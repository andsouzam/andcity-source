//! Intel XeSS frame generation (`frame_generator = xess` / `DARNER_XESS_FG=<2..4>`), ported from VODKA's `xefg.rs`.
//!
//! Uses Intel's `libxess_fg.dll` + `libxell.dll` (XeSS SDK 3.0+) proxy swap chain.

use std::ffi::{CStr, c_char, c_void};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_STATES, ID3D12CommandQueue, ID3D12Device, ID3D12GraphicsCommandList7, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::{DXGI_SWAP_CHAIN_DESC1, IDXGIFactory2, IDXGISwapChain3, IDXGISwapChain4};
use windows::core::{GUID, Interface};

type Handle = *mut c_void;
type LogFn = unsafe extern "C" fn(*const c_char, u32, *mut c_void);

const SUCCESS: i32 = 0;
const INIT_INVERTED_DEPTH: u32 = 1 << 0;
const INIT_HIGH_RES_MV: u32 = 1 << 2;
const INIT_JITTERED_MV: u32 = 1 << 4;
const RES_HUDLESS_COLOR: u32 = 0;
const RES_DEPTH: u32 = 1;
const RES_MOTION_VECTOR: u32 = 2;
const RV_ONLY_NOW: u32 = 1;
const UI_MODE_BACKBUFFER_HUDLESS: u32 = 4;
const LOG_WARNING: u32 = 2;
const XELL_SIMULATION_START: u32 = 0;
const XELL_SIMULATION_END: u32 = 1;
const XELL_RENDERSUBMIT_START: u32 = 2;
const XELL_RENDERSUBMIT_END: u32 = 3;
const XELL_PRESENT_START: u32 = 4;
const XELL_PRESENT_END: u32 = 5;

#[repr(C)]
struct InitParams {
    application_swap_chain: *mut c_void,
    init_flags: u32,
    max_interpolated_frames: u32,
    creation_node_mask: u32,
    visible_node_mask: u32,
    temp_buffer_heap: *mut c_void,
    buffer_heap_offset: u64,
    temp_texture_heap: *mut c_void,
    texture_heap_offset: u64,
    pipeline_library: *mut c_void,
    ui_mode: u32,
}

#[repr(C)]
struct ResourceData {
    kind: u32,
    validity: u32,
    base: [u32; 2],
    size: [u32; 2],
    resource: *mut c_void,
    incoming_state: i32,
}

#[repr(C)]
struct FrameConstants {
    view: [f32; 16],
    projection: [f32; 16],
    jitter: [f32; 2],
    motion_scale: [f32; 2],
    reset_history: u32,
    frame_render_time: f32,
}

#[repr(C)]
#[derive(Default)]
struct PresentStatus {
    frames_presented: u32,
    frame_gen_result: i32,
    is_frame_gen_enabled: u32,
}

#[repr(C)]
#[derive(Default)]
struct Properties {
    required_descriptor_count: u32,
    temp_buffer_heap_size: u64,
    temp_texture_heap_size: u64,
    constant_buffer_size: u64,
    max_supported_interpolations: u32,
}

#[repr(C)]
#[derive(Default)]
struct Version {
    major: u16,
    minor: u16,
    patch: u16,
    reserved: u16,
}

#[repr(C)]
struct SleepParams {
    minimum_interval_us: u32,
    bits: u32,
}

const _: () = {
    assert!(size_of::<InitParams>() == 72);
    assert!(size_of::<ResourceData>() == 40);
    assert!(size_of::<FrameConstants>() == 152);
    assert!(size_of::<Properties>() == 40);
};

type Destroy = unsafe extern "C" fn(Handle) -> i32;

struct Owned(Handle, Destroy);

impl Owned {
    fn transfer(self) -> Handle {
        std::mem::ManuallyDrop::new(self).0
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: owned SDK handle destroyed before transfer.
        unsafe { (self.1)(self.0) };
    }
}

