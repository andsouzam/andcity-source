//! Fullscreen interactive Leonida Map Atlas opened from the Pause Menu or F1 Map tab.
//! Renders full-screen high-resolution map tiles over the pause/game frame and supports full
//! analog-stick panning, trigger zoom, D-Pad UI navigation, LB/RB categories, mouse & keyboard.

use std::sync::atomic::{AtomicBool, Ordering::{AcqRel, Relaxed, Release}};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use darner_core::i18n;

use crate::panels::awards::Prompts;

use super::{
    MapCanvasData, Outcome, PoiRowInfo, clear_target, fit_island, focus_poi, fullscreen_summary,
    map_k_for_size, pan_by_screen_delta, pin_hit_radius_px, poi_near_screen_point,
    screen_to_map_coords, search_query, select_or_pin_at_screen, set_fullscreen, set_search_query,
    snapshot, step_category, teleport_to_target, toggle_follow_player, toggle_night,
    zoom_at_screen_point,
};

pub(crate) const LIST_ROWS: usize = 9;
const LATE: Duration = Duration::from_millis(190);
const CLOSE_GUARD: Duration = Duration::from_millis(180);

static OPEN: AtomicBool = AtomicBool::new(false);
static RETURN_TO_F1: AtomicBool = AtomicBool::new(false);
static NEEDS_FIT: AtomicBool = AtomicBool::new(false);
static PAGE: Mutex<PageState> = Mutex::new(PageState::new());

/// Interactive hit-test regions reported back by `panels::map_view`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HitAction {
    Close,
    TogglePanel,
    ToggleGps,
    ToggleStyle,
    FitIsland,
    SearchBox,
    ClearSearch,
    CategoryPrev,
    CategoryNext,
    PoiRow(usize),
    Teleport,
    ClearTarget,
    ZoomIn,
    ZoomOut,
    SidebarBg,
    ScrollListArea,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HitBox {
    pub rect: [f32; 4],
    pub action: HitAction,
}

/// D-Pad / controller UI focus targets when navigating the fullscreen atlas interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum UiFocus {
    /// Free-roam map mode: analog sticks pan map, crosshair selects/pins/teleports on A.
    #[default]
    Map,
    SearchBox,
    ClearSearch,
    CategoryPrev,
    CategoryNext,
    PoiRow(usize),
    TeleportBtn,
    ClearTargetBtn,
    GpsBtn,
    StyleBtn,
    FitBtn,
    PanelBtn,
    CloseBtn,
    ZoomOutBtn,
    ZoomInBtn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MapGo {
    Up,
    Down,
    Left,
    Right,
    PageBefore,
    PageAfter,
    CatBefore,
    CatAfter,
    Confirm,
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
    searching: bool,
    panel_open: bool,
    scroll: usize,
    pad_ui: bool,
    focus: UiFocus,
    opened: Option<Instant>,
    closing_until: Option<Instant>,
    hover: Option<HitAction>,
    hit_boxes: Vec<HitBox>,
    drag_start: Option<[f32; 2]>,
    drag_moved: bool,
    last_click: Option<(Instant, [f32; 2])>,
    last_row_click: Option<(Instant, usize)>,
    picture: [u32; 2],
    banner: Option<(String, Instant)>,
    rev: u64,
}

