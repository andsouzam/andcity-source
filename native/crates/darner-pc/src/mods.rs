//! Native mods: every `.dll` and `.asi` in Darner's `mods` folders
//! ([`dirs_of`]: those a start without this program reads, and `mods` beside
//! this program) is loaded before the title starts. Ported from LarpCity's
//! and Darner's `apps/darner/src/mods.rs`. `DARNER_NO_MODS=1` turns the folders off.
//!
//! A mod's loader that goes by the name of one of Windows' libraries
//! ([`PROXIES`]) and lies beside `darner.exe`, one folder up from this
//! program, is loaded by its full path before them ([`load_proxies`]).
//! `DARNER_HOST_NAME=<file name>` ([`host_name`]): the main module goes by that
//! name while all of this loads.
//!
//! The `.asi` files beside a plugin host ([`ASI_HOSTS`], ViceHook) are left
//! to that host, which loads them itself once it has loaded; if it fails to
//! load, they are loaded here as without it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub(crate) mod file_reads;
pub(crate) mod host_name;
mod vise;

/// Plugin hosts that load the `.asi` files beside them themselves.
const ASI_HOSTS: &[&str] = &["vicehook.dll"];

/// What happened to one mod file in [`load_folders`].
#[derive(Debug, PartialEq, Eq)]
enum ModEvent {
    /// Loaded.
    Loaded(PathBuf),
    /// `LoadLibraryW` failed with this Windows error.
    Failed(PathBuf, u32),
    /// An `.asi` beside a plugin host that loaded: the host loads it. Loaded
    /// here as well, it would run twice, or fail with error 126 when it sorts
    /// before the host DLL it imports.
    LeftToHost { asi: PathBuf, host: PathBuf },
}