struct Api {
    destroy: Destroy,
    xell_destroy: Destroy,
    create: unsafe extern "C" fn(*mut c_void, *mut Handle) -> i32,
    set_logging: unsafe extern "C" fn(Handle, u32, LogFn, *mut c_void) -> i32,
    set_latency: unsafe extern "C" fn(Handle, Handle) -> i32,
    init_from_desc: unsafe extern "C" fn(Handle, HWND, *const DXGI_SWAP_CHAIN_DESC1, *const c_void, *mut c_void, *mut c_void, *const InitParams) -> i32,
    swap_chain_ptr: unsafe extern "C" fn(Handle, *const GUID, *mut *mut c_void) -> i32,
    properties: unsafe extern "C" fn(Handle, *mut Properties) -> i32,
    set_interpolated: unsafe extern "C" fn(Handle, u32) -> i32,
    set_enabled: unsafe extern "C" fn(Handle, u32) -> i32,
    tag_resource: unsafe extern "C" fn(Handle, *mut c_void, u32, *const ResourceData) -> i32,
    tag_constants: unsafe extern "C" fn(Handle, u32, *const FrameConstants) -> i32,
    set_present_id: unsafe extern "C" fn(Handle, u32) -> i32,
    last_status: unsafe extern "C" fn(Handle, *mut PresentStatus) -> i32,
    xell_create: unsafe extern "C" fn(*mut c_void, *mut Handle) -> i32,
    xell_sleep_mode: unsafe extern "C" fn(Handle, *const SleepParams) -> i32,
    xell_sleep: unsafe extern "C" fn(Handle, u32) -> i32,
    xell_marker: unsafe extern "C" fn(Handle, u32, u32) -> i32,
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();
static VERSION: OnceLock<String> = OnceLock::new();

fn asked() -> u32 {
    static ENV: OnceLock<Option<u32>> = OnceLock::new();
    let env = *ENV.get_or_init(|| {
        std::env::var("DARNER_XESS_FG")
            .or_else(|_| std::env::var("LARP_XESS_FG"))
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(|v| v.trim().trim_end_matches(['x', 'X']).parse().ok().filter(|n| (2..=4).contains(n)).unwrap_or(0))
    });
    env.unwrap_or_else(super::generate::asked_of_xess)
}

/// XeSS frame generation was asked at startup (and its DLLs are needed).
pub(super) fn on() -> bool {
    asked() > 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Startup {
    Disabled,
    Pending,
    Active,
    PlainFallback,
}

static STARTUP: AtomicU8 = AtomicU8::new(Startup::Pending as u8);

fn phase(requested: bool, state: u8) -> Startup {
    if !requested {
        Startup::Disabled
    } else if state == Startup::Active as u8 {
        Startup::Active
    } else if state == Startup::PlainFallback as u8 {
        Startup::PlainFallback
    } else {
        Startup::Pending
    }
}

fn startup() -> Startup {
    phase(on(), STARTUP.load(Acquire))
}

/// Intel's swap chain is active in this run.
pub(super) fn presents() -> bool {
    startup() == Startup::Active
}

/// Intel's swap chain was asked for and declined / could not load.
pub(super) fn failed() -> bool {
    startup() == Startup::PlainFallback
}

fn resolve_xess_dir() -> Result<PathBuf, String> {
    let dirs = super::xess::candidate_dirs();
    dirs.iter()
        .find(|d| d.join("libxess_fg.dll").is_file() && d.join("libxell.dll").is_file())
        .cloned()
        .ok_or_else(|| format!("libxess_fg.dll/libxell.dll not found in {:?}", dirs))
}

/// Both XeSS-FG libraries exist on disk.
pub(super) fn installed() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| resolve_xess_dir().is_ok())
}

/// XeLL owns frame pacing/latency reduction when XeSS FG is pending or active and installed.
pub(super) fn reserves_latency() -> bool {
    matches!(startup(), Startup::Pending | Startup::Active) && installed()
}

/// Proxy swap chain should be used rather than creating a separate `Front` queue.
pub(super) fn reserves_swap_chain() -> bool {
    reserves_latency()
}

/// Whether frames are being gathered for XeSS FG right now.
pub(super) fn gathers() -> bool {
    presents() && !super::generate::is_xess_paused()
}

