//! Fullscreen Leonida Map Atlas state machine (`Pause > Mapa de Leonida` and `F1 > Mapa > Tela cheia`).
//!
//! Coordinates pause-menu vs. F1 return modes, floating sidebar toggle, live search input,
//! keyboard/gamepad pan & zoom, pointer drag/wheel/click hit-testing, and clean close guard so the
//! closing press never leaks back into the pause menu underneath.

use std::sync::atomic::{AtomicBool, Ordering::{AcqRel, Relaxed, Release}};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use darner_core::i18n;

use crate::panels::awards::Prompts;

use super::{
    MapCanvasData, Outcome, PoiRowInfo, begin_drag, clear_target, fit_island, focus_poi, fullscreen_summary,
    map_k_for_size, on_canvas_click, on_canvas_drag, on_canvas_wheel, open_url, pan_by_screen_delta, search_query,
    set_search_query, snapshot, step_category, teleport_to_target, toggle_follow_player, toggle_night, web_url, zoom_by,
};

pub(crate) const LIST_ROWS: usize = 9;
const LATE: Duration = Duration::from_millis(190);
const CLOSE_GUARD: Duration = Duration::from_millis(180);

static OPEN: AtomicBool = AtomicBool::new(false);
static RETURN_TO_F1: AtomicBool = AtomicBool::new(false);
static NEEDS_FIT: AtomicBool = AtomicBool::new(false);
static PAGE: Mutex<PageState> = Mutex::new(PageState::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HitAction {
    Close,
    TogglePanel,
    ToggleGps,
    ToggleStyle,
    FitIsland,
    OpenWeb,
    SearchBox,
    ClearSearch,
    CategoryPrev,
    CategoryNext,
    PoiRow(usize),
    Teleport,
    ClearTarget,
    ZoomIn,
    ZoomOut,
    ScrollListArea,
    SidebarBg,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HitBox {
    pub rect: [f32; 4],
    pub action: HitAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MapGo {
    Up,
    Down,
    PageBefore,
    PageAfter,
    CatBefore,
    CatAfter,
    Teleport,
    ToggleGps,
    TogglePanel,
    ToggleStyle,
    FitIsland,
    ZoomIn,
    ZoomOut,
    FocusSearch,
    Back,
}

#[derive(Debug)]
struct PageState {
    panel_open: bool,
    searching: bool,
    scroll: usize,
    pad_ui: bool,
    opened: Option<Instant>,
    closing_until: Option<Instant>,
    drag_start: Option<(u32, u32)>,
    drag_moved: bool,
    hover: Option<HitAction>,
    hit_boxes: Vec<HitBox>,
    last_picture: [u32; 2],
    banner: Option<(String, Instant)>,
    rev: u64,
}

impl PageState {
    const fn new() -> Self {
        Self {
            panel_open: true,
            searching: false,
            scroll: 0,
            pad_ui: false,
            opened: None,
            closing_until: None,
            drag_start: None,
            drag_moved: false,
            hover: None,
            hit_boxes: Vec::new(),
            last_picture: [1920, 1080],
            banner: None,
            rev: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MapPageView {
    pub snap: MapCanvasData,
    pub panel_open: bool,
    pub searching: bool,
    pub scroll: usize,
    pub cat_label: String,
    pub total_filtered: usize,
    pub rows: Vec<PoiRowInfo>,
    pub target_title: Option<String>,
    pub target_sub: Option<String>,
    pub clearable: bool,
    pub hover: Option<HitAction>,
    pub prompts: Prompts,
    pub banner: Option<String>,
    pub rev: u64,
}

fn page() -> MutexGuard<'static, PageState> {
    PAGE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn notify_panels() {
    crate::panels::page_changed();
}

pub(crate) fn is_open() -> bool {
    OPEN.load(Relaxed)
}

pub(crate) fn is_typing() -> bool {
    is_open() && page().searching
}

/// Returns `true` right after Pause-mode map close so Esc/B release never leaks into the pause menu.
pub(crate) fn is_closing_guard(now: Instant) -> bool {
    if is_open() {
        return false;
    }
    let mut p = page();
    match p.closing_until {
        Some(until) if now < until => true,
        Some(_) => {
            p.closing_until = None;
            false
        }
        None => false,
    }
}

pub(crate) fn release_close_guard() {
    page().closing_until = None;
}

pub(crate) fn open_from_pause() {
    open_inner(false);
}

pub(crate) fn open_from_f1() {
    open_inner(true);
}

fn open_inner(return_to_f1: bool) {
    {
        let mut p = page();
        p.searching = false;
        p.panel_open = true;
        p.scroll = 0;
        p.drag_start = None;
        p.drag_moved = false;
        p.opened = Some(Instant::now());
        p.closing_until = None;
        p.banner = None;
        p.rev = p.rev.wrapping_add(1);
    }
    RETURN_TO_F1.store(return_to_f1, Release);
    NEEDS_FIT.store(true, Release);
    OPEN.store(true, Release);
    crate::system::window::takes_text(false);
    notify_panels();
}

pub(crate) fn close() -> bool {
    OPEN.store(false, Release);
    let return_to_f1 = RETURN_TO_F1.swap(false, AcqRel);
    {
        let mut p = page();
        p.searching = false;
        p.drag_start = None;
        p.drag_moved = false;
        p.hover = None;
        p.closing_until = if return_to_f1 { None } else { Some(Instant::now() + CLOSE_GUARD) };
        p.rev = p.rev.wrapping_add(1);
    }
    crate::system::window::takes_text(false);
    notify_panels();
    return_to_f1
}

pub(crate) fn sidebar_width_px(picture: [u32; 2], panel_open: bool) -> u32 {
    if !panel_open {
        return 0;
    }
    let [w, h] = picture;
    let s = (w as f32 / 1920.0).min(h as f32 / 1080.0);
    (436.0 * s).round().clamp(240.0, (w as f32 * 0.45).max(240.0)) as u32
}

pub(crate) fn prepare_for_paint(picture: [u32; 2]) {
    let panel_open = {
        let mut p = page();
        p.last_picture = picture;
        p.panel_open
    };
    if picture[0] >= 480 && picture[1] >= 270 && NEEDS_FIT.swap(false, AcqRel) {
        let sidebar = sidebar_width_px(picture, panel_open);
        fit_island(picture[0], picture[1], sidebar);
    }
}

pub(crate) fn set_hit_boxes(boxes: Vec<HitBox>) {
    page().hit_boxes = boxes;
}

pub(crate) fn set_pad_ui(pad: bool) {
    let mut p = page();
    if p.pad_ui != pad {
        p.pad_ui = pad;
        p.rev = p.rev.wrapping_add(1);
    }
}

fn current_prompts(pad_ui: bool) -> Prompts {
    match darner_input::last_pad_used() {
        _ if !pad_ui => Prompts::Keys,
        Some(true) => Prompts::PlayStation,
        _ => Prompts::Xbox,
    }
}

fn sync_scroll_to_selection(p: &mut PageState, snap: &MapCanvasData) {
    let Some(sel) = snap.selected_poi else {
        p.scroll = p.scroll.min(snap.filtered.len().saturating_sub(LIST_ROWS));
        return;
    };
    if let Some(pos) = snap.filtered.iter().position(|&idx| idx == sel) {
        if pos < p.scroll {
            p.scroll = pos;
        } else if pos >= p.scroll + LIST_ROWS {
            p.scroll = pos + 1 - LIST_ROWS;
        }
    }
    p.scroll = p.scroll.min(snap.filtered.len().saturating_sub(LIST_ROWS));
}

fn set_banner(p: &mut PageState, msg: String) {
    if !msg.is_empty() {
        p.banner = Some((msg, Instant::now() + Duration::from_secs(4)));
    }
}

fn execute_teleport(p: &mut PageState) {
    match teleport_to_target() {
        Outcome::Note(msg) => {
            crate::panels::brief(&msg);
            set_banner(p, msg);
        }
        _ => {}
    }
}

pub(crate) fn shown() -> Option<MapPageView> {
    if !is_open() {
        return None;
    }
    let snap = snapshot();
    let now = Instant::now();
    let mut p = page();
    if p.banner.as_ref().is_some_and(|&(_, until)| now >= until) {
        p.banner = None;
    }
    p.scroll = p.scroll.min(snap.filtered.len().saturating_sub(LIST_ROWS));
    let (cat_label, total_filtered, rows, target_title, target_sub, clearable) =
        fullscreen_summary(&snap, p.scroll, LIST_ROWS);
    Some(MapPageView {
        snap,
        panel_open: p.panel_open,
        searching: p.searching,
        scroll: p.scroll,
        cat_label,
        total_filtered,
        rows,
        target_title,
        target_sub,
        clearable,
        hover: p.hover,
        prompts: current_prompts(p.pad_ui),
        banner: p.banner.as_ref().map(|(s, _)| s.clone()),
        rev: p.rev,
    })
}

fn step_poi_list(delta: isize, p: &mut PageState) {
    let snap = snapshot();
    let total = snap.filtered.len();
    if total == 0 {
        return;
    }
    let cur_pos = snap
        .selected_poi
        .and_then(|sel| snap.filtered.iter().position(|&idx| idx == sel))
        .unwrap_or(if delta >= 0 { usize::MAX } else { 0 });
    let next_pos = if delta < 0 {
        if cur_pos == usize::MAX { 0 } else { cur_pos.saturating_sub(delta.unsigned_abs()) }
    } else if cur_pos == usize::MAX {
        (delta as usize - 1).min(total - 1)
    } else {
        (cur_pos + delta as usize).min(total - 1)
    };
    let poi_idx = snap.filtered[next_pos];
    let pic = p.last_picture;
    let sidebar = sidebar_width_px(pic, p.panel_open);
    focus_poi(poi_idx, pic[0], pic[1], sidebar);
    let after = snapshot();
    sync_scroll_to_selection(p, &after);
}

pub(crate) fn go(what: MapGo, by_pad: bool) {
    if !is_open() {
        return;
    }
    if what == MapGo::Back {
        let late = page().opened.is_some_and(|at| at.elapsed() < LATE);
        if late {
            return;
        }
        if page().searching {
            page().searching = false;
            crate::system::window::takes_text(false);
            page().rev = page().rev.wrapping_add(1);
            notify_panels();
            return;
        }
        close();
        return;
    }

    let mut p = page();
    p.pad_ui = by_pad;
    let pic = p.last_picture;
    match what {
        MapGo::Up => step_poi_list(-1, &mut p),
        MapGo::Down => step_poi_list(1, &mut p),
        MapGo::PageBefore => step_poi_list(-(LIST_ROWS as isize), &mut p),
        MapGo::PageAfter => step_poi_list(LIST_ROWS as isize, &mut p),
        MapGo::CatBefore => {
            step_category(-1);
            p.scroll = 0;
        }
        MapGo::CatAfter => {
            step_category(1);
            p.scroll = 0;
        }
        MapGo::Teleport => execute_teleport(&mut p),
        MapGo::ToggleGps => {
            let on = toggle_follow_player();
            let key = if on { "map.value.gps_follow" } else { "map.value.gps_free" };
            set_banner(&mut p, i18n::text(key).to_owned());
        }
        MapGo::TogglePanel => {
            p.panel_open = !p.panel_open;
            if !p.panel_open {
                p.searching = false;
                crate::system::window::takes_text(false);
            }
        }
        MapGo::ToggleStyle => {
            let night = toggle_night();
            let key = if night { "map.style.night" } else { "map.style.day" };
            set_banner(&mut p, i18n::text(key).to_owned());
        }
        MapGo::FitIsland => {
            let sidebar = sidebar_width_px(pic, p.panel_open);
            fit_island(pic[0], pic[1], sidebar);
        }
        MapGo::ZoomIn => zoom_by(1.28),
        MapGo::ZoomOut => zoom_by(1.0 / 1.28),
        MapGo::FocusSearch => {
            p.panel_open = true;
            p.searching = true;
            crate::system::window::takes_text(true);
        }
        MapGo::Back => {}
    }
    p.rev = p.rev.wrapping_add(1);
    drop(p);
    notify_panels();
}

pub(crate) fn on_key(vk: u8, again: bool) {
    if !is_open() {
        return;
    }
    const VK_BACK: u8 = 0x08;
    const VK_TAB: u8 = 0x09;
    const VK_RETURN: u8 = 0x0D;
    const VK_ESCAPE: u8 = 0x1B;
    const VK_SPACE: u8 = 0x20;
    const VK_PRIOR: u8 = 0x21;
    const VK_NEXT: u8 = 0x22;
    const VK_LEFT: u8 = 0x25;
    const VK_UP: u8 = 0x26;
    const VK_RIGHT: u8 = 0x27;
    const VK_DOWN: u8 = 0x28;
    const VK_OEM_PLUS: u8 = 0xBB;
    const VK_OEM_MINUS: u8 = 0xBD;
    const VK_ADD: u8 = 0x6B;
    const VK_SUBTRACT: u8 = 0x6D;
    const VK_OEM_2: u8 = 0xBF; // '/'

    if page().searching {
        match vk {
            VK_ESCAPE => {
                let mut p = page();
                p.searching = false;
                p.rev = p.rev.wrapping_add(1);
                crate::system::window::takes_text(false);
                notify_panels();
            }
            VK_RETURN => {
                let mut p = page();
                p.searching = false;
                crate::system::window::takes_text(false);
                let snap = snapshot();
                if let Some(&first) = snap.filtered.first() {
                    let pic = p.last_picture;
                    let sidebar = sidebar_width_px(pic, p.panel_open);
                    focus_poi(first, pic[0], pic[1], sidebar);
                    p.scroll = 0;
                }
                p.rev = p.rev.wrapping_add(1);
                notify_panels();
            }
            VK_BACK => {
                let mut q = search_query();
                if q.pop().is_some() {
                    set_search_query(&q);
                    let mut p = page();
                    p.scroll = 0;
                    p.rev = p.rev.wrapping_add(1);
                    notify_panels();
                }
            }
            _ => {}
        }
        return;
    }

    match vk {
        VK_ESCAPE | VK_BACK if !again => go(MapGo::Back, false),
        VK_RETURN if !again => go(MapGo::Teleport, false),
        VK_SPACE if !again => go(MapGo::ToggleGps, false),
        VK_UP | b'W' => go(MapGo::Up, false),
        VK_DOWN | b'S' => go(MapGo::Down, false),
        VK_PRIOR => go(MapGo::PageBefore, false),
        VK_NEXT => go(MapGo::PageAfter, false),
        VK_LEFT | b'Q' if !again => go(MapGo::CatBefore, false),
        VK_RIGHT | b'E' if !again => go(MapGo::CatAfter, false),
        VK_OEM_PLUS | VK_ADD => go(MapGo::ZoomIn, false),
        VK_OEM_MINUS | VK_SUBTRACT => go(MapGo::ZoomOut, false),
        b'G' if !again => go(MapGo::ToggleGps, false),
        b'N' if !again => go(MapGo::ToggleStyle, false),
        b'R' if !again => go(MapGo::FitIsland, false),
        b'M' | VK_TAB if !again => go(MapGo::TogglePanel, false),
        VK_OEM_2 | b'F' if !again => go(MapGo::FocusSearch, false),
        _ => {}
    }
}

pub(crate) fn on_char(ch: char) {
    if !is_typing() || ch.is_control() {
        return;
    }
    let mut q = search_query();
    if q.chars().count() < 48 {
        q.push(ch);
        set_search_query(&q);
        let mut p = page();
        p.scroll = 0;
        p.rev = p.rev.wrapping_add(1);
        drop(p);
        notify_panels();
    }
}

/// Applies smooth analog right-stick panning and trigger zooming on each panel tick.
pub(crate) fn tick_analog(right_x: f32, right_y: f32, left_trigger: f32, right_trigger: f32) -> bool {
    if !is_open() {
        return false;
    }
    let mut changed = false;
    let h = page().last_picture[1].max(480);
    if right_x.abs() > 0.20 || right_y.abs() > 0.20 {
        let sx = if right_x.abs() > 0.20 { right_x * 16.0 } else { 0.0 };
        let sy = if right_y.abs() > 0.20 { -right_y * 16.0 } else { 0.0 };
        pan_by_screen_delta(sx, sy, h);
        changed = true;
    }
    if right_trigger > 0.25 {
        zoom_by(1.0 + right_trigger * 0.045);
        changed = true;
    }
    if left_trigger > 0.25 {
        zoom_by(1.0 / (1.0 + left_trigger * 0.045));
        changed = true;
    }
    if changed {
        let mut p = page();
        p.pad_ui = true;
        p.rev = p.rev.wrapping_add(1);
    }
    changed
}

fn hit_at(boxes: &[HitBox], x: f32, y: f32) -> Option<HitAction> {
    boxes
        .iter()
        .rev()
        .find(|b| x >= b.rect[0] && x <= b.rect[2] && y >= b.rect[1] && y <= b.rect[3])
        .map(|b| b.action)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerKind {
    Down { ctrl: bool },
    DblClick,
    Up { ctrl: bool },
    Move,
    Wheel(i32),
}

pub(crate) fn on_pointer(out_x: u32, out_y: u32, kind: PointerKind) {
    if !is_open() {
        return;
    }
    let (fx, fy) = (out_x as f32, out_y as f32);
    let hit = {
        let p = page();
        hit_at(&p.hit_boxes, fx, fy)
    };

    match kind {
        PointerKind::Move => {
            let mut p = page();
            p.pad_ui = false;
            if p.hover != hit {
                p.hover = hit;
                p.rev = p.rev.wrapping_add(1);
            }
            if let Some((sx, sy)) = p.drag_start {
                if (out_x as i32 - sx as i32).abs() + (out_y as i32 - sy as i32).abs() >= 4 {
                    p.drag_moved = true;
                }
                if p.drag_moved && on_canvas_drag(Some((out_x, out_y)), true) {
                    p.rev = p.rev.wrapping_add(1);
                }
            }
            drop(p);
            notify_panels();
        }
        PointerKind::Down { .. } => {
            let mut p = page();
            p.pad_ui = false;
            match hit {
                Some(HitAction::SearchBox) => {
                    p.searching = true;
                    crate::system::window::takes_text(true);
                    p.rev = p.rev.wrapping_add(1);
                }
                Some(action) => {
                    p.searching = false;
                    crate::system::window::takes_text(false);
                    match action {
                        HitAction::Close => {
                            drop(p);
                            close();
                            return;
                        }
                        HitAction::TogglePanel => {
                            p.panel_open = !p.panel_open;
                        }
                        HitAction::ToggleGps => {
                            let on = toggle_follow_player();
                            let key = if on { "map.value.gps_follow" } else { "map.value.gps_free" };
                            set_banner(&mut p, i18n::text(key).to_owned());
                        }
                        HitAction::ToggleStyle => {
                            let night = toggle_night();
                            let key = if night { "map.style.night" } else { "map.style.day" };
                            set_banner(&mut p, i18n::text(key).to_owned());
                        }
                        HitAction::FitIsland => {
                            let pic = p.last_picture;
                            let sidebar = sidebar_width_px(pic, p.panel_open);
                            fit_island(pic[0], pic[1], sidebar);
                        }
                        HitAction::OpenWeb => {
                            let url = web_url();
                            open_url(&url);
                            set_banner(&mut p, i18n::text("map.done.opened_web").to_owned());
                        }
                        HitAction::ClearSearch => {
                            set_search_query("");
                            p.scroll = 0;
                        }
                        HitAction::CategoryPrev => {
                            step_category(-1);
                            p.scroll = 0;
                        }
                        HitAction::CategoryNext => {
                            step_category(1);
                            p.scroll = 0;
                        }
                        HitAction::PoiRow(vis_idx) => {
                            let snap = snapshot();
                            let abs_idx = p.scroll + vis_idx;
                            if let Some(&poi_idx) = snap.filtered.get(abs_idx) {
                                let pic = p.last_picture;
                                let sidebar = sidebar_width_px(pic, p.panel_open);
                                focus_poi(poi_idx, pic[0], pic[1], sidebar);
                            }
                        }
                        HitAction::Teleport => execute_teleport(&mut p),
                        HitAction::ClearTarget => clear_target(),
                        HitAction::ZoomIn => zoom_by(1.28),
                        HitAction::ZoomOut => zoom_by(1.0 / 1.28),
                        HitAction::SidebarBg | HitAction::ScrollListArea | HitAction::SearchBox => {}
                    }
                    p.rev = p.rev.wrapping_add(1);
                }
                None => {
                    p.searching = false;
                    crate::system::window::takes_text(false);
                    p.drag_start = Some((out_x, out_y));
                    p.drag_moved = false;
                    begin_drag((out_x, out_y));
                }
            }
            drop(p);
            notify_panels();
        }
        PointerKind::Up { ctrl } => {
            let mut p = page();
            let was_drag = p.drag_start.take().is_some();
            let moved = p.drag_moved;
            p.drag_moved = false;
            on_canvas_drag(None, false);
            if was_drag && !moved {
                if let Some(msg) = on_canvas_click((out_x, out_y), ctrl) {
                    crate::panels::brief(&msg);
                    set_banner(&mut p, msg);
                }
                let after = snapshot();
                sync_scroll_to_selection(&mut p, &after);
                p.rev = p.rev.wrapping_add(1);
                drop(p);
                notify_panels();
            }
        }
        PointerKind::DblClick => {
            let mut p = page();
            p.pad_ui = false;
            p.drag_start = None;
            p.drag_moved = false;
            on_canvas_drag(None, false);
            match hit {
                Some(HitAction::PoiRow(vis_idx)) => {
                    let snap = snapshot();
                    if let Some(&poi_idx) = snap.filtered.get(p.scroll + vis_idx) {
                        let pic = p.last_picture;
                        let sidebar = sidebar_width_px(pic, p.panel_open);
                        focus_poi(poi_idx, pic[0], pic[1], sidebar);
                        execute_teleport(&mut p);
                        p.rev = p.rev.wrapping_add(1);
                    }
                }
                None => {
                    if let Some(msg) = on_canvas_click((out_x, out_y), true) {
                        crate::panels::brief(&msg);
                        set_banner(&mut p, msg);
                    }
                    let after = snapshot();
                    sync_scroll_to_selection(&mut p, &after);
                    p.rev = p.rev.wrapping_add(1);
                }
                _ => {}
            }
            drop(p);
            notify_panels();
        }
        PointerKind::Wheel(delta) => {
            let mut p = page();
            p.pad_ui = false;
            if matches!(hit, Some(HitAction::ScrollListArea | HitAction::PoiRow(_) | HitAction::SidebarBg)) {
                let snap = snapshot();
                let max_scroll = snap.filtered.len().saturating_sub(LIST_ROWS);
                if delta > 0 {
                    p.scroll = p.scroll.saturating_sub(2);
                } else if delta < 0 {
                    p.scroll = (p.scroll + 2).min(max_scroll);
                }
                p.rev = p.rev.wrapping_add(1);
                drop(p);
                notify_panels();
                return;
            }
            if on_canvas_wheel((out_x, out_y), delta) {
                p.rev = p.rev.wrapping_add(1);
                drop(p);
                notify_panels();
            }
        }
    }
    let _ = map_k_for_size;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_and_f1_return_modes_behave_cleanly() {
        let _p = crate::panels::TEST_OPEN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let _g = super::super::TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        open_from_pause();
        assert!(is_open());
        let view = shown().expect("view while open");
        assert!(view.panel_open);
        assert!(!view.searching);
        // Simulate past the initial LATE guard to verify Pause close + guard window
        page().opened = Some(Instant::now() - Duration::from_secs(1));
        assert!(!close(), "Pause mode must return return_to_f1=false");
        assert!(!is_open());
        assert!(is_closing_guard(Instant::now()));
        release_close_guard();

        open_from_f1();
        assert!(is_open());
        assert!(close(), "F1 mode must return return_to_f1=true");
        assert!(!is_open());
    }

    #[test]
    fn search_and_category_filter_update_fullscreen_view() {
        let _p = crate::panels::TEST_OPEN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let _g = super::super::TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        open_from_pause();
        go(MapGo::FocusSearch, false);
        assert!(is_typing());
        for ch in "Vice".chars() {
            on_char(ch);
        }
        let view = shown().expect("filtered view");
        assert!(view.snap.search.eq_ignore_ascii_case("Vice"));
        assert!(!view.rows.is_empty());

        // Esc exits typing first before closing map
        on_key(0x1B, false);
        assert!(is_open());
        assert!(!is_typing());

        set_search_query("");
        close();
        release_close_guard();
    }
}