#[cfg(windows)]
fn load_library(path: &Path) -> Result<(), u32> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
        fn GetLastError() -> u32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: a NUL-terminated UTF-16 path; the module stays loaded for the process.
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    if handle.is_null() {
        // SAFETY: plain query of this thread's last error.
        Err(unsafe { GetLastError() })
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn load_library(_path: &Path) -> Result<(), u32> {
    Err(0)
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn file_stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Loads the mods of `folders` (each one's `.dll` and `.asi` files, the
/// folders in search order) with `load`, by file name within a folder, a file
/// name already seen in an earlier folder skipped, and tells `event` what
/// happened to each. In a folder with a plugin host, the `.asi` files wait
/// for the host's result: left to the host once it has loaded, else loaded
/// after it, as without a host.
fn load_folders(folders: Vec<Vec<PathBuf>>, mut load: impl FnMut(&Path) -> Result<(), u32>, mut event: impl FnMut(ModEvent)) {
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase());
    let mut seen: HashSet<String> = HashSet::new();
    let mut load_one = |path: PathBuf, event: &mut dyn FnMut(ModEvent)| -> bool {
        match load(&path) {
            Ok(()) => {
                event(ModEvent::Loaded(path));
                true
            }
            Err(code) => {
                event(ModEvent::Failed(path, code));
                false
            }
        }
    };
    for mut files in folders {
        files.sort();
        let host = files
            .iter()
            .find(|p| lower(p).is_some_and(|n| ASI_HOSTS.contains(&n.as_str()) && !seen.contains(&n)))
            .cloned();
        let mut waiting: Vec<PathBuf> = Vec::new();
        let mut host_loaded = false;
        for path in files {
            let Some(name) = lower(&path) else { continue };
            if !seen.insert(name) {
                continue;
            }
            if host.is_some() && has_ext(&path, "asi") {
                waiting.push(path);
            } else if host.as_ref() == Some(&path) {
                host_loaded = load_one(path, &mut event);
            } else {
                load_one(path, &mut event);
            }
        }
        for asi in waiting {
            match &host {
                Some(host) if host_loaded => event(ModEvent::LeftToHost { asi, host: host.clone() }),
                _ => {
                    load_one(asi, &mut event);
                }
            }
        }
    }
}

/// The folder of this program's parts beside `darner.exe` (`apps/darner/src/native.rs`).
const NATIVE: &str = "native";

/// The folder `darner.exe` is in: the one above `program`, this program's, if that is called [`NATIVE`]; else this program stands where it would.
fn darners(program: &Path) -> Option<&Path> {
    if program.file_name().is_some_and(|name| name.eq_ignore_ascii_case(NATIVE)) { program.parent() } else { Some(program) }
}

/// The folder `darner.exe` is in.
pub(crate) fn darners_folder() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    darners(exe.parent()?).map(Path::to_owned)
}

/// Where another maker's MFG Unlocker for the RTX 20 and 30 is looked for: `named` (`DARNER_MFG_UNLOCKER_DLL`) alone if that is set; else the folders `mfg`
/// and `mfg-unlocker` in Darner's own folder `home`, beside `darner.exe` (`program`) and above it, and `winmm.dll` beside it. (Darner's `mods.rs`.)
fn unlocker_places(named: Option<PathBuf>, home: Option<&Path>, program: Option<&Path>) -> Vec<PathBuf> {
    if let Some(named) = named {
        return vec![named];
    }
    let folders = [home, program, program.and_then(Path::parent)].into_iter().flatten().flat_map(|f| [f.join("mfg"), f.join("mfg-unlocker")]);
    folders.flat_map(|f| [f.join("winmm.dll"), f.join("MFGUnlocker.dll")]).chain(program.map(|p| p.join("winmm.dll"))).collect()
}

/// The same for this player.
fn places_of_unlocker() -> Vec<PathBuf> {
    let of = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = of("DARNER_HOME").or_else(|| Some(of("LOCALAPPDATA")?.join("darner")));
    unlocker_places(of("DARNER_MFG_UNLOCKER_DLL"), home.as_deref(), darners_folder().as_deref())
}

/// That library, if the player has it.
pub(crate) fn unlocker() -> Option<PathBuf> {
    places_of_unlocker().into_iter().find(|file| file.is_file())
}

/// The player asked for it on an RTX 20 or 30, and there is none: the log says where it was looked for.
pub(crate) fn no_unlocker() {
    let places: Vec<String> = places_of_unlocker().iter().map(|file| file.display().to_string()).collect();
    tracing::warn!("mods: the MFG Unlocker is asked for, but its file is in none of these places: {}", places.join("; "));
}

static UNLOCKER: AtomicBool = AtomicBool::new(false);
static HOMESTEAD_LOADED: AtomicBool = AtomicBool::new(false);
static HOMESTEAD_PENDING: AtomicBool = AtomicBool::new(false);
static HOMESTEAD_SETTINGS: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn unlocker_loaded() -> bool {
    UNLOCKER.load(Relaxed)
}

/// Whether `homestead.dll` was loaded in this session.
pub(crate) fn homestead_loaded() -> bool {
    HOMESTEAD_LOADED.load(Relaxed)
}

/// Parses the custom Virtual Key code from `homestead-settings.tsv` (line 2, 5th tab column),
/// defaulting to `VK_H` (`0x48` / `72`).
fn parse_homestead_vk(text: &str) -> u16 {
    const VK_H: u16 = 0x48;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() >= 5
            && let Ok(vk) = cols[4].trim().parse::<u16>()
            && (1..=0xFE).contains(&vk)
        {
            return vk;
        }
    }
    VK_H
}

pub(crate) fn homestead_hotkey() -> u16 {
    let Some(path) = HOMESTEAD_SETTINGS.get() else {
        return 0x48;
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return 0x48;
    };
    parse_homestead_vk(&text)
}

