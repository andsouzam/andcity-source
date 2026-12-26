//! Painter for the fullscreen interactive Leonida Map Atlas ([`crate::map::page`]).
//!
//! Covers the entire viewport `[0, 0]..[w, h]` opaquely over the Pause Menu (or over the F1 menu when
//! toggled to fullscreen): real day/night satellite map rasterized via `map::rasterize_into`, crisp
//! GDI region labels (`Vice City`, `Port Gellhorn`, `Lake Leonida`, ...), and sleek floating glass
//! controls inspired by our `vice-mapa` web atlas.

use std::sync::OnceLock;

use crate::map::page::{HitAction, HitBox, LIST_ROWS, MapPageView};
use crate::map::{REGION_LABELS, map_k_for_size, rasterize_into, screen_coords};

use super::Pane;
use super::awards::Prompts;
use super::awards_glyphs::{PS_A, PS_B, PS_LB, PS_RB, SIDE, XB_A, XB_B, XB_LB, XB_RB, decode};
use super::f1::overlay::dfont::{Canvas, Face, Rgb};

const GRID: (f32, f32) = (1920.0, 1080.0);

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

#[derive(Clone, Copy)]
struct Fit {
    s: f32,
    ox: f32,
    oy: f32,
}

impl Fit {
    fn new(w: u32, h: u32) -> Self {
        let s = (w as f32 / GRID.0).min(h as f32 / GRID.1);
        Self {
            s,
            ox: (w as f32 - GRID.0 * s) * 0.5,
            oy: (h as f32 - GRID.1 * s) * 0.5,
        }
    }

    fn px(self, v: f32) -> f32 {
        v * self.s
    }

    fn rect(self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let x0 = self.ox + x * self.s;
        let y0 = self.oy + y * self.s;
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
    let x = cx - tw / 2;
    let y = cy - th / 2;
    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (1, 1)] {
        c.text(x + dx, y + dy, text, face, HALO, 0);
    }
    c.text(x, y, text, face, color, 0);
}

fn draw_pill_button(
    c: &mut Canvas,
    f: Fit,
    hits: &mut Vec<HitBox>,
    hover: Option<HitAction>,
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
    let is_hover = hover == Some(action);
    let bg = if accent {
        ACCENT
    } else if active {
        (22, 62, 78)
    } else if is_hover {
        HOVER_BG
    } else {
        GLASS_BG
    };
    let border = if accent {
        ACCENT_SOFT
    } else if active {
        CYAN
    } else {
        GLASS_BORDER
    };
    let alpha = if accent { 0.94 } else if is_hover { 0.92 } else { 0.84 };
    c.round_rect(r, f.px(10.0), bg, bg, alpha, None);
    c.round_rect(r, f.px(10.0), border, border, if active || accent { 0.72 } else { 0.16 }, Some(f.px(1.3).max(1.0)));

    let face = f.face(17.0, true);
    let fit_txt = c.fitted(label, face, (f.px(w) - f.px(16.0)) as i32);
    let (tw, _th) = c.text_size(fit_txt, face);
    let mid_y = ((r.1 + r.3) * 0.5).round() as i32;
    let mid_x = (((r.0 + r.2) * 0.5) - tw as f32 * 0.5).round() as i32;
    let text_col = if accent { (255, 255, 255) } else if active { CYAN } else { FG };
    c.text_mid(mid_x, mid_y, fit_txt, face, text_col, false);

    hits.push(HitBox { rect: [r.0, r.1, r.2, r.3], action });
}

fn prompt_glyphs() -> &'static [Vec<u8>; 8] {
    static GLYPHS: OnceLock<[Vec<u8>; 8]> = OnceLock::new();
    GLYPHS.get_or_init(|| {
        [
            decode(XB_A),
            decode(XB_B),
            decode(XB_LB),
            decode(XB_RB),
            decode(PS_A),
            decode(PS_B),
            decode(PS_LB),
            decode(PS_RB),
        ]
    })
}

