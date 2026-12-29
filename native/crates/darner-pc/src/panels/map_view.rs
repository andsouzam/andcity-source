//! Painter for the fullscreen interactive Leonida Map Atlas ([`crate::map::page`]).
//! Anchors HUD controls to true screen edges (16:9 & ultrawide-friendly), draws high-res map tiles,
//! center reticle, crosshair POI snap tag, and luminous D-Pad / mouse focus highlights.

use std::sync::OnceLock;

use crate::map::page::{HitAction, HitBox, LIST_ROWS, MapPageView, UiFocus};
use crate::map::{REGION_LABELS, map_k_for_size, rasterize_into, screen_coords};

use super::Pane;
use super::awards::Prompts;
use super::awards_glyphs::{PS_A, PS_B, PS_LB, PS_RB, SIDE, XB_A, XB_B, XB_LB, XB_RB, decode};
use super::f1::overlay::dfont::{Canvas, Face, Rgb};

const GLASS_BG: Rgb = (14, 16, 26);
const GLASS_BORDER: Rgb = (255, 255, 255);
const CARD_BG: Rgb = (24, 27, 42);
const HOVER_BG: Rgb = (44, 48, 72);
const SELECTED_BG: Rgb = (68, 34, 62);
const ACCENT: Rgb = (236, 72, 153);
const ACCENT_SOFT: Rgb = (244, 114, 182);
const CYAN: Rgb = (56, 224, 255);
const FG: Rgb = (244, 244, 248);
const MUTED: Rgb = (165, 173, 194);
const HALO: Rgb = (7, 9, 15);
const TRACK_BG: Rgb = (38, 42, 62);

/// Edge-anchored layout scaler (`vw` adapts naturally on 21:9 ultrawide without 320px floating inset).
#[derive(Clone, Copy)]
struct Fit {
    s: f32,
    vw: f32,
    vh: f32,
}

impl Fit {
    fn new(w: u32, h: u32) -> Self {
        let s = (h as f32 / 1080.0).min(w as f32 / 1280.0).max(0.5);
        Self { s, vw: w as f32 / s, vh: h as f32 / s }
    }

    fn px(self, v: f32) -> f32 {
        v * self.s
    }

    fn rect(self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let x0 = x * self.s;
        let y0 = y * self.s;
        (x0, y0, x0 + w * self.s, y0 + h * self.s)
    }

    fn face(self, size: f32, bold: bool) -> Face {
        Face::ui((size * self.s).round().max(10.0) as u32, bold)
    }
}

pub(crate) struct PaintedMap {
    pub pane: Pane,
    pub hit_boxes: Vec<HitBox>,
}

fn draw_halo_text_center(c: &mut Canvas, cx: i32, cy: i32, text: &str, face: Face, color: Rgb) {
    let (tw, th) = c.text_size(text, face);
    let (x, y) = (cx - tw / 2, cy - th / 2);
    for (dx, dy) in [(-1, -1), (1, -1), (-1, 1), (1, 1), (0, 1)] {
        c.text(x + dx, y + dy, text, face, HALO, 0);
    }
    c.text(x, y, text, face, color, 0);
}

#[allow(clippy::too_many_arguments)]
fn draw_pill_button(
    c: &mut Canvas,
    f: Fit,
    hits: &mut Vec<HitBox>,
    hover: Option<HitAction>,
    pad_focused: bool,
    action: HitAction,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    active: bool,
    accent: bool,
) {
    let r = f.rect(x, y, w, h);
    hits.push(HitBox { rect: [r.0, r.1, r.2, r.3], action });
    let hovered = hover == Some(action);
    let (bg, border, text_col, alpha) = if accent {
        let a = if hovered || pad_focused { 0.96 } else { 0.88 };
        ((88, 28, 66), ACCENT, (255, 240, 248), a)
    } else if active {
        (SELECTED_BG, ACCENT_SOFT, FG, 0.94)
    } else if hovered || pad_focused {
        (HOVER_BG, CYAN, FG, 0.92)
    } else {
        (GLASS_BG, GLASS_BORDER, MUTED, 0.86)
    };
    let draw_border = if pad_focused { CYAN } else { border };
    let border_alpha = if pad_focused { 0.98 } else if active || accent { 0.72 } else { 0.18 };
    let border_w = if pad_focused { f.px(2.4).max(2.0) } else { f.px(1.3).max(1.0) };
    c.round_rect(r, f.px(10.0), bg, bg, alpha, None);
    c.round_rect(r, f.px(10.0), draw_border, draw_border, border_alpha, Some(border_w));
    if pad_focused {
        let outer = (r.0 - f.px(2.5), r.1 - f.px(2.5), r.2 + f.px(2.5), r.3 + f.px(2.5));
        c.round_rect(outer, f.px(12.0), CYAN, CYAN, 0.32, Some(f.px(1.4).max(1.0)));
    }
    let face = f.face(17.5, active || accent || hovered || pad_focused);
    let fit_txt = c.fitted(label, face, (f.px(w) - f.px(16.0)) as i32);
    let (tw, _th) = c.text_size(fit_txt, face);
    let mid_x = ((r.0 + r.2) * 0.5 - tw as f32 * 0.5).round() as i32;
    let mid_y = ((r.1 + r.3) * 0.5).round() as i32;
    c.text_mid(mid_x, mid_y, fit_txt, face, text_col, false);
}

