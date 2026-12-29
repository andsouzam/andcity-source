//! Two entries in the game's pause menu, before its Settings row: "Achievements" opens their page ([`super::page`]), "Darner menu" the settings'.
//! (Darner's `achievements/pause.rs`, GPL-3.0-or-later.) `DARNER_PAUSE_ENTRIES=0`: neither; without achievements only the second.
//!
//! Each entry is a copy that the engine's own code makes of the Settings row, with its own memory in place of what it shares with that row and its
//! text key changed to one of ours; the engine's text lookup, looked at on its way in, answers our two keys. Two callbacks of the page (pointers in
//! its table) show us its sidebar on the engine's own thread for it. When one of ours is chosen, [`first_look`] keeps the press that confirms it from
//! the game, which would open its Settings.
//!
//! Every function, pointer and table used is compared with the program's before anything is changed ([`layout_ok`]), and whatever is not as
//! expected while copying leaves the menu alone for the rest of the run. Pointers out of the game's memory go through `ReadProcessMemory`: a
//! bad one only fails.

use std::collections::HashSet;

use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use darner_input::Look;

use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualProtect, VirtualQuery};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

mod trophy;

const O: Ordering = Ordering::SeqCst;

/// The image size of b99f876b.
const SIZE: usize = 0xB06_D000;
/// The pause landing page's id (at +0x188 of the page object) and vtable.
const LANDING: u32 = 0xEC21_20BE;
const LANDING_VTABLE: usize = 0x062F_6D60;
/// BaseFWUIPage sentinel id when no view is attached (`0x0402_EE7B`).
const INVALID_PAGE_ID: u32 = 0x4BCD_2941;
/// FWUI page state machine (`rcx = node, xmm1 = dt, r8b = flag`) and active state (`[node + 0x58] == 2`).
const STATE_MACHINE: usize = 0x0196_9770;
const STATE_MACHINE_CODE: &str = "56 57 48 83 EC 38 C5 F8 29 74 24 20 45 84 C0 75";
const STATE_MACHINE_DISPLACED: [u8; 12] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0xC5, 0xF8, 0x29, 0x74, 0x24, 0x20];
const FWUI_STATE_ACTIVE: u32 = 2;
/// The landing page's enter and exit callbacks: their pointer slots, the
/// functions there, and those functions' first bytes.
const SLOTS: [usize; 2] = [0x062F_6DA8, 0x062F_6DB0];
const TARGETS: [usize; 2] = [0x057E_5680, 0x057E_5970];
const TARGET_CODE: [&str; 2] = [
    "41 56 56 57 53 48 83 EC 38 48 89 CF 8B 89 48 01",
    "56 57 48 83 EC 38 48 8B 01 48 8D 7C 24 28 48 89",
];
/// The text lookup `(context, key, flag) -> UTF-8 text`, and the whole
/// instructions the detour moves (`push rsi; push rdi; push rbx; sub rsp, 40h`).
const TEXT: usize = 0x0375_D280;
const TEXT_CODE: &str = "56 57 53 48 83 EC 40 45 31 C9 31 F6";
const TEXT_DISPLACED: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x40];
/// Read-only helpers: a page key from an id, the live view of a key, a
/// widget's container, and a focus path's key.
const RESOLVE: usize = 0x0001_9DA0;
const VIEW: usize = 0x0169_DA90;
const CONTAINER: usize = 0x0059_3240;
const PATH_KEY: usize = 0x01A3_F210;
const LOOKUPS: [(usize, &str); 4] = [
    (RESOLVE, "89 0A C3 CC CC CC CC CC CC CC CC CC CC CC CC CC"),
    (VIEW, "56 48 83 EC 30 48 8D 54 24 2C 48 8D 74 24 28 89"),
    (CONTAINER, "56 57 48 83 EC 28 48 8D 7C 24 24 48 89 CE 48 89"),
    (PATH_KEY, "56 57 48 83 EC 28 49 C7 00 00 00 00 00 48 85 D2"),
];
/// Widget code that changes the menu: clone, init, id assignment, child
/// insertion, text refresh and focus flag.
const CLONE: usize = 0x019D_49E0;
const INIT: usize = 0x0195_C2C0;
const ASSIGN_ID: usize = 0x0066_BD60;
const INSERT: usize = 0x0199_8580;
const REMOVE_CHILD: usize = 0x02A2_E260;
const MARK_DIRTY: usize = 0x0066_9E30;
const INVALIDATE_ARR: usize = 0x0066_A390;
const LAYOUT_UPD: usize = 0x00CD_CEB0;
const REFRESH: usize = 0x00B8_51E0;
const SET_FOCUS: usize = 0x0230_B020;
const REMOVE_CHILD_CODE: &str = "56 57 48 83 EC 28 48 89 CF 48 89 D6 8B 89 6C 01";
const MARK_DIRTY_CODE: &str = "56 48 83 EC 20 81 89 4C 01 00 00 7F FF FF FF 48";
const INVALIDATE_ARR_CODE: &str = "56 48 83 EC 20 48 89 CE 48 8B 49 70 BA 00 08 00";
const LAYOUT_UPD_CODE: &str = "56 48 83 EC 20 48 89 CE 48 8B 49 70 BA 00 0A 00";
const MUTATION: [(usize, &str); 6] = [
    (CLONE, "56 57 48 83 EC 28 49 8B 00 4C 89 C6 4C 89 4C 24"),
    (INIT, "56 48 83 EC 50 48 8D 54 24 30 48 8D 44 24 2F 4C"),
    (ASSIGN_ID, "41 57 41 56 56 57 55 53 48 83 EC 28 8B A9 34 01"),
    (INSERT, "41 57 41 56 56 57 55 53 48 83 EC 48 44 89 C3 44"),
    (REFRESH, "56 48 83 EC 20 48 89 CE E8 43 00 00 00 48 89 F1"),
    (SET_FOCUS, "56 57 55 53 48 83 EC 28 40 8A 69 40 89 D3 40 38"),
];
/// A button's clone descriptor (the third entry of the button's table).
const DESCRIPTOR: usize = 0x0067_EE90;
/// The global the clone function takes its registry from.
const CLONE_REGISTRY: usize = 0x0697_35F0;
/// Widget and behaviour tables (class identities).
const LIST: usize = 0x0631_AD00;
const BUTTON: usize = 0x0631_0470;
const TEXT_WIDGET: usize = 0x061A_2C90;
const GROUP: usize = 0x061B_9F10;
const FOCUSABLE: usize = 0x061B_9AE0;
const ICON: usize = 0x0619_DBA0;
/// The sidebar list's id, the Settings row's text key and path id.
const PANEL_ID: u32 = 0x2482_E34C;
const SETTINGS_LABEL: u32 = 0x2226_FB22;
const SETTINGS_ID: u32 = 0xFAD7_56AB;
/// The focus path of a sidebar row, up to the sidebar.
const PATH_PREFIX: [u32; 10] = [
    0x770F_1A11, 0x2CAE_0838, 0x0EFA_3D24, 0x8C61_D597, 0xBB74_F894, 0xDE87_BB8C, 0x6316_6C4B, 0xB0E3_0C26,
    0x0632_3067, PANEL_ID,
];
/// Behaviour destructors known to free only their own object.
const RESET_DTOR: usize = 0x0233_4030;
const RESET_DIRECT_DTOR: usize = 0x0233_E060;
const RESET_THUNK: usize = 0x0232_D3E0;
const RESET_LEAF: usize = 0x01B6_D2C0;
const RESET_DTOR_CODE: &str = "56 57 48 83 EC 28 89 D7 48 89 CE E8 A0 93 FF FF 85 FF 74 0D BA 48 00 00 00 48 89 F1 E8 DF 80 A6 02 48 89 F0 48 83 C4 28 5F 5E C3";
const RESET_DIRECT_CODE: &str = "56 57 48 83 EC 28 89 D7 48 89 CE E8 50 F2 82 FF 85 FF 74 0D BA 90 00 00 00 48 89 F1 E8 AF E0 A5 02 48 89 F0 48 83 C4 28 5F 5E C3";
const RESET_THUNK_CODE: &str = "E9 DB FE 83 FF";
const RESET_LEAF_CODE: &str = "48 8D 05 D9 C9 63 04 48 8D 15 6A CA 63 04 4C 8D 05 73 CA 63 04 48 89 01 48 89 51 08 48 8D 15 75 CA 63 04 4C 89 41 10 4C 8D 05 7A CA 63 04 48 89 51 18 48 8D 15 7F CA 63 04 4C 89 41 20 48 89 51 28 C3";

/// Our text keys (no text of the title's has them).
const ACH_LABEL: u32 = 0x4D52_4C41;
const MENU_LABEL: u32 = 0x4452_4E52;
const MAP_LABEL: u32 = 0x4D41_505F;
const HOMESTEAD_LABEL: u32 = 0x484D_5354;
const IMPORT_LABEL: u32 = 0x494D_5053;
/// How many times a page is looked at before giving up on it.
const MAX_TRIES: usize = 24;

/// What a confirmed entry asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Achievements,
    AndCityMenu,
    LeonidaMap,
    Homestead,
    ImportSaves,
}

impl Entry {
    fn label(self) -> u32 {
        match self {
            Entry::Achievements => ACH_LABEL,
            Entry::AndCityMenu => MENU_LABEL,
            Entry::LeonidaMap => MAP_LABEL,
            Entry::Homestead => HOMESTEAD_LABEL,
            Entry::ImportSaves => IMPORT_LABEL,
        }
    }
}

/// Whether the game's Pause Menu landing or Game tab page is currently active.
pub(crate) fn is_landing_active() -> bool {
    ACTIVE.load(O) != 0 || GAME_ACTIVE.load(O) != 0
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static ENABLED: AtomicBool = AtomicBool::new(false);
static ORIGINAL: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static ORIGINAL_TEXT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_STATE_MACHINE: AtomicUsize = AtomicUsize::new(0);
static TEXT_LANG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The landing page now entered (its object), `0` when none.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static TRIES: AtomicUsize = AtomicUsize::new(0);
/// The Pause > Game page now entered (its object and page ID), `0` when none.
static GAME_ACTIVE: AtomicUsize = AtomicUsize::new(0);
static GAME_PAGE_ID: AtomicU32 = AtomicU32::new(0);
/// Set after a failed copy: no further change to the landing or game page this run.
static CLONE_DISABLED: AtomicBool = AtomicBool::new(false);
static GAME_CLONE_DISABLED: AtomicBool = AtomicBool::new(false);
static SCENE: Mutex<Option<Scene>> = Mutex::new(None);
static GAME_SCENE: Mutex<Option<Scene>> = Mutex::new(None);
static HAS_GAME_TRIED: AtomicBool = AtomicBool::new(false);
static GAME_TRIED: Mutex<Vec<TriedPage>> = Mutex::new(Vec::new());
static SAID: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy)]
struct TriedPage {
    host: usize,
    page_id: u32,
    tries: usize,
}

#[derive(Clone)]
struct FocusRef {
    owner: usize,
    owner_kind: usize,
    set: usize,
    index: usize,
    behaviour: usize,
}