fn draw_prompt_chip(c: &mut Canvas, f: Fit, mut x: f32, y: f32, badge: Option<&[u8]>, key_fallback: &str, label: &str) -> f32 {
    let label_face = f.face(16.0, false);
    let mut cur_x = f.ox + x * f.s;
    let mid_y = f.oy + (y + 15.0) * f.s;

    if let Some(glyph) = badge {
        let side = f.px(26.0);
        c.image(glyph, SIDE, (cur_x, mid_y - side * 0.5, side), 0.0, false);
        cur_x += side + f.px(6.0);
    } else {
        let kface = f.face(14.0, true);
        let kw = (c.text_width(key_fallback, kface) as f32 / f.s).max(24.0) + 14.0;
        let kr = (cur_x, mid_y - f.px(12.0), cur_x + kw * f.s, mid_y + f.px(12.0));
        c.round_rect(kr, f.px(6.0), CARD_BG, CARD_BG, 0.92, None);
        c.round_rect(kr, f.px(6.0), GLASS_BORDER, GLASS_BORDER, 0.25, Some(1.0));
        let tw = c.text_width(key_fallback, kface);
        c.text_mid(((kr.0 + kr.2 - tw as f32) * 0.5).round() as i32, mid_y.round() as i32, key_fallback, kface, FG, false);
        cur_x = kr.2 + f.px(7.0);
    }

    let lw = c.text_mid(cur_x.round() as i32, mid_y.round() as i32, label, label_face, MUTED, false);
    cur_x += lw as f32 + f.px(18.0);
    x = (cur_x - f.ox) / f.s;
    x
}