static SHOWN_EACH: AtomicU32 = AtomicU32::new(0);
static MOST: AtomicU32 = AtomicU32::new(0);
static GENERATED: AtomicU64 = AtomicU64::new(0);
static ACTIVE_NOW: AtomicBool = AtomicBool::new(false);
static HINT_FLAGS: AtomicU32 = AtomicU32::new(INIT_INVERTED_DEPTH);
static NEEDS_REBUILD: AtomicBool = AtomicBool::new(false);

pub(super) fn needs_rebuild() -> bool {
    NEEDS_REBUILD.swap(false, Relaxed)
}

/// Releases XeSS-FG and XeLL contexts after the swap chain (`Proxy::Xess`) has been dropped.
pub(super) fn shutdown() {
    let mut slot = held();
    let Some(r) = slot.take() else { return };
    if let Some(api) = api() {
        // SAFETY: swap chain already dropped before calling shutdown; destroy FG before XeLL.
        unsafe {
            (api.destroy)(r.fg);
            (api.xell_destroy)(r.xell);
        }
    }
    ACTIVE_NOW.store(false, Relaxed);
    SHOWN_EACH.store(0, Relaxed);
    MOST.store(0, Relaxed);
    let _ = STARTUP.compare_exchange(Startup::Active as u8, Startup::Pending as u8, Release, Relaxed);
}

#[allow(dead_code)]
pub(super) fn active_now() -> bool {
    presents() && ACTIVE_NOW.load(Relaxed)
}

pub(super) fn most() -> u32 {
    MOST.load(Relaxed)
}

pub(super) fn capped() -> Option<(u32, u32)> {
    if !presents() {
        return None;
    }
    held_to(asked(), most())
}

fn held_to(asked: u32, most: u32) -> Option<(u32, u32)> {
    (most > 0 && asked > most).then_some((asked, most))
}

/// Status string for the settings menu.
pub(super) fn does() -> String {
    if failed() {
        return "No frame generation: XeSS refused the swap chain (see log)".into();
    }
    if !presents() {
        return "Frame generation (XeSS) waits for the window".into();
    }
    let each = SHOWN_EACH.load(Relaxed);
    if each > 1 {
        let cap = match capped() {
            Some((wanted, offered)) => format!(" ({wanted}x asked, {offered}x max here)"),
            None => String::new(),
        };
        format!("Frame generation: {each}x{cap}, by XeSS")
    } else if super::generate::is_xess_paused() {
        "Frame generation (XeSS) rests".into()
    } else {
        "Frame generation (XeSS) waits for a frame of the world".into()
    }
}

fn load() -> Result<Api, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
    let dir = resolve_xess_dir()?;
    let open = |name: &str| -> Result<_, String> {
        let path = std::path::absolute(dir.join(name)).map_err(|e| e.to_string())?;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: NUL-terminated absolute path to Intel's DLL.
        let module = unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if module.is_null() { Err(format!("cannot load {}: {}", path.display(), std::io::Error::last_os_error())) } else { Ok(module) }
    };
    let xell = open("libxell.dll")?;
    let fg = open("libxess_fg.dll")?;
    let find = |m, name: &CStr| -> Result<usize, String> {
        // SAFETY: loaded module and NUL-terminated export name.
        unsafe { GetProcAddress(m, name.as_ptr().cast()) }.map(|f| f as usize).ok_or_else(|| format!("no {}", name.to_string_lossy()))
    };
    macro_rules! f {
        ($m:expr, $n:literal) => {
            // SAFETY: export matches the struct field's XeSS SDK signature.
            unsafe { std::mem::transmute::<usize, _>(find($m, $n)?) }
        };
    }
    let mut v = Version::default();
    let get_version: unsafe extern "C" fn(*mut Version) -> i32 = f!(fg, c"xefgSwapChainGetVersion");
    // SAFETY: stack `Version` struct for SDK version query.
    if unsafe { get_version(&mut v) } == SUCCESS {
        let _ = VERSION.set(format!("{}.{}.{}", v.major, v.minor, v.patch));
    }
    Ok(Api {
        destroy: f!(fg, c"xefgSwapChainDestroy"),
        xell_destroy: f!(xell, c"xellDestroyContext"),
        create: f!(fg, c"xefgSwapChainD3D12CreateContext"),
        set_logging: f!(fg, c"xefgSwapChainSetLoggingCallback"),
        set_latency: f!(fg, c"xefgSwapChainSetLatencyReduction"),
        init_from_desc: f!(fg, c"xefgSwapChainD3D12InitFromSwapChainDesc"),
        swap_chain_ptr: f!(fg, c"xefgSwapChainD3D12GetSwapChainPtr"),
        properties: f!(fg, c"xefgSwapChainGetProperties"),
        set_interpolated: f!(fg, c"xefgSwapChainSetNumInterpolatedFrames"),
        set_enabled: f!(fg, c"xefgSwapChainSetEnabled"),
        tag_resource: f!(fg, c"xefgSwapChainD3D12TagFrameResource"),
        tag_constants: f!(fg, c"xefgSwapChainTagFrameConstants"),
        set_present_id: f!(fg, c"xefgSwapChainSetPresentId"),
        last_status: f!(fg, c"xefgSwapChainGetLastPresentStatus"),
        xell_create: f!(xell, c"xellD3D12CreateContext"),
        xell_sleep_mode: f!(xell, c"xellSetSleepMode"),
        xell_sleep: f!(xell, c"xellSleep"),
        xell_marker: f!(xell, c"xellAddMarkerData"),
    })
}