#[derive(Clone)]
struct Row {
    index: usize,
    label: u32,
    node: usize,
    text: usize,
    focus: Vec<FocusRef>,
}

#[derive(Clone)]
struct Scene {
    host: usize,
    page_id: u32,
    panel: usize,
    panel_kind: usize,
    panel_id: u32,
    group: usize,
    rows: Vec<Row>,
}

fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    if at < 0x10000 || at.checked_add(N).is_none() {
        return None;
    }
    let mut data = [0u8; N];
    let mut got = 0usize;
    // SAFETY: a read of our own process; a bad address only fails.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const c_void, data.as_mut_ptr().cast(), N, &mut got) };
    (ok != 0 && got == N).then_some(data)
}

fn ptr(p: usize, offset: usize) -> Option<usize> {
    read::<8>(p.checked_add(offset)?).map(|x| u64::from_le_bytes(x) as usize)
}

fn word(p: usize, offset: usize) -> Option<u32> {
    read::<4>(p.checked_add(offset)?).map(u32::from_le_bytes)
}

fn half(p: usize, offset: usize) -> Option<u16> {
    read::<2>(p.checked_add(offset)?).map(u16::from_le_bytes)
}

/// The protection of `len` committed bytes at `at` in one region.
fn protection(at: usize, len: usize) -> Option<u32> {
    if at < 0x10000 || len == 0 {
        return None;
    }
    // SAFETY: plain data, filled by VirtualQuery.
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a query of our own address space.
    if unsafe { VirtualQuery(at as *const c_void, &mut mbi, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
        return None;
    }
    let start = mbi.BaseAddress as usize;
    if mbi.State != 0x1000 || mbi.Protect & 0x101 != 0 || at.checked_add(len)? > start.checked_add(mbi.RegionSize)? {
        return None;
    }
    Some(mbi.Protect)
}

fn executable(at: usize) -> bool {
    let base = BASE.load(O);
    if base != 0 {
        static CODE: std::sync::OnceLock<Vec<std::ops::Range<usize>>> = std::sync::OnceLock::new();
        if CODE.get_or_init(|| executable_ranges(base, base + SIZE)).iter().any(|r| r.contains(&at)) {
            return true;
        }
    }
    runs(at)
}

/// Whether the system says code may run at `at`. Slow in a large image: it goes over every page
/// from there to the region's end (hundreds of these made the pause menu open 0.1 to 0.3 s late).
fn runs(at: usize) -> bool {
    protection(at, 1).is_some_and(|p| matches!(p & 0xFF, 0x20 | 0x40 | 0x80))
}

/// The parts of `from..to` code may run in, asked once a region.
fn executable_ranges(from: usize, to: usize) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    let mut at = from;
    while at < to {
        // SAFETY: plain data, filled by VirtualQuery.
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own address space.
        let got = unsafe { VirtualQuery(at as *const c_void, &mut mbi, size_of::<MEMORY_BASIC_INFORMATION>()) };
        let end = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize).min(to);
        if got == 0 || end <= at {
            break;
        }
        if mbi.State == 0x1000 && mbi.Protect & 0x101 == 0 && matches!(mbi.Protect & 0xFF, 0x20 | 0x40 | 0x80) {
            match out.last_mut() {
                Some(last) if last.end == at => last.end = end,
                _ => out.push(at..end),
            }
        }
        at = end;
    }
    out
}

/// Whether `pattern` (hex bytes) is at `at`, in executable memory.
fn code(at: usize, pattern: &str) -> bool {
    executable(at)
        && pattern
            .split_whitespace()
            .enumerate()
            .all(|(i, t)| u8::from_str_radix(t, 16).ok().is_some_and(|want| read::<1>(at + i) == Some([want])))
}

fn in_image(base: usize, p: usize) -> bool {
    p >= base && p - base < SIZE
}

/// A widget's class: its table, as an offset in the image.
fn class(base: usize, p: usize) -> Option<usize> {
    let vt = ptr(p, 0)?;
    if !in_image(base, vt) {
        return None;
    }
    let entry = ptr(vt, 0)?;
    (in_image(base, entry) && executable(entry)).then(|| vt - base)
}

fn helpers_ok(base: usize) -> bool {
    LOOKUPS.iter().chain(MUTATION.iter()).all(|&(rva, c)| code(base + rva, c))
        && [LIST, BUTTON, TEXT_WIDGET, GROUP, FOCUSABLE]
            .iter()
            .all(|rva| (0..4).all(|i| ptr(base + rva, i * 8).is_some_and(|v| in_image(base, v) && executable(v))))
        && ptr(base + BUTTON, 16) == Some(base + DESCRIPTOR)
        && executable(base + DESCRIPTOR)
}

/// Every place this module uses has the bytes b99f876b has.
fn layout_ok(base: usize, size: usize) -> bool {
    // (The Windows program is the console's with sections behind it, so it is larger.)
    size >= SIZE
        && code(base + TEXT, TEXT_CODE)
        && helpers_ok(base)
        && code(base + RESET_LEAF, RESET_LEAF_CODE)
        && (0..SLOTS.len()).all(|i| ptr(base + SLOTS[i], 0) == Some(base + TARGETS[i]) && code(base + TARGETS[i], TARGET_CODE[i]))
}

/// Puts `new` in the pointer slot at `at` if it holds `old`.
fn swap_slot(at: usize, old: usize, new: usize) -> bool {
    if !at.is_multiple_of(8) || ptr(at, 0) != Some(old) {
        return false;
    }
    let mut was = 0u32;
    // SAFETY: an aligned pointer slot of the title's image, checked above.
    unsafe {
        if VirtualProtect(at as *const c_void, 8, 0x04, &mut was) == 0 {
            return false;
        }
        let done = (*(at as *const AtomicUsize)).compare_exchange(old, new, O, O).is_ok();
        let mut ignored = 0u32;
        VirtualProtect(at as *const c_void, 8, was, &mut ignored);
        done
    }
}

/// The program was another one where the entries go, as a mod's changes would make it.
static CHANGED: AtomicBool = AtomicBool::new(false);

/// Whether the entries are missing because of that. (The menu says so.)
pub(crate) fn changed_by_another() -> bool {
    CHANGED.load(O)
}

/// Puts ours in place; without it the game's menu stays as it is.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(crate) unsafe fn install(base: usize) {
    if !entries_on(std::env::var("DARNER_PAUSE_ENTRIES").ok().as_deref()) {
        return tracing::info!("pause menu entries: none (DARNER_PAUSE_ENTRIES=0)");
    }
    if !layout_ok(base, crate::scripthook::image_size(base)) {
        CHANGED.store(true, O);
        return tracing::warn!("pause menu entries: none: the program is another one here, as a mod's changes would make it");
    }
    BASE.store(base, O);
    // SAFETY: the bytes were compared; nothing runs yet.
    if let Err(e) = unsafe { darner_loader::detour(base + TEXT, &TEXT_DISPLACED, &[], text_lookup as TextFn as usize, &ORIGINAL_TEXT) } {
        return tracing::warn!("pause menu entries: none: the text lookup: {e}");
    }
    let hooks = [enter as Callback as usize, exit as Callback as usize];
    for i in 0..SLOTS.len() {
        ORIGINAL[i].store(base + TARGETS[i], O);
    }
    for i in 0..SLOTS.len() {
        if !swap_slot(base + SLOTS[i], base + TARGETS[i], hooks[i]) {
            for j in (0..i).rev() {
                swap_slot(base + SLOTS[j], hooks[j], base + TARGETS[j]);
            }
            // (The lookup stays ours: it only answers two keys nobody asks for.)
            return tracing::warn!("pause menu entries: none: the page's callback {i}");
        }
    }
    if code(base + STATE_MACHINE, STATE_MACHINE_CODE) {
        // SAFETY: exact 12-byte prologue verified above; nothing runs yet.
        match unsafe {
            darner_loader::detour(
                base + STATE_MACHINE,
                &STATE_MACHINE_DISPLACED,
                &[],
                fwui_tick as StateMachineFn as usize,
                &ORIGINAL_STATE_MACHINE,
            )
        } {
            Ok(()) => tracing::info!("pause game menu: Importar Save subpage hook active"),
            Err(e) => tracing::warn!("pause game menu: Importar Save hook failed: {e}"),
        }
    } else {
        tracing::warn!("pause game menu: FWUI state machine signature mismatch");
    }
    ENABLED.store(true, O);
    tracing::info!("pause menu entries: ready");
}

type Callback = unsafe extern "system" fn(*mut c_void, usize, usize, usize) -> usize;
type TextFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> *const c_char;
type StateMachineFn = unsafe extern "system" fn(usize, f32, u8) -> usize;

unsafe fn forward(index: usize, p: *mut c_void, a: usize, b: usize, c: usize) -> usize {
    // SAFETY: stored before the slot was changed.
    let f: Callback = unsafe { std::mem::transmute(ORIGINAL[index].load(O)) };
    // SAFETY: the title's own callback, with its arguments.
    unsafe { f(p, a, b, c) }
}

fn clear_game_page_state(host: Option<usize>) {
    match host {
        Some(page) => {
            if GAME_ACTIVE.compare_exchange(page, 0, O, O).is_ok() {
                GAME_PAGE_ID.store(0, O);
                if let Ok(mut s) = GAME_SCENE.try_lock()
                    && s.as_ref().is_some_and(|sc| sc.host == page)
                {
                    *s = None;
                }
            }
            if HAS_GAME_TRIED.load(O)
                && let Ok(mut cache) = GAME_TRIED.try_lock()
            {
                cache.retain(|entry| entry.host != page);
                if cache.is_empty() {
                    HAS_GAME_TRIED.store(false, O);
                }
            }
        }
        None => {
            GAME_ACTIVE.store(0, O);
            GAME_PAGE_ID.store(0, O);
            if let Ok(mut s) = GAME_SCENE.try_lock() {
                *s = None;
            }
            if HAS_GAME_TRIED.load(O)
                && let Ok(mut cache) = GAME_TRIED.try_lock()
            {
                cache.clear();
                HAS_GAME_TRIED.store(false, O);
            }
        }
    }
}

unsafe extern "system" fn enter(p: *mut c_void, a: usize, b: usize, c: usize) -> usize {
    // SAFETY: forwarded as called.
    let result = unsafe { forward(0, p, a, b, c) };
    let page = p as usize;
    if word(page, 0x188) == Some(LANDING) {
        if ACTIVE.swap(page, O) != page {
            TRIES.store(0, O);
            if let Ok(mut s) = SCENE.try_lock() {
                *s = None;
            }
        }
        if read::<1>(page + 0x181).is_some_and(|[ready]| ready != 0) && ENABLED.load(O) {
            // SAFETY: on the title's UI thread, in its page callback.
            unsafe { inspect_page(page) };
        }
    }
    result
}

unsafe extern "system" fn exit(p: *mut c_void, a: usize, b: usize, c: usize) -> usize {
    let page = p as usize;
    if word(page, 0x188) == Some(LANDING) {
        let _ = ACTIVE.compare_exchange(page, 0, O, O);
        clear_game_page_state(None);
    }
    // SAFETY: forwarded as called.
    unsafe { forward(1, p, a, b, c) }
}