/// Renders the entire `[0, 0]..[picture[0], picture[1]]` opaque fullscreen Leonida atlas pane.
pub(crate) fn paint(view: &MapPageView, picture: [u32; 2]) -> Option<PaintedMap> {
    let [w, h] = picture;
    if w < 480 || h < 270 {
        return None;
    }

    let mut c = Canvas::new(w, h)?;
    let f = Fit::new(w, h);
    let mut hits = Vec::with_capacity(28);
    let pt = view.snap.pt;

    // 1. Fullscreen satellite Leonida map (`[0, 0] .. [w, h]`)
    {
        let (dw, dh, bgra) = c.pixels_bgra_mut();
        let k = map_k_for_size(dh);
        rasterize_into(bgra, dw, dh, [0, 0, dw as i32, dh as i32], (0, 0), k, &view.snap);
    }

    // 2. Subtle top & bottom gradient scrims so floating HUD reads cleanly without hiding map
    c.shade((0.0, 0.0, w as f32, f.px(92.0)), (8, 10, 18), (8, 10, 18), 0.70, 0.0);
    c.shade((0.0, (h as f32 - f.px(84.0)).max(0.0), w as f32, h as f32), (8, 10, 18), (8, 10, 18), 0.0, 0.76);

    // 3. Real Leonida region labels anchored cleanly to satellite coordinates
    let k = map_k_for_size(h);
    let min_x_visible = if view.panel_open { f.ox + f.px(440.0) } else { 20.0 };
    for &(name, rx, ry, major) in REGION_LABELS {
        if !major && view.snap.zoom < 1.15 {
            continue;
        }
        let [sx, sy] = screen_coords(&view.snap, w, h, k, rx, ry);
        if sx < min_x_visible || sx > w as f32 - 30.0 || sy < f.px(88.0) || sy > h as f32 - f.px(74.0) {
            continue;
        }
        let size = if major { (19.0 + view.snap.zoom * 1.4).min(26.0) } else { 15.0 };
        let col = if major { (248, 245, 252) } else { (214, 224, 242) };
        let face = f.face(size, true);
        draw_halo_text_center(&mut c, sx.round() as i32, sy.round() as i32, name, face, col);
    }

    // 4. Floating Header Brand Pill (top-left)
    {
        let pill = f.rect(24.0, 18.0, 404.0, 48.0);
        c.round_rect(pill, f.px(12.0), GLASS_BG, GLASS_BG, 0.88, None);
        c.round_rect(pill, f.px(12.0), GLASS_BORDER, GLASS_BORDER, 0.16, Some(1.0));
        c.round_rect(f.rect(40.0, 35.0, 14.0, 14.0), f.px(7.0), ACCENT, ACCENT, 1.0, None);
        let title = if pt { "MAPA DE LEONIDA" } else { "LEONIDA ATLAS" };
        let tface = f.face(19.0, true);
        c.text_mid((pill.0 + f.px(42.0)).round() as i32, ((pill.1 + pill.3) * 0.5).round() as i32, title, tface, FG, false);
        let count_s = if pt {
            format!("{} locais", view.total_filtered)
        } else {
            format!("{} POIs", view.total_filtered)
        };
        let cface = f.face(15.0, false);
        c.text_mid((pill.2 - f.px(16.0)).round() as i32, ((pill.1 + pill.3) * 0.5).round() as i32, &count_s, cface, MUTED, true);
    }

    // 5. Floating Action Bar (top-right inside 1920x1080 virtual Fit frame)
    {
        let gps_lbl = if pt { "GPS" } else { "GPS" };
        let style_lbl = if view.snap.night {
            if pt { "Noite" } else { "Night" }
        } else if pt {
            "Dia"
        } else {
            "Day"
        };
        let fit_lbl = if pt { "Ajustar Ilha" } else { "Fit Island" };
        let panel_lbl = if pt {
            if view.panel_open { "Ocultar Painel" } else { "Painel" }
        } else if view.panel_open {
            "Hide Panel"
        } else {
            "Panel"
        };
        let web_lbl = "Web";
        let back_lbl = if pt { "Voltar" } else { "Back" };

        draw_pill_button(&mut c, f, &mut hits, view.hover, HitAction::ToggleGps, 1086.0, 18.0, 96.0, 48.0, gps_lbl, view.snap.follow_player, false);
        draw_pill_button(&mut c, f, &mut hits, view.hover, HitAction::ToggleStyle, 1192.0, 18.0, 108.0, 48.0, style_lbl, view.snap.night, false);
        draw_pill_button(&mut c, f, &mut hits, view.hover, HitAction::FitIsland, 1310.0, 18.0, 142.0, 48.0, fit_lbl, false, false);
        draw_pill_button(&mut c, f, &mut hits, view.hover, HitAction::TogglePanel, 1462.0, 18.0, 162.0, 48.0, panel_lbl, view.panel_open, false);
        draw_pill_button(&mut c, f, &mut hits, view.hover, HitAction::OpenWeb, 1634.0, 18.0, 96.0, 48.0, web_lbl, false, false);
        draw_pill_button(&mut c, f, &mut hits, view.hover, HitAction::Close, 1740.0, 18.0, 156.0, 48.0, back_lbl, false, true);
    }

    // 6. Collapsible Left Atlas Glass Sidebar
    if view.panel_open {
        let sx = 24.0;
        let sy = 80.0;
        let sw = 404.0;
        let sh = 918.0;
        let card = f.rect(sx, sy, sw, sh);
        c.round_rect(card, f.px(14.0), GLASS_BG, GLASS_BG, 0.90, None);
        c.round_rect(card, f.px(14.0), GLASS_BORDER, GLASS_BORDER, 0.14, Some(1.0));
        hits.push(HitBox { rect: [card.0, card.1, card.2, card.3], action: HitAction::SidebarBg });

        // 6a. Search Input Box
        let search_r = f.rect(sx + 16.0, sy + 16.0, sw - 32.0, 46.0);
        let search_bg = if view.searching { (32, 36, 58) } else { CARD_BG };
        let search_border = if view.searching { ACCENT } else { GLASS_BORDER };
        c.round_rect(search_r, f.px(10.0), search_bg, search_bg, 0.95, None);
        c.round_rect(search_r, f.px(10.0), search_border, search_border, if view.searching { 0.85 } else { 0.18 }, Some(1.4));
        let sface = f.face(17.0, false);
        let search_disp = if view.snap.search.is_empty() && !view.searching {
            if pt { "/  Buscar local, estrada, segredo..." } else { "/  Search POI, district, secret..." }.to_owned()
        } else if view.searching {
            format!("{}|", view.snap.search)
        } else {
            view.snap.search.clone()
        };
        let s_col = if view.snap.search.is_empty() && !view.searching { MUTED } else { FG };
        let max_search_w = (f.px(sw - 76.0)) as i32;
        let fitted_q = c.fitted(&search_disp, sface, max_search_w);
        c.text_mid((search_r.0 + f.px(14.0)).round() as i32, ((search_r.1 + search_r.3) * 0.5).round() as i32, fitted_q, sface, s_col, false);
        hits.push(HitBox { rect: [search_r.0, search_r.1, search_r.2 - if view.snap.search.is_empty() { 0.0 } else { f.px(40.0) }, search_r.3], action: HitAction::SearchBox });

        if !view.snap.search.is_empty() {
            let xr = (search_r.2 - f.px(36.0), search_r.1 + f.px(6.0), search_r.2 - f.px(6.0), search_r.3 - f.px(6.0));
            c.round_rect(xr, f.px(7.0), TRACK_BG, TRACK_BG, 0.90, None);
            let xface = f.face(15.0, true);
            let xw = c.text_width("X", xface);
            c.text_mid(((xr.0 + xr.2 - xw as f32) * 0.5).round() as i32, ((xr.1 + xr.3) * 0.5).round() as i32, "X", xface, FG, false);
            hits.push(HitBox { rect: [xr.0, xr.1, xr.2, xr.3], action: HitAction::ClearSearch });
        }

        // 6b. Category Stepper Row (`◀  Category (count)  ▶`)
        let cat_y = sy + 76.0;
        let cat_h = 42.0;
        let prev_r = f.rect(sx + 16.0, cat_y, 44.0, cat_h);
        let next_r = f.rect(sx + sw - 60.0, cat_y, 44.0, cat_h);
        let mid_r = f.rect(sx + 66.0, cat_y, sw - 132.0, cat_h);
        for &(r, lbl, act) in &[(prev_r, "<", HitAction::CategoryPrev), (next_r, ">", HitAction::CategoryNext)] {
            let bg = if view.hover == Some(act) { HOVER_BG } else { CARD_BG };
            c.round_rect(r, f.px(9.0), bg, bg, 0.92, None);
            c.round_rect(r, f.px(9.0), GLASS_BORDER, GLASS_BORDER, 0.16, Some(1.0));
            let aface = f.face(18.0, true);
            let aw = c.text_width(lbl, aface);
            c.text_mid(((r.0 + r.2 - aw as f32) * 0.5).round() as i32, ((r.1 + r.3) * 0.5).round() as i32, lbl, aface, FG, false);
            hits.push(HitBox { rect: [r.0, r.1, r.2, r.3], action: act });
        }
        c.round_rect(mid_r, f.px(9.0), CARD_BG, CARD_BG, 0.85, None);
        let cat_face = f.face(16.0, true);
        let cat_fit = c.fitted(&view.cat_label, cat_face, (f.px(sw - 150.0)) as i32);
        let cw = c.text_width(cat_fit, cat_face);
        c.text_mid(((mid_r.0 + mid_r.2 - cw as f32) * 0.5).round() as i32, ((mid_r.1 + mid_r.3) * 0.5).round() as i32, cat_fit, cat_face, CYAN, false);

        // 6c. Scrollable POI List (`LIST_ROWS = 9` rows)
        let list_y = sy + 134.0;
        let row_h = 56.0;
        let row_gap = 6.0;
        let list_area = f.rect(sx + 16.0, list_y, sw - 32.0, LIST_ROWS as f32 * (row_h + row_gap));
        hits.push(HitBox { rect: [list_area.0, list_area.1, list_area.2, list_area.3], action: HitAction::ScrollListArea });

        if view.rows.is_empty() {
            let empty_msg = if pt { "Nenhum local encontrado para este filtro." } else { "No locations match this filter." };
            let eface = f.face(17.0, false);
            c.text((list_area.0 + f.px(12.0)).round() as i32, (list_area.1 + f.px(24.0)).round() as i32, empty_msg, eface, MUTED, 0);
        } else {
            let pface = f.face(17.0, true);
            let subface = f.face(14.0, false);
            for (i, row) in view.rows.iter().enumerate() {
                let ry = list_y + i as f32 * (row_h + row_gap);
                let rr = f.rect(sx + 16.0, ry, sw - 46.0, row_h);
                let selected = view.snap.selected_poi == Some(row.poi_idx);
                let hovered = view.hover == Some(HitAction::PoiRow(i));
                let bg = if selected { SELECTED_BG } else if hovered { HOVER_BG } else { CARD_BG };
                c.round_rect(rr, f.px(9.0), bg, bg, if selected { 0.94 } else { 0.80 }, None);
                if selected {
                    c.round_rect(rr, f.px(9.0), ACCENT, ACCENT, 0.78, Some(1.4));
                }
                // Color category dot
                let dot = f.rect(sx + 28.0, ry + 22.0, 12.0, 12.0);
                let dot_rgb = (row.rgb[0], row.rgb[1], row.rgb[2]);
                c.round_rect(dot, f.px(6.0), dot_rgb, dot_rgb, 1.0, None);

                let right_txt = row
                    .dist_meters
                    .map_or_else(|| format!("({:.0}, {:.0})", row.x, row.y), |m| format!("{m} m"));
                let rw = c.text_width(&right_txt, subface);
                let name_room = (f.px(sw - 118.0) - rw as f32).max(f.px(100.0)) as i32;
                let nfit = c.fitted(&row.name, pface, name_room);
                c.text((rr.0 + f.px(32.0)).round() as i32, (rr.1 + f.px(8.0)).round() as i32, nfit, pface, FG, 0);
                let kfit = c.fitted(&row.kind_name, subface, name_room);
                c.text((rr.0 + f.px(32.0)).round() as i32, (rr.1 + f.px(31.0)).round() as i32, kfit, subface, MUTED, 0);
                c.text_right((rr.2 - f.px(10.0)).round() as i32, (rr.1 + f.px(18.0)).round() as i32, &right_txt, subface, if selected { ACCENT_SOFT } else { CYAN }, 0);

                hits.push(HitBox { rect: [rr.0, rr.1, rr.2, rr.3], action: HitAction::PoiRow(i) });
            }

            // Scrollbar track & thumb
            if view.total_filtered > LIST_ROWS {
                let track = f.rect(sx + sw - 22.0, list_y, 6.0, LIST_ROWS as f32 * (row_h + row_gap) - row_gap);
                c.round_rect(track, f.px(3.0), TRACK_BG, TRACK_BG, 0.85, None);
                let track_h = track.3 - track.1;
                let thumb_h = (track_h * (LIST_ROWS as f32 / view.total_filtered as f32)).max(f.px(26.0));
                let frac = view.scroll as f32 / (view.total_filtered - LIST_ROWS).max(1) as f32;
                let ty = track.1 + (track_h - thumb_h) * frac.clamp(0.0, 1.0);
                c.round_rect((track.0, ty, track.2, ty + thumb_h), f.px(3.0), ACCENT, ACCENT, 0.90, None);
            }
        }

        // 6d. Bottom Selected Target & Teleport Action Card
        let card_y = sy + sh - 208.0;
        let tcard = f.rect(sx + 16.0, card_y, sw - 32.0, 192.0);
        c.round_rect(tcard, f.px(12.0), CARD_BG, CARD_BG, 0.92, None);
        c.round_rect(tcard, f.px(12.0), GLASS_BORDER, GLASS_BORDER, 0.14, Some(1.0));

        let head_lbl = if pt { "DESTINO ATUAL" } else { "SELECTED TARGET" };
        c.text((tcard.0 + f.px(14.0)).round() as i32, (tcard.1 + f.px(12.0)).round() as i32, head_lbl, f.face(13.0, true), ACCENT_SOFT, 0);

        if let Some(title) = &view.target_title {
            let tface = f.face(19.0, true);
            let tfit = c.fitted(title, tface, (f.px(sw - 64.0)) as i32);
            c.text((tcard.0 + f.px(14.0)).round() as i32, (tcard.1 + f.px(34.0)).round() as i32, tfit, tface, FG, 0);
            if let Some(sub) = &view.target_sub {
                let bface = f.face(15.0, false);
                let bfit = c.fitted(sub, bface, (f.px(sw - 64.0)) as i32);
                c.text((tcard.0 + f.px(14.0)).round() as i32, (tcard.1 + f.px(64.0)).round() as i32, bfit, bface, MUTED, 0);
            }
        } else {
            let hint = if pt {
                "Clique no mapa ou escolha um local na lista."
            } else {
                "Click anywhere on the map or pick a POI."
            };
            c.text((tcard.0 + f.px(14.0)).round() as i32, (tcard.1 + f.px(42.0)).round() as i32, hint, f.face(16.0, false), MUTED, 0);
        }

        let tp_lbl = if pt { "TELEPORTAR AGORA" } else { "TELEPORT NOW" };
        let tp_w = if view.clearable { sw - 156.0 } else { sw - 60.0 };
        draw_pill_button(&mut c, f, &mut hits, view.hover, HitAction::Teleport, sx + 30.0, card_y + 126.0, tp_w, 48.0, tp_lbl, false, view.target_title.is_some());
        if view.clearable {
            let clr_lbl = if pt { "Limpar" } else { "Clear" };
            draw_pill_button(&mut c, f, &mut hits, view.hover, HitAction::ClearTarget, sx + 30.0 + tp_w + 10.0, card_y + 126.0, 86.0, 48.0, clr_lbl, false, false);
        }
    }

    // 7. Bottom-Right Zoom & Coordinates Widget
    {
        let zoom_s = format!("{:.1}x", view.snap.zoom);
        let zbox = f.rect(1706.0, 1014.0, 190.0, 46.0);
        c.round_rect(zbox, f.px(11.0), GLASS_BG, GLASS_BG, 0.88, None);
        c.round_rect(zbox, f.px(11.0), GLASS_BORDER, GLASS_BORDER, 0.16, Some(1.0));
        draw_pill_button(&mut c, f, &mut hits, view.hover, HitAction::ZoomOut, 1712.0, 1020.0, 42.0, 34.0, "-", false, false);
        let zface = f.face(16.0, true);
        let zw = c.text_width(&zoom_s, zface);
        c.text_mid((f.ox + 1801.0 * f.s - zw as f32 * 0.5).round() as i32, (f.oy + 1037.0 * f.s).round() as i32, &zoom_s, zface, FG, false);
        draw_pill_button(&mut c, f, &mut hits, view.hover, HitAction::ZoomIn, 1848.0, 1020.0, 42.0, 34.0, "+", false, false);
    }

    // 8. Optional Toast Banner at Top-Center
    if let Some(msg) = &view.banner {
        let bface = f.face(17.0, true);
        let bw = ((c.text_width(msg, bface) as f32 / f.s) + 48.0).clamp(240.0, 620.0);
        let bx = (1920.0 - bw) * 0.5;
        let br = f.rect(bx, 82.0, bw, 42.0);
        c.round_rect(br, f.px(10.0), (18, 22, 34), (18, 22, 34), 0.94, None);
        c.round_rect(br, f.px(10.0), CYAN, CYAN, 0.65, Some(1.3));
        let tw = c.text_width(msg, bface);
        c.text_mid(((br.0 + br.2 - tw as f32) * 0.5).round() as i32, ((br.1 + br.3) * 0.5).round() as i32, msg, bface, FG, false);
    }

    // 9. Bottom-Center Legend & Controller/Key Prompts
    {
        let start_x = if view.panel_open { 456.0 } else { 28.0 };
        let bar_y = 1022.0;
        let glyphs = prompt_glyphs();
        let (a_g, b_g, lb_g, rb_g) = match view.prompts {
            Prompts::Xbox => (
                Some(glyphs[0].as_slice()),
                Some(glyphs[1].as_slice()),
                Some(glyphs[2].as_slice()),
                Some(glyphs[3].as_slice()),
            ),
            Prompts::PlayStation => (
                Some(glyphs[4].as_slice()),
                Some(glyphs[5].as_slice()),
                Some(glyphs[6].as_slice()),
                Some(glyphs[7].as_slice()),
            ),
            Prompts::Keys => (None, None, None, None),
        };

        let (l_back, l_tp, l_cat, l_gps, l_pan) = if pt {
            ("Voltar", "Teleportar", "Categoria", "GPS", "Painel")
        } else {
            ("Back", "Teleport", "Category", "GPS", "Panel")
        };

        let mut cur = start_x;
        cur = draw_prompt_chip(&mut c, f, cur, bar_y, b_g, "Esc", l_back);
        cur = draw_prompt_chip(&mut c, f, cur, bar_y, a_g, "Enter", l_tp);
        cur = draw_prompt_chip(&mut c, f, cur, bar_y, lb_g.or(rb_g), "Q/E", l_cat);
        cur = draw_prompt_chip(&mut c, f, cur, bar_y, None, "Space", l_gps);
        let _ = draw_prompt_chip(&mut c, f, cur, bar_y, None, "M", l_pan);
    }

    // Convert BGRA Canvas (`[b, g, r, _]`) to opaque `Pane` texels (`0xFF_RR_GG_BB`)
    let (_, _, bgra) = c.pixels_bgra_mut();
    let texels = bgra
        .chunks_exact(4)
        .map(|px| u32::from_le_bytes([px[0], px[1], px[2], 0xFF]))
        .collect();

    Some(PaintedMap {
        pane: Pane { at: [0, 0], size: [w, h], texels },
        hit_boxes: hits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{PoiRowInfo, snapshot};

    #[test]
    fn fullscreen_map_covers_entire_viewport_opaquely_with_hitboxes() {
        let mut snap = snapshot();
        snap.zoom = 1.5;
        let view = MapPageView {
            snap,
            panel_open: true,
            searching: false,
            scroll: 0,
            cat_label: "Todos (11084)".into(),
            total_filtered: 11084,
            rows: vec![PoiRowInfo {
                poi_idx: 0,
                name: "Vice Beach".into(),
                kind_name: "District".into(),
                rgb: [236, 72, 153],
                dist_meters: Some(250),
                x: 558.6,
                y: 485.3,
            }],
            target_title: Some("Vice Beach".into()),
            target_sub: Some("District (559, 485)".into()),
            clearable: true,
            hover: None,
            prompts: Prompts::Keys,
            banner: None,
            rev: 1,
        };
        let painted = paint(&view, [1280, 720]).expect("fullscreen painted map");
        assert_eq!(painted.pane.at, [0, 0]);
        assert_eq!(painted.pane.size, [1280, 720]);
        assert_eq!(painted.pane.texels.len(), 1280 * 720);
        assert!(painted.pane.texels.iter().all(|t| (t >> 24) == 0xFF), "must be 100% opaque fullscreen");
        assert!(painted.hit_boxes.iter().any(|h| h.action == HitAction::Close));
        assert!(painted.hit_boxes.iter().any(|h| h.action == HitAction::Teleport));
        assert!(painted.hit_boxes.iter().any(|h| h.action == HitAction::PoiRow(0)));
        assert!(paint(&view, [320, 200]).is_none());
    }
}
