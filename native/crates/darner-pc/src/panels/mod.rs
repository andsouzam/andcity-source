//! Panels of ours over the picture (`docs/PC_RENDER.md`, "Panels"): how the game runs (F3, F9: [`overlay`]) and the player's settings (F1, or F10).
//!
//! A thread of its own has them. The settings are Darner's menu ([`f1`]). The thread hears the keys from the window, reads the pads, does what the
//! player wants, and paints a panel anew when something on it has changed. The renderer asks with every picture what lies over it: a look at one number as long as nothing does.
pub(crate) mod awards;
mod awards_glyphs;
pub(crate) mod building;
mod f1;
mod map_view;
pub(crate) use f1::{benchmark_goes_on, set_by_rows};
pub(crate) use f1::base::folders::home as darner_folder;
pub(crate) use f1::base::rig::{on_wine, windows_build};
mod figures;
mod limits;
mod load;
mod notice;
mod overlay;
/// Has the log say what the card itself does (`overlay/temps.rs`).
pub(crate) use overlay::temps::for_the_log as card_in_the_log;
mod page;
mod paint;
pub(crate) mod start_menu;
pub(crate) mod waiting;

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::*};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use darner_input::{Asked, mnk, pad};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VSC_TO_VK_EX, MapVirtualKeyW};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, HTCLIENT, IDC_ARROW, LoadCursorW, SetCursor, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::{render, rows, screenshot, settings};
use crate::achievements::page::{self as awards_page, Go};
use figures::Figures;
use load::Load;
use notice::Notices;
pub(crate) use notice::{brief, lasting as lasting_notice, show as notice};
use page::Page;

/// A panel as it lies over a picture.
pub(crate) struct Pane {
    /// Its upper left corner in the picture.
    pub(crate) at: [u32; 2],
    pub(crate) size: [u32; 2],
    /// Row by row: blue in the lowest byte, green, red, and how much it covers. The colours are multiplied by that.
    pub(crate) texels: Vec<u32>,
}

/// The menu is open, or what closed it is still held.
static OPEN: AtomicBool = AtomicBool::new(false);
/// Pending request to open the F1 Menu in fullscreen mode (invoked from Pause Menu).
static OPEN_FULLSCREEN: AtomicBool = AtomicBool::new(false);
/// Pending request to jump straight to F1's Map tab on open.
static OPEN_ON_MAP: AtomicBool = AtomicBool::new(false);
/// Pending request to open F1's Save Importer list immediately.
static OPEN_IMPORT: AtomicBool = AtomicBool::new(false);
/// One-shot flag consumed on boot after restarting to apply settings (auto-loads the latest save).
static AUTO_LOAD_ONCE: AtomicBool = AtomicBool::new(false);
pub(crate) const SETTINGS_RESTART_GAME_MARKER: &str = "::settings_restart::";
pub(crate) const SETTINGS_RESTART_MENU_MARKER: &str = "::settings_restart_menu::";
/// Fullscreen profile-switch / settings-restart curtain message (`Some(target)` when active).
static RESTART_CURTAIN: Mutex<Option<String>> = Mutex::new(None);

/// Captures `ANDCITY_AUTO_LOAD_SAVE=1` once at startup and removes it from process env.
pub(crate) fn capture_auto_load_env() {
    let on = std::env::var_os("ANDCITY_AUTO_LOAD_SAVE").is_some_and(|v| v == "1");
    // SAFETY: called once during single-threaded early boot in `start::set_up`.
    unsafe { std::env::remove_var("ANDCITY_AUTO_LOAD_SAVE") };
    if on {
        AUTO_LOAD_ONCE.store(true, Relaxed);
    }
}

/// Whether this boot was restarted with pending settings requesting immediate reload of the last save.
pub(crate) fn auto_load_active() -> bool {
    AUTO_LOAD_ONCE.load(Relaxed)
}
/// How much there is of the figures: none, how fast the game runs, all.
static FIGURES: AtomicU8 = AtomicU8::new(0);
/// The size of the pictures the panels lie over: width, height.
static PICTURE: AtomicU64 = AtomicU64::new(0);
/// Something lies over them.
static ANY: AtomicBool = AtomicBool::new(false);
static PANES: Mutex<Vec<Arc<Pane>>> = Mutex::new(Vec::new());
static THREAD: OnceLock<Sender<Event>> = OnceLock::new();
static LAST_OUT_PT: Mutex<(u32, u32)> = Mutex::new((960, 540));