/// Observes every active FWUI `BaseFWUIPage` tick so subpages such as Pause > Game can receive `Importar Save`.
unsafe extern "system" fn fwui_tick(node: usize, dt: f32, flag: u8) -> usize {
    // SAFETY: `ORIGINAL_STATE_MACHINE` holds the detour trampoline for `STATE_MACHINE`.
    let orig: StateMachineFn = unsafe { std::mem::transmute(ORIGINAL_STATE_MACHINE.load(O)) };
    // SAFETY: forwards the exact Win64 arguments `(rcx, xmm1, r8b)`.
    let result = unsafe { orig(node, dt, flag) };
    if !ENABLED.load(O) || node == 0 {
        return result;
    }
    let Some(page) = ptr(node, 0x40).filter(|&p| p != 0) else {
        return result;
    };
    let base = BASE.load(O);
    if page == ACTIVE.load(O) || ptr(page, 0) == Some(base + LANDING_VTABLE) {
        return result;
    }
    if word(node, 0x58) != Some(FWUI_STATE_ACTIVE) {
        clear_game_page_state(Some(page));
        return result;
    }
    let Some(page_id) = word(page, 0x18).filter(|&id| id != 0 && id != LANDING && id != INVALID_PAGE_ID) else {
        return result;
    };
    if GAME_ACTIVE.load(O) == page {
        if GAME_PAGE_ID.load(O) == page_id {
            return result;
        }
        clear_game_page_state(Some(page));
    }
    {
        let Ok(cache) = GAME_TRIED.try_lock() else { return result };
        if cache.iter().any(|e| e.host == page && e.page_id == page_id && e.tries >= MAX_TRIES) {
            return result;
        }
    }
    // SAFETY: running synchronously on the UI thread inside `FWUIStateMachine` with `state == 2`.
    if unsafe { inspect_game_page(page, page_id) } {
        GAME_ACTIVE.store(page, O);
        GAME_PAGE_ID.store(page_id, O);
        if HAS_GAME_TRIED.load(O)
            && let Ok(mut cache) = GAME_TRIED.try_lock()
        {
            cache.retain(|e| e.host != page);
            if cache.is_empty() {
                HAS_GAME_TRIED.store(false, O);
            }
        }
    } else if let Ok(mut cache) = GAME_TRIED.try_lock() {
        if let Some(entry) = cache.iter_mut().find(|e| e.host == page && e.page_id == page_id) {
            entry.tries = entry.tries.saturating_add(1);
        } else {
            if cache.len() >= 64 {
                cache.remove(0);
            }
            cache.push(TriedPage { host: page, page_id, tries: 1 });
        }
        HAS_GAME_TRIED.store(true, O);
    }
    result
}

/// Our texts in the player's language, with a nought at the end; kept for good.
fn label_text(label: u32) -> *const c_char {
    static TEXTS: OnceLock<[CString; 5]> = OnceLock::new();
    let of = |key: &str| CString::new(super::text(key).replace('\0', "")).unwrap_or_default();
    let texts = TEXTS.get_or_init(|| {
        [
            "achievements.pause_entry",
            "achievements.pause_menu_entry",
            "achievements.pause_map_entry",
            "achievements.pause_homestead_entry",
            "achievements.pause_import_entry",
        ]
        .map(of)
    });
    let idx = if label == ACH_LABEL {
        0
    } else if label == MENU_LABEL {
        1
    } else if label == MAP_LABEL {
        2
    } else if label == HOMESTEAD_LABEL {
        3
    } else {
        4
    };
    texts[idx].as_ptr()
}

unsafe extern "system" fn text_lookup(ctx: *mut c_void, key: u32, flag: u32) -> *const c_char {
    if key == ACH_LABEL || key == MENU_LABEL || key == MAP_LABEL || key == HOMESTEAD_LABEL || key == IMPORT_LABEL {
        return label_text(key);
    }
    if TEXT_LANG.load(Ordering::Relaxed) == 0 && !ctx.is_null() {
        if let Some(bytes) = read::<8>(ctx as usize) {
            TEXT_LANG.store(u64::from_le_bytes(bytes), Ordering::Relaxed);
        }
    }
    // SAFETY: the detour's copy of the title's function.
    let f: TextFn = unsafe { std::mem::transmute(ORIGINAL_TEXT.load(Ordering::Relaxed)) };
    // SAFETY: the title's arguments.
    unsafe { f(ctx, key, flag) }
}

/// Resolves a title localization key to UTF-8 on the UI thread via the detour's original `TEXT` function.
unsafe fn resolve_label_text(key: u32) -> Option<String> {
    if key == 0 {
        return None;
    }
    let orig = ORIGINAL_TEXT.load(Ordering::Relaxed);
    if orig == 0 {
        return None;
    }
    let mut lang = TEXT_LANG.load(Ordering::Relaxed);
    // SAFETY: `orig` is `0x0375_D280` whose context parameter starts with the two-word locale id;
    // when zero, `0x0375_80D0` falls back cleanly to the title's global language.
    let f: TextFn = unsafe { std::mem::transmute(orig) };
    let ptr = unsafe { f((&raw mut lang).cast(), key, 0) } as usize;
    if ptr < 0x10000 {
        return None;
    }
    let mut buf = [0u8; 128];
    let mut n = 0usize;
    while n < buf.len() {
        let [b] = read::<1>(ptr + n)?;
        if b == 0 {
            break;
        }
        buf[n] = b;
        n += 1;
    }
    Some(String::from_utf8_lossy(&buf[..n]).into_owned())
}

/// A widget's children (through the title's container cast; UI thread only).
unsafe fn kids(base: usize, node: usize) -> Option<Vec<usize>> {
    class(base, node)?;
    type Convert = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
    // SAFETY: checked in `layout_ok`.
    let convert: Convert = unsafe { std::mem::transmute(base + CONTAINER) };
    // SAFETY: a live widget of a known class, on the UI thread.
    let c = unsafe { convert(node as *mut c_void) } as usize;
    if c == 0 {
        return Some(Vec::new());
    }
    class(base, c)?;
    let n = word(c, 0x16C)? as usize;
    if n > 256 {
        return None;
    }
    if n == 0 {
        return Some(Vec::new());
    }
    let array = ptr(c, 0x170)?;
    (0..n).map(|i| ptr(array, i * 8).filter(|&p| p != 0)).collect()
}

/// The widgets under `root` with their classes (bounded; a malformed tree is `None`).
unsafe fn walk(base: usize, root: usize, limit: usize, depth_limit: usize) -> Option<Vec<(usize, usize)>> {
    let mut todo = vec![(root, 0usize)];
    let mut seen: Vec<(usize, usize)> = Vec::new();
    while let Some((node, depth)) = todo.pop() {
        if seen.iter().any(|&(p, _)| p == node) {
            continue;
        }
        if seen.len() >= limit || depth > depth_limit {
            return None;
        }
        let kind = class(base, node)?;
        // SAFETY: forwarded.
        let children = unsafe { kids(base, node) }?;
        if todo.len() + children.len() > limit {
            return None;
        }
        seen.push((node, kind));
        todo.extend(children.into_iter().rev().map(|p| (p, depth + 1)));
    }
    Some(seen)
}

/// The sidebar list under the live view.
unsafe fn locate_panel(base: usize, root: usize) -> Option<usize> {
    let mut todo = std::collections::VecDeque::from([(root, 0usize)]);
    let mut seen = Vec::new();
    while let Some((node, depth)) = todo.pop_front() {
        if seen.contains(&node) {
            continue;
        }
        if seen.len() >= 768 {
            return None;
        }
        seen.push(node);
        if class(base, node) == Some(LIST) && word(node, 0x134) == Some(PANEL_ID) {
            return Some(node);
        }
        if depth >= 16 {
            continue;
        }
        // SAFETY: forwarded.
        if let Some(children) = unsafe { kids(base, node) } {
            if todo.len() + children.len() > 768 {
                return None;
            }
            todo.extend(children.into_iter().map(|p| (p, depth + 1)));
        }
    }
    None
}

fn own_focus(base: usize, owner: usize, kind: usize) -> Vec<FocusRef> {
    let mut out = Vec::new();
    let Some(set) = ptr(owner, 0x78).filter(|&s| s != 0) else { return out };
    let (Some(arr), Some(n)) = (ptr(set, 0), half(set, 8)) else { return out };
    if arr == 0 || n > 64 {
        return out;
    }
    for i in 0..usize::from(n) {
        if let Some(b) = ptr(arr, 8 * i) {
            if b != 0 && ptr(b, 0) == Some(base + FOCUSABLE) {
                out.push(FocusRef { owner, owner_kind: kind, set, index: i, behaviour: b });
            }
        }
    }
    out
}

/// The landing page's sidebar rows and focus group.
unsafe fn scan(base: usize, host: usize) -> Result<Scene, &'static str> {
    if !helpers_ok(base) {
        return Err("helper code changed");
    }
    type Resolve = unsafe extern "system" fn(u32, *mut u32);
    type Lookup = unsafe extern "system" fn(u32) -> *mut c_void;
    // SAFETY: checked in `helpers_ok`.
    let (resolve, lookup): (Resolve, Lookup) = unsafe { (std::mem::transmute(base + RESOLVE), std::mem::transmute(base + VIEW)) };
    let mut key = 0;
    // SAFETY: the title's read-only lookups, on its UI thread.
    unsafe { resolve(LANDING, &mut key) };
    if key == 0 {
        return Err("page key not resolved");
    }
    // SAFETY: as above.
    let view = unsafe { lookup(key) } as usize;
    if view == 0 {
        return Err("no live view");
    }
    // SAFETY: forwarded.
    let panel = unsafe { locate_panel(base, view) }.ok_or("no sidebar")?;
    // SAFETY: forwarded.
    let children = unsafe { kids(base, panel) }.ok_or("sidebar unreadable")?;
    let mut rows = Vec::new();
    for (index, node) in children.into_iter().enumerate() {
        if class(base, node) != Some(BUTTON) {
            continue;
        }
        // SAFETY: forwarded.
        let sub = unsafe { walk(base, node, 128, 8) }.ok_or("row tree incomplete")?;
        let labels: Vec<u32> = sub.iter().filter_map(|&(p, c)| (c == TEXT_WIDGET).then(|| word(p, 0x198)).flatten()).collect();
        let label = [ACH_LABEL, MENU_LABEL, MAP_LABEL, HOMESTEAD_LABEL, IMPORT_LABEL, SETTINGS_LABEL]
            .into_iter()
            .find(|l| labels.contains(l))
            .unwrap_or_else(|| labels.first().copied().unwrap_or(0));
        let text = sub.iter().find(|&&(p, c)| c == TEXT_WIDGET && word(p, 0x198) == Some(label)).map_or(0, |&(p, _)| p);
        let focus = sub.iter().flat_map(|&(owner, kind)| own_focus(base, owner, kind)).collect();
        rows.push(Row { index, label, node, text, focus });
    }
    if rows.iter().filter(|r| r.label == SETTINGS_LABEL).count() != 1 {
        return Err("Settings row missing or twice");
    }
    let set = ptr(panel, 0x78).ok_or("no behaviour set")?;
    let values = ptr(set, 0).ok_or("no behaviour array")?;
    let n = half(set, 8).ok_or("no behaviour count")? as usize;
    if n == 0 || n > 64 {
        return Err("behaviour count out of bounds");
    }
    let groups: Vec<usize> = (0..n).filter_map(|i| ptr(values, i * 8)).filter(|&p| p != 0 && class(base, p) == Some(GROUP)).collect();
    if groups.len() != 1 {
        return Err("focus group missing or twice");
    }
    Ok(Scene { host, page_id: LANDING, panel, panel_kind: LIST, panel_id: PANEL_ID, group: groups[0], rows })
}