fn api() -> Option<&'static Api> {
    match API.get_or_init(load) {
        Ok(api) => Some(api),
        Err(why) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(why, "XeSS frame generation: not loaded; plain presentation used");
            }
            None
        }
    }
}

unsafe extern "C" fn log(message: *const c_char, level: u32, _: *mut c_void) {
    if message.is_null() {
        return;
    }
    // SAFETY: NUL-terminated string passed by XeSS-FG SDK during callback.
    let text = unsafe { CStr::from_ptr(message) }.to_string_lossy();
    if level >= 3 {
        tracing::warn!(%text, "XeSS frame generation");
    } else {
        tracing::info!(%text, "XeSS frame generation");
    }
}

struct Running {
    fg: Handle,
    xell: Handle,
    id: u32,
    flags: u32,
    interpolated: u32,
    max_interpolated: u32,
    enabled: bool,
    slept: Option<u32>,
    meter: Meter,
}

struct Meter {
    start: std::time::Instant,
    last: Option<std::time::Instant>,
    presents: u32,
    shown: u64,
    longest_ms: f32,
    untagged: u32,
    pauses: u32,
}

impl Meter {
    fn new() -> Self {
        Self { start: std::time::Instant::now(), last: None, presents: 0, shown: 0, longest_ms: 0.0, untagged: 0, pauses: 0 }
    }

    fn presented(&mut self, shown: u32) {
        let now = std::time::Instant::now();
        if let Some(last) = self.last {
            let ms = now.duration_since(last).as_secs_f32() * 1000.0;
            self.longest_ms = self.longest_ms.max(ms);
        }
        self.last = Some(now);
        self.presents += 1;
        self.shown += u64::from(shown.max(1));
        let secs = now.duration_since(self.start).as_secs_f64();
        if secs >= 5.0 {
            tracing::info!(
                "XeSS frame generation: {:.1} presents/s, {:.1} shown/s; max gap {:.1} ms; {} untagged, {} pauses",
                f64::from(self.presents) / secs,
                self.shown as f64 / secs,
                self.longest_ms,
                self.untagged,
                self.pauses,
            );
            let last = self.last;
            *self = Self::new();
            self.last = last;
        }
    }
}

// SAFETY: accessed exclusively under `RUNNING` mutex on the presenting thread.
unsafe impl Send for Running {}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

fn held() -> std::sync::MutexGuard<'static, Option<Running>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Creates Intel's proxy swap chain if XeSS FG was asked at startup.
pub(super) fn swap_chain(
    factory: &IDXGIFactory2,
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    hwnd: HWND,
    desc: &DXGI_SWAP_CHAIN_DESC1,
) -> Option<IDXGISwapChain3> {
    if startup() != Startup::Pending {
        return None;
    }
    let mut slot = held();
    activate(asked(), &STARTUP, &MOST, &SHOWN_EACH, &mut slot, || build(factory, device, queue, hwnd, desc))
}