/// What the thread hears of.
enum Event {
    /// The menu was opened or closed, there are more or fewer figures, or the picture has another size.
    Changed,
    /// A key went down or up.
    Key { vk: u8, down: bool },
    /// A character typed via `WM_CHAR` while interactive text search is focused.
    Char(char),
    /// The player's input method has finished these words.
    Text(String),
    /// A pad asks for the menu, or to have it closed.
    Menu,
    /// The window is no longer in front: no key is held any more as far as it hears.
    Away,
    /// The achievements' page is to be looked at again.
    Page,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

fn tell(event: Event) {
    if let Some(thread) = THREAD.get() {
        let _ = thread.send(event);
    }
}

/// Something that a panel shows was turned on or off elsewhere.
pub(crate) fn changed() {
    tell(Event::Changed);
}

/// Begins the thread that has the panels. Without it there are none, and the game runs as well.
pub fn install() {
    let (say, heard) = channel();
    match std::thread::Builder::new().name("pc-panels".into()).spawn(move || Panels::default().run(&heard)) {
        Ok(_) => _ = THREAD.set(say),
        Err(e) => tracing::warn!("panels: there are none: {e}"),
    }
    let begins = std::env::var("DARNER_PERF_OVERLAY").unwrap_or_default();
    let figures = match begins.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" => 0,
        "mini" | "small" | "simple" => 1,
        _ => 2,
    };
    FIGURES.store(figures, Relaxed);
    if figures > 0 || rows::limits() || rows::fps_line() || notice::waits() {
        tell(Event::Changed);
    }
}

/// What this PC is, in a line for the log.
pub(crate) fn pc() -> String {
    let mut memory = windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX { dwLength: 64, ..Default::default() };
    // SAFETY: a structure of the size it says.
    unsafe { windows_sys::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut memory) };
    let gib = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    let windows = f1::base::rig::windows_build().map_or("?".into(), |build| build.to_string());
    let (all, free, kept) = (gib(memory.ullTotalPhys), gib(memory.ullAvailPhys), gib(memory.ullTotalPageFile));
    format!("{}; {all:.1} GiB of memory, {free:.1} free, {kept:.1} with the page file; Windows build {windows}", overlay::pc())
}

/// The menu, the achievements' page, the fullscreen Leonida map, or the initial start menu is open: pads, keys and the mouse are its own.
pub fn open() -> bool {
    OPEN.load(Relaxed)
        || awards_page::is_open()
        || crate::map::page::is_open()
        || crate::map::page::is_closing_guard(Instant::now())
        || start_menu::is_open()
}

/// Whether there is anybody to paint panels and to close them again.
pub(crate) fn there_are_any() -> bool {
    THREAD.get().is_some()
}

/// Opens the menu in fullscreen integrated mode (invoked from Pause Menu).
pub(crate) fn open_menu() {
    if there_are_any() {
        OPEN.store(true, Release);
        OPEN_FULLSCREEN.store(true, Release);
        tell(Event::Menu);
    }
}

/// Opens the F1 Save Importer list in fullscreen integrated mode (invoked from Pause Menu).
pub(crate) fn open_save_import() {
    if there_are_any() {
        OPEN.store(true, Release);
        OPEN_FULLSCREEN.store(true, Release);
        OPEN_IMPORT.store(true, Release);
        tell(Event::Menu);
    }
}

/// Opens the F1 menu directly onto the Leonida Map tab.
pub(crate) fn open_map() {
    if there_are_any() {
        OPEN.store(true, Release);
        OPEN_ON_MAP.store(true, Release);
        tell(Event::Menu);
    }
}

pub(crate) fn take_open_on_map() -> bool {
    OPEN_ON_MAP.swap(false, AcqRel)
}

pub(crate) fn take_open_fullscreen() -> bool {
    OPEN_FULLSCREEN.swap(false, AcqRel)
}

pub(crate) fn take_open_import() -> bool {
    OPEN_IMPORT.swap(false, AcqRel)
}

/// Shows a fullscreen Vice-dusk transition curtain while restarting mid-game for a profile switch.
pub(crate) fn show_restart_curtain(profile_name: Option<&str>) {
    *RESTART_CURTAIN.lock().unwrap_or_else(PoisonError::into_inner) = Some(profile_name.unwrap_or_default().to_owned());
    if there_are_any() {
        #[cfg(not(test))]
        let before = crate::render::frames::so_far();
        tell(Event::Changed);
        #[cfg(not(test))]
        if crate::render::frames::next(before, Duration::from_millis(200)).is_none() {
            std::thread::sleep(Duration::from_millis(160));
        }
    }
}

/// Clears the fullscreen restart curtain if a mid-game restart failed to spawn.
pub(crate) fn clear_restart_curtain() {
    *RESTART_CURTAIN.lock().unwrap_or_else(PoisonError::into_inner) = None;
    if there_are_any() {
        tell(Event::Changed);
    }
}