fn contains_any_term(lower: &str, terms: &[&str]) -> bool {
    terms.iter().any(|t| lower.contains(t))
}

fn is_exit_game_label(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    if lower.is_empty()
        || contains_any_term(&lower, &["online", "sessão", "sessao", "session", "story", "história", "historia", "rockstar"])
    {
        return false;
    }
    contains_any_term(
        &lower,
        &[
            "sair do jogo",
            "sair",
            "exit game",
            "quit game",
            "salir del juego",
            "salir",
            "quitter le jeu",
            "quitter",
            "spiel verlassen",
            "spiel beenden",
            "beenden",
            "esci dal gioco",
            "esci",
            "wyjdź z gry",
            "wyjdź",
            "выйти из игры",
            "выйти",
            "выход",
            "oyundan çık",
            "çık",
            "退出游戏",
            "退出",
            "離開遊戲",
            "離開",
        ],
    )
}

fn is_game_tab_save_or_load_label(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    contains_any_term(
        &lower,
        &[
            "salvar",
            "recarregar",
            "iniciar novo",
            "novo jogo",
            "save game",
            "save",
            "reload",
            "load game",
            "new game",
            "start new",
            "replay",
            "guardar",
            "cargar",
            "nueva partida",
            "enregistrer",
            "charger",
            "nouvelle partie",
            "speichern",
            "laden",
            "neues spiel",
            "salva",
            "carica",
            "nuova partita",
            "zapisz",
            "wczytaj",
            "nowa gra",
            "сохран",
            "загруз",
            "новая игра",
            "kaydet",
            "yükle",
            "yeni oyun",
            "保存",
            "載入",
            "加载",
            "新游戏",
            "新遊戲",
        ],
    )
}

/// Identifies the Pause > Game button list and returns the index of its "Exit Game" / "Sair" row.
fn detect_game_exit_row(rows: &[(u32, String)]) -> Option<usize> {
    if rows.len() < 2 || rows.len() > 16 || rows.iter().any(|(k, _)| *k == SETTINGS_LABEL) {
        return None;
    }
    let has_save_or_load = rows.iter().any(|(_, text)| is_game_tab_save_or_load_label(text));
    if !has_save_or_load {
        return None;
    }
    rows.iter().rposition(|(_, text)| is_exit_game_label(text))
}

unsafe fn find_group_in_view(base: usize, view: usize, panel: usize, panel_id: u32, rows: &[Row]) -> Option<usize> {
    if let Some(set) = ptr(panel, 0x78)
        && let (Some(values), Some(n)) = (ptr(set, 0), half(set, 8))
        && (1..=64).contains(&n)
    {
        let groups: Vec<usize> =
            (0..n as usize).filter_map(|i| ptr(values, i * 8)).filter(|&p| p != 0 && class(base, p) == Some(GROUP)).collect();
        if groups.len() == 1 {
            return Some(groups[0]);
        }
    }
    let mut todo = std::collections::VecDeque::from([(view, 0usize)]);
    let mut seen = Vec::new();
    let row_ids: Vec<u32> = rows.iter().filter_map(|r| word(r.node, 0x134)).filter(|&id| id != 0).collect();
    while let Some((node, depth)) = todo.pop_front() {
        if seen.contains(&node) || seen.len() >= 768 {
            continue;
        }
        seen.push(node);
        if let Some(set) = ptr(node, 0x78)
            && let (Some(values), Some(n)) = (ptr(set, 0), half(set, 8))
            && (1..=64).contains(&n)
        {
            for i in 0..n as usize {
                if let Some(g) = ptr(values, i * 8).filter(|&p| p != 0 && class(base, p) == Some(GROUP))
                    && let (Some(path), Some(len)) = (ptr(g, 0x78), ptr(g, 0x80))
                    && (2..=24).contains(&len)
                    && (word(path, (len - 2) * 4) == Some(panel_id) || row_ids.contains(&word(path, (len - 1) * 4).unwrap_or(0)))
                {
                    return Some(g);
                }
            }
        }
        if depth < 16
            && let Some(children) = unsafe { kids(base, node) }
            && todo.len() + children.len() <= 768
        {
            todo.extend(children.into_iter().map(|p| (p, depth + 1)));
        }
    }
    None
}

fn is_container_class(base: usize, kind: usize) -> bool {
    if kind == LIST {
        return true;
    }
    if kind == BUTTON || kind >= SIZE {
        return false;
    }
    (0..4).all(|i| ptr(base + kind, i * 8).is_some_and(|v| in_image(base, v) && executable(v)))
        && (0..4).all(|i| ptr(base + kind, 0x40 + i * 8) == ptr(base + LIST, 0x40 + i * 8))
        && ptr(base + kind, 0x2F0) == ptr(base + LIST, 0x2F0)
}

unsafe fn scan_game_page(base: usize, host: usize, page_id: u32) -> Result<(Scene, u32), &'static str> {
    if !helpers_ok(base) {
        return Err("helper code changed");
    }
    type Resolve = unsafe extern "system" fn(u32, *mut u32);
    type Lookup = unsafe extern "system" fn(u32) -> *mut c_void;
    let (resolve, lookup): (Resolve, Lookup) = unsafe { (std::mem::transmute(base + RESOLVE), std::mem::transmute(base + VIEW)) };
    let mut key = 0;
    unsafe { resolve(page_id, &mut key) };
    if key == 0 {
        return Err("page key not resolved");
    }
    let view = unsafe { lookup(key) } as usize;
    if view == 0 {
        return Err("no live view");
    }
    let mut todo = std::collections::VecDeque::from([(view, 0usize)]);
    let mut seen = Vec::new();
    while let Some((node, depth)) = todo.pop_front() {
        if seen.contains(&node) {
            continue;
        }
        if seen.len() >= 768 {
            break;
        }
        seen.push(node);
        if let Some(panel_kind) = class(base, node).filter(|&k| is_container_class(base, k))
            && let Some(panel_id) = word(node, 0x134).filter(|&id| id != 0)
            && let Some(children) = unsafe { kids(base, node) }
            && children.len() >= 2
        {
            let mut rows = Vec::new();
            let mut labeled = Vec::new();
            for (index, child) in children.into_iter().enumerate() {
                if class(base, child) != Some(BUTTON) {
                    continue;
                }
                let Some(sub) = (unsafe { walk(base, child, 128, 8) }) else { continue };
                let text_entries: Vec<(usize, u32)> = sub
                    .iter()
                    .filter_map(|&(p, c)| (c == TEXT_WIDGET).then(|| word(p, 0x198).map(|k| (p, k))).flatten().filter(|&(_, k)| k != 0))
                    .collect();
                let (label, text, resolved) = if let Some(&(p, _)) = text_entries.iter().find(|&&(_, k)| k == IMPORT_LABEL) {
                    (IMPORT_LABEL, p, "Importar Save".to_owned())
                } else {
                    let mut chosen: Option<(u32, usize, String)> = None;
                    for &(p, k) in &text_entries {
                        let s = unsafe { resolve_label_text(k) }.unwrap_or_default();
                        if is_exit_game_label(&s) || is_game_tab_save_or_load_label(&s) {
                            chosen = Some((k, p, s));
                            break;
                        }
                        if chosen.as_ref().is_none_or(|(_, _, prev)| prev.is_empty() && !s.is_empty()) {
                            chosen = Some((k, p, s));
                        }
                    }
                    chosen.unwrap_or((0, 0, String::new()))
                };
                let focus = sub.iter().flat_map(|&(owner, kind)| own_focus(base, owner, kind)).collect();
                labeled.push((label, resolved));
                rows.push(Row { index, label, node: child, text, focus });
            }
            if let Some(exit_idx) = detect_game_exit_row(&labeled)
                && let Some(group) = unsafe { find_group_in_view(base, view, node, panel_id, &rows) }
            {
                let exit_label = rows[exit_idx].label;
                return Ok((Scene { host, page_id, panel: node, panel_kind, panel_id, group, rows }, exit_label));
            }
        }
        if depth < 16
            && let Some(children) = unsafe { kids(base, node) }
            && todo.len() + children.len() <= 768
        {
            todo.extend(children.into_iter().map(|p| (p, depth + 1)));
        }
    }
    Err("not pause game page")
}

unsafe fn inspect_game_page(host: usize, page_id: u32) -> bool {
    let base = BASE.load(O);
    let Ok(mut current) = GAME_SCENE.try_lock() else { return false };
    if current.as_ref().is_some_and(|s| s.host == host && s.page_id == page_id) {
        return true;
    }
    let (mut scene, exit_label) = match unsafe { scan_game_page(base, host, page_id) } {
        Ok(res) => res,
        Err(_) => return false,
    };
    if !scene.rows.iter().any(|r| r.label == IMPORT_LABEL) && !GAME_CLONE_DISABLED.load(O) {
        if exit_label == 0 {
            GAME_CLONE_DISABLED.store(true, O);
            return false;
        }
        match unsafe { add_entry_at(base, &scene, IMPORT_LABEL, exit_label, None, InsertAt::BeforeTemplate) }
            .and_then(|()| unsafe { scan_game_page(base, host, page_id) }.map_err(String::from))
        {
            Ok((fresh, _)) => scene = fresh,
            Err(why) => {
                tracing::warn!(why, page_id = format_args!("{page_id:#010x}"), "pause game menu: Importar Save not added");
                GAME_CLONE_DISABLED.store(true, O);
                return false;
            }
        }
    }
    tracing::info!(
        page_id = format_args!("{page_id:#010x}"),
        panel_kind = format_args!("{:#010x}", scene.panel_kind),
        rows = scene.rows.len(),
        "pause game menu: Importar Save ready"
    );
    *current = Some(scene);
    true
}