fn activate<C, R>(
    requested: u32,
    state: &AtomicU8,
    most: &AtomicU32,
    shown: &AtomicU32,
    slot: &mut Option<R>,
    attempt: impl FnOnce() -> Result<(C, R, u32), String>,
) -> Option<C> {
    if phase(requested != 0, state.load(Acquire)) != Startup::Pending {
        return None;
    }
    match attempt() {
        Ok((chain, running, offered)) => {
            *slot = Some(running);
            shown.store(0, Relaxed);
            most.store(offered, Relaxed);
            state.store(Startup::Active as u8, Release);
            Some(chain)
        }
        Err(why) => {
            shown.store(0, Relaxed);
            most.store(0, Relaxed);
            tracing::warn!(why, "XeSS frame generation declined the swap chain, using plain presentation");
            state.store(Startup::PlainFallback as u8, Release);
            None
        }
    }
}

fn checked(stage: &str, code: i32) -> Result<(), String> {
    if code == SUCCESS { Ok(()) } else { Err(format!("{stage} ({code})")) }
}

fn build(
    factory: &IDXGIFactory2,
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    hwnd: HWND,
    desc: &DXGI_SWAP_CHAIN_DESC1,
) -> Result<(IDXGISwapChain3, Running, u32), String> {
    let api = API.get_or_init(load).as_ref().map_err(|why| format!("loading: {why}"))?;
    let mut xell = null_mut();
    // SAFETY: live device and stack pointer for XeLL context.
    checked("XeLL create", unsafe { (api.xell_create)(device.as_raw(), &mut xell) })?;
    if xell.is_null() {
        return Err("null XeLL handle".into());
    }
    let latency = Owned(xell, api.xell_destroy);
    // SAFETY: live XeLL context enabling latency sleep mode.
    checked("XeLL sleep mode", unsafe { (api.xell_sleep_mode)(xell, &SleepParams { minimum_interval_us: 0, bits: 1 }) })?;
    let mut fg = null_mut();
    // SAFETY: live device and stack pointer for XeSS-FG context.
    checked("FG create", unsafe { (api.create)(device.as_raw(), &mut fg) })?;
    if fg.is_null() {
        return Err("null FG handle".into());
    }
    let generation = Owned(fg, api.destroy);
    let flags = HINT_FLAGS.load(Relaxed);
    let params = InitParams {
        application_swap_chain: null_mut(),
        init_flags: flags,
        max_interpolated_frames: u32::MAX,
        creation_node_mask: 0,
        visible_node_mask: 0,
        temp_buffer_heap: null_mut(),
        buffer_heap_offset: 0,
        temp_texture_heap: null_mut(),
        texture_heap_offset: 0,
        pipeline_library: null_mut(),
        ui_mode: UI_MODE_BACKBUFFER_HUDLESS,
    };
    let mut chain = null_mut();
    // SAFETY: live device, queue, factory, HWND and DXGI desc outliving init.
    unsafe {
        if let Err(why) = checked("logging", (api.set_logging)(fg, LOG_WARNING, log, null_mut())) {
            tracing::debug!(why, "XeSS FG logging unavailable");
        }
        checked("latency binding", (api.set_latency)(fg, xell))?;
        if let Err(why) = checked("initialization", (api.init_from_desc)(fg, hwnd, desc, null(), queue.as_raw(), factory.as_raw(), &params)) {
            const ALLOW_TEARING: u32 = windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32;
            if desc.Flags & ALLOW_TEARING != 0 {
                let mut plain_desc = *desc;
                plain_desc.Flags &= !ALLOW_TEARING;
                tracing::info!(why, "XeSS frame generation: retrying swap chain init without ALLOW_TEARING flag");
                checked("initialization", (api.init_from_desc)(fg, hwnd, &plain_desc, null(), queue.as_raw(), factory.as_raw(), &params))?;
            } else {
                return Err(why);
            }
        }
        checked("proxy fetch", (api.swap_chain_ptr)(fg, &IDXGISwapChain4::IID, &mut chain))?;
    }
    if chain.is_null() {
        return Err("null proxy".into());
    }
    // SAFETY: `swap_chain_ptr` returned an owned `IDXGISwapChain4` interface pointer.
    let proxy = unsafe { IDXGISwapChain4::from_raw(chain) };
    let mut props = Properties::default();
    // SAFETY: live FG handle and stack `Properties`.
    checked("properties", unsafe { (api.properties)(fg, &mut props) })?;
    let max_interpolated = props.max_supported_interpolations.max(1);
    let interpolated = (asked().saturating_sub(1)).clamp(1, max_interpolated);
    if props.max_supported_interpolations == 0 {
        return Err("no supported interpolation count".into());
    }
    // SAFETY: `interpolated` is clamped to `max_supported_interpolations`.
    checked("interpolation count", unsafe { (api.set_interpolated)(fg, interpolated) })?;
    let swap_chain = proxy.cast().map_err(|e| format!("proxy cast: {e}"))?;
    let most = props.max_supported_interpolations.saturating_add(1);
    tracing::info!(
        version = VERSION.get().map_or("?", String::as_str),
        asked = asked(),
        most,
        multiplier = interpolated.saturating_add(1),
        flags,
        "XeSS frame generation: its swap chain presents"
    );
    let running = Running { fg: generation.transfer(), xell: latency.transfer(), id: 0, flags, interpolated, max_interpolated, enabled: false, slept: None, meter: Meter::new() };
    Ok((swap_chain, running, most))
}

