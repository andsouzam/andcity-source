//! Intel XeSS super resolution in place of the engine's FidelityFX upscaler, ported from VODKA's `xess.rs`.
//!
//! Loaded dynamically from `libxess.dll` (XeSS SDK) in `DARNER_XESS_PATH` (`LARP_XESS_PATH`),
//! `xess\` beside the executable or beside `darner.exe`, or those folders directly.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::passes::{Is, turn};
use super::textures::Tex;

/// `xess_context_handle_t`.
type Handle = *mut c_void;

/// `xess_version_t`.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Version {
    major: u16,
    minor: u16,
    patch: u16,
    reserved: u16,
}

/// `xess_d3d12_init_params_t`.
#[repr(C)]
struct InitParams {
    output: [u32; 2],
    quality: i32,
    flags: u32,
    creation_node_mask: u32,
    visible_node_mask: u32,
    temp_buffer_heap: *mut c_void,
    buffer_heap_offset: u64,
    temp_texture_heap: *mut c_void,
    texture_heap_offset: u64,
    pipeline_library: *mut c_void,
}

/// `xess_d3d12_execute_params_t`.
#[repr(C)]
struct ExecuteParams {
    color: *mut c_void,
    velocity: *mut c_void,
    depth: *mut c_void,
    exposure_scale: *mut c_void,
    responsive_mask: *mut c_void,
    output: *mut c_void,
    jitter: [f32; 2],
    exposure: f32,
    reset_history: u32,
    input: [u32; 2],
    color_base: [u32; 2],
    velocity_base: [u32; 2],
    depth_base: [u32; 2],
    responsive_mask_base: [u32; 2],
    reserved0: [u32; 2],
    output_base: [u32; 2],
    descriptor_heap: *mut c_void,
    descriptor_heap_offset: u32,
}

const _: () = {
    assert!(size_of::<InitParams>() == 64);
    assert!(std::mem::offset_of!(InitParams, temp_buffer_heap) == 24);
    assert!(std::mem::offset_of!(ExecuteParams, jitter) == 48);
    assert!(std::mem::offset_of!(ExecuteParams, input) == 64);
    assert!(std::mem::offset_of!(ExecuteParams, descriptor_heap) == 120);
    assert!(size_of::<ExecuteParams>() == 136);
};

const SUCCESS: i32 = 0;

/// `xess_init_flags_t`.
const HIGH_RES_MV: u32 = 1 << 0;
const INVERTED_DEPTH: u32 = 1 << 1;
const EXPOSURE_SCALE_TEXTURE: u32 = 1 << 2;
const LDR_INPUT_COLOR: u32 = 1 << 6;
const JITTERED_MV: u32 = 1 << 7;
const ENABLE_AUTOEXPOSURE: u32 = 1 << 8;

/// `FFX_UPSCALE_ENABLE_*` create flags of the engine's description.
const FFX_HDR: u32 = 1 << 0;
const FFX_DISPLAY_RESOLUTION_MV: u32 = 1 << 1;
const FFX_MV_JITTERED: u32 = 1 << 2;
const FFX_DEPTH_INVERTED: u32 = 1 << 3;
const FFX_AUTO_EXPOSURE: u32 = 1 << 5;

type GetVersion = unsafe extern "C" fn(*mut Version) -> i32;
type CreateContext = unsafe extern "C" fn(device: *mut c_void, context: *mut Handle) -> i32;
type BuildPipelines = unsafe extern "C" fn(Handle, library: *mut c_void, blocking: bool, flags: u32) -> i32;
type Init = unsafe extern "C" fn(Handle, *const InitParams) -> i32;
type Execute = unsafe extern "C" fn(Handle, list: *mut c_void, *const ExecuteParams) -> i32;
type DestroyContext = unsafe extern "C" fn(Handle) -> i32;
type SetPair = unsafe extern "C" fn(Handle, f32, f32) -> i32;
type SetOne = unsafe extern "C" fn(Handle, f32) -> i32;
type LogCallback = unsafe extern "C" fn(message: *const std::ffi::c_char, level: i32);
type SetLogging = unsafe extern "C" fn(Handle, level: i32, Option<LogCallback>) -> i32;