fn restart_curtain_target() -> Option<String> {
    RESTART_CURTAIN.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The achievements' page was opened, or shows something else.
pub(crate) fn page_changed() {
    tell(Event::Page);
}

fn more_figures() {
    FIGURES.store((FIGURES.load(Relaxed) + 1) % 3, Relaxed);
    tell(Event::Changed);
}

/// What an option of the trainer's did that a key or a pad's buttons asked for, over the picture.
pub(crate) fn trainer_ran(what: &str) {
    notice::brief(what);
}

/// Does what the player asked with a pad.
pub(crate) fn asked(what: Asked) {
    match what {
        // (Without the thread nobody would close it again.)
        Asked::Menu if THREAD.get().is_some() => tell(Event::Menu),
        Asked::Figures => more_figures(),
        Asked::FirstPerson => settings::change_first_person(),
        Asked::Screenshot => screenshot::take(),
        Asked::Trainer(name) if crate::trainer::action_index(name).is_some() => {
            crate::trainer::action_index(name).into_iter().for_each(|i| trainer_ran(&crate::trainer::rows::run(i)));
        }
        Asked::Menu | Asked::Trainer(_) => tracing::warn!("panels: {what:?} was asked for, which is not here"),
    }
}

/// What lies over a picture of this size.
pub(crate) fn over(size: [u32; 2]) -> Vec<Arc<Pane>> {
    let picture = u64::from(size[0]) << 32 | u64::from(size[1]);
    if PICTURE.load(Relaxed) != picture {
        PICTURE.store(picture, Relaxed);
        tell(Event::Changed);
    }
    if ANY.load(Acquire) { lock(&PANES).clone() } else { Vec::new() }
}

/// The menu reads what the player chose in it. (`settings`: the file they are in, which has been read.)
pub fn load(settings: std::path::PathBuf) {
    f1::load(settings);
}

/// A message for the game's window. True: it was for a panel, and Windows has nothing more to do with it.
pub(crate) fn message(message: u32, wparam: usize, lparam: isize) -> bool {
    const F1: usize = 0x70;
    const F2: usize = 0x71;
    const F3: usize = 0x72;
    const F4: usize = 0x73;
    const F9: usize = 0x78;
    const F10: usize = 0x79;
    const STILL_DOWN: isize = 1 << 30;
    const IN_THE_MAKING: usize = 0xE5;
    if THREAD.get().is_none() {
        return false;
    }
    // (The input method has the key: what comes of it is [`typed`]. When it goes up it is an ordinary one.)
    if message == WM_KEYDOWN && wparam == IN_THE_MAKING {
        return open();
    }
    let again = lparam & STILL_DOWN != 0;
    let key = |down| tell(Event::Key { vk: which(wparam, lparam), down });
    // (While the menu waits for a key, any may be it.)
    let ours = !mnk::capturing_rebind();
    match message {
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && wparam == F2 => {
            if !again {
                rows::turn_limits();
            }
            true
        }
        // (With Alt it closes the window, which is Windows' affair.)
        WM_KEYDOWN if ours && wparam == F4 => {
            if !again {
                rows::turn_fps_line();
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && wparam == F9 => {
            if !again {
                more_figures();
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && wparam == F3 => {
            if !again {
                FIGURES.store(overlay::shown_or_not(FIGURES.load(Relaxed)), Relaxed);
                tell(Event::Changed);
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if ours && screenshot::is_key(wparam) => {
            if !again {
                screenshot::take();
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if open() || matches!(wparam, F1 | F10) => {
            if !again {
                key(true);
            }
            true
        }
        WM_KEYUP if wparam == F4 => {
            key(false);
            true
        }
        WM_KEYUP | WM_SYSKEYUP if open() || matches!(wparam, F1 | F2 | F3 | F9 | F10) => {
            key(false);
            true
        }
        WM_CHAR | WM_SYSCHAR => {
            if crate::map::page::is_typing() {
                if let Some(ch) = char::from_u32(wparam as u32) {
                    tell(Event::Char(ch));
                }
                return true;
            }
            open()
        }
        // (The game has its cursor hidden. The low half says what part of the window the mouse is over.)
        WM_SETCURSOR if open() && lparam as u16 == HTCLIENT as u16 => {
            // SAFETY: Windows' own arrow, on the window's thread.
            unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_ARROW)) };
            true
        }
        WM_KILLFOCUS => {
            tell(Event::Away);
            false
        }
        _ => false,
    }
}

/// Words the player's input method has finished, for the box that takes text.
pub(crate) fn typed(text: String) {
    if open() {
        tell(Event::Text(text));
    }
}

/// The mouse over the game's window: its clicks and its wheel are the menu's while that is open.
pub(crate) fn pointer(window: HWND, message: u32, wparam: usize, lparam: isize) {
    if !open() {
        return;
    }
    if crate::map::page::is_open() {
        use crate::map::page::PointerKind;
        let to_out = |at: (i32, i32)| -> Option<(u32, u32)> {
            let mut inside = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            // SAFETY: a plain question about the window whose message this is.
            if unsafe { GetClientRect(window, &mut inside) } == 0 {
                return None;
            }
            let packed = PICTURE.load(Relaxed);
            let pw = ((packed >> 32) as u32).max(1);
            let ph = (packed as u32).max(1);
            let cw = (inside.right - inside.left).max(1);
            let ch = (inside.bottom - inside.top).max(1);
            let ox = ((at.0.clamp(0, cw) as f32 / cw as f32) * pw as f32).round() as u32;
            let oy = ((at.1.clamp(0, ch) as f32 / ch as f32) * ph as f32).round() as u32;
            let pt = (ox.min(pw - 1), oy.min(ph - 1));
            *lock(&LAST_OUT_PT) = pt;
            Some(pt)
        };
        let at = (i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16));
        let ctrl = (wparam & 0x0008) != 0;
        match message {
            WM_LBUTTONDOWN => {
                if let Some((ox, oy)) = to_out(at) {
                    crate::map::page::on_pointer(ox, oy, PointerKind::Down { ctrl });
                }
            }
            WM_LBUTTONDBLCLK => {
                if let Some((ox, oy)) = to_out(at) {
                    crate::map::page::on_pointer(ox, oy, PointerKind::DblClick);
                }
            }
            WM_LBUTTONUP => {
                if let Some((ox, oy)) = to_out(at) {
                    crate::map::page::on_pointer(ox, oy, PointerKind::Up { ctrl });
                }
            }
            WM_MOUSEMOVE => {
                if let Some((ox, oy)) = to_out(at) {
                    crate::map::page::on_pointer(ox, oy, PointerKind::Move);
                }
            }
            WM_MOUSEWHEEL => {
                let (ox, oy) = *lock(&LAST_OUT_PT);
                let delta = i32::from((wparam >> 16) as u16 as i16);
                crate::map::page::on_pointer(ox, oy, PointerKind::Wheel(delta));
            }
            _ => {}
        }
        return;
    }
    use f1::base::mouse;
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let at = (i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16));
            let mut inside = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            // SAFETY: a plain question about the window whose message this is.
            if unsafe { GetClientRect(window, &mut inside) } != 0 {
                mouse::clicked((at, (inside.right, inside.bottom)));
            }
        }
        WM_MOUSEWHEEL => mouse::wheel(i32::from((wparam >> 16) as u16 as i16)),
        _ => {}
    }
}

/// The key that went down: of those there are two of, which one.
fn which(wparam: usize, lparam: isize) -> u8 {
    const EXTENDED: isize = 1 << 24;
    const SHIFT: usize = 0x10;
    const CONTROL: usize = 0x11;
    const ALT: usize = 0x12;
    let right = lparam & EXTENDED != 0;
    match wparam {
        // SAFETY: a plain question.
        SHIFT => match unsafe { MapVirtualKeyW((lparam >> 16 & 0xff) as u32, MAPVK_VSC_TO_VK_EX) } {
            0xa1 => 0xa1,
            _ => 0xa0,
        },
        CONTROL => 0xa2 + u8::from(right),
        ALT => 0xa4 + u8::from(right),
        other => other as u8,
    }
}

/// What the menu is asked by the keys that are held, as Darner has them.
fn wanted(keys: &[u8]) -> u32 {
    let alt = keys.iter().any(|&vk| matches!(vk, 0x12 | 0xa4 | 0xa5));
    let of = |&vk: &u8| match vk {
        0x70 | 0x79 => f1::TOGGLE,
        0x26 => f1::UP,
        0x28 => f1::DOWN,
        0x25 => f1::LEFT,
        0x27 => f1::RIGHT,
        0x0d if !alt => f1::CONFIRM,
        0x1b => f1::BACK,
        0x21 | b'Q' => f1::PREV_PAGE,
        0x22 | b'E' => f1::NEXT_PAGE,
        0x09 if !alt => f1::NEXT_PAGE,
        b' ' | b'R' => f1::RESET,
        b'F' | b'Y' => f1::RESET_ALL,
        _ => 0,
    };
    keys.iter().map(of).fold(0, |all, one| all | one)
}

/// ... and by a pad.
fn wanted_of_pad(now: &pad::PadState) -> u32 {
    let held = now.buttons;
    let far = |v: f32, less: u32, more: u32| match v {
        ..=-0.5 => less,
        0.5.. => more,
        _ => 0,
    };
    let of = [
        (pad::UP, f1::UP),
        (pad::DOWN, f1::DOWN),
        (pad::LEFT, f1::LEFT),
        (pad::RIGHT, f1::RIGHT),
        (pad::A, f1::CONFIRM),
        (pad::B, f1::BACK),
        (pad::X, f1::RESET),
        (pad::Y, f1::RESET_ALL),
        (pad::LEFT_SHOULDER, f1::PREV_PAGE),
        (pad::RIGHT_SHOULDER, f1::NEXT_PAGE),
    ];
    let buttons = of.iter().filter(|(button, _)| held & button != 0).fold(0, |all, (_, what)| all | what);
    buttons | far(now.left_y, f1::DOWN, f1::UP) | far(now.left_x, f1::LEFT, f1::RIGHT)
}

/// What a wish for the menu means on the achievements' page.
fn there(what: u32) -> Option<Go> {
    let of = [
        (f1::UP, Go::Up),
        (f1::DOWN, Go::Down),
        (f1::LEFT, Go::PageBefore),
        (f1::RIGHT, Go::PageAfter),
        (f1::CONFIRM, Go::Pin),
        (f1::BACK, Go::Back),
        (f1::PREV_PAGE, Go::TabBefore),
        (f1::NEXT_PAGE, Go::TabAfter),
        (f1::RESET, Go::Order),
    ];
    of.into_iter().find(|&(bit, _)| what & bit != 0).map(|(_, go)| go)
}

/// What the thread has.
#[derive(Default)]
struct Panels {
    /// The keys that are held, and the pad's buttons as they were.
    keys: Vec<u8>,
    pad: u32,
    /// A box in the menu takes text, and the window was told.
    typing: bool,
    /// What the menu was when it was painted last ([`f1::overlay::changed`]).
    menu: u64,
    /// The achievements' page as it was painted last.
    awards: Option<awards::HubView>,
    /// The fullscreen Leonida map as it was painted last.
    map: Option<crate::map::page::MapPageView>,
    was_map_open: bool,
    map_tick: Option<Instant>,
    was_start_menu: bool,
    was_restart_curtain: bool,
    key_again: Option<(u8, Instant)>,
    /// What the pad held there.
    held: u32,
    /// When a direction that is held on a pad counts again on that page.
    again: Option<Instant>,
    /// The figures: how much of them is painted, and when they are painted anew.
    figures: u8,
    load: Option<Load>,
    overlay: overlay::Overlay,
    online_hud: overlay::online_hud::OnlineHud,
    online_hud_tick: Option<Instant>,
    was_online_hud: bool,
    next: Option<Instant>,
    notices: Notices,
    /// What limits the frames is painted.
    limits: bool,
    /// The frame rate is, while there are no figures.
    rate: Option<overlay::line::Line>,
    /// The panels as they were painted last: the menu, the figures, a notice, what limits the frames, the achievements' page, the frame rate or the online pill.
    painted: [Option<Arc<Pane>>; 7],
    /// The size of the picture they were painted for.
    picture: [u32; 2],
    failed: bool,
}

impl Panels {
    /// How often the menu looks at pads and the mouse while it is open, and at pads that might open it.
    const OPEN: Duration = Duration::from_millis(10);
    const CLOSED: Duration = Duration::from_millis(50);
    /// How often there are new figures.
    const FIGURES: Duration = overlay::EVERY;
    const MAP_GPS_TICK: Duration = Duration::from_millis(140);

    fn run(mut self, heard: &Receiver<Event>) {
        loop {
            let look = if open() { Self::OPEN } else { Self::CLOSED };
            let next = self.next.into_iter().chain(self.notices.until()).chain(self.map_tick).chain(self.online_hud_tick).min();
            let wait = next.map_or(look, |next| next.saturating_duration_since(Instant::now()).min(look));
            let event = heard.recv_timeout(wait);
            let event = match event {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            self.turn(event, Instant::now());
        }
    }

    fn turn(&mut self, event: Option<Event>, now: Instant) {
        if AUTO_LOAD_ONCE.load(Relaxed)
            && crate::render::frames::world_drawn()
            && AUTO_LOAD_ONCE.swap(false, AcqRel)
        {
            f1::restore_auto_load_overrides();
            clear_restart_curtain();
            start_menu::mark_launched();
        }
        let packed = PICTURE.load(Relaxed);
        let picture = [(packed >> 32) as u32, packed as u32];
        let another = std::mem::replace(&mut self.picture, picture) != picture;
        let figures = FIGURES.load(Relaxed);
        let asked = matches!(event, Some(Event::Menu));
        let of_page = matches!(event, Some(Event::Page));
        let event_key = match event {
            Some(Event::Key { vk, down: true }) => Some((vk, self.keys.contains(&vk))),
            _ => None,
        };
        match event {
            Some(Event::Key { vk, down }) => {
                self.keys.retain(|&held| held != vk);
                if down {
                    self.keys.push(vk);
                }
            }
            Some(Event::Away) => {
                self.keys.clear();
                self.key_again = None;
            }
            Some(Event::Char(ch)) => crate::map::page::on_char(ch),
            Some(Event::Text(text)) => {
                if start_menu::is_open() {
                    start_menu::typed(&text);
                } else {
                    f1::typed(&text);
                }
            }
            _ => {}
        }
        let limits = rows::limits();
        let rate = figures == 0 && rows::fps_line();
        let another_kind = figures != self.figures || limits != self.limits || rate != self.rate.is_some();
        let figures_due = (figures > 0 || limits || rate) && (another || another_kind || self.next.is_none_or(|next| now >= next));
        let map_open = crate::map::page::is_open();
        crate::trainer::set_fullscreen_map_active(map_open);
        let was_map = std::mem::replace(&mut self.was_map_open, map_open);
        let returning_from_map = !map_open && was_map;
        if !map_open && self.keys.is_empty() && darner_input::pads_now().buttons == 0 {
            crate::map::page::release_close_guard();
        }
        let curtain = restart_curtain_target();
        let curtain_active = curtain.is_some();
        let curtain_toggled = curtain_active != std::mem::replace(&mut self.was_restart_curtain, curtain_active);
        let start_open = if curtain_active {
            false
        } else if asked {
            self.ask_menu(true);
            start_menu::sync_visibility(map_open || awards_page::is_open() || OPEN.load(Relaxed))
        } else {
            let show_start = start_menu::sync_visibility(map_open || awards_page::is_open() || OPEN.load(Relaxed));
            if !show_start {
                if map_open {
                    self.ask_map(event_key, now);
                } else if awards_page::is_open() && !OPEN.load(Relaxed) {
                    self.ask_awards(event_key, now);
                } else {
                    self.ask_menu(false);
                }
            }
            start_menu::sync_visibility(map_open || awards_page::is_open() || OPEN.load(Relaxed))
        };
        let typing = f1::takes_text() || start_menu::takes_text();
        if std::mem::replace(&mut self.typing, typing) != typing {
            crate::system::window::takes_text(typing);
        }
        let was_start = std::mem::replace(&mut self.was_start_menu, start_open);
        let start_toggled = start_open != was_start;
        let start_changed = if start_open {
            let pads = darner_input::pads_now();
            start_menu::poll(&self.keys, &pads, picture, now) || !was_start || another
        } else {
            start_toggled
        };
        let map_due = map_open && !curtain_active && self.map_tick.is_none_or(|t| now >= t);
        let (map_view, map_changed) = if map_open && !curtain_active {
            if map_due {
                self.map_tick = Some(now + Self::MAP_GPS_TICK);
            }
            if map_due || of_page || another || self.map.is_none() {
                if picture[0] != 0 {
                    crate::map::page::prepare_for_paint(picture);
                }
                let mv = crate::map::page::shown();
                let ch = mv != self.map || (mv.is_some() && (another || of_page));
                self.map = mv.clone();
                (mv, ch)
            } else {
                (self.map.clone(), false)
            }
        } else {
            self.map_tick = None;
            let had = self.map.take().is_some();
            (None, had)
        };
        // (Its pictures come later than the page.)
        let awards = if map_open || start_open || curtain_active { None } else { awards_page::shown() };
        let awards_changed = !map_open && !start_open && !curtain_active && (awards != self.awards || (awards.is_some() && (another || of_page)));
        self.awards = awards;
        let menu = f1::overlay::changed();
        let menu_changed = !map_open && !curtain_active && (std::mem::replace(&mut self.menu, menu) != menu || another && open() || returning_from_map);
        // (Without a picture nobody would see it: it waits.)
        let notice_changed = picture[0] != 0 && (self.notices.turn(now) || another);
        let online_on = picture[0] != 0
            && !map_open
            && !start_open
            && !curtain_active
            && crate::online::active()
            && darner_coop::coop::should_draw_session_bar();
        let online_toggled = online_on != std::mem::replace(&mut self.was_online_hud, online_on);
        let online_due = online_on && (online_toggled || another || start_toggled || returning_from_map || self.online_hud_tick.is_none_or(|t| now >= t));
        if !curtain_toggled && !(curtain_active && another) && !menu_changed && !awards_changed && !map_changed && !start_changed && !returning_from_map && !figures_due && !notice_changed && !online_toggled && !online_due && !another_kind {
            return;
        }
        (self.figures, self.limits) = (figures, limits);
        if rate != self.rate.is_some() {
            (self.rate, self.painted[5]) = (rate.then(Default::default), None);
        }
        if picture[0] == 0 {
            return;
        }
        if curtain_active || map_open || start_open {
            self.painted[0] = None;
        } else if menu_changed {
            let began = Instant::now();
            self.painted[0] = f1::overlay::painted((picture[0], picture[1])).map(Arc::new);
            tracing::debug!("panels: the menu is painted in {:.1} ms", began.elapsed().as_secs_f32() * 1000.0);
        }
        if let Some(ref prof_name) = curtain {
            if curtain_toggled || another || self.painted[4].is_none() {
                let name = (!prof_name.is_empty()).then_some(prof_name.as_str());
                self.painted[4] = start_menu::paint_restart_curtain(picture, name).map(Arc::new);
            }
        } else if start_open && start_changed {
            self.painted[4] = start_menu::paint(picture).map(Arc::new);
        } else if map_open && map_changed {
            if let Some(pm) = map_view.as_ref().and_then(|view| map_view::paint(view, picture)) {
                crate::map::page::set_hit_boxes(pm.hit_boxes);
                self.painted[4] = Some(Arc::new(pm.pane));
            } else {
                self.painted[4] = None;
            }
        } else if !map_open && !start_open && (awards_changed || returning_from_map || start_toggled || curtain_toggled) {
            self.painted[4] = self.awards.as_ref().and_then(|view| awards::paint(view, picture)).map(Arc::new);
        }
        if notice_changed {
            self.painted[2] = self.notices.page().and_then(|page| self.paint(&page, 1.0, Place::Below));
        }
        if !online_on {
            self.painted[6] = None;
            self.online_hud_tick = None;
        } else if online_due {
            self.online_hud_tick = Some(now + Duration::from_millis(500));
            self.painted[6] = self.online_hud.pane(picture);
        }
        if figures == 0 {
            (self.painted[1], self.overlay) = (None, Default::default());
        }
        if !limits {
            self.painted[3] = None;
        }
        if figures != 2 && !limits {
            self.load = None;
        }
        if figures == 0 && !limits && !rate {
            self.next = None;
        } else if figures_due {
            self.next = Some(now + Self::FIGURES);
            let all = figures == 2;
            let mut numbers = Figures::of_frames(&render::frames::last_minute());
            numbers.shown = render::frames::with_generated();
            numbers.less = render::streamline::less();
            if all || limits {
                self.load.get_or_insert_with(Load::default).fill(&mut numbers, now);
            }
            if let Some(line) = &mut self.rate {
                self.painted[5] = line.pane(numbers.frame, numbers.shown, picture);
            }
            let [place, other] = if settings::panel_left() { [Place::Left, Place::Right] } else { [Place::Right, Place::Left] };
            if figures > 0 {
                // (The plain panel stands in where Darner's cannot be painted.)
                let own = self.overlay.pane(&numbers, all, picture, now);
                self.painted[1] = own.or_else(|| self.paint(&numbers.page(all), settings::panel_scale(), place));
            }
            if limits {
                self.painted[3] = self.paint(&limits::page(&numbers, &limits::Also::now()), settings::panel_scale(), other);
            }
        }
        let panes: Vec<_> = self.painted.iter().rev().flatten().cloned().collect();
        let any = !panes.is_empty();
        *lock(&PANES) = panes;
        ANY.store(any, Release);
    }

    /// The menu gets what is held, and does what comes of it.
    fn ask_menu(&mut self, by_pad: bool) {
        let pads = darner_input::pads_now();
        // (The combination of buttons for it never comes here: `darner_input` hears it, and keeps it from everyone else.)
        let held = wanted(&self.keys) | wanted_of_pad(&pads) | if by_pad { f1::TOGGLE } else { 0 };
        let new = pads.buttons & !self.pad;
        self.pad = pads.buttons;
        if !self.keys.is_empty() || new != 0 || by_pad {
            f1::from_pad(self.keys.is_empty());
        }
        OPEN.store(f1::input_with_state(held, pads.buttons, &self.keys), Relaxed);
    }

    /// The keys and pads on the achievements' page. `key`: one that went down, and whether it was down already.
    fn ask_awards(&mut self, key: Option<(u8, bool)>, now: Instant) {
        const AROUND: u32 = f1::UP | f1::DOWN | f1::LEFT | f1::RIGHT;
        if let Some((vk, again)) = key
            && let Some(what) = there(if vk == 0x08 { f1::BACK } else { wanted(&[vk]) })
            && (!again || wanted(&[vk]) & AROUND != 0)
        {
            awards_page::go(what, false);
        }
        let pads = darner_input::pads_now();
        let held = wanted_of_pad(&pads);
        // (What was held while the page opened was meant for the game.)
        let before = if self.awards.is_none() { held } else { self.held };
        self.held = held;
        self.pad = pads.buttons;
        let mut what = held & !before;
        if what & AROUND != 0 {
            self.again = Some(now + Duration::from_millis(350));
        } else if held & AROUND == 0 {
            self.again = None;
        } else if self.again.is_some_and(|at| now >= at) {
            self.again = Some(now + Duration::from_millis(90));
            what |= held & AROUND;
        }
        if let Some(what) = there(what) {
            awards_page::go(what, true);
        }
    }

    /// Keyboard and gamepad navigation on the fullscreen Leonida atlas page.
    fn ask_map(&mut self, key: Option<(u8, bool)>, now: Instant) {
        use crate::map::page::{self, MapGo};
        const DPAD: u32 = pad::UP | pad::DOWN | pad::LEFT | pad::RIGHT;
        const REPEATABLE_VKS: &[u8] = &[0x08, 0x26, 0x28, 0x21, 0x22, b'W', b'S', 0xBB, 0xBD, 0x6B, 0x6D];

        if let Some((vk, again)) = key {
            page::on_key(vk, again);
            if !again && REPEATABLE_VKS.contains(&vk) {
                self.key_again = Some((vk, now + Duration::from_millis(290)));
            }
        } else if let Some((vk, at)) = self.key_again {
            if self.keys.contains(&vk) {
                if now >= at {
                    self.key_again = Some((vk, now + Duration::from_millis(75)));
                    page::on_key(vk, true);
                }
            } else {
                self.key_again = None;
            }
        }

        if page::is_typing() {
            let pads = darner_input::pads_now();
            self.held = wanted_of_pad(&pads);
            self.pad = pads.buttons;
            return;
        }

        let pads = darner_input::pads_now();
        let before_pad = if self.map.is_none() { pads.buttons } else { self.pad };
        self.held = wanted_of_pad(&pads);
        self.pad = pads.buttons;

        // Avoid double-firing fallback keyboard->pad bindings while physical keys are held.
        if !self.keys.is_empty() {
            return;
        }

        let mut what_pad = pads.buttons & !before_pad;
        if what_pad & DPAD != 0 {
            self.again = Some(now + Duration::from_millis(300));
        } else if pads.buttons & DPAD == 0 {
            self.again = None;
        } else if self.again.is_some_and(|at| now >= at) {
            self.again = Some(now + Duration::from_millis(85));
            what_pad |= pads.buttons & DPAD;
        }

        let map_go = if what_pad & (pad::B | pad::MENU) != 0 {
            Some(MapGo::Back)
        } else if what_pad & pad::A != 0 {
            Some(MapGo::Confirm)
        } else if what_pad & pad::UP != 0 {
            Some(MapGo::Up)
        } else if what_pad & pad::DOWN != 0 {
            Some(MapGo::Down)
        } else if what_pad & pad::LEFT != 0 {
            Some(MapGo::Left)
        } else if what_pad & pad::RIGHT != 0 {
            Some(MapGo::Right)
        } else if what_pad & pad::LEFT_SHOULDER != 0 {
            Some(MapGo::CatBefore)
        } else if what_pad & pad::RIGHT_SHOULDER != 0 {
            Some(MapGo::CatAfter)
        } else if what_pad & pad::X != 0 {
            Some(MapGo::ToggleGps)
        } else if what_pad & pad::Y != 0 {
            Some(MapGo::TogglePanel)
        } else if what_pad & pad::LEFT_STICK != 0 {
            Some(MapGo::FitIsland)
        } else if what_pad & pad::RIGHT_STICK != 0 {
            Some(MapGo::ToggleStyle)
        } else if what_pad & pad::VIEW != 0 {
            Some(MapGo::FocusSearch)
        } else {
            None
        };
        if let Some(g) = map_go {
            page::go(g, true);
        }
        let _ = page::tick_analog(
            pads.left_x,
            pads.left_y,
            pads.right_x,
            pads.right_y,
            pads.left_trigger,
            pads.right_trigger,
        );
    }

    /// A panel for the picture as it is; `scale`: of the usual size of its text.
    fn paint(&mut self, page: &Page, scale: f32, place: Place) -> Option<Arc<Pane>> {
        let [width, height] = self.picture.map(|n| n as f32);
        // Text is a little over a sixtieth of the picture high, and smaller where the panel would not fit.
        let em = (height / 64.0 * scale).min(0.94 * width / page.size[0]).min(0.94 * height / page.size[1]).max(6.0);
        match paint::paint(page, em) {
            Ok((size, texels)) => {
                let free = [0, 1].map(|i| self.picture[i].saturating_sub(size[i]));
                let margin = em.round() as u32;
                let at = match place {
                    Place::Below => [free[0] / 2, free[1].saturating_sub(4 * margin)],
                    Place::Left => free.map(|n| margin.min(n)),
                    Place::Right => [free[0].saturating_sub(margin), margin.min(free[1])],
                };
                Some(Arc::new(Pane { at, size, texels }))
            }
            Err(why) => {
                if !std::mem::replace(&mut self.failed, true) {
                    tracing::warn!("panels: {why}");
                }
                None
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Place {
    /// In the middle, near the lower edge.
    Below,
    Left,
    Right,
}

#[cfg(test)]
pub(crate) static TEST_OPEN_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_pads_ask_the_menu() {
        let _g = lock(&TEST_OPEN_LOCK);
        assert_eq!((wanted(&[0x70]), wanted(&[0x26, 0x0d]), wanted(b"W")), (f1::TOGGLE, f1::UP | f1::CONFIRM, 0));
        const RIGHT: isize = 1 << 24;
        assert_eq!([which(0x11, 0), which(0x11, RIGHT), which(0x12, RIGHT), which(b'Q'.into(), RIGHT)], [0xa2, 0xa3, 0xa5, b'Q']);
        // (The left and the right one have places of their own on every keyboard.)
        assert_eq!([which(0x10, 0x2a << 16), which(0x10, 0x36 << 16)], [0xa0, 0xa1]);
        // Without the thread nobody would close it again.
        assert!([0x70, 0x79].iter().all(|&key| !message(WM_KEYDOWN, key, 0)) && !open());
        asked(Asked::Menu);
        assert!(!open());
    }

    #[test]
    fn a_pad_goes_through_the_menu() {
        let of = |buttons, left_x, left_y| wanted_of_pad(&pad::PadState { buttons, left_x, left_y, ..Default::default() });
        assert_eq!([of(pad::A, 0.0, 0.9), of(0, -0.7, 0.3)], [f1::CONFIRM | f1::UP, f1::LEFT]);
    }

    #[test]
    fn settings_restart_curtain_covers_autoload_until_world_drawn() {
        let _g = lock(&TEST_OPEN_LOCK);
        let _launch = start_menu::TestLaunchGuard::new();
        let prev_figures = FIGURES.swap(0, AcqRel);
        struct Guard(u8);
        impl Drop for Guard {
            fn drop(&mut self) {
                AUTO_LOAD_ONCE.store(false, Release);
                clear_restart_curtain();
                crate::render::frames::clear_world_drawn_for_test();
                PICTURE.store(0, Relaxed);
                *lock(&PANES) = Vec::new();
                ANY.store(false, Release);
                FIGURES.store(self.0, Release);
            }
        }
        let _reset = Guard(prev_figures);

        crate::render::frames::clear_world_drawn_for_test();
        PICTURE.store((1280u64 << 32) | 720u64, Relaxed);
        AUTO_LOAD_ONCE.store(true, Release);
        show_restart_curtain(Some(SETTINGS_RESTART_GAME_MARKER));

        let mut panels = Panels::default();
        // Non-zero swapchain size paints the fullscreen stylized curtain pane immediately.
        panels.turn(None, Instant::now());
        assert!(panels.painted[4].is_some(), "stylized restart curtain pane must be painted");
        assert!(ANY.load(Acquire), "stylized restart curtain should cover the auto-load screen before world_drawn");
        assert!(!open(), "restart curtain must not hold panel input so darner_input can auto-confirm start screen");
        assert!(restart_curtain_target().as_deref() == Some(SETTINGS_RESTART_GAME_MARKER));

        // Once Leonida renders a world frame (>= WORLD draws), the curtain and auto-load flag clear cleanly.
        crate::render::frames::mark_world_drawn_for_test();
        panels.turn(None, Instant::now());
        assert!(!AUTO_LOAD_ONCE.load(Relaxed));
        assert!(restart_curtain_target().is_none());
        assert!(panels.painted[4].is_none());
    }
}