fn flat(m: [[f32; 4]; 4]) -> [f32; 16] {
    let mut out = [0.0; 16];
    for (i, row) in m.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(row);
    }
    out
}

/// Tags the current frame on `list` before execution (`hudless` in `hudless_state` = COMMON/PRESENT `0`).
pub(super) fn tag(
    list: &ID3D12GraphicsCommandList7,
    hudless: &ID3D12Resource,
    hudless_state: D3D12_RESOURCE_STATES,
    size: [u32; 2],
    inputs: Option<&super::generate::Inputs>,
) {
    let mut running = held();
    let Some(r) = running.as_mut() else { return };
    let Some(api) = api() else { return };
    let id = r.id;
    sleep(api, r);
    // SAFETY: live XeLL context and sequential frame id.
    unsafe {
        for marker in [XELL_SIMULATION_START, XELL_SIMULATION_END, XELL_RENDERSUBMIT_START] {
            (api.xell_marker)(r.xell, id, marker);
        }
    }
    let Some(input) = inputs.filter(|_| !super::generate::is_xess_paused()) else {
        r.meter.untagged += 1;
        set_enabled(api, r, false);
        return;
    };
    let Some(view) = input.view else {
        r.meter.untagged += 1;
        set_enabled(api, r, false);
        return;
    };
    let vectors_at_output = input.said.vectors_size == size && input.said.render != size;
    let want = (if input.said.inverted { INIT_INVERTED_DEPTH } else { 0 })
        | (if input.said.vectors_jittered { INIT_JITTERED_MV } else { 0 })
        | (if vectors_at_output { INIT_HIGH_RES_MV } else { 0 });
    if want != r.flags {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::info!(made = r.flags, frame = want, "XeSS frame generation: updating swap chain flags to match motion vector / depth layout");
        }
        HINT_FLAGS.store(want, Relaxed);
        NEEDS_REBUILD.store(true, Relaxed);
        set_enabled(api, r, false);
        return;
    }
    let want_interp = asked().saturating_sub(1).clamp(1, r.max_interpolated);
    if want_interp != r.interpolated {
        // SAFETY: live FG handle and clamped interpolation count.
        if unsafe { (api.set_interpolated)(r.fg, want_interp) } == SUCCESS {
            r.interpolated = want_interp;
        }
    }
    let mk_tag = |kind: u32, res: &ID3D12Resource, ext: [u32; 2], state: D3D12_RESOURCE_STATES| ResourceData {
        kind,
        validity: RV_ONLY_NOW,
        base: [0, 0],
        size: ext,
        resource: res.as_raw(),
        incoming_state: state.0,
    };
    let home = D3D12_RESOURCE_STATES(0);
    let or_one = |v: f32| if v == 0.0 { 1.0 } else { v };
    let motion_scale = [
        or_one(input.said.vectors_scale[0]) / input.said.vectors_size[0].max(1) as f32,
        or_one(input.said.vectors_scale[1]) / input.said.vectors_size[1].max(1) as f32,
    ];
    let constants = FrameConstants {
        view: flat(super::generate::single(&view.from_world)),
        projection: flat(super::generate::single(&view.to_clip)),
        jitter: input.said.jitter,
        motion_scale,
        reset_history: u32::from(input.said.reset || !r.enabled),
        frame_render_time: 0.0,
    };
    let raw = list.as_raw();
    // SAFETY: live FG handle, open list, and textures held on `flight.keeps` until GPU completion.
    let code = unsafe {
        let mut code = (api.tag_resource)(r.fg, raw, id, &mk_tag(RES_DEPTH, &input.copies.depth, input.said.vectors_size, home));
        if code == SUCCESS {
            code = (api.tag_resource)(r.fg, raw, id, &mk_tag(RES_MOTION_VECTOR, &input.copies.vectors, input.said.vectors_size, home));
        }
        if code == SUCCESS {
            code = (api.tag_resource)(r.fg, raw, id, &mk_tag(RES_HUDLESS_COLOR, hudless, size, hudless_state));
        }
        if code == SUCCESS {
            code = (api.tag_constants)(r.fg, id, &constants);
        }
        code
    };
    if code != SUCCESS {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(code, "XeSS frame generation: frame could not be tagged; pausing (said once)");
        }
        set_enabled(api, r, false);
        return;
    }
    set_enabled(api, r, true);
}