struct Api {
    create: CreateContext,
    build: BuildPipelines,
    init: Init,
    execute: Execute,
    destroy: DestroyContext,
    velocity_scale: SetPair,
    exposure_multiplier: SetOne,
    logging: SetLogging,
}

static API: OnceLock<Api> = OnceLock::new();
static VERSION: OnceLock<String> = OnceLock::new();
static CREATED: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);

const LIBRARY: &str = "libxess.dll";

/// Whether XeSS super resolution is ready on this card.
pub(super) fn there() -> bool {
    API.get().is_some()
}

/// Candidate folders that may hold Intel's XeSS DLLs.
pub(super) fn candidate_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for var in ["DARNER_XESS_PATH", "LARP_XESS_PATH"] {
        if let Some(p) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            dirs.push(PathBuf::from(p));
        }
    }
    let program = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_owned));
    let darner = crate::mods::darners_folder();
    for base in [program, darner].into_iter().flatten() {
        for sub in [base.join("xess"), base] {
            if !dirs.contains(&sub) {
                dirs.push(sub);
            }
        }
    }
    dirs
}

fn library_path() -> Result<PathBuf, String> {
    let dirs = candidate_dirs();
    dirs.iter()
        .map(|d| d.join(LIBRARY))
        .find(|f| f.is_file())
        .ok_or_else(|| format!("{LIBRARY} not found in {:?}", dirs))
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn export(module: usize, name: &std::ffi::CStr) -> Result<usize, String> {
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    // SAFETY: a loaded module and a NUL-terminated ASCII export name.
    match unsafe { GetProcAddress(module as _, name.as_ptr().cast()) } {
        Some(f) => Ok(f as usize),
        None => Err(format!("{LIBRARY} has no {}", name.to_string_lossy())),
    }
}

/// Loads `libxess.dll` and checks that `device` supports XeSS.
pub(super) fn install(device: &ID3D12Device) {
    match prepare(device) {
        Ok(what) => tracing::info!("XeSS: ready ({what})"),
        Err(why) => tracing::info!("XeSS: not to be had ({why})"),
    }
}

fn prepare(device: &ID3D12Device) -> Result<String, String> {
    if let Some(version) = VERSION.get() {
        return Ok(format!("XeSS {version}"));
    }
    use windows_sys::Win32::System::LibraryLoader::{LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
    let path = std::path::absolute(library_path()?).map_err(|e| e.to_string())?;
    let w = wide(&path);
    // SAFETY: an absolute NUL-terminated path to Intel's DLL.
    let module = unsafe { LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if module.is_null() {
        return Err(format!("{} did not load: {}", path.display(), std::io::Error::last_os_error()));
    }
    let module = module as usize;
    let get_version = export(module, c"xessGetVersion")?;
    // SAFETY: Intel XeSS C ABI exports (`xess.h`, `xess_d3d12.h`).
    let api = unsafe {
        Api {
            create: std::mem::transmute::<usize, CreateContext>(export(module, c"xessD3D12CreateContext")?),
            build: std::mem::transmute::<usize, BuildPipelines>(export(module, c"xessD3D12BuildPipelines")?),
            init: std::mem::transmute::<usize, Init>(export(module, c"xessD3D12Init")?),
            execute: std::mem::transmute::<usize, Execute>(export(module, c"xessD3D12Execute")?),
            destroy: std::mem::transmute::<usize, DestroyContext>(export(module, c"xessDestroyContext")?),
            velocity_scale: std::mem::transmute::<usize, SetPair>(export(module, c"xessSetVelocityScale")?),
            exposure_multiplier: std::mem::transmute::<usize, SetOne>(export(module, c"xessSetExposureMultiplier")?),
            logging: std::mem::transmute::<usize, SetLogging>(export(module, c"xessSetLoggingCallback")?),
        }
    };
    let mut version = Version::default();
    // SAFETY: `version` is initialized output storage for `xessGetVersion`.
    let result = unsafe { std::mem::transmute::<usize, GetVersion>(get_version)(&mut version) };
    let version = if result == SUCCESS { format!("{}.{}.{}", version.major, version.minor, version.patch) } else { "?".to_owned() };
    let mut probe: Handle = std::ptr::null_mut();
    // SAFETY: a live D3D12 device and output pointer.
    let result = unsafe { (api.create)(device.as_raw(), &mut probe) };
    if result < SUCCESS || probe.is_null() {
        return Err(format!("XeSS {version} at {} takes no context on this card ({})", path.display(), result_name(result)));
    }
    // SAFETY: destroy the probe context just created.
    unsafe { (api.destroy)(probe) };
    let _ = API.set(api);
    let _ = VERSION.set(version.clone());
    Ok(format!("XeSS {version} at {}", path.display()))
}

fn result_name(result: i32) -> String {
    let name = match result {
        2 => "warning: old driver",
        1 => "warning: nonexisting folder",
        0 => "success",
        -1 => "unsupported device",
        -2 => "unsupported driver",
        -3 => "uninitialized",
        -4 => "invalid argument",
        -5 => "device out of memory",
        -6 => "device error",
        -7 => "not implemented",
        -8 => "invalid context",
        -9 => "operation in progress",
        -10 => "unsupported",
        -11 => "cannot load library",
        -12 => "wrong call order",
        _ => "unknown",
    };
    format!("{result}, {name}")
}

unsafe extern "C" fn log(message: *const std::ffi::c_char, level: i32) {
    if message.is_null() {
        return;
    }
    // SAFETY: NUL-terminated string from XeSS SDK for this callback invocation.
    let text = unsafe { std::ffi::CStr::from_ptr(message) }.to_string_lossy();
    if level >= 3 {
        tracing::error!("XeSS: {text}");
    } else {
        tracing::warn!("XeSS: {text}");
    }
}

fn preset(ratio: f32) -> (i32, &'static str) {
    match ratio {
        r if r <= 1.01 => (106, "native anti-aliasing"),
        r if r <= 1.51 => (104, "ultra quality"),
        r if r <= 1.71 => (103, "quality"),
        r if r <= 2.01 => (102, "balanced"),
        r if r <= 2.31 => (101, "performance"),
        _ => (100, "ultra performance"),
    }
}

struct Runtime {
    handle: Handle,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    initialised: Option<u32>,
    velocity_scale: [f32; 2],
    exposure_multiplier: f32,
    evaluated: bool,
}

// SAFETY: XeSS context handles are accessed exclusively under `State`'s mutex.
unsafe impl Send for Runtime {}
// SAFETY: synchronized by `State`'s mutex.
unsafe impl Sync for Runtime {}

impl Drop for Runtime {
    fn drop(&mut self) {
        if let Some(api) = API.get() {
            // SAFETY: owned context, released after the 5s retire grace window (`LEFT_XESS`).
            unsafe { (api.destroy)(self.handle) };
        }
    }
}

/// An XeSS upscaling context tied to the engine's `ffxCreateContext`.
pub(super) struct Context {
    runtime: Arc<Runtime>,
    flags: u32,
    max_render: [u32; 2],
    output: [u32; 2],
    quality: i32,
}

fn init_flags(ffx_flags: u32, exposure_texture: bool) -> u32 {
    let mut flags = 0;
    if ffx_flags & FFX_HDR == 0 {
        flags |= LDR_INPUT_COLOR;
    }
    if ffx_flags & FFX_DISPLAY_RESOLUTION_MV != 0 {
        flags |= HIGH_RES_MV;
    }
    if ffx_flags & FFX_MV_JITTERED != 0 {
        flags |= JITTERED_MV;
    }
    if ffx_flags & FFX_DEPTH_INVERTED != 0 {
        flags |= INVERTED_DEPTH;
    }
    if exposure_texture && ffx_flags & FFX_AUTO_EXPOSURE == 0 {
        flags |= EXPOSURE_SCALE_TEXTURE;
    } else {
        flags |= ENABLE_AUTOEXPOSURE;
    }
    flags
}

fn negate_jitter() -> bool {
    static NEGATE: OnceLock<bool> = OnceLock::new();
    *NEGATE.get_or_init(|| {
        std::env::var("DARNER_XESS_JITTER").or_else(|_| std::env::var("LARP_XESS_JITTER")).as_deref() == Ok("negate")
    })
}

fn set_changed<T: PartialEq>(cached: &mut T, value: T, set: impl FnOnce() -> i32) -> Result<(), i32> {
    if *cached != value {
        let code = set();
        if code < SUCCESS {
            return Err(code);
        }
        *cached = value;
    }
    Ok(())
}

impl State {
    fn begin(&mut self, requested: bool) -> bool {
        let prior = std::mem::take(&mut self.evaluated);
        requested || !prior
    }
}

fn once_failed(what: &str, result: i32) {
    FAILED.fetch_add(1, Relaxed);
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::error!(what, result = %result_name(result), "XeSS: call failed (said once)");
    }
}

/// Dispatch inputs forwarded from `dlss::evaluate`.
pub(super) struct Dispatch<'a> {
    pub(super) color: &'a Arc<Tex>,
    pub(super) depth: &'a Arc<Tex>,
    pub(super) vectors: &'a Arc<Tex>,
    pub(super) clean: [Option<&'a ID3D12Resource>; 2],
    pub(super) exposure: Option<&'a Arc<Tex>>,
    pub(super) output: &'a ID3D12Resource,
    pub(super) jitter: [f32; 2],
    pub(super) vectors_scale: [f32; 2],
    pub(super) render: [u32; 2],
    pub(super) output_size: [u32; 2],
    pub(super) pre_exposure: f32,
    pub(super) reset: bool,
}

impl Context {
    /// Creates an XeSS context from the engine's `ffxCreateContextDescUpscale` at `desc`.
    ///
    /// # Safety
    /// `desc` points to a readable `ffxCreateContextDescUpscale` struct.
    pub(super) unsafe fn new(device: &ID3D12Device, desc: *const u8) -> Result<Self, String> {
        let api = API.get().ok_or("XeSS is not loaded")?;
        let read = |offset: usize| -> u32 {
            // SAFETY: caller guarantees `desc` points to a valid create description.
            unsafe { desc.add(offset).cast::<u32>().read_unaligned() }
        };
        let flags = read(0x10);
        let max_render = [read(0x14), read(0x18)];
        let output = [read(0x1C), read(0x20)];
        let ratio = (output[0] as f32 / max_render[0].max(1) as f32).max(output[1] as f32 / max_render[1].max(1) as f32);
        let (quality, quality_name) = preset(ratio);
        let mut handle: Handle = std::ptr::null_mut();
        // SAFETY: live D3D12 device and output context pointer.
        let result = unsafe { (api.create)(device.as_raw(), &mut handle) };
        if result < SUCCESS || handle.is_null() {
            return Err(format!("{max_render:?} to {output:?} is refused ({})", result_name(result)));
        }
        // SAFETY: context created above, callback has `'static` lifetime.
        unsafe { (api.logging)(handle, 2, Some(log)) };
        let runtime = Arc::new(Runtime { handle, state: Mutex::new(State::default()) });
        CREATED.fetch_add(1, Relaxed);
        let predicted = init_flags(flags, flags & FFX_AUTO_EXPOSURE == 0);
        let started = std::time::Instant::now();
        // SAFETY: newly created context, no pipeline library, blocking build for predicted flags.
        let built = unsafe { (api.build)(handle, std::ptr::null_mut(), true, predicted) };
        tracing::info!(
            flags = format_args!("{flags:#x}"),
            max_render = format_args!("{}x{}", max_render[0], max_render[1]),
            output = format_args!("{}x{}", output[0], output[1]),
            preset = quality_name,
            pipelines = %result_name(built),
            build_ms = started.elapsed().as_millis() as u64,
            "XeSS: upscaler context made"
        );
        Ok(Self { runtime, flags, max_render, output, quality })
    }

    /// Records `xessD3D12Execute` into `list` with input textures at `Is::Home` and `output` already in `Is::Written`.
    pub(super) fn record(&mut self, list: &ID3D12GraphicsCommandList7, d: &Dispatch) -> Result<(), String> {
        let api = API.get().ok_or("XeSS is not loaded")?;
        if d.output_size != self.output || d.render.contains(&0) || d.output_size.contains(&0) || d.render[0] > self.max_render[0] || d.render[1] > self.max_render[1] {
            return Err(format!("dispatch sizes {:?} -> {:?} outside context {:?} -> {:?}", d.render, d.output_size, self.max_render, self.output));
        }
        let mut s = self.runtime.state.lock().unwrap_or_else(|e| e.into_inner());
        let reset = s.begin(d.reset);
        let flags = match s.initialised {
            Some(flags) => flags,
            None => {
                let flags = init_flags(self.flags, d.exposure.is_some());
                let params = InitParams {
                    output: self.output,
                    quality: self.quality,
                    flags,
                    creation_node_mask: 1,
                    visible_node_mask: 1,
                    temp_buffer_heap: std::ptr::null_mut(),
                    buffer_heap_offset: 0,
                    temp_texture_heap: std::ptr::null_mut(),
                    texture_heap_offset: 0,
                    pipeline_library: std::ptr::null_mut(),
                };
                // SAFETY: valid XeSS context and stack `InitParams`.
                let result = unsafe { (api.init)(self.runtime.handle, &params) };
                if result < SUCCESS {
                    once_failed("initialising", result);
                    return Err(format!("XeSS init refused ({})", result_name(result)));
                }
                tracing::info!(
                    init_flags = format_args!("{flags:#x}"),
                    exposure_texture = flags & EXPOSURE_SCALE_TEXTURE != 0,
                    auto_exposure = flags & ENABLE_AUTOEXPOSURE != 0,
                    "XeSS: context initialised"
                );
                s.initialised = Some(flags);
                flags
            }
        };
        let scale = [
            if d.vectors_scale[0] == 0.0 { 1.0 } else { d.vectors_scale[0] },
            if d.vectors_scale[1] == 0.0 { 1.0 } else { d.vectors_scale[1] },
        ];
        // SAFETY: initialized XeSS context locked by `s`.
        if let Err(code) = set_changed(&mut s.velocity_scale, scale, || unsafe { (api.velocity_scale)(self.runtime.handle, scale[0], scale[1]) }) {
            once_failed("setting velocity scale", code);
            return Err(format!("XeSS velocity scale refused ({})", result_name(code)));
        }
        let multiplier = if d.pre_exposure.is_finite() && d.pre_exposure > 0.0 { 1.0 / d.pre_exposure } else { 1.0 };
        // SAFETY: initialized XeSS context locked by `s`.
        if let Err(code) = set_changed(&mut s.exposure_multiplier, multiplier, || unsafe { (api.exposure_multiplier)(self.runtime.handle, multiplier) }) {
            once_failed("setting exposure multiplier", code);
            return Err(format!("XeSS exposure multiplier refused ({})", result_name(code)));
        }
        let exposure_res = if flags & EXPOSURE_SCALE_TEXTURE != 0 {
            match d.exposure {
                Some(e) => e.resource.as_raw(),
                None => return Err("XeSS expected exposure texture missing".into()),
            }
        } else {
            std::ptr::null_mut()
        };
        let jitter = if negate_jitter() { [-d.jitter[0], -d.jitter[1]] } else { d.jitter };

        let mut read: Vec<&Arc<Tex>> = [
            if d.clean[0].is_some() { None } else { Some(d.color) },
            Some(d.depth),
            if d.clean[1].is_some() { None } else { Some(d.vectors) },
            d.exposure,
        ]
        .into_iter()
        .flatten()
        .collect();
        read.sort_by_key(|t| t.id);
        read.dedup_by_key(|t| t.id);
        read.iter().map(|t| &t.resource).chain(d.clean.iter().flatten().copied()).for_each(|t| turn(list, t, Is::Home, Is::Read));

        let params = ExecuteParams {
            color: d.clean[0].unwrap_or(&d.color.resource).as_raw(),
            velocity: d.clean[1].unwrap_or(&d.vectors.resource).as_raw(),
            depth: d.depth.resource.as_raw(),
            exposure_scale: exposure_res,
            responsive_mask: std::ptr::null_mut(),
            output: d.output.as_raw(),
            jitter,
            exposure: 1.0,
            reset_history: u32::from(reset),
            input: d.render,
            color_base: [0, 0],
            velocity_base: [0, 0],
            depth_base: [0, 0],
            responsive_mask_base: [0, 0],
            reserved0: [0, 0],
            output_base: [0, 0],
            descriptor_heap: std::ptr::null_mut(),
            descriptor_heap_offset: 0,
        };
        // SAFETY: initialized XeSS context, open command list, resources in NON_PIXEL_SHADER_RESOURCE / UNORDERED_ACCESS.
        let result = unsafe { (api.execute)(self.runtime.handle, list.as_raw(), &params) };
        s.evaluated = result >= SUCCESS;

        read.iter().map(|t| &t.resource).chain(d.clean.iter().flatten().copied()).for_each(|t| turn(list, t, Is::Read, Is::Home));
        if result < SUCCESS {
            once_failed("executing", result);
            return Err(format!("XeSS execute refused ({})", result_name(result)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_cut_only_the_affected_history_until_success() {
        let mut s = State::default();
        assert!(s.begin(false));
        s.evaluated = true;
        assert!(!s.begin(false));
        s.evaluated = true;
        assert!(s.begin(true));
        assert!(s.begin(false));
    }

    #[test]
    fn rejected_setters_are_retried() {
        let mut cached = 1.0;
        assert_eq!(set_changed(&mut cached, 2.0, || -1), Err(-1));
        assert_eq!(cached, 1.0);
        assert_eq!(set_changed(&mut cached, 2.0, || 1), Ok(()));
        assert_eq!(cached, 2.0);
        assert_eq!(set_changed(&mut cached, 2.0, || panic!()), Ok(()));
    }

    #[test]
    fn presets_hold_the_title_ratios() {
        assert_eq!(preset(1.0).0, 106);
        assert_eq!(preset(1.5).0, 104);
        assert_eq!(preset(1.0 / 0.58).0, 102);
        assert_eq!(preset(2.0).0, 102);
        assert_eq!(preset(3.0).0, 100);
    }

    #[test]
    fn flags_follow_the_title() {
        assert_eq!(init_flags(0x29, false), INVERTED_DEPTH | ENABLE_AUTOEXPOSURE);
        assert_eq!(init_flags(0x29, true), INVERTED_DEPTH | ENABLE_AUTOEXPOSURE);
        assert_eq!(init_flags(FFX_DEPTH_INVERTED, true), LDR_INPUT_COLOR | INVERTED_DEPTH | EXPOSURE_SCALE_TEXTURE);
    }
}