#[cfg(windows)]
fn send_vk_tap(vk: u16, hold_ms: u64) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput,
    };
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    let make_key = |flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    };
    let down = [make_key(0)];
    let up = [make_key(KEYEVENTF_KEYUP)];
    unsafe {
        SendInput(1, down.as_ptr(), size_of::<INPUT>() as i32);
    }
    std::thread::sleep(std::time::Duration::from_millis(hold_ms));
    unsafe {
        SendInput(1, up.as_ptr(), size_of::<INPUT>() as i32);
    }
}

fn spawn_homestead_trigger(from_pause: bool) {
    if !homestead_loaded() || HOMESTEAD_PENDING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let vk = homestead_hotkey();
    let spawned = std::thread::Builder::new().name("homestead-open".into()).spawn(move || {
        #[cfg(windows)]
        {
            if from_pause {
                const VK_ESCAPE: u16 = 0x1B;
                let still_paused = || darner_input::paused() || crate::achievements::pause::is_landing_active();
                // Wait briefly for any overlay/confirm transition to settle before backing out of Pause.
                std::thread::sleep(std::time::Duration::from_millis(80));
                for attempt in 0..8 {
                    if !still_paused() {
                        break;
                    }
                    let pad_mode = darner_input::last_pad_used().is_some();
                    if pad_mode || attempt % 2 == 1 {
                        // In TrueKeys pad mode keyboard ESC is dropped, so pulse B through darner_input.
                        darner_input::pulse_pause_back();
                    }
                    if !pad_mode || attempt % 2 == 1 {
                        send_vk_tap(VK_ESCAPE, 65);
                    }
                    for _ in 0..10 {
                        if !still_paused() {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(25));
                    }
                }
                // Wait until Rockstar's pause fade-out finishes so Homestead's 60ms pause-state check
                // and script tick run cleanly in free roam.
                for _ in 0..24 {
                    if !still_paused() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                std::thread::sleep(std::time::Duration::from_millis(240));
            } else {
                // Wait for F1 overlay closing frame, then fire keystroke once free roam regains focus.
                for _ in 0..12 {
                    if !crate::panels::open() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            send_vk_tap(vk, 95);
        }
        HOMESTEAD_PENDING.store(false, std::sync::atomic::Ordering::Release);
    });
    if spawned.is_err() {
        HOMESTEAD_PENDING.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Triggers Homestead from the in-game menu by releasing the keystroke cleanly after the overlay
/// closes (~110 ms), sparing controller users from holding L3 + R3.
pub(crate) fn trigger_homestead() {
    spawn_homestead_trigger(false);
}

/// Exits Rockstar's Pause Menu if active, waits briefly for free roam to resume, and opens
/// Homestead cleanly without needing controller L3 + R3 or keyboard H.
pub(crate) fn trigger_homestead_from_pause() {
    spawn_homestead_trigger(true);
}

/// Loads it. It has to be there before Streamline, and without Streamline it lets no frame generation through.
pub(crate) fn load_unlocker(dll: &Path) {
    match load_library(dll) {
        Ok(()) => {
            UNLOCKER.store(true, Relaxed);
            tracing::info!(path = %dll.display(), "mods: the MFG Unlocker is loaded");
            tracing::warn!("mods: on an RTX 20 or 30 DLSS's upscaler often fails beside it (0xBAD00004); frame generation by Streamline does not need that one");
        }
        Err(code) => tracing::warn!(path = %dll.display(), error = code, "mods: the MFG Unlocker did not load"),
    }
}

/// The folders mods are read from, in order, each once: `named` (`DARNER_MODS_DIR`); those Darner reads (`mods` in the folder above `darner.exe`'s,
/// beside it, and in `%LOCALAPPDATA%\darner`); and `mods` beside this program, whose folder is `program`.
fn dirs_of(named: Option<PathBuf>, program: Option<&Path>, local: Option<&Path>) -> Vec<PathBuf> {
    let darner = program.and_then(darners);
    let beside = [darner.and_then(Path::parent), darner].into_iter().flatten().map(|dir| dir.join("mods"));
    let local = local.map(|dir| dir.join("darner").join("mods"));
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in named.into_iter().chain(beside).chain(local).chain(program.map(|dir| dir.join("mods"))) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// The names of Windows' libraries under which mods' loaders lie beside `darner.exe`: Windows takes them for that program, and the title is not in it.
/// (`winmm.dll`: the MFG Unlocker and others; `xinput1_4.dll`: VISE's. Those of the graphics are not among them: they have to be there before a device.)
const PROXIES: [&str; 2] = ["winmm.dll", "xinput1_4.dll"];

/// The [`PROXIES`] that lie beside `darner.exe`, if this program, whose folder is `program`, runs from the folder below it. (One beside this program is
/// Windows' to load.)
fn proxies(program: &Path, is_file: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let Some(above) = darners(program).filter(|&dir| dir != program) else { return Vec::new() };
    PROXIES.iter().filter(|name| !is_file(&program.join(name))).map(|name| above.join(name)).filter(|file| is_file(file)).collect()
}

/// Loads them. (By their full path, so ours go on calling Windows' own: a pad is read as without one.)
fn load_proxies(program: &Path) {
    for proxy in proxies(program, Path::is_file) {
        match load_library(&proxy) {
            Ok(()) => tracing::info!(path = %proxy.display(), "mods: the loader beside darner.exe is loaded"),
            Err(code) => tracing::warn!(path = %proxy.display(), error = code, "mods: the loader beside darner.exe did not load"),
        }
    }
}

/// Names of mods' loaders nobody loads from beside `darner.exe`: Windows takes them for the program they lie beside, and that is not the title.
const NOT_FROM_THERE: [&str; 2] = ["dxgi.dll", "version.dll"];

/// Those of [`NOT_FROM_THERE`] that lie beside `darner.exe` and not beside this program, whose folder is `program`: their place is this one's. (Only a hint for
/// the log: another library may go by such a name.)
fn misplaced(program: &Path, is_file: impl Fn(&Path) -> bool) -> Vec<&'static str> {
    let Some(above) = darners(program).filter(|&dir| dir != program) else { return Vec::new() };
    NOT_FROM_THERE.into_iter().filter(|name| is_file(&above.join(name)) && !is_file(&program.join(name))).collect()
}

fn none_wanted() -> bool {
    std::env::var("DARNER_NO_MODS").is_ok_and(|v| v.trim() == "1")
}

/// [`dirs_of`], for this player.
fn folders() -> Vec<PathBuf> {
    let program = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned()));
    let folder = |variable: &str| std::env::var_os(variable).filter(|value| !value.is_empty()).map(PathBuf::from);
    dirs_of(folder("DARNER_MODS_DIR"), program.as_deref(), folder("LOCALAPPDATA").as_deref())
}

/// The script host in one of those folders, for the game at `base` ([`vise`]).
pub(crate) fn script_host(base: usize, size: u32) {
    if !none_wanted() {
        vise::start(&folders(), base, size);
    }
}

/// Loads the [`PROXIES`], then the `.dll` and `.asi` mods ([`dirs_of`], [`load_folders`]), the mods unless `DARNER_NO_MODS=1`.
pub fn load_mods() {
    let program = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned()));
    let darners = program.as_deref().and_then(darners).map(Path::to_owned);
    let _name = host_name::apply(darners.as_deref());
    if let Some(program) = &program {
        load_proxies(program);
        let misplaced = misplaced(program, Path::is_file);
        if !misplaced.is_empty() {
            tracing::warn!("mods: {} beside darner.exe: the game does not load it from there, it runs from the folder native", misplaced.join(", "));
        }
    }
    if none_wanted() {
        tracing::info!("mods: off (DARNER_NO_MODS=1)");
        return;
    }
    let dirs = folders();
    let there: Vec<String> = dirs.iter().filter(|dir| dir.is_dir()).map(|dir| dir.display().to_string()).collect();
    tracing::info!("mods: folders read: {}", if there.is_empty() { "none is there".to_owned() } else { there.join(", ") });
    // (Files a mod names without a folder are beside `darner.exe` too, where a start without this program looks for them. Nothing of ours is named so.)
    if let Some(darners) = darners.filter(|_| !there.is_empty())
        && let Err(e) = std::env::set_current_dir(&darners)
    {
        tracing::warn!("mods: {} cannot be the current folder: {e}", darners.display());
    }
    let folders: Vec<Vec<PathBuf>> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && (has_ext(p, "dll") || has_ext(p, "asi")))
                .collect()
        })
        .collect();
    load_folders(folders, load_library, |event| match event {
        ModEvent::Loaded(dll) => {
            let name = file_stem(&dll);
            if name.eq_ignore_ascii_case("homestead") {
                HOMESTEAD_LOADED.store(true, Relaxed);
                if let Some(dir) = dll.parent() {
                    let _ = HOMESTEAD_SETTINGS.set(dir.join("Homestead").join("homestead-settings.tsv"));
                }
            }
            tracing::info!(mod_name = %name, path = %dll.display(), "mod loaded");
        }
        ModEvent::Failed(dll, code) => {
            let name = file_stem(&dll);
            tracing::warn!(mod_name = %name, path = %dll.display(), error = code, "mod failed to load");
        }
        ModEvent::LeftToHost { asi, host } => {
            let name = file_stem(&asi);
            tracing::info!(mod_name = %name, path = %asi.display(), host = %host.display(), "mod left to its plugin host");
        }
    });
    file_reads::look();
}