fn claim_sleep(slept: &mut Option<u32>, id: u32) -> bool {
    slept.replace(id) != Some(id)
}

fn sleep(api: &Api, r: &mut Running) {
    if claim_sleep(&mut r.slept, r.id) {
        // SAFETY: live XeLL context and current frame id.
        let code = unsafe { (api.xell_sleep)(r.xell, r.id) };
        if code != SUCCESS {
            tracing::warn!(code, id = r.id, "XeLL sleep failed");
        }
    }
}

fn set_enabled(api: &Api, r: &mut Running, on: bool) {
    ACTIVE_NOW.store(on, Relaxed);
    if r.enabled != on {
        // SAFETY: live FG handle.
        unsafe { (api.set_enabled)(r.fg, u32::from(on)) };
        r.enabled = on;
        if !on {
            r.meter.pauses += 1;
            SHOWN_EACH.store(0, Relaxed);
        }
    }
}

/// Temporarily disables generation around swap-chain `ResizeBuffers`.
pub(super) fn resizing() {
    let mut running = held();
    let Some(r) = running.as_mut() else { return };
    if let Some(api) = api() {
        set_enabled(api, r, false);
    }
}

pub(super) fn before_present() {
    let running = held();
    let Some(r) = running.as_ref() else { return };
    let Some(api) = api() else { return };
    // SAFETY: live FG + XeLL contexts.
    unsafe {
        (api.xell_marker)(r.xell, r.id, XELL_RENDERSUBMIT_END);
        (api.set_present_id)(r.fg, r.id);
        (api.xell_marker)(r.xell, r.id, XELL_PRESENT_START);
    }
}