unsafe fn inspect_page(host: usize) {
    let base = BASE.load(O);
    let Ok(mut current) = SCENE.try_lock() else { return };
    if current.as_ref().is_some_and(|s| s.host == host) {
        return;
    }
    let attempt = TRIES.fetch_add(1, O);
    if attempt >= MAX_TRIES {
        return;
    }
    let began = std::time::Instant::now();
    // SAFETY: on the UI thread (the caller's promise).
    let mut scene = match unsafe { scan(base, host) } {
        Ok(s) => s,
        Err(why) => {
            if attempt + 1 == MAX_TRIES {
                tracing::info!(why, "pause menu entries: page not readable");
            }
            return;
        }
    };
    // Achievements, Menu AndCity, Leonida Map, and Homestead if loaded (Importar Save lives in Pause > Game).
    // Clone the audited Settings row as template, append first so all cloned widgets initialize safely,
    // then hide stock Store ("Loja") and arrange the sidebar into the custom order:
    // Mapa -> Mapa de Leonida -> Jogo -> Estúdio de fotos -> Homestead -> Conquistas -> Configurações -> Menu AndCity -> Ajuda.
    let mut wanted: Vec<u32> = Vec::with_capacity(4);
    wanted.extend_from_slice(&[MAP_LABEL, MENU_LABEL]);
    if crate::mods::homestead_loaded() {
        wanted.push(HOMESTEAD_LABEL);
    }
    if super::kept() {
        wanted.push(ACH_LABEL);
    }
    for label in wanted {
        if scene.rows.iter().any(|r| r.label == label) || CLONE_DISABLED.load(O) {
            continue;
        }
        // SAFETY: as above.
        let added = unsafe { add_entry_at(base, &scene, label, SETTINGS_LABEL, Some(SETTINGS_ID), InsertAt::AfterLastRow) };
        match added.and_then(|()| unsafe { scan(base, host) }.map_err(String::from)) {
            Ok(fresh) => scene = fresh,
            Err(why) => {
                tracing::warn!(why, "pause menu entries: not added");
                CLONE_DISABLED.store(true, O);
                break;
            }
        }
    }
    if !CLONE_DISABLED.load(O) && organize_helpers_ok(base) {
        match unsafe { organize_landing_sidebar(base, host, &mut scene) } {
            Ok((hid_store, reordered)) if hid_store || reordered => {
                tracing::info!(hid_store, reordered, rows = scene.rows.len(), "pause menu entries: landing menu organized");
            }
            Ok(_) => {}
            Err(why) => {
                tracing::warn!(why, "pause menu entries: could not organize landing menu");
            }
        }
    }
    if SAID.fetch_add(1, O) < 4 {
        tracing::info!(rows = scene.rows.len(), ms = began.elapsed().as_secs_f32() * 1000.0, "pause menu entries: page read");
    }
    *current = Some(scene);
}

fn row_is_live(base: usize, scene: &Scene, r: &Row) -> bool {
    let Some(count) = word(scene.panel, 0x16C) else { return false };
    let Some(arr) = ptr(scene.panel, 0x170) else { return false };
    count <= 256
        && r.index < count as usize
        && ptr(arr, r.index * 8) == Some(r.node)
        && ptr(r.node, 0) == Some(base + BUTTON)
        && r.text != 0
        && ptr(r.text, 0) == Some(base + TEXT_WIDGET)
        && word(r.text, 0x198) == Some(r.label)
}

/// A focus behaviour's flags, read twice around to refuse a torn sample.
fn sample_flag(base: usize, f: &FocusRef) -> Option<[u8; 2]> {
    if ptr(f.owner, 0) != Some(base + f.owner_kind) || ptr(f.owner, 0x78) != Some(f.set) {
        return None;
    }
    let count = half(f.set, 8)? as usize;
    if count > 64 || f.index >= count {
        return None;
    }
    let array = ptr(f.set, 0)?;
    if ptr(array, f.index * 8) != Some(f.behaviour) || ptr(f.behaviour, 0) != Some(base + FOCUSABLE) {
        return None;
    }
    let bytes = read::<2>(f.behaviour + 0x40)?;
    (ptr(f.behaviour, 0) == Some(base + FOCUSABLE) && ptr(array, f.index * 8) == Some(f.behaviour)).then_some(bytes)
}

// --- Copying the Settings row ------------------------------------------------

#[derive(Clone, Copy)]
enum Alias {
    /// Shared with the stock row: the copy is refused.
    Reject,
    /// Shared: cleared in the copy (the copy makes its own on use).
    Clear,
    /// Shared array: cleared with its count at the given offset.
    ClearArray(usize),
}

struct Owned {
    address: usize,
    owner: usize,
    offset: usize,
    value: usize,
    policy: Alias,
}

struct Tree {
    nodes: Vec<(usize, usize)>,
    identities: HashSet<usize>,
    slots: Vec<Owned>,
    keys: Vec<(usize, usize)>,
    description: Vec<usize>,
}

fn add_owned(tree: &mut Tree, p: usize, offset: usize, policy: Alias) -> Result<(), String> {
    let address = p.checked_add(offset).ok_or("overflow")?;
    let value = ptr(address, 0).ok_or_else(|| format!("field +{offset:#x} unreadable"))?;
    tree.slots.push(Owned { address, owner: p, offset, value, policy });
    Ok(())
}

fn reset_only_behaviour(base: usize, kind: usize) -> bool {
    if kind >= SIZE || !code(base + RESET_LEAF, RESET_LEAF_CODE) {
        return false;
    }
    match ptr(base + kind, 0) {
        Some(d) if d == base + RESET_DTOR => code(d, RESET_DTOR_CODE) && code(base + RESET_THUNK, RESET_THUNK_CODE),
        Some(d) if d == base + RESET_DIRECT_DTOR => code(d, RESET_DIRECT_CODE),
        _ => false,
    }
}

/// Every widget, behaviour and owned field of a row, by the audited classes.
unsafe fn inventory(base: usize, root: usize) -> Result<Tree, String> {
    use Alias::*;
    // SAFETY: forwarded.
    let nodes = unsafe { walk(base, root, 128, 8) }.ok_or("incomplete widget tree")?;
    let mut tree = Tree { nodes: nodes.clone(), identities: HashSet::new(), slots: Vec::new(), keys: Vec::new(), description: Vec::new() };
    for &(node, kind) in &nodes {
        if !tree.identities.insert(node) {
            return Err("widget twice".into());
        }
        tree.description.push(kind);
        for off in [0x78, 0x90, 0xB8, 0xE8, 0xF0, 0xF8, 0x100, 0x140] {
            add_owned(&mut tree, node, off, Reject)?;
        }
        tree.keys.push((node + 0x80, ptr(node, 0x80).ok_or("widget key unreadable")?));
        match kind {
            BUTTON | ICON => {}
            TEXT_WIDGET => {
                for off in [0x168, 0x1B8] {
                    add_owned(&mut tree, node, off, Reject)?;
                }
                for off in [0x190, 0x1B0] {
                    add_owned(&mut tree, node, off, Clear)?;
                }
            }
            0x0631_00A0 => {
                add_owned(&mut tree, node, 0x1C8, ClearArray(0x1C0))?;
                add_owned(&mut tree, node, 0x1D8, ClearArray(0x1D0))?;
            }
            0x061A_0F90 => {
                for off in [0x168, 0x170, 0x178] {
                    add_owned(&mut tree, node, off, Clear)?;
                }
            }
            0x061A_7660 => {
                for off in [0x168, 0x170] {
                    add_owned(&mut tree, node, off, Clear)?;
                }
            }
            _ => return Err(format!("widget class {kind:#x} not audited")),
        }
        type Convert = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
        // SAFETY: checked in `layout_ok`; on the UI thread.
        let convert: Convert = unsafe { std::mem::transmute(base + CONTAINER) };
        // SAFETY: a live widget of an audited class.
        let c = unsafe { convert(node as *mut c_void) } as usize;
        if c != 0 {
            if class(base, c).is_none() {
                return Err("container class unreadable".into());
            }
            for off in [0x160, 0x170, 0x1B0] {
                add_owned(&mut tree, c, off, Reject)?;
            }
        }
        let set = ptr(node, 0x78).ok_or("behaviour set unreadable")?;
        if set == 0 {
            continue;
        }
        if !tree.identities.insert(set) {
            return Err("behaviour set shared in the row".into());
        }
        add_owned(&mut tree, set, 0, Reject)?;
        let array = ptr(set, 0).ok_or("behaviour array unreadable")?;
        let count = half(set, 8).ok_or("behaviour count unreadable")? as usize;
        if count > 64 {
            return Err("behaviour count out of bounds".into());
        }
        if count == 0 {
            continue;
        }
        if array == 0 || !tree.identities.insert(array) {
            return Err("behaviour array shared or missing".into());
        }
        for i in 0..count {
            let b = ptr(array, i * 8).ok_or("behaviour unreadable")?;
            if b == 0 {
                continue;
            }
            if !tree.identities.insert(b) {
                return Err("behaviour shared in the row".into());
            }
            let k = class(base, b).ok_or("behaviour class unreadable")?;
            tree.description.push(k);
            match k {
                FOCUSABLE => {}
                k if reset_only_behaviour(base, k) => {}
                0x061B_ED90 => {
                    add_owned(&mut tree, b, 0x80, Clear)?;
                    for off in [0x60, 0x68, 0x70] {
                        add_owned(&mut tree, b, off, Reject)?;
                    }
                }
                0x061B_D1E0 => {
                    for off in [0x80, 0x1C0] {
                        add_owned(&mut tree, b, off, Clear)?;
                    }
                    add_owned(&mut tree, b, 0xB8, Reject)?;
                }
                0x061B_0380 => add_owned(&mut tree, b, 0x50, Clear)?,
                0x061A_9EF0 => add_owned(&mut tree, b, 0x70, Reject)?,
                0x061B_3B00 => add_owned(&mut tree, b, 0x150, Clear)?,
                _ => return Err(format!("behaviour class {k:#x} not audited")),
            }
        }
    }
    Ok(tree)
}

fn replace_word(at: usize, old: usize, new: usize) -> bool {
    replace(at, &(old as u64).to_le_bytes(), &(new as u64).to_le_bytes())
}

fn replace_u32(at: usize, old: u32, new: u32) -> bool {
    replace(at, &old.to_le_bytes(), &new.to_le_bytes())
}

fn replace(at: usize, old: &[u8], new: &[u8]) -> bool {
    let mut now = [0u8; 8];
    let now = &mut now[..old.len()];
    let mut got = 0usize;
    // SAFETY: reads and writes of our own process (heap objects of the title's
    // widgets); a bad address only fails.
    unsafe {
        if ReadProcessMemory(GetCurrentProcess(), at as *const c_void, now.as_mut_ptr().cast(), old.len(), &mut got) == 0
            || now != old
        {
            return false;
        }
        let mut written = 0usize;
        WriteProcessMemory(GetCurrentProcess(), at as *const c_void, new.as_ptr().cast(), new.len(), &mut written) != 0
            && written == new.len()
    }
}