fn prompt_glyphs() -> &'static [Vec<u8>; 8] {
    static GLYPHS: OnceLock<[Vec<u8>; 8]> = OnceLock::new();
    GLYPHS.get_or_init(|| {
        let dec = |raw: &[u8]| decode(raw);
        [dec(XB_A), dec(XB_B), dec(XB_LB), dec(XB_RB), dec(PS_A), dec(PS_B), dec(PS_LB), dec(PS_RB)]
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_prompt_chip(
    c: &mut Canvas,
    f: Fit,
    mut x: f32,
    y: f32,
    badge: Option<&[u8]>,
    key_fallback: &str,
    label: &str,
) -> f32 {
    let mid_y = f.px(y + 16.0);
    if let Some(glyph) = badge {
        let side = f.px(26.0);
        let cur_x = f.px(x);
        c.image(glyph, SIDE, (cur_x, mid_y - side * 0.5, side), 0.0, false);
        x += 31.0;
    } else {
        let kface = f.face(13.5, true);
        let kw = (c.text_width(key_fallback, kface) as f32 / f.s).max(24.0) + 14.0;
        let kr = f.rect(x, y + 3.0, kw, 25.0);
        c.round_rect(kr, f.px(6.0), CARD_BG, CARD_BG, 0.92, None);
        c.round_rect(kr, f.px(6.0), GLASS_BORDER, GLASS_BORDER, 0.25, Some(1.0));
        let tw = c.text_width(key_fallback, kface);
        c.text_mid(((kr.0 + kr.2 - tw as f32) * 0.5).round() as i32, mid_y.round() as i32, key_fallback, kface, FG, false);
        x += kw + 6.0;
    }
    let label_face = f.face(15.0, false);
    let cur_x = f.px(x);
    let lw = c.text_mid(cur_x.round() as i32, mid_y.round() as i32, label, label_face, MUTED, false);
    x + lw as f32 / f.s + 16.0
}

fn draw_crosshair(c: &mut Canvas, f: Fit, view: &MapPageView, cx: f32, cy: f32) {
    let active = view.pad_ui || view.focus == UiFocus::Map;
    if !active && view.crosshair_poi.is_none() {
        return;
    }
    let snap_poi = view.crosshair_poi.is_some();
    let arm = f.px(if snap_poi { 14.0 } else { 11.0 });
    let gap = f.px(4.5);
    let thick = f.px(if snap_poi { 2.2 } else { 1.8 }).max(1.5);
    let col = if snap_poi { ACCENT_SOFT } else { CYAN };

    // Shadow outlines + crisp lines for crosshair ticks
    for &(x0, y0, x1, y1) in &[
        (cx - arm - gap, cy - thick * 0.5, cx - gap, cy + thick * 0.5),
        (cx + gap, cy - thick * 0.5, cx + arm + gap, cy + thick * 0.5),
        (cx - thick * 0.5, cy - arm - gap, cx + thick * 0.5, cy - gap),
        (cx - thick * 0.5, cy + gap, cx + thick * 0.5, cy + arm + gap),
    ] {
        c.round_rect((x0 - 1.0, y0 - 1.0, x1 + 1.0, y1 + 1.0), 1.0, HALO, HALO, 0.72, None);
        c.round_rect((x0, y0, x1, y1), 1.0, col, col, 0.96, None);
    }
    // Outer focus ring & center dot
    let ring = f.px(if snap_poi { 15.0 } else { 11.0 });
    c.round_rect((cx - ring, cy - ring, cx + ring, cy + ring), ring, col, col, 0.65, Some(f.px(1.5).max(1.0)));
    c.round_rect((cx - 2.0, cy - 2.0, cx + 2.0, cy + 2.0), 2.0, HALO, HALO, 0.9, None);
    c.round_rect((cx - 1.2, cy - 1.2, cx + 1.2, cy + 1.2), 1.2, FG, FG, 1.0, None);

    // Floating tag above/below reticle
    if let Some((_, name, kind)) = &view.crosshair_poi {
        let tag = format!("{name}  ·  {kind}");
        let face = f.face(15.0, true);
        let tw = c.text_width(&tag, face) as f32 + f.px(24.0);
        let bw = tw.clamp(f.px(150.0), f.px(420.0));
        let bh = f.px(32.0);
        let bx0 = cx - bw * 0.5;
        let by0 = (cy - ring - bh - f.px(10.0)).max(f.px(88.0));
        c.round_rect((bx0, by0, bx0 + bw, by0 + bh), f.px(9.0), GLASS_BG, GLASS_BG, 0.92, None);
        c.round_rect((bx0, by0, bx0 + bw, by0 + bh), f.px(9.0), ACCENT_SOFT, ACCENT_SOFT, 0.85, Some(1.3));
        let fit = c.fitted(&tag, face, (bw - f.px(16.0)) as i32);
        let ftw = c.text_width(fit, face);
        c.text_mid((cx - ftw as f32 * 0.5).round() as i32, (by0 + bh * 0.5).round() as i32, fit, face, FG, false);
    } else if let Some(cl) = view.crosshair_cluster {
        let count_s = crate::map::format_cluster_count(cl.count);
        let tag = if view.pt {
            format!("{count_s} locais  ·  [A] Aproximar")
        } else {
            format!("{count_s} POIs  ·  [A] Zoom in")
        };
        let face = f.face(14.0, true);
        let tw = c.text_width(&tag, face) as f32 + f.px(24.0);
        let bw = tw.clamp(f.px(160.0), f.px(360.0));
        let bh = f.px(28.0);
        let bx0 = cx - bw * 0.5;
        let by0 = (cy - ring - bh - f.px(10.0)).max(f.px(88.0));
        c.round_rect((bx0, by0, bx0 + bw, by0 + bh), f.px(8.0), GLASS_BG, GLASS_BG, 0.90, None);
        c.round_rect((bx0, by0, bx0 + bw, by0 + bh), f.px(8.0), CYAN, CYAN, 0.78, Some(1.2));
        let fit = c.fitted(&tag, face, (bw - f.px(16.0)) as i32);
        let ftw = c.text_width(fit, face);
        c.text_mid((cx - ftw as f32 * 0.5).round() as i32, (by0 + bh * 0.5).round() as i32, fit, face, FG, false);
    } else if view.pad_ui {
        let [gx, gy] = crate::map::map_to_game(view.crosshair_map[0], view.crosshair_map[1]);
        let _ = (gx, gy);
        let coord_txt = format!("X {:.0}  Y {:.0}", gx, gy);
        let face = f.face(12.5, true);
        let bw = c.text_width(&coord_txt, face) as f32 + f.px(20.0);
        let bh = f.px(24.0);
        let bx0 = cx - bw * 0.5;
        let by0 = cy + ring + f.px(10.0);
        c.round_rect((bx0, by0, bx0 + bw, by0 + bh), f.px(7.0), GLASS_BG, GLASS_BG, 0.82, None);
        let ftw = c.text_width(&coord_txt, face);
        c.text_mid((cx - ftw as f32 * 0.5).round() as i32, (by0 + bh * 0.5).round() as i32, &coord_txt, face, CYAN, false);
    }
}

pub(crate) fn paint(view: &MapPageView, picture: [u32; 2]) -> Option<PaintedMap> {
    if picture[0] < 640 || picture[1] < 360 {
        return None;
    }
    let [w, h] = picture;
    let f = Fit::new(w, h);
    let mut c = Canvas::new(w, h)?;
    let mut hits = Vec::with_capacity(32);

    // 1. Fullscreen High-Res Map Tile Layer + Cluster Bubble Count Labels
    let k = map_k_for_size(h);
    {
        let (dw, dh, bgra) = c.pixels_bgra_mut();
        rasterize_into(bgra, dw, dh, [0, 0, dw as i32, dh as i32], (0, 0), k, &view.snap);
    }
    for cl in crate::map::last_clusters() {
        if cl.sx < f.px(24.0) || cl.sx > w as f32 - f.px(24.0) || cl.sy < f.px(24.0) || cl.sy > h as f32 - f.px(24.0) {
            continue;
        }
        let lbl = crate::map::format_cluster_count(cl.count);
        let pt_sz = if cl.count >= 1000 { 13.0 } else if cl.count >= 100 { 14.0 } else { 15.0 };
        draw_halo_text_center(&mut c, cl.sx.round() as i32, cl.sy.round() as i32, &lbl, f.face(pt_sz, true), FG);
    }

    // 2. Top & Bottom Gradient Scrims
    c.shade((0.0, 0.0, w as f32, f.px(92.0)), (8, 10, 18), (8, 10, 18), 0.72, 0.0);
    c.shade((0.0, (h as f32 - f.px(88.0)).max(0.0), w as f32, h as f32), (8, 10, 18), (8, 10, 18), 0.0, 0.78);

    // 3. Regional Watermarks
    let sidebar_edge = if view.panel_open { f.px(470.0) } else { 0.0 };
    for &(label, mx, my, big) in REGION_LABELS {
        let [sx, sy] = screen_coords(&view.snap, w, h, k, mx, my);
        if sx < sidebar_edge.max(f.px(60.0)) || sx > w as f32 - f.px(60.0) || sy < f.px(88.0) || sy > h as f32 - f.px(90.0) {
            continue;
        }
        let face = f.face(if big { 19.0 } else { 15.0 }, true);
        let col = if view.snap.night {
            if big { (236, 224, 245) } else { (194, 212, 232) }
        } else if big {
            (255, 250, 246)
        } else {
            (226, 242, 252)
        };
        draw_halo_text_center(&mut c, sx.round() as i32, sy.round() as i32, label, face, col);
    }

    // 4. Center Crosshair & Snap Tooltip (over map canvas, under UI HUD cards)
    draw_crosshair(&mut c, f, view, w as f32 * 0.5, h as f32 * 0.5);

    // 5. Top Bar: Left Title Pill
    let pill = f.rect(24.0, 18.0, 430.0, 48.0);
    c.round_rect(pill, f.px(12.0), GLASS_BG, GLASS_BG, 0.88, None);
    c.round_rect(pill, f.px(12.0), GLASS_BORDER, GLASS_BORDER, 0.16, Some(1.0));
    c.round_rect(f.rect(40.0, 35.0, 14.0, 14.0), f.px(7.0), ACCENT, ACCENT, 1.0, None);
    let title = if view.pt { "ATLAS DE LEONIDA" } else { "LEONIDA ATLAS" };
    let tface = f.face(20.0, true);
    c.text_mid((pill.0 + f.px(42.0)).round() as i32, ((pill.1 + pill.3) * 0.5).round() as i32, title, tface, FG, false);
    let count_s = if view.pt { format!("{} locais", view.total) } else { format!("{} POIs", view.total) };
    let cface = f.face(15.0, true);
    c.text_mid((pill.2 - f.px(16.0)).round() as i32, ((pill.1 + pill.3) * 0.5).round() as i32, &count_s, cface, MUTED, true);

    // 6. Top Bar: Right-Aligned Controls (anchored to f.vw - 24; Web button removed)
    let gps_lbl = if view.snap.follow_player { "GPS ON" } else { "GPS OFF" };
    let style_lbl = if view.snap.night {
        if view.pt { "Noite" } else { "Night" }
    } else if view.pt {
        "Oficial"
    } else {
        "Official"
    };
    let fit_lbl = if view.pt { "Ajustar ilha" } else { "Fit Island" };
    let panel_lbl = if view.pt {
        if view.panel_open { "Ocultar Painel" } else { "Mostrar Painel" }
    } else if view.panel_open {
        "Hide Panel"
    } else {
        "Show Panel"
    };
    let back_lbl = if view.pt { "Voltar" } else { "Back" };

    let rx = f.vw - 24.0;
    let is_f = |target: UiFocus| view.pad_ui && view.focus == target;
    draw_pill_button(&mut c, f, &mut hits, view.hover, is_f(UiFocus::CloseBtn), HitAction::Close, rx - 156.0, 18.0, 156.0, 48.0, back_lbl, false, true);
    draw_pill_button(&mut c, f, &mut hits, view.hover, is_f(UiFocus::PanelBtn), HitAction::TogglePanel, rx - 332.0, 18.0, 166.0, 48.0, panel_lbl, view.panel_open, false);
    draw_pill_button(&mut c, f, &mut hits, view.hover, is_f(UiFocus::FitBtn), HitAction::FitIsland, rx - 486.0, 18.0, 144.0, 48.0, fit_lbl, false, false);
    draw_pill_button(&mut c, f, &mut hits, view.hover, is_f(UiFocus::StyleBtn), HitAction::ToggleStyle, rx - 604.0, 18.0, 108.0, 48.0, style_lbl, view.snap.night, false);
    draw_pill_button(&mut c, f, &mut hits, view.hover, is_f(UiFocus::GpsBtn), HitAction::ToggleGps, rx - 710.0, 18.0, 96.0, 48.0, gps_lbl, view.snap.follow_player, false);

    // 7. Floating Left Sidebar
    if view.panel_open {
        let (sx, sy, sw, sh) = (24.0, 84.0, 430.0, 904.0);
        let card = f.rect(sx, sy, sw, sh);
        c.round_rect(card, f.px(14.0), GLASS_BG, GLASS_BG, 0.90, None);
        c.round_rect(card, f.px(14.0), GLASS_BORDER, GLASS_BORDER, 0.14, Some(1.0));
        hits.push(HitBox { rect: [card.0, card.1, card.2, card.3], action: HitAction::SidebarBg });

        // 7a. Search Bar
        let search_r = f.rect(sx + 16.0, sy + 16.0, sw - 32.0, 44.0);
        let search_focused = is_f(UiFocus::SearchBox);
        let search_bg = if view.searching || search_focused { HOVER_BG } else { CARD_BG };
        let search_border = if view.searching || search_focused { CYAN } else { GLASS_BORDER };
        c.round_rect(search_r, f.px(10.0), search_bg, search_bg, 0.95, None);
        c.round_rect(
            search_r,
            f.px(10.0),
            search_border,
            search_border,
            if view.searching || search_focused { 0.92 } else { 0.18 },
            Some(if search_focused { 2.0 } else { 1.4 }),
        );
        let sface = f.face(17.0, false);
        let (search_disp, s_col) = if view.snap.search.is_empty() && !view.searching {
            (if view.pt { "Buscar local ou categoria (/)" } else { "Search location (/)" }.to_owned(), MUTED)
        } else if view.searching {
            (format!("{}|", view.snap.search), FG)
        } else {
            (view.snap.search.clone(), FG)
        };
        let max_search_w = (search_r.2 - search_r.0 - f.px(if view.snap.search.is_empty() { 24.0 } else { 62.0 })) as i32;
        let fitted_q = c.fitted(&search_disp, sface, max_search_w);
        c.text_mid((search_r.0 + f.px(14.0)).round() as i32, ((search_r.1 + search_r.3) * 0.5).round() as i32, fitted_q, sface, s_col, false);
        hits.push(HitBox { rect: [search_r.0, search_r.1, search_r.2 - if view.snap.search.is_empty() { 0.0 } else { f.px(40.0) }, search_r.3], action: HitAction::SearchBox });

        if !view.snap.search.is_empty() {
            let xr = f.rect(sx + sw - 52.0, sy + 22.0, 30.0, 32.0);
            let cf = is_f(UiFocus::ClearSearch);
            c.round_rect(xr, f.px(7.0), TRACK_BG, TRACK_BG, 0.92, None);
            if cf {
                c.round_rect(xr, f.px(7.0), CYAN, CYAN, 0.95, Some(2.0));
            }
            let xface = f.face(15.0, true);
            let xw = c.text_width("X", xface);
            c.text_mid(((xr.0 + xr.2 - xw as f32) * 0.5).round() as i32, ((xr.1 + xr.3) * 0.5).round() as i32, "X", xface, FG, false);
            hits.push(HitBox { rect: [xr.0, xr.1, xr.2, xr.3], action: HitAction::ClearSearch });
        }

        // 7b. Category Selector Bar (<  Category  >)
        let cat_y = sy + 74.0;
        let prev_r = f.rect(sx + 16.0, cat_y, 44.0, 42.0);
        let next_r = f.rect(sx + sw - 60.0, cat_y, 44.0, 42.0);
        for &(r, lbl, act, foc) in &[
            (prev_r, "<", HitAction::CategoryPrev, is_f(UiFocus::CategoryPrev)),
            (next_r, ">", HitAction::CategoryNext, is_f(UiFocus::CategoryNext)),
        ] {
            let bg = if foc || view.hover == Some(act) { HOVER_BG } else { CARD_BG };
            c.round_rect(r, f.px(9.0), bg, bg, 0.92, None);
            c.round_rect(
                r,
                f.px(9.0),
                if foc { CYAN } else { GLASS_BORDER },
                if foc { CYAN } else { GLASS_BORDER },
                if foc { 0.95 } else { 0.16 },
                Some(if foc { 2.2 } else { 1.0 }),
            );
            let aface = f.face(20.0, true);
            let aw = c.text_width(lbl, aface);
            c.text_mid(((r.0 + r.2 - aw as f32) * 0.5).round() as i32, ((r.1 + r.3) * 0.5).round() as i32, lbl, aface, FG, false);
            hits.push(HitBox { rect: [r.0, r.1, r.2, r.3], action: act });
        }
        let mid_r = f.rect(sx + 68.0, cat_y, sw - 136.0, 42.0);
        c.round_rect(mid_r, f.px(9.0), CARD_BG, CARD_BG, 0.85, None);
        let cat_face = f.face(16.5, true);
        let cat_fit = c.fitted(&view.cat_label, cat_face, (f.px(sw - 150.0)) as i32);
        let cw = c.text_width(cat_fit, cat_face);
        c.text_mid(((mid_r.0 + mid_r.2 - cw as f32) * 0.5).round() as i32, ((mid_r.1 + mid_r.3) * 0.5).round() as i32, cat_fit, cat_face, CYAN, false);

        // 7c. Scrollable POI List (`LIST_ROWS = 9` rows)
        let list_y = sy + 130.0;
        let row_h = 56.0;
        let row_gap = 6.0;
        let list_h = LIST_ROWS as f32 * (row_h + row_gap) - row_gap;
        let list_area = f.rect(sx + 16.0, list_y, sw - 38.0, list_h);
        hits.push(HitBox { rect: [list_area.0, list_area.1, list_area.2, list_area.3], action: HitAction::ScrollListArea });

        if view.rows.is_empty() {
            let empty_msg = if view.pt { "Nenhum local encontrado" } else { "No matching locations" };
            let eface = f.face(17.0, false);
            c.text((list_area.0 + f.px(12.0)).round() as i32, (list_area.1 + f.px(24.0)).round() as i32, empty_msg, eface, MUTED, 0);
        } else {
            let pface = f.face(16.5, true);
            let subface = f.face(13.5, false);
            for (i, row) in view.rows.iter().enumerate() {
                let ry = list_y + i as f32 * (row_h + row_gap);
                let rr = f.rect(sx + 16.0, ry, sw - 42.0, row_h);
                let selected = view.selected_row == Some(i);
                let pad_row = is_f(UiFocus::PoiRow(i));
                let hovered = view.hover == Some(HitAction::PoiRow(i));
                let bg = if selected { SELECTED_BG } else if pad_row || hovered { HOVER_BG } else { CARD_BG };
                c.round_rect(rr, f.px(9.0), bg, bg, if selected || pad_row { 0.94 } else { 0.80 }, None);
                if pad_row {
                    c.round_rect(rr, f.px(9.0), CYAN, CYAN, 0.95, Some(2.2));
                } else if selected {
                    c.round_rect(rr, f.px(9.0), ACCENT, ACCENT, 0.78, Some(1.4));
                }

                let dot = f.rect(sx + 28.0, ry + 21.0, 12.0, 12.0);
                let dot_rgb = (row.rgb[0], row.rgb[1], row.rgb[2]);
                c.round_rect(dot, f.px(6.0), dot_rgb, dot_rgb, 1.0, None);

                let right_txt = row.dist_meters.map(|d| if d >= 1000 { format!("{:.1}km", d as f32 / 1000.0) } else { format!("{d}m") }).unwrap_or_default();
                let rw = c.text_width(&right_txt, subface);
                let name_room = (rr.2 - rr.0 - f.px(44.0) - rw as f32 - f.px(12.0)) as i32;
                let nfit = c.fitted(&row.name, pface, name_room);
                c.text((rr.0 + f.px(32.0)).round() as i32, (rr.1 + f.px(8.0)).round() as i32, nfit, pface, FG, 0);
                let kfit = c.fitted(&row.kind_name, subface, name_room);
                c.text((rr.0 + f.px(32.0)).round() as i32, (rr.1 + f.px(31.0)).round() as i32, kfit, subface, MUTED, 0);
                c.text_right((rr.2 - f.px(10.0)).round() as i32, (rr.1 + f.px(18.0)).round() as i32, &right_txt, subface, if selected { ACCENT_SOFT } else { CYAN }, 0);

                hits.push(HitBox { rect: [rr.0, rr.1, rr.2, rr.3], action: HitAction::PoiRow(i) });
            }
        }

        // Scrollbar
        if view.total > LIST_ROWS {
            let track = f.rect(sx + sw - 20.0, list_y, 6.0, list_h);
            c.round_rect(track, f.px(3.0), TRACK_BG, TRACK_BG, 0.85, None);
            let track_h = track.3 - track.1;
            let thumb_h = (track_h * (LIST_ROWS as f32 / view.total as f32)).max(f.px(28.0)).min(track_h);
            let frac = view.scroll as f32 / view.total.saturating_sub(LIST_ROWS).max(1) as f32;
            let ty = track.1 + (track_h - thumb_h) * frac.clamp(0.0, 1.0);
            c.round_rect((track.0, ty, track.2, ty + thumb_h), f.px(3.0), ACCENT, ACCENT, 0.90, None);
        }

        // 7d. Selected Target & Teleport Action Card
        let card_y = sy + sh - 204.0;
        let tcard = f.rect(sx + 16.0, card_y, sw - 32.0, 188.0);
        c.round_rect(tcard, f.px(12.0), CARD_BG, CARD_BG, 0.92, None);
        c.round_rect(tcard, f.px(12.0), GLASS_BORDER, GLASS_BORDER, 0.14, Some(1.0));

        let head_lbl = if view.pt { "DESTINO SELECIONADO" } else { "SELECTED DESTINATION" };
        c.text((tcard.0 + f.px(14.0)).round() as i32, (tcard.1 + f.px(12.0)).round() as i32, head_lbl, f.face(13.0, true), ACCENT_SOFT, 0);

        if let Some(title) = &view.target_title {
            let tface = f.face(21.0, true);
            let tfit = c.fitted(title, tface, (f.px(sw - 64.0)) as i32);
            c.text((tcard.0 + f.px(14.0)).round() as i32, (tcard.1 + f.px(34.0)).round() as i32, tfit, tface, FG, 0);
            if let Some(sub) = &view.target_sub {
                let bface = f.face(14.5, false);
                let bfit = c.fitted(sub, bface, (f.px(sw - 64.0)) as i32);
                c.text((tcard.0 + f.px(14.0)).round() as i32, (tcard.1 + f.px(64.0)).round() as i32, bfit, bface, MUTED, 0);
            }
        } else {
            let hint = if view.pt {
                "Mova a mira pelo analógico + [A], ou escolha na lista."
            } else {
                "Pan crosshair with sticks + [A], or pick from the list."
            };
            let hfit = c.fitted(hint, f.face(15.0, false), (f.px(sw - 60.0)) as i32);
            c.text((tcard.0 + f.px(14.0)).round() as i32, (tcard.1 + f.px(42.0)).round() as i32, hfit, f.face(15.0, false), MUTED, 0);
        }

        let tp_lbl = if view.pt { "Teleportar" } else { "Teleport" };
        let clr_lbl = if view.pt { "Limpar" } else { "Clear" };
        let tp_w = if view.target_title.is_some() { sw - 160.0 } else { sw - 60.0 };
        draw_pill_button(&mut c, f, &mut hits, view.hover, is_f(UiFocus::TeleportBtn), HitAction::Teleport, sx + 30.0, card_y + 126.0, tp_w, 48.0, tp_lbl, false, view.target_title.is_some());
        if view.target_title.is_some() {
            draw_pill_button(&mut c, f, &mut hits, view.hover, is_f(UiFocus::ClearTargetBtn), HitAction::ClearTarget, sx + 30.0 + tp_w + 10.0, card_y + 126.0, 86.0, 48.0, clr_lbl, false, false);
        }
    }

    // 8. Bottom-Right Zoom Pill (edge anchored to f.vw - 24)
    let zx = f.vw - 216.0;
    let zy = f.vh - 66.0;
    let zbox = f.rect(zx, zy, 192.0, 48.0);
    c.round_rect(zbox, f.px(11.0), GLASS_BG, GLASS_BG, 0.88, None);
    c.round_rect(zbox, f.px(11.0), GLASS_BORDER, GLASS_BORDER, 0.16, Some(1.0));
    draw_pill_button(&mut c, f, &mut hits, view.hover, is_f(UiFocus::ZoomOutBtn), HitAction::ZoomOut, zx + 8.0, zy + 7.0, 42.0, 34.0, "-", false, false);
    let zoom_s = format!("{:.1}x", view.snap.zoom);
    let zface = f.face(16.0, true);
    let zw = c.text_width(&zoom_s, zface);
    c.text_mid((f.px(zx + 96.0) - zw as f32 * 0.5).round() as i32, f.px(zy + 24.0).round() as i32, &zoom_s, zface, FG, false);
    draw_pill_button(&mut c, f, &mut hits, view.hover, is_f(UiFocus::ZoomInBtn), HitAction::ZoomIn, zx + 142.0, zy + 7.0, 42.0, 34.0, "+", false, false);

    // 9. Status Banner
    if let Some(msg) = &view.banner {
        let bface = f.face(17.5, true);
        let bw = ((c.text_width(msg, bface) as f32 / f.s) + 48.0).clamp(240.0, 680.0);
        let br = f.rect((f.vw - bw) * 0.5, 22.0, bw, 42.0);
        c.round_rect(br, f.px(10.0), (18, 22, 34), (18, 22, 34), 0.94, None);
        c.round_rect(br, f.px(10.0), CYAN, CYAN, 0.65, Some(1.3));
        let fit = c.fitted(msg, bface, (br.2 - br.0 - f.px(20.0)) as i32);
        let tw = c.text_width(fit, bface);
        c.text_mid(((br.0 + br.2 - tw as f32) * 0.5).round() as i32, ((br.1 + br.3) * 0.5).round() as i32, fit, bface, FG, false);
    }

    // 10. Bottom Prompt Legend Strip
    let py = f.vh - 50.0;
    let px_start = if view.panel_open && f.vw < 2100.0 { 476.0 } else { 32.0 };
    let mut px = px_start;
    let glyphs = prompt_glyphs();
    let (a_g, b_g, lb_g, rb_g) = match view.prompts {
        Prompts::Xbox => (Some(glyphs[0].as_slice()), Some(glyphs[1].as_slice()), Some(glyphs[2].as_slice()), Some(glyphs[3].as_slice())),
        Prompts::PlayStation => (Some(glyphs[4].as_slice()), Some(glyphs[5].as_slice()), Some(glyphs[6].as_slice()), Some(glyphs[7].as_slice())),
        Prompts::Keys => (None, None, None, None),
    };
    let is_pad = view.prompts != Prompts::Keys;
    let move_lbl = if view.pt { "Mover mapa" } else { "Pan Map" };
    let dpad_lbl = if view.pt { "Filtros / UI" } else { "Filters / UI" };
    let zoom_lbl = if view.pt { "Zoom" } else { "Zoom" };
    let gps_p = if view.pt { "GPS" } else { "GPS" };
    let panel_p = if view.pt { "Painel" } else { "Panel" };

    if view.pt {
        px = draw_prompt_chip(&mut c, f, px, py, b_g, "Esc", "Voltar");
        if is_pad {
            px = draw_prompt_chip(&mut c, f, px, py, None, "L/R", move_lbl);
            px = draw_prompt_chip(&mut c, f, px, py, a_g, "Enter", if view.focus == UiFocus::Map { "Marcar / TP" } else { "Confirmar" });
            px = draw_prompt_chip(&mut c, f, px, py, None, "Setas", dpad_lbl);
            px = draw_prompt_chip(&mut c, f, px, py, lb_g, "Q", "");
            px = draw_prompt_chip(&mut c, f, px - 12.0, py, rb_g, "E", "Categoria");
            px = draw_prompt_chip(&mut c, f, px, py, None, "LT/RT", zoom_lbl);
            px = draw_prompt_chip(&mut c, f, px, py, None, "X", gps_p);
            let _ = draw_prompt_chip(&mut c, f, px, py, None, "Y", panel_p);
        } else {
            px = draw_prompt_chip(&mut c, f, px, py, None, "Arrastar", move_lbl);
            px = draw_prompt_chip(&mut c, f, px, py, a_g, "Click / Enter", "Marcar / TP");
            px = draw_prompt_chip(&mut c, f, px, py, lb_g, "Q/E", "Categoria");
            px = draw_prompt_chip(&mut c, f, px, py, None, "Scroll", zoom_lbl);
            px = draw_prompt_chip(&mut c, f, px, py, None, "G", gps_p);
            px = draw_prompt_chip(&mut c, f, px, py, None, "N", "Dia/Noite");
            let _ = draw_prompt_chip(&mut c, f, px, py, None, "M", panel_p);
        }
    } else {
        px = draw_prompt_chip(&mut c, f, px, py, b_g, "Esc", "Back");
        if is_pad {
            px = draw_prompt_chip(&mut c, f, px, py, None, "L/R", move_lbl);
            px = draw_prompt_chip(&mut c, f, px, py, a_g, "Enter", if view.focus == UiFocus::Map { "Pin / TP" } else { "Select" });
            px = draw_prompt_chip(&mut c, f, px, py, None, "D-Pad", dpad_lbl);
            px = draw_prompt_chip(&mut c, f, px, py, lb_g, "Q", "");
            px = draw_prompt_chip(&mut c, f, px - 12.0, py, rb_g, "E", "Category");
            px = draw_prompt_chip(&mut c, f, px, py, None, "LT/RT", zoom_lbl);
            px = draw_prompt_chip(&mut c, f, px, py, None, "X", gps_p);
            let _ = draw_prompt_chip(&mut c, f, px, py, None, "Y", panel_p);
        } else {
            px = draw_prompt_chip(&mut c, f, px, py, None, "Drag", move_lbl);
            px = draw_prompt_chip(&mut c, f, px, py, a_g, "Click / Enter", "Pin / TP");
            px = draw_prompt_chip(&mut c, f, px, py, lb_g, "Q/E", "Category");
            px = draw_prompt_chip(&mut c, f, px, py, None, "Scroll", zoom_lbl);
            px = draw_prompt_chip(&mut c, f, px, py, None, "G", gps_p);
            px = draw_prompt_chip(&mut c, f, px, py, None, "N", "Day/Night");
            let _ = draw_prompt_chip(&mut c, f, px, py, None, "M", panel_p);
        }
    }

    // 11. Convert Canvas BGRA to opaque `Pane` texels (`0xFF_RR_GG_BB`)
    let (_, _, bgra) = c.pixels_bgra_mut();
    let mut texels = Vec::with_capacity((w as usize) * (h as usize));
    texels.extend(bgra.chunks_exact(4).map(|px| u32::from_le_bytes([px[0], px[1], px[2], 0xFF])));

    Some(PaintedMap { pane: Pane { at: [0, 0], size: [w, h], texels }, hit_boxes: hits })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{PoiRowInfo, snapshot};

    #[test]
    fn fullscreen_map_covers_entire_viewport_opaquely_with_hitboxes() {
        let snap = snapshot();
        let view = MapPageView {
            cat_label: "All (100)".into(),
            total: snap.filtered.len(),
            scroll: 0,
            rows: vec![PoiRowInfo {
                poi_idx: 0,
                name: "Ocean Beach".into(),
                kind_name: "District".into(),
                rgb: [236, 72, 153],
                dist_meters: Some(420),
                x: 100.0,
                y: 200.0,
            }],
            selected_row: Some(0),
            target_title: Some("Ocean Beach".into()),
            target_sub: Some("District · Leonida".into()),
            searching: false,
            panel_open: true,
            banner: None,
            hover: None,
            focus: UiFocus::GpsBtn,
            crosshair_poi: None,
            crosshair_cluster: None,
            crosshair_map: [240.0, 220.0],
            prompts: Prompts::Xbox,
            pad_ui: true,
            pt: false,
            rev: 1,
            snap,
        };
        let painted = paint(&view, [2560, 1080]).expect("fullscreen painted map");
        assert_eq!(painted.pane.size, [2560, 1080]);
        assert_eq!(painted.pane.texels.len(), 2560 * 1080);
        assert!(painted.pane.texels.iter().all(|&t| (t >> 24) == 0xFF));
        assert!(painted.hit_boxes.iter().any(|h| h.action == HitAction::Close));
        assert!(painted.hit_boxes.iter().any(|h| h.action == HitAction::Teleport));
        assert!(painted.hit_boxes.iter().any(|h| h.action == HitAction::PoiRow(0)));
        assert!(!painted.hit_boxes.iter().any(|h| matches!(h.action, HitAction::ToggleStyle) && h.rect[2] < 10.0));
    }
}