pub(super) fn after_present() -> u32 {
    let mut running = held();
    let Some(r) = running.as_mut() else { return 0 };
    let Some(api) = api() else { return 0 };
    let mut status = PresentStatus::default();
    // SAFETY: live FG + XeLL contexts and output `PresentStatus`.
    let status_code = unsafe {
        (api.xell_marker)(r.xell, r.id, XELL_PRESENT_END);
        (api.last_status)(r.fg, &mut status)
    };
    r.id = r.id.wrapping_add(1);
    if status_code != SUCCESS {
        sleep(api, r);
        return 0;
    }
    r.meter.presented(status.frames_presented);
    sleep(api, r);
    if r.enabled && status.frame_gen_result < 0 {
        static SAID: AtomicU32 = AtomicU32::new(0);
        if SAID.fetch_add(1, Relaxed) < 20 {
            tracing::warn!(result = status.frame_gen_result, "XeSS frame generation: failed; paused for frame");
        }
        set_enabled(api, r, false);
        return 0;
    }
    if status.frames_presented > 1 {
        if GENERATED.fetch_add(u64::from(status.frames_presented - 1), Relaxed) == 0 {
            tracing::info!(shown = status.frames_presented, "XeSS frame generation: generating");
        }
        SHOWN_EACH.store(status.frames_presented, Relaxed);
        status.frames_presented - 1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_is_terminal_and_sleep_is_once_per_id_even_on_failure() {
        for state in [Startup::Pending, Startup::Active, Startup::PlainFallback] {
            assert_eq!(phase(false, state as u8), Startup::Disabled);
            assert_eq!(phase(true, state as u8), state);
        }
        let mut slept = None;
        for id in [0, 1, u32::MAX, 0] {
            assert!(claim_sleep(&mut slept, id));
            assert!(!claim_sleep(&mut slept, id));
        }
    }

    #[test]
    fn the_sdk_maximum_is_kept_whatever_was_asked_for_at_startup() {
        for (asked, offered, held) in [(2, 2, None), (3, 2, Some((3, 2))), (4, 2, Some((4, 2))), (2, 4, None), (4, 4, None)] {
            let (state, most, shown) = (AtomicU8::new(Startup::Pending as u8), AtomicU32::new(0), AtomicU32::new(0));
            assert_eq!(activate(asked, &state, &most, &shown, &mut None, || Ok(((), (), offered))), Some(()));
            assert_eq!(most.load(Relaxed), offered);
            assert_eq!(held_to(asked, most.load(Relaxed)), held);
        }
        assert_eq!(held_to(4, 0), None);
    }

    #[test]
    fn partial_owners_drop_in_reverse_order_unless_transferred() {
        static ORDER: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        unsafe extern "C" fn destroy(handle: Handle) -> i32 {
            held_order().push(handle as usize);
            SUCCESS
        }
        fn held_order() -> std::sync::MutexGuard<'static, Vec<usize>> {
            ORDER.lock().unwrap()
        }
        let stages = ["load", "latency", "mode", "create", "binding", "init", "fetch", "null", "properties", "unsupported", "interpolation", "cast", "success"];
        for (failure, &stage) in stages.iter().enumerate() {
            let state = AtomicU8::new(Startup::Pending as u8);
            let cap = AtomicU32::new(0);
            let shown = AtomicU32::new(0);
            let mut slot = None;
            let unreachable: fn() -> Result<(u32, (), u32), String> = || panic!();
            assert_eq!(activate(0, &state, &cap, &shown, &mut slot, unreachable), None);
            assert_eq!(state.load(Acquire), Startup::Pending as u8);
            let attempt = || {
                let step = |name| checked(name, if name == stage { -1 } else { SUCCESS });
                step("load")?;
                step("latency")?;
                let latency = Owned(1usize as Handle, destroy);
                step("mode")?;
                step("create")?;
                let generation = Owned(2usize as Handle, destroy);
                for name in &stages[4..12] {
                    step(name)?;
                    assert_eq!(cap.load(Relaxed), 0);
                }
                generation.transfer();
                latency.transfer();
                Ok((42, (), 2))
            };
            let result = activate(4, &state, &cap, &shown, &mut slot, attempt);
            let ok = stage == "success";
            assert_eq!(result, ok.then_some(42));
            assert_eq!(slot.is_some(), ok);
            assert_eq!(cap.load(Relaxed), if ok { 2 } else { 0 });
            assert_eq!(phase(true, state.load(Acquire)), if ok { Startup::Active } else { Startup::PlainFallback });
            assert_eq!(activate(4, &state, &cap, &shown, &mut slot, unreachable), None);
            let expected: &[usize] = match failure {
                2..=3 => &[1],
                4..=11 => &[2, 1],
                _ => &[],
            };
            assert_eq!(*held_order(), expected);
            held_order().clear();
        }
    }
}