/// Clears in the copy what it shares with the stock row; refuses a copy that
/// shares anything not known to be safe to clear.
fn separate(base: usize, stock: &Tree, copy: &Tree) -> Result<usize, String> {
    use Alias::*;
    if stock.description != copy.description || stock.nodes.len() != copy.nodes.len() {
        return Err("copy differs from the stock row".into());
    }
    if !stock.identities.is_disjoint(&copy.identities) {
        return Err("copy shares an object with the stock row".into());
    }
    let mut owned = stock.identities.clone();
    owned.extend(stock.slots.iter().filter_map(|f| (f.value != 0).then_some(f.value)));
    let mut edits: Vec<(usize, usize)> = Vec::new();
    for f in &copy.slots {
        if f.value == 0 || !owned.contains(&f.value) {
            continue;
        }
        match f.policy {
            Reject => {
                let owner = ptr(f.owner, 0).filter(|&p| in_image(base, p)).map(|p| p - base);
                return Err(format!("copy shares a protected field +{:#x} (class {owner:x?})", f.offset));
            }
            Clear => edits.push((f.address, f.value)),
            ClearArray(count_at) => {
                let object = f.address.checked_sub(count_at + 8).ok_or("bad array field")?;
                let count_addr = object.checked_add(count_at).ok_or("bad count field")?;
                edits.push((count_addr, ptr(count_addr, 0).ok_or("array count unreadable")?));
                edits.push((f.address, f.value));
            }
        }
    }
    let stock_keys: HashSet<usize> = stock.keys.iter().map(|k| k.1).filter(|&v| v != 0).collect();
    edits.extend(copy.keys.iter().filter(|&&(_, k)| k != 0 && stock_keys.contains(&k)).copied());
    edits.sort_unstable_by_key(|e| e.0);
    edits.dedup_by_key(|e| e.0);
    if edits.iter().any(|&(at, old)| ptr(at, 0) != Some(old)) {
        return Err("copy changed before it was separated".into());
    }
    if !edits.iter().all(|&(at, old)| replace_word(at, old, 0)) {
        return Err("a separating write failed".into());
    }
    Ok(edits.len())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InsertAt {
    BeforeTemplate,
    AfterLastRow,
}

fn insertion_slot(stock_index: usize, rows: &[Row], place: InsertAt) -> usize {
    match place {
        InsertAt::BeforeTemplate => stock_index,
        InsertAt::AfterLastRow => rows.iter().map(|r| r.index + 1).max().unwrap_or(stock_index),
    }
}

/// Adds one copy of the `stock_label` row, labelled `label`, at `place`.
unsafe fn add_entry_at(base: usize, scene: &Scene, label: u32, stock_label: u32, stock_id: Option<u32>, place: InsertAt) -> Result<(), String> {
    if !helpers_ok(base) {
        return Err("helper code changed".into());
    }
    let stock = scene.rows.iter().find(|r| r.label == stock_label).ok_or("no stock row")?;
    if !row_is_live(base, scene, stock) || stock_id.is_some_and(|want| word(stock.node, 0x134) != Some(want)) {
        return Err("stock row not as b99f876b has it".into());
    }
    // SAFETY: forwarded (UI thread).
    let before = unsafe { kids(base, scene.panel) }.ok_or("sidebar unreadable")?;
    if before.is_empty() || before.len() > 64 || word(scene.panel, 0x16C) != Some(before.len() as u32) {
        return Err("sidebar count out of bounds".into());
    }
    if scene.rows.iter().any(|r| before.get(r.index) != Some(&r.node) || !row_is_live(base, scene, r)) {
        return Err("sidebar does not match its rows".into());
    }
    // SAFETY: forwarded.
    let stock_tree = unsafe { inventory(base, stock.node) }?;
    let registry = ptr(base + CLONE_REGISTRY, 0).ok_or("clone registry unreadable")?;
    if registry == 0 || ptr(registry, 0).is_none() {
        return Err("clone registry not ready".into());
    }
    type Descriptor = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
    type CloneFn = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void, *mut c_void) -> u8;
    type Init = unsafe extern "system" fn(*mut c_void);
    type Assign = unsafe extern "system" fn(*mut c_void, *mut c_void, u32);
    type Insert = unsafe extern "system" fn(*mut c_void, *mut c_void, i32) -> u8;
    type Refresh = unsafe extern "system" fn(*mut c_void) -> u8;
    type SetFocus = unsafe extern "system" fn(*mut c_void, u8) -> u8;
    // SAFETY: every one checked in `helpers_ok`; called on the UI thread with
    // the arguments the title passes them.
    unsafe {
        let descriptor: Descriptor = std::mem::transmute(base + DESCRIPTOR);
        let clone_fn: CloneFn = std::mem::transmute(base + CLONE);
        let init: Init = std::mem::transmute(base + INIT);
        let desc = descriptor(stock.node as *mut c_void);
        if desc.is_null() {
            return Err("no clone descriptor".into());
        }
        let mut clone = std::ptr::null_mut();
        let made = clone_fn(stock.node as *mut c_void, desc, &mut clone, registry as *mut c_void);
        let c = clone as usize;
        // A failed copy is left alone (not destroyed): its ownership is not known.
        if made == 0 || c == 0 || stock_tree.identities.contains(&c) {
            return Err("clone failed".into());
        }
        if class(base, c) != Some(BUTTON) {
            return Err("copy of another class".into());
        }
        let pre = walk(base, c, 128, 8).ok_or("copy unreadable")?;
        if pre.iter().any(|&(p, _)| stock_tree.identities.contains(&p)) {
            return Err("copy shares a widget before init".into());
        }
        // The Achievements entry shows a trophy, not the gear ([`trophy`]).
        if label == ACH_LABEL {
            trophy::retarget(base, &pre, &stock_tree.identities);
        }
        init(clone);
        let copy_tree = inventory(base, c)?;
        let separated = separate(base, &stock_tree, &copy_tree)?;
        let rebuilt = inventory(base, c)?;
        let mut stock_owned = stock_tree.identities.clone();
        stock_owned.extend(stock_tree.slots.iter().filter_map(|f| (f.value != 0).then_some(f.value)));
        if !stock_tree.identities.is_disjoint(&rebuilt.identities)
            || rebuilt.slots.iter().any(|f| f.value != 0 && stock_owned.contains(&f.value))
        {
            return Err("copy still shares with the stock row".into());
        }
        let texts: Vec<usize> = copy_tree
            .nodes
            .iter()
            .filter_map(|&(p, k)| (k == TEXT_WIDGET && word(p, 0x198) == Some(stock_label)).then_some(p))
            .collect();
        let [text] = texts[..] else {
            return Err("copy's label not found once".into());
        };
        if ptr(text, 0x190) != Some(0) {
            return Err("copy has its own text buffer".into());
        }
        if !replace_u32(text + 0x198, stock_label, label) {
            return Err("label write failed".into());
        }
        let assign: Assign = std::mem::transmute(base + ASSIGN_ID);
        let insert: Insert = std::mem::transmute(base + INSERT);
        let refresh: Refresh = std::mem::transmute(base + REFRESH);
        let set_focus: SetFocus = std::mem::transmute(base + SET_FOCUS);
        if class(base, scene.panel) != Some(scene.panel_kind) || word(scene.panel, 0x134) != Some(scene.panel_id) {
            return Err("sidebar changed".into());
        }
        let after = kids(base, scene.panel).ok_or("sidebar unreadable")?;
        let count = word(scene.panel, 0x16C).ok_or("sidebar count unreadable")?;
        if before != after || count as usize != after.len() || after.contains(&c) || scene.rows.iter().any(|r| !row_is_live(base, scene, r)) {
            return Err("sidebar changed before the insert".into());
        }
        let slot = insertion_slot(stock.index, &scene.rows, place);
        assign(scene.panel as *mut c_void, clone, count);
        let id = word(c, 0x134).ok_or("copy id unreadable")?;
        if id == 0 || scene.rows.iter().any(|r| word(r.node, 0x134) == Some(id)) {
            return Err("copy id not unique".into());
        }
        if insert(scene.panel as *mut c_void, clone, slot as i32) == 0 {
            return Err("insert failed".into());
        }
        let mut expected = before.clone();
        expected.insert(slot, c);
        if kids(base, scene.panel).as_ref() != Some(&expected) || word(scene.panel, 0x16C) != Some(count + 1) {
            return Err("insert left another order".into());
        }
        let _ = refresh(text as *mut c_void);
        for &(p, k) in &copy_tree.nodes {
            for f in own_focus(base, p, k) {
                if sample_flag(base, &f).is_some_and(|v| v[0] != 0) {
                    let _ = set_focus(f.behaviour as *mut c_void, 0);
                }
            }
        }
        tracing::info!(label = format_args!("{label:#010x}"), slot, separated, "pause menu entries: entry added");
    }
    Ok(())
}

// --- Confirm -------------------------------------------------------------------

/// The id of the selected row in `scene`, from the focus group's path.
fn selected_id(base: usize, scene: &Scene) -> Option<u32> {
    if ptr(scene.group, 0) != Some(base + GROUP) {
        return None;
    }
    let path = ptr(scene.group, 0x78)?;
    let len = ptr(scene.group, 0x80)?;
    if scene.page_id == LANDING {
        if len != 11 || PATH_PREFIX.iter().enumerate().any(|(i, v)| word(path, i * 4) != Some(*v)) {
            return None;
        }
        let id = word(path, 40)?;
        return (ptr(scene.group, 0x78) == Some(path) && ptr(scene.group, 0x80) == Some(11)).then_some(id);
    }
    if !(2..=24).contains(&len) {
        return None;
    }
    let id = word(path, (len - 1) * 4)?;
    let has_panel = (0..len - 1).any(|i| word(path, i * 4) == Some(scene.panel_id));
    let matches_row = scene.rows.iter().any(|r| word(r.node, 0x134) == Some(id));
    if !has_panel && !matches_row {
        return None;
    }
    (ptr(scene.group, 0x78) == Some(path) && ptr(scene.group, 0x80) == Some(len)).then_some(id)
}

/// The one row whose focus flag is up (`None` for none, more than one, or an unreadable flag).
fn focused_row(base: usize, scene: &Scene) -> Option<usize> {
    let mut selected = None;
    for r in &scene.rows {
        if !row_is_live(base, scene, r) || r.focus.is_empty() {
            return None;
        }
        let mut up = false;
        for f in &r.focus {
            up |= sample_flag(base, f)?[0] != 0;
        }
        if up {
            if selected.is_some() {
                return None;
            }
            selected = Some(r.index);
        }
    }
    selected
}

fn page_id_offset(page_id: u32) -> usize {
    if page_id == LANDING { 0x188 } else { 0x18 }
}

/// Whether the landing or sub-page's list still holds its focus group.
fn group_still_owned(base: usize, scene: &Scene) -> bool {
    if ptr(scene.panel, 0) != Some(base + scene.panel_kind) || word(scene.panel, 0x134) != Some(scene.panel_id) || ptr(scene.group, 0) != Some(base + GROUP) {
        return false;
    }
    if scene.page_id != LANDING {
        return ptr(scene.group, 0x78).is_some() && ptr(scene.group, 0x80).is_some_and(|len| (2..=24).contains(&len));
    }
    let Some(set) = ptr(scene.panel, 0x78) else { return false };
    let Some(array) = ptr(set, 0) else { return false };
    let Some(n) = half(set, 8) else { return false };
    if n == 0 || n > 64 {
        return false;
    }
    let mut unique = 0;
    for i in 0..n as usize {
        let Some(p) = ptr(array, i * 8) else { return false };
        if p == scene.group {
            unique += 1;
        }
    }
    unique == 1 && ptr(scene.panel, 0x78) == Some(set) && ptr(set, 0) == Some(array)
}