#[cfg(test)]
mod tests {
    use super::{ModEvent, dirs_of, load_folders, misplaced, proxies, unlocker_places};
    use std::path::{Path, PathBuf};

    #[test]
    fn the_folders_are_darners_wherever_this_program_lies() {
        let local = Path::new("L");
        let below = dirs_of(None, Some(Path::new("root/bin/native")), Some(local));
        assert_eq!(below, ["root/mods", "root/bin/mods", "L/darner/mods", "root/bin/native/mods"].map(PathBuf::from));
        // Where `darner.exe` would be: beside it is its own, once.
        let beside = dirs_of(Some("mine".into()), Some(Path::new("root/bin")), Some(local));
        assert_eq!(beside, ["mine", "root/mods", "root/bin/mods", "L/darner/mods"].map(PathBuf::from));
        assert!(dirs_of(None, None, None).is_empty());
    }

    #[test]
    fn a_loader_beside_darner_is_taken_unless_one_lies_beside_this_program() {
        let there = |files: &'static [&'static str]| move |file: &Path| files.iter().any(|f| Path::new(f) == file);
        let native = Path::new("game/native");
        assert_eq!(proxies(native, there(&["game/xinput1_4.dll", "game/version.dll"])), [PathBuf::from("game/xinput1_4.dll")]);
        assert_eq!(proxies(native, there(&["game/winmm.dll", "game/xinput1_4.dll"])), ["game/winmm.dll", "game/xinput1_4.dll"].map(PathBuf::from));
        // Windows has taken that one already.
        assert!(proxies(native, there(&["game/xinput1_4.dll", "game/native/xinput1_4.dll"])).is_empty());
        // This program stands where `darner.exe` would: Windows takes them all.
        assert!(proxies(Path::new("game"), there(&["game/xinput1_4.dll"])).is_empty());
    }

    #[test]
    fn what_nobody_loads_beside_darner_is_named_once() {
        let there = |files: &'static [&'static str]| move |file: &Path| files.iter().any(|f| Path::new(f) == file);
        let native = Path::new("game/native");
        assert!(misplaced(native, there(&[])).is_empty());
        // Those are loaded from there.
        assert!(misplaced(native, there(&["game/winmm.dll", "game/xinput1_4.dll"])).is_empty());
        assert_eq!(misplaced(native, there(&["game/version.dll", "game/dxgi.dll"])), ["dxgi.dll", "version.dll"]);
        // One beside the title is the one it takes.
        assert_eq!(misplaced(native, there(&["game/version.dll", "game/dxgi.dll", "game/native/dxgi.dll"])), ["version.dll"]);
        // This program stands where `darner.exe` would.
        assert!(misplaced(Path::new("game"), there(&["game/dxgi.dll"])).is_empty());
    }

    #[test]
    fn the_unlocker_is_where_darner_looks_for_it() {
        let all = unlocker_places(None, Some(Path::new("H")), Some(Path::new("root/bin")));
        let first = ["H/mfg/winmm.dll", "H/mfg/MFGUnlocker.dll", "H/mfg-unlocker/winmm.dll", "H/mfg-unlocker/MFGUnlocker.dll", "root/bin/mfg/winmm.dll"];
        assert_eq!(all[..5], first.map(PathBuf::from));
        assert!(all.contains(&PathBuf::from("root/mfg-unlocker/winmm.dll")));
        assert_eq!(all.last(), Some(&PathBuf::from("root/bin/winmm.dll")));
        assert_eq!(unlocker_places(Some("mine.dll".into()), Some(Path::new("H")), None), [PathBuf::from("mine.dll")]);
    }

    fn run(folders: Vec<Vec<&str>>, fail: &[&str]) -> Vec<ModEvent> {
        let folders = folders.into_iter().map(|f| f.into_iter().map(PathBuf::from).collect()).collect();
        let mut events = Vec::new();
        load_folders(
            folders,
            |p| if fail.iter().any(|f| p.ends_with(f)) { Err(126) } else { Ok(()) },
            |e| events.push(e),
        );
        events
    }

    #[test]
    fn loads_dlls_and_asis_and_skips_duplicate_names() {
        let events = run(vec![vec!["a/menu.dll", "a/trainer.asi"], vec!["b/MENU.dll", "b/other.dll"]], &[]);
        assert_eq!(
            events,
            vec![
                ModEvent::Loaded("a/menu.dll".into()),
                ModEvent::Loaded("a/trainer.asi".into()),
                ModEvent::Loaded("b/other.dll".into()),
            ]
        );
    }

    #[test]
    fn asis_beside_vicehook_are_left_to_it_unless_it_fails() {
        let events = run(vec![vec!["m/x.asi", "m/ViceHook.dll"]], &[]);
        assert_eq!(
            events,
            vec![
                ModEvent::Loaded("m/ViceHook.dll".into()),
                ModEvent::LeftToHost { asi: "m/x.asi".into(), host: "m/ViceHook.dll".into() },
            ]
        );
        let events = run(vec![vec!["m/x.asi", "m/ViceHook.dll"]], &["ViceHook.dll"]);
        assert_eq!(
            events,
            vec![ModEvent::Failed("m/ViceHook.dll".into(), 126), ModEvent::Loaded("m/x.asi".into())]
        );
    }

    #[test]
    fn parses_homestead_vk_from_settings_or_defaults_to_vk_h() {
        let sample = "# homestead settings 2\n100\t100\t6\t6144\t72\n00000f0a\t1\n# end\n";
        assert_eq!(super::parse_homestead_vk(sample), 0x48);
        let custom = "# homestead settings 2\n100\t100\t6\t6144\t116\n# end\n";
        assert_eq!(super::parse_homestead_vk(custom), 116);
        assert_eq!(super::parse_homestead_vk("bad\n"), 0x48);
    }

    #[test]
    fn homestead_hotkey_trigger_is_noop_when_unloaded() {
        assert!(!super::homestead_loaded());
        super::trigger_homestead_from_pause();
        super::trigger_homestead();
    }
}