impl PageState {
    const fn new() -> Self {
        Self {
            searching: false,
            panel_open: true,
            scroll: 0,
            pad_ui: false,
            focus: UiFocus::Map,
            opened: None,
            closing_until: None,
            hover: None,
            hit_boxes: Vec::new(),
            drag_start: None,
            drag_moved: false,
            last_click: None,
            last_row_click: None,
            picture: [1920, 1080],
            banner: None,
            rev: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MapPageView {
    pub snap: MapCanvasData,
    pub cat_label: String,
    pub total: usize,
    pub scroll: usize,
    pub rows: Vec<PoiRowInfo>,
    pub selected_row: Option<usize>,
    pub target_title: Option<String>,
    pub target_sub: Option<String>,
    pub searching: bool,
    pub panel_open: bool,
    pub banner: Option<String>,
    pub hover: Option<HitAction>,
    pub focus: UiFocus,
    pub crosshair_poi: Option<(usize, String, String)>,
    pub crosshair_cluster: Option<crate::map::ClusterBubble>,
    pub crosshair_map: [f32; 2],
    pub prompts: Prompts,
    pub pad_ui: bool,
    pub pt: bool,
    pub rev: u64,
}

fn page() -> MutexGuard<'static, PageState> {
    PAGE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn bump_rev() {
    let mut p = page();
    p.rev = p.rev.wrapping_add(1);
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

/// Prevents the Pause key from re-opening pause right on the release frame after closing map.
pub(crate) fn is_closing_guard(now: Instant) -> bool {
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
    let initial_pad = darner_input::last_pad_used().is_some();
    {
        let mut p = page();
        p.searching = false;
        p.panel_open = true;
        p.pad_ui = initial_pad;
        p.focus = UiFocus::Map;
        p.scroll = 0;
        p.drag_start = None;
        p.drag_moved = false;
        p.last_click = None;
        p.last_row_click = None;
        p.opened = Some(Instant::now());
        p.closing_until = None;
        p.banner = None;
        p.rev = p.rev.wrapping_add(1);
    }
    RETURN_TO_F1.store(return_to_f1, Release);
    NEEDS_FIT.store(true, Release);
    set_fullscreen(true);
    OPEN.store(true, Release);
    crate::trainer::set_fullscreen_map_active(true);
    crate::system::window::takes_text(false);
    notify_panels();
}

/// Closes the fullscreen map; returns `true` if opened from F1 so Panels should reopen F1.
pub(crate) fn close() -> bool {
    OPEN.store(false, Release);
    crate::trainer::set_fullscreen_map_active(false);
    let return_to_f1 = RETURN_TO_F1.swap(false, AcqRel);
    set_fullscreen(false);
    {
        let mut p = page();
        p.searching = false;
        p.focus = UiFocus::Map;
        p.drag_start = None;
        p.drag_moved = false;
        p.last_click = None;
        p.last_row_click = None;
        p.hover = None;
        p.closing_until = if return_to_f1 { None } else { Some(Instant::now() + CLOSE_GUARD) };
        p.rev = p.rev.wrapping_add(1);
    }
    crate::system::window::takes_text(false);
    notify_panels();
    return_to_f1
}

/// Left sidebar visual width in actual picture pixels (matches `panels::map_view` Fit).
pub(crate) fn sidebar_width_px(picture: [u32; 2], panel_open: bool) -> u32 {
    if !panel_open {
        return 0;
    }
    let [w, h] = [picture[0].max(640) as f32, picture[1].max(360) as f32];
    let s = (h / 1080.0).min(w / 1280.0);
    (470.0 * s).round() as u32
}

pub(crate) fn prepare_for_paint(picture: [u32; 2]) {
    {
        let mut p = page();
        p.picture = picture;
    }
    if NEEDS_FIT.swap(false, AcqRel) {
        let panel_open = page().panel_open;
        let sidebar = sidebar_width_px(picture, panel_open);
        fit_island(picture[0], picture[1], sidebar);
    }
}

pub(crate) fn set_hit_boxes(boxes: Vec<HitBox>) {
    page().hit_boxes = boxes;
}

fn current_prompts(pad_ui: bool) -> Prompts {
    match darner_input::last_pad_used() {
        _ if !pad_ui => Prompts::Keys,
        Some(true) => Prompts::PlayStation,
        _ => Prompts::Xbox,
    }
}

fn sync_scroll_to_selection(p: &mut PageState, snap: &MapCanvasData) {
    if let Some(sel) = snap.selected_poi {
        if let Some(pos) = snap.filtered.iter().position(|&idx| idx == sel) {
            if pos < p.scroll {
                p.scroll = pos;
            } else if pos >= p.scroll + LIST_ROWS {
                p.scroll = pos + 1 - LIST_ROWS;
            }
        }
    }
    let max_scroll = snap.filtered.len().saturating_sub(LIST_ROWS);
    if p.scroll > max_scroll {
        p.scroll = max_scroll;
    }
}

fn set_banner(p: &mut PageState, msg: String) {
    p.banner = Some((msg, Instant::now() + Duration::from_secs(3)));
    p.rev = p.rev.wrapping_add(1);
}

fn execute_teleport(p: &mut PageState) {
    if let Outcome::Note(msg) = teleport_to_target() {
        crate::panels::brief(&msg);
        set_banner(p, msg);
    }
}

pub(crate) fn shown() -> Option<MapPageView> {
    if !is_open() {
        return None;
    }
    let snap = snapshot();
    let mut p = page();
    sync_scroll_to_selection(&mut p, &snap);
    let scroll = p.scroll;
    let pic = p.picture;
    let pad_ui = p.pad_ui;
    let mut focus = p.focus;
    let hover = p.hover;
    let searching = p.searching;
    let panel_open = p.panel_open;
    let banner = match &p.banner {
        Some((msg, until)) if Instant::now() < *until => Some(msg.clone()),
        Some(_) => {
            p.banner = None;
            None
        }
        None => None,
    };
    let rev = p.rev;
    drop(p);

    let (cat_label, total, rows, target_title, target_sub, has_target) = fullscreen_summary(&snap, scroll, LIST_ROWS);
    let selected_row = snap.selected_poi.and_then(|sel| rows.iter().position(|r| r.poi_idx == sel));

    // Keep D-Pad focus within currently valid rows/controls.
    focus = match focus {
        UiFocus::PoiRow(_v) if rows.is_empty() => {
            if panel_open { UiFocus::CategoryPrev } else { UiFocus::Map }
        }
        UiFocus::PoiRow(v) if v >= rows.len() => UiFocus::PoiRow(rows.len() - 1),
        UiFocus::ClearSearch if snap.search.is_empty() => UiFocus::SearchBox,
        UiFocus::ClearTargetBtn if !has_target => UiFocus::TeleportBtn,
        UiFocus::SearchBox
        | UiFocus::ClearSearch
        | UiFocus::CategoryPrev
        | UiFocus::CategoryNext
        | UiFocus::PoiRow(_)
        | UiFocus::TeleportBtn
        | UiFocus::ClearTargetBtn
            if !panel_open =>
        {
            UiFocus::Map
        }
        other => other,
    };

    let k = map_k_for_size(pic[1]);
    let [cx, cy] = [pic[0] as f32 * 0.5, pic[1] as f32 * 0.5];
    let crosshair_map = screen_to_map_coords(&snap, pic[0], pic[1], k, cx, cy);
    let crosshair_r = pin_hit_radius_px(snap.zoom, k, true);
    let crosshair_poi = poi_near_screen_point(&snap, pic[0], pic[1], k, cx, cy, crosshair_r);
    let crosshair_cluster = if crosshair_poi.is_none() {
        crate::map::cluster_near_screen_point(&snap, pic[0], pic[1], k, cx, cy)
    } else {
        None
    };

    Some(MapPageView {
        pt: snap.pt,
        cat_label,
        total,
        scroll,
        rows,
        selected_row,
        target_title,
        target_sub,
        searching,
        panel_open,
        banner,
        hover,
        focus,
        crosshair_poi,
        crosshair_cluster,
        crosshair_map,
        prompts: current_prompts(pad_ui),
        pad_ui,
        rev,
        snap,
    })
}

fn step_poi_list(delta: isize, p: &mut PageState) {
    let snap = snapshot();
    let total = snap.filtered.len();
    if total == 0 {
        return;
    }
    let cur = snap.selected_poi.and_then(|sel| snap.filtered.iter().position(|&idx| idx == sel));
    let next = match cur {
        Some(pos) => (pos as isize + delta).clamp(0, total.saturating_sub(1) as isize) as usize,
        None => 0,
    };
    let pic = p.picture;
    let sidebar = sidebar_width_px(pic, p.panel_open);
    focus_poi(snap.filtered[next], pic[0], pic[1], sidebar);
    let after = snapshot();
    sync_scroll_to_selection(p, &after);
    p.rev = p.rev.wrapping_add(1);
}

fn step_ui_focus(dir: MapGo, p: &mut PageState) {
    let snap = snapshot();
    let (_, total, rows, _, _, has_target) = fullscreen_summary(&snap, p.scroll, LIST_ROWS);
    let visible = rows.len();
    let has_query = !snap.search.is_empty();
    let panel_open = p.panel_open;
    let pt = snap.pt;
    drop(snap);

    let next = match (p.focus, dir) {
        (UiFocus::Map, MapGo::Left) => {
            if panel_open {
                if visible > 0 { UiFocus::PoiRow(0) } else { UiFocus::CategoryPrev }
            } else {
                UiFocus::PanelBtn
            }
        }
        (UiFocus::Map, MapGo::Right) => UiFocus::GpsBtn,
        (UiFocus::Map, MapGo::Up) => UiFocus::GpsBtn,
        (UiFocus::Map, MapGo::Down) => {
            if panel_open {
                if has_target {
                    UiFocus::TeleportBtn
                } else if visible > 0 {
                    UiFocus::PoiRow(0)
                } else {
                    UiFocus::SearchBox
                }
            } else {
                UiFocus::ZoomOutBtn
            }
        }

        // Sidebar: SearchBox & ClearSearch
        (UiFocus::SearchBox, MapGo::Up) => UiFocus::GpsBtn,
        (UiFocus::SearchBox, MapGo::Down) => UiFocus::CategoryPrev,
        (UiFocus::SearchBox, MapGo::Left) => UiFocus::Map,
        (UiFocus::SearchBox, MapGo::Right) => if has_query { UiFocus::ClearSearch } else { UiFocus::Map },

        (UiFocus::ClearSearch, MapGo::Up) => UiFocus::GpsBtn,
        (UiFocus::ClearSearch, MapGo::Down) => UiFocus::CategoryNext,
        (UiFocus::ClearSearch, MapGo::Left) => UiFocus::SearchBox,
        (UiFocus::ClearSearch, MapGo::Right) => UiFocus::Map,

        // Sidebar: CategoryPrev & CategoryNext
        (UiFocus::CategoryPrev, MapGo::Up) => UiFocus::SearchBox,
        (UiFocus::CategoryPrev, MapGo::Down) => {
            if visible > 0 { UiFocus::PoiRow(0) } else if has_target { UiFocus::TeleportBtn } else { UiFocus::SearchBox }
        }
        (UiFocus::CategoryPrev, MapGo::Left) => UiFocus::Map,
        (UiFocus::CategoryPrev, MapGo::Right) => UiFocus::CategoryNext,

        (UiFocus::CategoryNext, MapGo::Up) => if has_query { UiFocus::ClearSearch } else { UiFocus::SearchBox },
        (UiFocus::CategoryNext, MapGo::Down) => {
            if visible > 0 { UiFocus::PoiRow(0) } else if has_target { UiFocus::TeleportBtn } else { UiFocus::SearchBox }
        }
        (UiFocus::CategoryNext, MapGo::Left) => UiFocus::CategoryPrev,
        (UiFocus::CategoryNext, MapGo::Right) => UiFocus::Map,

        // Sidebar: POI Rows (D-Pad Up/Down walks & scrolls list cleanly)
        (UiFocus::PoiRow(v), MapGo::Up) => {
            if v > 0 {
                UiFocus::PoiRow(v - 1)
            } else if p.scroll > 0 {
                p.scroll -= 1;
                UiFocus::PoiRow(0)
            } else {
                UiFocus::CategoryPrev
            }
        }
        (UiFocus::PoiRow(v), MapGo::Down) => {
            if v + 1 < visible {
                UiFocus::PoiRow(v + 1)
            } else if p.scroll + visible < total {
                p.scroll += 1;
                UiFocus::PoiRow(visible.saturating_sub(1))
            } else if has_target || !rows.is_empty() {
                UiFocus::TeleportBtn
            } else {
                UiFocus::SearchBox
            }
        }
        (UiFocus::PoiRow(_), MapGo::Left | MapGo::Right) => UiFocus::Map,

        // Sidebar: Teleport & Clear Target
        (UiFocus::TeleportBtn, MapGo::Up) => {
            if visible > 0 { UiFocus::PoiRow(visible - 1) } else { UiFocus::CategoryPrev }
        }
        (UiFocus::TeleportBtn, MapGo::Down) => UiFocus::SearchBox,
        (UiFocus::TeleportBtn, MapGo::Left) => UiFocus::Map,
        (UiFocus::TeleportBtn, MapGo::Right) => if has_target { UiFocus::ClearTargetBtn } else { UiFocus::Map },

        (UiFocus::ClearTargetBtn, MapGo::Up) => {
            if visible > 0 { UiFocus::PoiRow(visible - 1) } else { UiFocus::CategoryNext }
        }
        (UiFocus::ClearTargetBtn, MapGo::Down) => UiFocus::SearchBox,
        (UiFocus::ClearTargetBtn, MapGo::Left) => UiFocus::TeleportBtn,
        (UiFocus::ClearTargetBtn, MapGo::Right) => UiFocus::Map,

        // Top Bar
        (UiFocus::GpsBtn, MapGo::Left) => if panel_open { UiFocus::SearchBox } else { UiFocus::Map },
        (UiFocus::GpsBtn, MapGo::Right) => UiFocus::StyleBtn,
        (UiFocus::StyleBtn, MapGo::Left) => UiFocus::GpsBtn,
        (UiFocus::StyleBtn, MapGo::Right) => UiFocus::FitBtn,
        (UiFocus::FitBtn, MapGo::Left) => UiFocus::StyleBtn,
        (UiFocus::FitBtn, MapGo::Right) => UiFocus::PanelBtn,
        (UiFocus::PanelBtn, MapGo::Left) => UiFocus::FitBtn,
        (UiFocus::PanelBtn, MapGo::Right) => UiFocus::CloseBtn,
        (UiFocus::CloseBtn, MapGo::Left) => UiFocus::PanelBtn,
        (UiFocus::CloseBtn, MapGo::Right) => UiFocus::Map,
        (UiFocus::GpsBtn | UiFocus::StyleBtn | UiFocus::FitBtn | UiFocus::PanelBtn | UiFocus::CloseBtn, MapGo::Up | MapGo::Down) => {
            UiFocus::Map
        }

        // Bottom Zoom
        (UiFocus::ZoomOutBtn, MapGo::Left) => {
            if panel_open && has_target { UiFocus::ClearTargetBtn } else { UiFocus::Map }
        }
        (UiFocus::ZoomOutBtn, MapGo::Right) => UiFocus::ZoomInBtn,
        (UiFocus::ZoomInBtn, MapGo::Left) => UiFocus::ZoomOutBtn,
        (UiFocus::ZoomInBtn, MapGo::Right) => UiFocus::Map,
        (UiFocus::ZoomOutBtn | UiFocus::ZoomInBtn, MapGo::Up | MapGo::Down) => UiFocus::Map,

        (cur, _) => cur,
    };

    if matches!(next, UiFocus::SearchBox) && p.focus != UiFocus::SearchBox {
        set_banner(
            p,
            if pt {
                "Busca: pressione [A] para digitar filtro".to_owned()
            } else {
                "Search: press [A] to type filter".to_owned()
            },
        );
    }
    p.focus = next;
    p.rev = p.rev.wrapping_add(1);
}

fn confirm_at_crosshair_or_focus(p: &mut PageState) {
    let pic = p.picture;
    let sidebar = sidebar_width_px(pic, p.panel_open);
    let [cx, cy] = [pic[0] as f32 * 0.5, pic[1] as f32 * 0.5];

    match p.focus {
        UiFocus::Map => {
            let snap = snapshot();
            let k = map_k_for_size(pic[1]);
            let [mx, my] = screen_to_map_coords(&snap, pic[0], pic[1], k, cx, cy);
            let crosshair_r = pin_hit_radius_px(snap.zoom, k, true);
            let near_poi = poi_near_screen_point(&snap, pic[0], pic[1], k, cx, cy, crosshair_r);
            let same_poi = near_poi.as_ref().is_some_and(|(idx, _, _)| snap.selected_poi == Some(*idx));
            let near_custom = snap.custom_pin.is_some_and(|[px, py]| {
                let d2 = (px - mx).powi(2) + (py - my).powi(2);
                let ppu = (snap.zoom * k).max(0.4);
                let thresh = (crosshair_r / ppu).min(12.0);
                d2 <= thresh * thresh
            });

            if same_poi || (near_poi.is_none() && near_custom) {
                execute_teleport(p);
                return;
            }

            if near_poi.is_none()
                && let Some(cl) = crate::map::cluster_near_screen_point(&snap, pic[0], pic[1], k, cx, cy)
            {
                crate::map::zoom_to_cluster(&cl, pic[0], pic[1], sidebar);
                let msg = if snap.pt {
                    format!("Grupo com {} locais — aproximando", crate::map::format_cluster_count(cl.count))
                } else {
                    format!("Cluster of {} locations — zooming in", crate::map::format_cluster_count(cl.count))
                };
                set_banner(p, msg);
                return;
            }

            let (selected_poi, _) = select_or_pin_at_screen(cx, cy, pic[0], pic[1], true);
            let after = snapshot();
            sync_scroll_to_selection(p, &after);
            let hint = if after.pt {
                if selected_poi {
                    "Local selecionado — pressione [A] de novo para teleportar"
                } else {
                    "Marcador no mapa — pressione [A] de novo para teleportar"
                }
            } else if selected_poi {
                "Location selected — press [A] again to teleport"
            } else {
                "Map pin dropped — press [A] again to teleport"
            };
            set_banner(p, hint.to_owned());
        }
        UiFocus::SearchBox => {
            p.searching = true;
            crate::system::window::takes_text(true);
        }
        UiFocus::ClearSearch => {
            set_search_query("");
            p.scroll = 0;
            p.focus = UiFocus::SearchBox;
        }
        UiFocus::CategoryPrev => {
            step_category(-1);
            p.scroll = 0;
        }
        UiFocus::CategoryNext => {
            step_category(1);
            p.scroll = 0;
        }
        UiFocus::PoiRow(vis_idx) => {
            let snap = snapshot();
            let (_, _, rows, _, _, _) = fullscreen_summary(&snap, p.scroll, LIST_ROWS);
            if let Some(row) = rows.get(vis_idx) {
                if snap.selected_poi == Some(row.poi_idx) {
                    execute_teleport(p);
                } else {
                    focus_poi(row.poi_idx, pic[0], pic[1], sidebar);
                    let after = snapshot();
                    sync_scroll_to_selection(p, &after);
                    set_banner(
                        p,
                        if after.pt {
                            format!("{} — pressione [A] novamente para teleportar", row.name)
                        } else {
                            format!("{} — press [A] again to teleport", row.name)
                        },
                    );
                }
            }
        }
        UiFocus::TeleportBtn => execute_teleport(p),
        UiFocus::ClearTargetBtn => {
            clear_target();
            p.focus = UiFocus::Map;
        }
        UiFocus::GpsBtn => {
            let on = toggle_follow_player();
            set_banner(p, if on { i18n::text("map.follow_on").to_owned() } else { i18n::text("map.follow_off").to_owned() });
        }
        UiFocus::StyleBtn => {
            let night = toggle_night();
            set_banner(p, if night { "Modo Noturno".to_owned() } else { "Mapa Oficial (Dia)".to_owned() });
        }
        UiFocus::FitBtn => {
            fit_island(pic[0], pic[1], sidebar);
            p.focus = UiFocus::Map;
        }
        UiFocus::PanelBtn => {
            p.panel_open = !p.panel_open;
            if !p.panel_open {
                p.searching = false;
                crate::system::window::takes_text(false);
                p.focus = UiFocus::Map;
            }
        }
        UiFocus::CloseBtn => {}
        UiFocus::ZoomOutBtn => zoom_at_screen_point(1.0 / 1.28, pic[0], pic[1], cx, cy),
        UiFocus::ZoomInBtn => zoom_at_screen_point(1.28, pic[0], pic[1], cx, cy),
    }
    p.rev = p.rev.wrapping_add(1);
}

pub(crate) fn go(what: MapGo, by_pad: bool) {
    if what == MapGo::Back {
        {
            let mut p = page();
            if p.searching {
                p.searching = false;
                crate::system::window::takes_text(false);
                p.rev = p.rev.wrapping_add(1);
                return;
            }
            if p.opened.is_some_and(|at| Instant::now().saturating_duration_since(at) < LATE) {
                return;
            }
        }
        let return_f1 = close();
        if return_f1 {
            crate::panels::open_map();
        }
        return;
    }

    let mut p = page();
    p.pad_ui = by_pad;
    if matches!(what, MapGo::Confirm | MapGo::Teleport)
        && p.opened.is_some_and(|at| Instant::now().saturating_duration_since(at) < LATE)
    {
        return;
    }
    let pic = p.picture;
    let [cx, cy] = [pic[0] as f32 * 0.5, pic[1] as f32 * 0.5];

    if matches!(what, MapGo::Confirm) && p.focus == UiFocus::CloseBtn {
        drop(p);
        let return_f1 = close();
        if return_f1 {
            crate::panels::open_map();
        }
        return;
    }

    match what {
        MapGo::Up | MapGo::Down | MapGo::Left | MapGo::Right => {
            if by_pad {
                step_ui_focus(what, &mut p);
            } else {
                match what {
                    MapGo::Up => step_poi_list(-1, &mut p),
                    MapGo::Down => step_poi_list(1, &mut p),
                    MapGo::Left => {
                        step_category(-1);
                        p.scroll = 0;
                    }
                    MapGo::Right => {
                        step_category(1);
                        p.scroll = 0;
                    }
                    _ => {}
                }
            }
        }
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
        MapGo::Confirm => confirm_at_crosshair_or_focus(&mut p),
        MapGo::Teleport => execute_teleport(&mut p),
        MapGo::ToggleGps => {
            let on = toggle_follow_player();
            set_banner(&mut p, if on { i18n::text("map.follow_on").to_owned() } else { i18n::text("map.follow_off").to_owned() });
        }
        MapGo::TogglePanel => {
            p.panel_open = !p.panel_open;
            if !p.panel_open {
                p.searching = false;
                crate::system::window::takes_text(false);
                p.focus = UiFocus::Map;
            }
        }
        MapGo::ToggleStyle => {
            let night = toggle_night();
            set_banner(&mut p, if night { "Modo Noturno".to_owned() } else { "Mapa Oficial (Dia)".to_owned() });
        }
        MapGo::FitIsland => {
            let sidebar = sidebar_width_px(pic, p.panel_open);
            fit_island(pic[0], pic[1], sidebar);
            p.focus = UiFocus::Map;
        }
        MapGo::ZoomIn => zoom_at_screen_point(1.28, pic[0], pic[1], cx, cy),
        MapGo::ZoomOut => zoom_at_screen_point(1.0 / 1.28, pic[0], pic[1], cx, cy),
        MapGo::FocusSearch => {
            p.panel_open = true;
            p.searching = true;
            p.focus = UiFocus::SearchBox;
            crate::system::window::takes_text(true);
        }
        MapGo::Back => {}
    }
    p.rev = p.rev.wrapping_add(1);
    notify_panels();
}

/// Processes a physical keyboard key event while the fullscreen atlas is open.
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

    let searching = page().searching;
    if searching {
        match vk {
            VK_ESCAPE | VK_RETURN if !again => {
                let mut p = page();
                p.searching = false;
                p.pad_ui = false;
                crate::system::window::takes_text(false);
                p.rev = p.rev.wrapping_add(1);
                notify_panels();
            }
            VK_BACK => {
                let mut q = search_query();
                q.pop();
                set_search_query(&q);
                let mut p = page();
                p.scroll = 0;
                p.rev = p.rev.wrapping_add(1);
                notify_panels();
            }
            VK_UP => go(MapGo::Up, false),
            VK_DOWN => go(MapGo::Down, false),
            _ => {}
        }
        return;
    }

    match vk {
        VK_ESCAPE | VK_BACK if !again => go(MapGo::Back, false),
        VK_RETURN if !again => go(MapGo::Confirm, false),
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
    if !is_typing() {
        return;
    }
    if ch.is_control() || ch == '\u{7f}' {
        return;
    }
    let mut q = search_query();
    if q.chars().count() < 42 {
        q.push(ch);
        set_search_query(&q);
        let mut p = page();
        p.scroll = 0;
        p.rev = p.rev.wrapping_add(1);
        notify_panels();
    }
}

/// Smooth Left & Right analog stick panning and LT/RT crosshair-anchored zoom.
pub(crate) fn tick_analog(
    left_x: f32,
    left_y: f32,
    right_x: f32,
    right_y: f32,
    left_trigger: f32,
    right_trigger: f32,
) -> bool {
    if !is_open() {
        return false;
    }
    let pic = page().picture;
    let [cx, cy] = [pic[0] as f32 * 0.5, pic[1] as f32 * 0.5];
    let mut moved = false;

    // Pick whichever analog stick is deflected further so both L and R sticks pan smoothly.
    let mag_l = left_x * left_x + left_y * left_y;
    let mag_r = right_x * right_x + right_y * right_y;
    let (sx, sy) = if mag_l >= mag_r { (left_x, left_y) } else { (right_x, right_y) };
    let dead = 0.16;
    if sx.abs() > dead || sy.abs() > dead {
        let shape = |v: f32| {
            let av = v.abs();
            if av <= dead { 0.0 } else { v.signum() * ((av - dead) / (1.0 - dead)).powf(1.35) }
        };
        let dx = shape(sx) * 26.0 * map_k_for_size(pic[1]);
        let dy = -shape(sy) * 26.0 * map_k_for_size(pic[1]);
        pan_by_screen_delta(dx, dy, pic[1]);
        let mut p = page();
        p.pad_ui = true;
        p.focus = UiFocus::Map;
        p.rev = p.rev.wrapping_add(1);
        moved = true;
    }

    if right_trigger > 0.08 {
        let factor = 1.0 + right_trigger.min(1.0) * 0.055;
        zoom_at_screen_point(factor, pic[0], pic[1], cx, cy);
        page().pad_ui = true;
        moved = true;
    }
    if left_trigger > 0.08 {
        let factor = 1.0 / (1.0 + left_trigger.min(1.0) * 0.055);
        zoom_at_screen_point(factor, pic[0], pic[1], cx, cy);
        page().pad_ui = true;
        moved = true;
    }
    if moved {
        bump_rev();
        notify_panels();
    }
    moved
}

fn hit_at(boxes: &[HitBox], x: f32, y: f32) -> Option<HitAction> {
    boxes
        .iter()
        .rev()
        .find(|b| x >= b.rect[0] && x <= b.rect[2] && y >= b.rect[1] && y <= b.rect[3])
        .map(|b| b.action)
}

#[derive(Clone, Copy, Debug)]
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

    match kind {
        PointerKind::Move => {
            let mut p = page();
            p.pad_ui = false;
            if let Some(start) = p.drag_start {
                let dx = fx - start[0];
                let dy = fy - start[1];
                if dx * dx + dy * dy > 9.0 {
                    p.drag_moved = true;
                }
                if p.drag_moved {
                    p.drag_start = Some([fx, fy]);
                    let pic = p.picture;
                    drop(p);
                    pan_by_screen_delta(-dx, -dy, pic[1]);
                    bump_rev();
                    notify_panels();
                    return;
                }
            }
            let new_hover = hit_at(&p.hit_boxes, fx, fy);
            if new_hover != p.hover {
                p.hover = new_hover;
                p.rev = p.rev.wrapping_add(1);
                notify_panels();
            }
        }
        PointerKind::Down { .. } => {
            let mut p = page();
            p.pad_ui = false;
            p.focus = UiFocus::Map;
            let hit = hit_at(&p.hit_boxes, fx, fy);
            if !matches!(hit, Some(HitAction::SearchBox)) && p.searching {
                p.searching = false;
                crate::system::window::takes_text(false);
            }
            match hit {
                Some(HitAction::Close) => {
                    drop(p);
                    let return_f1 = close();
                    if return_f1 {
                        crate::panels::open_map();
                    }
                    return;
                }
                Some(HitAction::TogglePanel) => {
                    p.panel_open = !p.panel_open;
                    p.searching = false;
                }
                Some(HitAction::ToggleGps) => {
                    let on = toggle_follow_player();
                    set_banner(&mut p, if on { i18n::text("map.follow_on").to_owned() } else { i18n::text("map.follow_off").to_owned() });
                }
                Some(HitAction::ToggleStyle) => {
                    let night = toggle_night();
                    set_banner(&mut p, if night { "Modo Noturno".to_owned() } else { "Mapa Oficial (Dia)".to_owned() });
                }
                Some(HitAction::FitIsland) => {
                    let pic = p.picture;
                    let sidebar = sidebar_width_px(pic, p.panel_open);
                    fit_island(pic[0], pic[1], sidebar);
                }
                Some(HitAction::SearchBox) => {
                    p.searching = true;
                    crate::system::window::takes_text(true);
                }
                Some(HitAction::ClearSearch) => {
                    set_search_query("");
                    p.scroll = 0;
                }
                Some(HitAction::CategoryPrev) => {
                    step_category(-1);
                    p.scroll = 0;
                }
                Some(HitAction::CategoryNext) => {
                    step_category(1);
                    p.scroll = 0;
                }
                Some(HitAction::PoiRow(vis_idx)) => {
                    let now = Instant::now();
                    let row_dbl = p
                        .last_row_click
                        .is_some_and(|(t, prev_idx)| prev_idx == vis_idx && now.duration_since(t) <= Duration::from_millis(400));
                    p.last_row_click = if row_dbl { None } else { Some((now, vis_idx)) };
                    p.last_click = None;
                    let snap = snapshot();
                    let (_, _, rows, _, _, _) = fullscreen_summary(&snap, p.scroll, LIST_ROWS);
                    if let Some(row) = rows.get(vis_idx) {
                        let pic = p.picture;
                        let sidebar = sidebar_width_px(pic, p.panel_open);
                        focus_poi(row.poi_idx, pic[0], pic[1], sidebar);
                        if row_dbl {
                            execute_teleport(&mut p);
                        }
                    }
                }
                Some(HitAction::Teleport) => execute_teleport(&mut p),
                Some(HitAction::ClearTarget) => clear_target(),
                Some(HitAction::ZoomIn) => {
                    let pic = p.picture;
                    zoom_at_screen_point(1.28, pic[0], pic[1], pic[0] as f32 * 0.5, pic[1] as f32 * 0.5);
                }
                Some(HitAction::ZoomOut) => {
                    let pic = p.picture;
                    zoom_at_screen_point(1.0 / 1.28, pic[0], pic[1], pic[0] as f32 * 0.5, pic[1] as f32 * 0.5);
                }
                Some(HitAction::SidebarBg | HitAction::ScrollListArea) => {}
                None => {
                    p.drag_start = Some([fx, fy]);
                    p.drag_moved = false;
                }
            }
            p.rev = p.rev.wrapping_add(1);
            notify_panels();
        }
        PointerKind::Up { ctrl } => {
            let mut p = page();
            let was_drag = p.drag_moved;
            let had_start = p.drag_start.take().is_some();
            p.drag_moved = false;
            if had_start && !was_drag {
                let pic = p.picture;
                let k = map_k_for_size(pic[1]);
                let now = Instant::now();
                let dbl_tol = 10.0 * k;
                let timed_dbl = p.last_click.is_some_and(|(t, prev_pt)| {
                    now.duration_since(t) <= Duration::from_millis(480)
                        && (prev_pt[0] - fx).abs() <= dbl_tol
                        && (prev_pt[1] - fy).abs() <= dbl_tol
                });
                p.last_click = if timed_dbl { None } else { Some((now, [fx, fy])) };
                let sidebar = sidebar_width_px(pic, p.panel_open);
                drop(p);
                if !ctrl && !timed_dbl {
                    let snap_before = snapshot();
                    let poi_hit = poi_near_screen_point(
                        &snap_before,
                        pic[0],
                        pic[1],
                        k,
                        fx,
                        fy,
                        pin_hit_radius_px(snap_before.zoom, k, false),
                    );
                    if poi_hit.is_none()
                        && let Some(cl) = crate::map::cluster_near_screen_point(&snap_before, pic[0], pic[1], k, fx, fy)
                    {
                        crate::map::zoom_to_cluster(&cl, pic[0], pic[1], sidebar);
                        let mut p = page();
                        p.last_click = None;
                        p.rev = p.rev.wrapping_add(1);
                        notify_panels();
                        return;
                    }
                }
                let _ = select_or_pin_at_screen(fx, fy, pic[0], pic[1], false);
                let mut p = page();
                let after = snapshot();
                sync_scroll_to_selection(&mut p, &after);
                if ctrl || timed_dbl {
                    execute_teleport(&mut p);
                }
                p.rev = p.rev.wrapping_add(1);
                notify_panels();
            }
        }
        PointerKind::DblClick => {
            let mut p = page();
            p.last_click = None;
            p.last_row_click = None;
            let hit = hit_at(&p.hit_boxes, fx, fy);
            let pic = p.picture;
            match hit {
                Some(HitAction::PoiRow(vis_idx)) => {
                    let snap = snapshot();
                    let (_, _, rows, _, _, _) = fullscreen_summary(&snap, p.scroll, LIST_ROWS);
                    let sidebar = sidebar_width_px(pic, p.panel_open);
                    if let Some(row) = rows.get(vis_idx) {
                        focus_poi(row.poi_idx, pic[0], pic[1], sidebar);
                    }
                    execute_teleport(&mut p);
                    p.rev = p.rev.wrapping_add(1);
                    notify_panels();
                }
                None => {
                    drop(p);
                    let _ = select_or_pin_at_screen(fx, fy, pic[0], pic[1], false);
                    let mut p = page();
                    execute_teleport(&mut p);
                    p.rev = p.rev.wrapping_add(1);
                    notify_panels();
                }
                _ => {}
            }
        }
        PointerKind::Wheel(delta) => {
            let mut p = page();
            p.pad_ui = false;
            let hit = hit_at(&p.hit_boxes, fx, fy);
            if matches!(hit, Some(HitAction::ScrollListArea | HitAction::PoiRow(_) | HitAction::SidebarBg)) {
                let total = snapshot().filtered.len();
                let max_scroll = total.saturating_sub(LIST_ROWS);
                if delta > 0 {
                    p.scroll = p.scroll.saturating_sub(2);
                } else if delta < 0 {
                    p.scroll = (p.scroll + 2).min(max_scroll);
                }
                p.rev = p.rev.wrapping_add(1);
                notify_panels();
            } else if hit.is_none() {
                let pic = p.picture;
                drop(p);
                let factor = if delta > 0 { 1.24 } else { 1.0 / 1.24 };
                zoom_at_screen_point(factor, pic[0], pic[1], fx, fy);
                bump_rev();
                notify_panels();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::TEST_OPEN_LOCK;

    #[test]
    fn pause_and_f1_return_modes_behave_cleanly() {
        let _g = TEST_OPEN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let _mg = crate::map::TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        open_from_pause();
        assert!(is_open());
        assert!(!close());
        assert!(!is_open());

        open_from_f1();
        assert!(is_open());
        assert!(close());
        assert!(!is_open());
    }

    #[test]
    fn analog_pan_and_dpad_focus_graph_behave_cleanly() {
        let _g = TEST_OPEN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let _mg = crate::map::TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        open_from_pause();
        prepare_for_paint([2560, 1080]);
        let v0 = shown().expect("view");
        assert_eq!(v0.focus, UiFocus::Map);

        assert!(tick_analog(0.8, 0.0, 0.0, 0.0, 0.0, 0.0));
        let v1 = shown().expect("view after stick");
        assert!(v1.snap.center[0] > v0.snap.center[0]);
        assert!(v1.pad_ui);

        go(MapGo::Up, true);
        assert_eq!(shown().expect("after up").focus, UiFocus::GpsBtn);
        go(MapGo::Right, true);
        assert_eq!(shown().expect("after right").focus, UiFocus::StyleBtn);
        go(MapGo::Down, true);
        assert_eq!(shown().expect("after down").focus, UiFocus::Map);
        go(MapGo::Left, true);
        assert!(matches!(shown().expect("after left").focus, UiFocus::PoiRow(0) | UiFocus::CategoryPrev));

        let _ = close();
    }

    #[test]
    fn search_and_category_filter_update_fullscreen_view() {
        let _g = TEST_OPEN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let _mg = crate::map::TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        set_search_query("");
        open_from_pause();
        go(MapGo::FocusSearch, false);
        assert!(is_typing());
        for ch in "vice".chars() {
            on_char(ch);
        }
        let v = shown().expect("map view");
        assert!(v.total > 0 && v.total < snapshot().filtered.len() + 10_000);
        set_search_query("ocean beach");
        let v2 = shown().expect("filtered map view");
        assert!(v2.total > 0 && v2.total < 400);
        set_search_query("");
        on_key(0x1B, false);
        assert!(!is_typing());
        let _ = close();
    }

    #[test]
    fn double_click_via_two_ups_or_dblclk_places_exact_pin_away_from_pois() {
        let _g = TEST_OPEN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let _mg = crate::map::TEST_GUARD.lock().unwrap_or_else(PoisonError::into_inner);
        open_from_pause();
        prepare_for_paint([1920, 1080]);
        let mut p = page();
        p.panel_open = false;
        p.hit_boxes.clear();
        drop(p);
        crate::map::zoom_at_screen_point(6.0, 1920, 1080, 960.0, 540.0);
        // Simulate fast two-click double-click (without OS WM_LBUTTONDBLCLK) at ocean spot well away from POIs.
        on_pointer(1500, 820, PointerKind::Down { ctrl: false });
        on_pointer(1500, 820, PointerKind::Up { ctrl: false });
        on_pointer(1502, 821, PointerKind::Down { ctrl: false });
        on_pointer(1502, 821, PointerKind::Up { ctrl: false });

        let snap = snapshot();
        let k = map_k_for_size(1080);
        let expected = screen_to_map_coords(&snap, 1920, 1080, k, 1502.0, 821.0);
        assert_eq!(snap.selected_poi, None, "expected exact pin, not POI");
        let pin = snap.custom_pin.expect("custom pin placed by double-click");
        assert!(
            (pin[0] - expected[0]).abs() < 0.05 && (pin[1] - expected[1]).abs() < 0.05,
            "pin={pin:?} expected={expected:?}"
        );
        assert!(page().last_click.is_none());

        // Also verify OS WM_LBUTTONDBLCLK path places exact pin cleanly.
        on_pointer(1560, 840, PointerKind::DblClick);
        let snap2 = snapshot();
        let expected2 = screen_to_map_coords(&snap2, 1920, 1080, k, 1560.0, 840.0);
        let pin2 = snap2.custom_pin.expect("custom pin placed by DblClick");
        assert!(
            (pin2[0] - expected2[0]).abs() < 0.05 && (pin2[1] - expected2[1]).abs() < 0.05,
            "pin2={pin2:?} expected2={expected2:?}"
        );

        let _ = close();
    }
}