fn check_scene_entry(base: usize, scene: &Scene, expected_page: u32, allowed: &[Entry]) -> Result<Entry, &'static str> {
    if word(scene.host, page_id_offset(expected_page)) != Some(expected_page) {
        return Err("wrong page");
    }
    if !group_still_owned(base, scene) {
        return Err("page gone");
    }
    let id = selected_id(base, scene).ok_or("selection unreadable")?;
    let row = scene.rows.iter().find(|r| word(r.node, 0x134) == Some(id)).ok_or("selected row not found")?;
    let entry = allowed.iter().copied().find(|e| e.label() == row.label).ok_or("not our row")?;
    if scene.rows.iter().filter(|r| word(r.node, 0x134) == Some(id)).count() != 1 {
        return Err("row id not unique");
    }
    if !row_is_live(base, scene, row) {
        return Err("row not live");
    }
    if focused_row(base, scene) != Some(row.index) {
        return Err("focus differs");
    }
    if selected_id(base, scene) != Some(id) {
        return Err("selection moved");
    }
    Ok(entry)
}

/// Which of our entries is selected on the landing or Pause > Game page up now, or why none is.
fn selected_entry() -> Result<Entry, &'static str> {
    if !ENABLED.load(O) {
        return Err("entries off");
    }
    let base = BASE.load(O);
    if GAME_ACTIVE.load(O) != 0
        && let Ok(guard) = GAME_SCENE.try_lock()
        && let Some(game) = guard.as_ref()
        && let Ok(entry) = check_scene_entry(base, game, game.page_id, &[Entry::ImportSaves])
    {
        return Ok(entry);
    }
    let scene = SCENE.try_lock().map_err(|_| "page busy")?.as_ref().ok_or("no page read")?.clone();
    check_scene_entry(base, &scene, LANDING, &[Entry::Achievements, Entry::AndCityMenu, Entry::LeonidaMap, Entry::Homestead])
}

/// The entry that is chosen, for a press that confirms.
fn confirm() -> Option<Entry> {
    static SAID: AtomicUsize = AtomicUsize::new(0);
    match selected_entry() {
        Ok(entry) => {
            tracing::info!("pause menu entries: {entry:?} is confirmed");
            Some(entry)
        }
        Err(why) => {
            // (The first presses of a run, wherever they are, say why they were not ours.)
            if SAID.fetch_add(1, O) < 24 {
                tracing::info!("pause menu entries: a press is the game's: {why}");
            }
            None
        }
    }
}

/// How our overlay opens from Pause: wait for the confirm press to be let go while keeping Pause open underneath; when F1/Map closes later, Pause returns right where the player left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Resume {
    LetGo,
}

impl Resume {
    /// What the frame gets, and what comes after; none opens the overlay over Pause immediately.
    fn step(self, held: bool, _now: Instant) -> (Look, Option<Resume>) {
        match self {
            Resume::LetGo if held => (Look::Ours, Some(self)),
            Resume::LetGo => (Look::Ours, None),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PauseTarget {
    Menu,
    Map,
    Homestead,
    ImportSaves,
}

struct First {
    confirmed: bool,
    resume: Option<Resume>,
    target: PauseTarget,
}

impl First {
    /// Whether a press that confirms begins with this frame. Every frame counts, the ones without a press too: else a run would have one press only.
    fn is_new(&mut self, confirms: bool) -> bool {
        !std::mem::replace(&mut self.confirmed, confirms) && confirms
    }
}

/// A frame's input before the game has it ([`darner_input::Host::first_look`]): a press that confirms one of our entries is ours.
pub(crate) fn first_look(confirms: bool, held: bool) -> Look {
    static FIRST: Mutex<First> = Mutex::new(First { confirmed: false, resume: None, target: PauseTarget::Menu });
    let mut first = FIRST.lock().unwrap_or_else(PoisonError::into_inner);
    let new = first.is_new(confirms);
    if let Some(step) = first.resume {
        let (look, next) = step.step(held, Instant::now());
        first.resume = next;
        if next.is_none() {
            match std::mem::replace(&mut first.target, PauseTarget::Menu) {
                PauseTarget::Map => crate::map::page::open_from_pause(),
                PauseTarget::Homestead => crate::mods::trigger_homestead_from_pause(),
                PauseTarget::ImportSaves => crate::panels::open_save_import(),
                PauseTarget::Menu => crate::panels::open_menu(),
            }
        }
        return look;
    }
    if !new || !ENABLED.load(Ordering::Relaxed) || crate::panels::open() {
        return Look::Games;
    }
    match confirm() {
        Some(Entry::Achievements) => super::page::open(),
        Some(Entry::AndCityMenu) => {
            first.target = PauseTarget::Menu;
            first.resume = Some(Resume::LetGo);
        }
        Some(Entry::LeonidaMap) => {
            first.target = PauseTarget::Map;
            first.resume = Some(Resume::LetGo);
        }
        Some(Entry::Homestead) => {
            first.target = PauseTarget::Homestead;
            first.resume = Some(Resume::LetGo);
        }
        Some(Entry::ImportSaves) => {
            first.target = PauseTarget::ImportSaves;
            first.resume = Some(Resume::LetGo);
        }
        None => return Look::Games,
    }
    Look::Ours
}

fn entries_on(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), Some("0" | "off" | "false"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_press_that_confirms_is_looked_at_once() {
        let mut first = First { confirmed: false, resume: None, target: PauseTarget::Menu };
        let frames = [false, true, true, false, false, true, false, true, true];
        assert_eq!(frames.map(|confirms| first.is_new(confirms)), [false, true, false, false, false, true, false, true, false]);
    }

    #[test]
    fn the_pause_menu_entries_are_on_unless_switched_off() {
        assert!(entries_on(None));
        assert!(entries_on(Some("1")));
        assert!(!entries_on(Some(" 0 ")));
        assert!(!entries_on(Some("off")));
    }

    #[test]
    fn the_code_ranges_say_what_the_system_says() {
        let at = the_code_ranges_say_what_the_system_says as fn() as usize;
        let near = at & !0xFFFF;
        let ranges = executable_ranges(near, near + 0x20000);
        assert!(runs(at) && ranges.iter().any(|r| r.contains(&at)));
        assert!(ranges.windows(2).all(|w| w[0].end < w[1].start));
        // none of a page of data
        let data = [0u8; 16];
        let page = data.as_ptr() as usize & !0xFFF;
        assert!(!runs(page) && executable_ranges(page, page + 0x1000).is_empty());
    }

    #[test]
    fn the_menu_waits_for_release_and_keeps_pause_open() {
        let t = Instant::now();
        assert_eq!(Resume::LetGo.step(true, t), (Look::Ours, Some(Resume::LetGo)));
        assert_eq!(Resume::LetGo.step(false, t), (Look::Ours, None));
    }

    #[test]
    fn detects_pause_game_list_above_exit_across_locales() {
        let pt_br = vec![
            (1, "Salvar jogo".to_owned()),
            (2, "Recarregar jogo".to_owned()),
            (3, "Iniciar novo jogo".to_owned()),
            (4, "Sair".to_owned()),
        ];
        assert_eq!(detect_game_exit_row(&pt_br), Some(3));

        let en_us = vec![
            (1, "Save Game".to_owned()),
            (2, "Reload Game".to_owned()),
            (3, "Start New Game".to_owned()),
            (4, "Exit Game".to_owned()),
        ];
        assert_eq!(detect_game_exit_row(&en_us), Some(3));

        let online_quit = vec![
            (1, "Join Friends".to_owned()),
            (2, "Leave GTA Online".to_owned()),
        ];
        assert_eq!(detect_game_exit_row(&online_quit), None);

        let landing = vec![
            (SETTINGS_LABEL, "Settings".to_owned()),
            (4, "Exit Game".to_owned()),
        ];
        assert_eq!(detect_game_exit_row(&landing), None);
    }

    #[test]
    fn subpage_id_offset_and_state_machine_prologue_match_fwui_layout() {
        assert_eq!(page_id_offset(LANDING), 0x188);
        assert_eq!(page_id_offset(0x1234_5678), 0x18);
        let prefix = STATE_MACHINE_DISPLACED
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(STATE_MACHINE_CODE.starts_with(&prefix));
        assert!(STATE_MACHINE_DISPLACED.len() >= 5);
    }

    #[test]
    fn landing_insert_slot_preserves_all_stock_rows_in_place() {
        let row = |index, label| Row { index, label, node: index + 1, text: 0, focus: Vec::new() };
        let rows = vec![row(0, 0x10), row(2, SETTINGS_LABEL), row(3, 0x20)];
        assert_eq!(insertion_slot(2, &rows, InsertAt::BeforeTemplate), 2);
        assert_eq!(insertion_slot(2, &rows, InsertAt::AfterLastRow), 4);
        assert_eq!(insertion_slot(0, &[], InsertAt::AfterLastRow), 0);
    }

    #[test]
    fn classifies_landing_rows_and_builds_requested_order_without_store() {
        let items = vec![
            (0usize, 0x1001, 0xAA01, Some("Mapa")),
            (1, 0x1002, 0xAA02, Some("Jogo")),
            (2, 0x1003, 0xAA03, Some("Loja")),
            (3, 0x1004, 0xAA04, Some("Ajuda")),
            (4, 0x1005, 0xAA05, Some("Estúdio de fotos")),
            (5, SETTINGS_LABEL, 0xAA06, Some("Configurações")),
            (6, MENU_LABEL, 0xAA07, Some("Menu AndCity")),
            (7, MAP_LABEL, 0xAA08, Some("Mapa de Leonida")),
            (8, HOMESTEAD_LABEL, 0xAA09, Some("Homestead")),
            (9, ACH_LABEL, 0xAA0A, Some("Conquistas")),
        ];
        assert_eq!(classify_landing_role(0x1003, &["Loja"]), LandingRole::Store);
        assert_eq!(classify_landing_role(0x1005, &["Estúdio de fotos"]), LandingRole::PhotoStudio);
        assert_eq!(classify_landing_role(0x1005, &["Photo Mode"]), LandingRole::PhotoStudio);
        assert_eq!(classify_landing_role(0x1001, &["Map"]), LandingRole::Map);
        assert_eq!(classify_landing_role(0x1002, &["Game"]), LandingRole::Game);
        assert_eq!(classify_landing_role(0x1004, &["Help"]), LandingRole::Help);

        let without_store: Vec<(usize, LandingRole)> = items
            .iter()
            .filter_map(|&(idx, key, node, lbl)| {
                let role = classify_landing_role(key, &[lbl.unwrap_or("")]);
                (role != LandingRole::Store).then_some((node, role))
            })
            .collect();
        let ordered = ordered_landing_nodes(&without_store);
        assert_eq!(
            ordered,
            vec![
                0xAA01, // Mapa
                0xAA08, // Mapa de Leonida
                0xAA02, // Jogo
                0xAA05, // Estúdio de fotos
                0xAA09, // Homestead
                0xAA0A, // Conquistas
                0xAA06, // Configurações
                0xAA07, // Menu AndCity
                0xAA04, // Ajuda
            ]
        );

        assert_eq!(classify_landing_role(0x1005, &["Estúdio\u{00a0}de\u{00a0}fotos"]), LandingRole::PhotoStudio);
        assert_eq!(classify_landing_role(0x1001, &["~w~Mapa"]), LandingRole::Map);

        // Non-button widgets (e.g., spacer/divider at indices 0 and 5) stay pinned at their slots.
        let children_with_spacers = vec![0x9990, 0xAA01, 0xAA02, 0xAA04, 0xAA05, 0x9991, 0xAA06, 0xAA08, 0xAA07, 0xAA09, 0xAA0A];
        let button_slots = vec![1, 2, 3, 4, 6, 7, 8, 9, 10];
        let desired = apply_button_slots(&children_with_spacers, &button_slots, &ordered).expect("slot permutation");
        assert_eq!(
            desired,
            vec![0x9990, 0xAA01, 0xAA08, 0xAA02, 0xAA05, 0x9991, 0xAA09, 0xAA0A, 0xAA06, 0xAA07, 0xAA04]
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LandingRole {
    Map,
    LeonidaMap,
    Game,
    PhotoStudio,
    Homestead,
    Achievements,
    Settings,
    AndCityMenu,
    Help,
    Store,
    Other,
}

impl LandingRole {
    fn rank(self) -> u8 {
        match self {
            LandingRole::Map => 0,
            LandingRole::LeonidaMap => 1,
            LandingRole::Game => 2,
            LandingRole::PhotoStudio => 3,
            LandingRole::Homestead => 4,
            LandingRole::Achievements => 5,
            LandingRole::Settings => 6,
            LandingRole::AndCityMenu => 7,
            LandingRole::Help => 8,
            LandingRole::Other => 9,
            LandingRole::Store => 10,
        }
    }
}

fn organize_helpers_ok(base: usize) -> bool {
    code(base + REMOVE_CHILD, REMOVE_CHILD_CODE)
        && code(base + MARK_DIRTY, MARK_DIRTY_CODE)
        && code(base + INVALIDATE_ARR, INVALIDATE_ARR_CODE)
        && code(base + LAYOUT_UPD, LAYOUT_UPD_CODE)
}

fn normalize_landing_text(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        if ch == '~' {
            in_tag = !in_tag;
            continue;
        }
        if !in_tag {
            cleaned.push(if ch.is_whitespace() { ' ' } else { ch });
        }
    }
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn classify_landing_role(label_key: u32, resolved_texts: &[&str]) -> LandingRole {
    if label_key == MAP_LABEL {
        return LandingRole::LeonidaMap;
    }
    if label_key == HOMESTEAD_LABEL {
        return LandingRole::Homestead;
    }
    if label_key == ACH_LABEL {
        return LandingRole::Achievements;
    }
    if label_key == SETTINGS_LABEL {
        return LandingRole::Settings;
    }
    if label_key == MENU_LABEL {
        return LandingRole::AndCityMenu;
    }
    for raw in resolved_texts {
        let t = normalize_landing_text(raw);
        if t.is_empty() {
            continue;
        }
        if matches!(
            t.as_str(),
            "loja" | "store" | "tienda" | "boutique" | "magasin" | "geschäft" | "negozio" | "sklep" | "магазин" | "mağaza" | "商店"
        ) || t.contains("rockstar store")
            || t.contains("loja rockstar")
        {
            return LandingRole::Store;
        }
        if matches!(
            t.as_str(),
            "mapa" | "map" | "carte" | "karte" | "mappa" | "карта" | "harita" | "地圖" | "地图"
        ) {
            return LandingRole::Map;
        }
        if matches!(
            t.as_str(),
            "jogo" | "game" | "juego" | "jeu" | "spiel" | "gioco" | "gra" | "игра" | "oyun" | "遊戲" | "游戏"
        ) {
            return LandingRole::Game;
        }
        if matches!(
            t.as_str(),
            "ajuda" | "help" | "ayuda" | "aide" | "hilfe" | "aiuto" | "pomoc" | "помощь" | "yardım" | "幫助" | "帮助"
        ) {
            return LandingRole::Help;
        }
        if contains_any_term(
            &t,
            &[
                "estúdio de fotos",
                "estudio de fotos",
                "estúdio",
                "estudio",
                "photo studio",
                "photo mode",
                "modo foto",
                "estudio fotográfico",
                "estudio fotografico",
                "estúdio fotográfico",
                "studio photo",
                "fotostudio",
                "galerie",
                "galeria",
                "gallery",
                "snapmatic",
                "fotos",
                "photos",
                "tryb foto",
                "фото",
                "fotoğraf",
                "相片",
                "照片",
                "摄影",
                "攝影",
            ],
        ) {
            return LandingRole::PhotoStudio;
        }
    }
    LandingRole::Other
}

fn ordered_landing_nodes(entries: &[(usize, LandingRole)]) -> Vec<usize> {
    let mut keyed: Vec<((u8, usize), usize)> = entries
        .iter()
        .enumerate()
        .map(|(idx, &(node, role))| ((role.rank(), idx), node))
        .collect();
    keyed.sort_unstable_by_key(|&(key, _)| key);
    keyed.into_iter().map(|(_, node)| node).collect()
}

fn apply_button_slots(current: &[usize], button_slots: &[usize], ordered_buttons: &[usize]) -> Result<Vec<usize>, String> {
    if button_slots.len() != ordered_buttons.len() {
        return Err("button slot mismatch".into());
    }
    let mut desired = current.to_vec();
    for (&slot, &node) in button_slots.iter().zip(ordered_buttons.iter()) {
        let Some(dst) = desired.get_mut(slot) else {
            return Err("button slot out of range".into());
        };
        *dst = node;
    }
    if !desired.iter().all(|n| current.contains(n)) || !current.iter().all(|n| desired.contains(n)) {
        return Err("reordered nodes are not a permutation".into());
    }
    Ok(desired)
}

fn read_cstr(ptr_addr: usize) -> Option<String> {
    if ptr_addr < 0x10000 {
        return None;
    }
    let mut buf = [0u8; 128];
    let mut n = 0usize;
    while n < buf.len() {
        let [b] = read::<1>(ptr_addr + n)?;
        if b == 0 {
            break;
        }
        buf[n] = b;
        n += 1;
    }
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n]).into_owned())
}

unsafe fn row_landing_role(base: usize, row: &Row) -> LandingRole {
    if let Some(role) = match row.label {
        MAP_LABEL => Some(LandingRole::LeonidaMap),
        HOMESTEAD_LABEL => Some(LandingRole::Homestead),
        ACH_LABEL => Some(LandingRole::Achievements),
        SETTINGS_LABEL => Some(LandingRole::Settings),
        MENU_LABEL => Some(LandingRole::AndCityMenu),
        _ => None,
    } {
        return role;
    }
    let mut texts: Vec<String> = Vec::new();
    if let Some(sub) = unsafe { walk(base, row.node, 128, 8) } {
        for (p, kind) in sub {
            if kind == TEXT_WIDGET {
                if let Some(inline_ptr) = ptr(p, 0x190).filter(|&a| a >= 0x10000)
                    && let Some(s) = read_cstr(inline_ptr)
                {
                    texts.push(s);
                }
                if let Some(key) = word(p, 0x198)
                    && key != 0
                    && let Some(s) = unsafe { resolve_label_text(key) }
                {
                    texts.push(s);
                }
            }
        }
    } else if row.label != 0
        && let Some(s) = unsafe { resolve_label_text(row.label) }
    {
        texts.push(s);
    }
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    classify_landing_role(row.label, &refs)
}

unsafe fn organize_landing_sidebar(base: usize, host: usize, scene: &mut Scene) -> Result<(bool, bool), String> {
    let mut hid_store = false;
    let store_nodes: Vec<usize> = scene
        .rows
        .iter()
        .filter(|r| unsafe { row_landing_role(base, r) } == LandingRole::Store && row_is_live(base, scene, r))
        .map(|r| r.node)
        .collect();

    if !store_nodes.is_empty() && word(scene.panel, 0x17C) == Some(0) {
        type RemoveChild = unsafe extern "system" fn(*mut c_void, *mut c_void);
        let remove_child: RemoveChild = unsafe { std::mem::transmute(base + REMOVE_CHILD) };
        for store_node in store_nodes {
            let before = unsafe { kids(base, scene.panel) }.ok_or("sidebar unreadable before store hide")?;
            if !before.contains(&store_node) {
                continue;
            }
            unsafe { remove_child(scene.panel as *mut c_void, store_node as *mut c_void) };
            let after = unsafe { kids(base, scene.panel) }.ok_or("sidebar unreadable after store hide")?;
            if after.len() + 1 != before.len() || after.contains(&store_node) {
                return Err("store row hide left unexpected children".into());
            }
            hid_store = true;
        }
        if hid_store {
            *scene = unsafe { scan(base, host) }.map_err(String::from)?;
        }
    }

    let button_slots: Vec<usize> = scene.rows.iter().map(|r| r.index).collect();
    let entries: Vec<(usize, LandingRole)> = scene
        .rows
        .iter()
        .map(|r| (r.node, unsafe { row_landing_role(base, r) }))
        .collect();
    let ordered_buttons = ordered_landing_nodes(&entries);
    let current = unsafe { kids(base, scene.panel) }.ok_or("sidebar unreadable before reorder")?;
    let desired = apply_button_slots(&current, &button_slots, &ordered_buttons)?;
    if current == desired {
        return Ok((hid_store, false));
    }
    let Some(array) = ptr(scene.panel, 0x170).filter(|&a| a != 0) else {
        return Err("sidebar array pointer unreadable".into());
    };
    if word(scene.panel, 0x16C) != Some(current.len() as u32) {
        return Err("sidebar count changed".into());
    }
    for (i, (&old_ptr, &new_ptr)) in current.iter().zip(desired.iter()).enumerate() {
        if old_ptr != new_ptr && !replace_word(array + i * 8, old_ptr, new_ptr) {
            // Roll back any already-swapped slots so `panel` stays valid if a write failed.
            for (j, (&orig, &cur)) in current[..i].iter().zip(desired[..i].iter()).enumerate() {
                if orig != cur {
                    let _ = replace_word(array + j * 8, cur, orig);
                }
            }
            return Err("sidebar slot write failed".into());
        }
    }
    if unsafe { kids(base, scene.panel) }.as_ref() != Some(&desired) {
        return Err("sidebar reorder verification failed".into());
    }
    type MarkDirty = unsafe extern "system" fn(*mut c_void);
    type InvalidateArr = unsafe extern "system" fn(*mut c_void);
    type LayoutUpd = unsafe extern "system" fn(*mut c_void);
    let mark_dirty: MarkDirty = unsafe { std::mem::transmute(base + MARK_DIRTY) };
    let invalidate_arr: InvalidateArr = unsafe { std::mem::transmute(base + INVALIDATE_ARR) };
    let layout_upd: LayoutUpd = unsafe { std::mem::transmute(base + LAYOUT_UPD) };
    unsafe {
        if let Some(parent) = ptr(scene.panel, 0x70).filter(|&p| p != 0) {
            mark_dirty(parent as *mut c_void);
        }
        mark_dirty(scene.panel as *mut c_void);
        invalidate_arr(scene.panel as *mut c_void);
        layout_upd(scene.panel as *mut c_void);
    }
    *scene = unsafe { scan(base, host) }.map_err(String::from)?;
    Ok((hid_store, true))
}
