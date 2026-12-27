//! Native GTA VI ("CONFIGURAÇÕES") fullscreen renderer for Menu AndCity.
//! Shares backdrop, selection bars, pink toggle pills, progress sliders, and footer
//! action badges with the initial start menu via [`super::super::vice_theme`].

use std::sync::atomic::Ordering::Relaxed;

use super::super::dfont::{Canvas, Face, Rgb};
use super::super::vice_theme::{self, palette};
use super::{Hit, Hits, MenuRow, MenuView, RowKind, cut, draw_modals, list_top, wrapped, DOCK_ROWS, ROWS};
use crate::panels::f1::base::core::i18n;

/// Renders `MenuView` in full native GTA VI `CONFIGURAÇÕES` style covering `[out_w, out_h]`.
pub(super) fn render(v: &MenuView, out_w: u32, out_h: u32) -> Option<(Canvas, Hits)> {
    let w = out_w.max(1);
    let h = out_h.max(1);
    DOCK_ROWS.store(0, Relaxed);
    let mut c = Canvas::new(w, h)?;
    let mut hits = Hits::default();
    vice_theme::draw_dusk_backdrop(&mut c);

    let wf = w as f32;
    let hf = h as f32;
    let k = (hf / 1080.0).clamp(0.45, 2.5);
    let pt = !i18n::language().starts_with("en");
    let chinese = i18n::language().starts_with("zh");
    let font = |size: f32, bold: bool| -> Face {
        Face::ui(((size * v.text.clamp(0.85, 1.35) * k).round() as u32).max(9), bold)
    };
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| -> [u32; 4] {
        [
            x0.round().max(0.0) as u32,
            y0.round().max(0.0) as u32,
            x1.round().min(wf) as u32,
            y1.round().min(hf) as u32,
        ]
    };

    let margin = (wf * 0.044).round();
    let right_edge = wf - margin;
    let list_x0 = margin;
    let list_w = (wf * 0.44).clamp(460.0 * k, 880.0 * k).min(wf - margin * 2.0 - 340.0 * k);
    let list_x1 = (list_x0 + list_w).max(list_x0 + 320.0 * k);
    let about_x0 = (list_x1 + wf * 0.068).min(right_edge - 220.0 * k);

    // Header title ("CONFIGURAÇÕES" / "SETTINGS") matching native Configurações screen.
    let header_title = if pt { "CONFIGURAÇÕES" } else { "SETTINGS" };
    let title_face = font(29.0, true);
    let title_y = 54.0 * k;
    let header_w = c.text_mid(list_x0 as i32, title_y as i32, header_title, title_face, palette::TEXT_WHITE, false) as f32;

    if v.search.is_none()
        && let Some((lw, lh, px_bgra)) = vice_theme::logo_vi_white()
    {
        let logo_h = 46.0 * k;
        let logo_w = logo_h * (*lw as f32 / (*lh).max(1) as f32);
        vice_theme::draw_bitmap(
            &mut c,
            right_edge - logo_w,
            title_y - logo_h * 0.52,
            logo_w,
            logo_h,
            *lw,
            *lh,
            px_bgra,
            0.9,
        );
    }

    // Optional interactive Search box (only visible when user activates '/' search).
    if let Some(words) = &v.search {
        let sx1 = right_edge;
        let sx0 = (sx1 - 310.0 * k).max(list_x0 + header_w + 220.0 * k);
        let (sy0, sy1) = (36.0 * k, 70.0 * k);
        c.round_rect((sx0, sy0, sx1, sy1), 6.0 * k, palette::TRACK_DARK, palette::TRACK_DARK, 0.9, Some(1.2 * k));
        let shown = if words.is_empty() { v.search_hint.clone() } else { format!("{words}|") };
        let col = if words.is_empty() { palette::TEXT_DIM } else { palette::TEXT_WHITE };
        let sface = font(14.5, false);
        let txt = cut(&mut c, &shown, sface, (sx1 - sx0 - 20.0 * k) as i32);
        c.text_mid((sx0 + 10.0 * k) as i32, ((sy0 + sy1) * 0.5) as i32, &txt, sface, col, false);
        hits.shortcuts.push((Hit::Search, rect(sx0, sy0, sx1, sy1)));
    }

    // Top category tab strip with [Q] / [E] or [LB] / [RB] keycaps & white active pill.
    draw_tab_strip(&mut c, v, chinese, k, list_x0, right_edge, &font, &rect, &mut hits);

    // Left settings list (~14 rows visible matching `dmenu::ROWS`).
    let list_top_y = 196.0 * k;
    let row_h = 49.0 * k;
    let shown_cap = ROWS.min((((hf * 0.86) - list_top_y) / row_h).floor().max(4.0) as usize);
    let total = v.rows.len();
    let cur = (v.picked < total).then_some(v.picked);
    let top = list_top(v.top, cur, total, shown_cap);
    hits.list = (v.tab, top, total, shown_cap);

    let hair = (1.2 * k).max(1.0);
    let head_face = font(21.0, true);
    let row_face = font(18.5, false);
    let row_face_bold = font(18.5, true);
    let val_face = font(17.5, false);
    let val_face_bold = font(17.5, true);
    let cnt_face = font(15.5, false);

    for slot in 0..shown_cap {
        let idx = top + slot;
        if idx >= total {
            break;
        }
        let y0 = list_top_y + slot as f32 * row_h;
        let y1 = y0 + row_h;
        let mid_y = ((y0 + y1) * 0.5).round() as i32;

        match &v.rows[idx] {
            MenuRow::Heading(heading) => {
                let text = cut(&mut c, &upper_if(heading, chinese), head_face, (list_x1 - list_x0 - 16.0 * k) as i32);
                c.text_mid((list_x0 + 4.0 * k) as i32, mid_y, &text, head_face, palette::TEXT_WHITE, false);
            }
            MenuRow::Setting {
                label,
                value,
                toggle,
                place,
                slider,
                pending,
                dim,
                tags,
                kind,
                ..
            } => {
                let selected = idx == v.picked;
                if selected {
                    vice_theme::draw_selection_bar(&mut c, list_x0, y0, list_x1, y1 - hair);
                }
                vice_theme::draw_row_divider(&mut c, list_x0, y1 - hair, list_x1, hair, if selected { 0.0 } else { 0.18 });

                let is_dim = *dim;
                let ink_main = if selected {
                    palette::TEXT_BLACK
                } else if is_dim {
                    palette::TEXT_DIM
                } else {
                    palette::TEXT_WHITE
                };
                let ink_sub = if selected {
                    (78, 52, 74)
                } else if is_dim {
                    palette::TEXT_DIM
                } else {
                    palette::TEXT_MUTED
                };

                let lface = if selected { row_face_bold } else { row_face };
                let vface = if selected { val_face_bold } else { val_face };
                let mut back_span: Option<(u32, u32)> = None;
                let mut tag_span: Option<(u32, u32)> = None;

                // Right widget area width reservation + clean GTA VI widgets.
                let right_pad = list_x1 - 14.0 * k;
                let widget_left = if let Some(on) = *toggle {
                    let pill_w = 46.0 * k;
                    let pill_h = 22.0 * k;
                    let pill_x0 = right_pad - pill_w;
                    vice_theme::draw_toggle_pill(&mut c, pill_x0, mid_y as f32, pill_w, pill_h, on);
                    let yn = if pt {
                        if on { "Sim" } else { "Não" }
                    } else if on {
                        "Yes"
                    } else {
                        "No"
                    };
                    let vw = c.text_mid((pill_x0 - 12.0 * k) as i32, mid_y, yn, vface, ink_main, true) as f32;
                    pill_x0 - 12.0 * k - vw - 14.0 * k
                } else if let Some(frac) = *slider {
                    let short = concise_slider_value(value, pt);
                    let val_shown = cut(&mut c, &short, vface, (108.0 * k) as i32);
                    let vw = c.text_size(&val_shown, vface).0 as f32;
                    let val_col = vw.max(44.0 * k);
                    c.text_mid(right_pad as i32, mid_y, &val_shown, vface, ink_main, true);
                    let bar_w = 132.0 * k;
                    let bar_h = 9.0 * k;
                    let bar_x1 = right_pad - val_col - 16.0 * k;
                    let bar_x0 = bar_x1 - bar_w;
                    vice_theme::draw_slider_bar(&mut c, bar_x0, mid_y as f32, bar_w, bar_h, frac, hair);
                    back_span = Some((bar_x0.max(0.0) as u32, (bar_x0 + bar_w * 0.45) as u32));
                    bar_x0 - 16.0 * k
                } else if let Some((pos, count)) = *place {
                    let arrow_r = right_pad;
                    let arrow_l = right_pad - 24.0 * k;
                    let aw = c.text_mid(arrow_r as i32, mid_y, ">", vface, ink_main, true) as f32;
                    c.text_mid(arrow_l as i32, mid_y, "<", vface, ink_main, true);
                    back_span = Some(((arrow_l - aw - 12.0 * k).max(0.0) as u32, (arrow_l + 4.0 * k) as u32));
                    let cnt_str = format!("{pos}  /  {count}");
                    let cw = c.text_mid((arrow_l - aw - 14.0 * k) as i32, mid_y, &cnt_str, cnt_face, ink_sub, true) as f32;
                    let val_anchor = arrow_l - aw - 14.0 * k - cw - 16.0 * k;
                    let apply_pill = tags.iter().find(|(t, _)| t.contains("Enter") || t.contains("Aplicar"));
                    let val_room = ((list_x1 - list_x0) * 0.42).max(110.0 * k) as i32;
                    let val_txt = cut(&mut c, value, vface, val_room);
                    let vw = c.text_mid(val_anchor as i32, mid_y, &val_txt, vface, ink_main, true) as f32;
                    if let Some((tag_txt, _)) = apply_pill {
                        let tx1 = val_anchor - vw - 10.0 * k;
                        let tf = font(12.5, true);
                        let tw = c.text_size(tag_txt, tf).0 as f32 + 16.0 * k;
                        let tx0 = (tx1 - tw).max(list_x0 + 160.0 * k);
                        if tx1 > tx0 + 24.0 * k {
                            c.round_rect((tx0, y0 + 12.0 * k, tx1, y1 - 12.0 * k), 5.0 * k, palette::ACCENT_PINK, palette::ACCENT_PINK, 0.95, None);
                            c.text_mid((tx0 + 8.0 * k) as i32, mid_y, tag_txt, tf, palette::TEXT_WHITE, false);
                            tag_span = Some((tx0 as u32, tx1 as u32));
                        }
                    }
                    val_anchor - vw - 16.0 * k
                } else if *kind == RowKind::Action {
                    let act_txt = if value.is_empty() {
                        if pt { "Executar" } else { "Run" }.to_owned()
                    } else {
                        value.clone()
                    };
                    let pill_f = font(14.5, true);
                    let pw = (c.text_size(&act_txt, pill_f).0 as f32 + 24.0 * k).min(190.0 * k);
                    let px0 = right_pad - pw;
                    let bg: Rgb = if selected { palette::TRACK_DARK } else { palette::ACCENT_PINK };
                    c.round_rect((px0, y0 + 9.0 * k, right_pad, y1 - 9.0 * k), 5.0 * k, bg, bg, 0.95, None);
                    let txt = cut(&mut c, &act_txt, pill_f, (pw - 14.0 * k) as i32);
                    let tw = c.text_size(&txt, pill_f).0 as f32;
                    c.text_mid(((px0 + right_pad - tw) * 0.5) as i32, mid_y, &txt, pill_f, palette::TEXT_WHITE, false);
                    px0 - 14.0 * k
                } else {
                    let val_txt = cut(&mut c, value, vface, ((list_x1 - list_x0) * 0.42) as i32);
                    let vw = c.text_mid(right_pad as i32, mid_y, &val_txt, vface, ink_main, true) as f32;
                    right_pad - vw - 14.0 * k
                };

                let label_text = if *pending { format!("{label} *") } else { label.clone() };
                let label_room = (widget_left - (list_x0 + 18.0 * k)).max(80.0 * k) as i32;
                let shown_label = cut(&mut c, &label_text, lface, label_room);
                c.text_mid((list_x0 + 16.0 * k) as i32, mid_y, &shown_label, lface, ink_main, false);
                hits.rows.push((idx, rect(list_x0, y0, list_x1, y1), back_span, tag_span));
            }
        }
    }

    // Subtle right scrollbar track along `list_x1 + 14*k` when rows overflow.
    if total > shown_cap {
        let sx = list_x1 + 14.0 * k;
        let sb_h = (shown_cap as f32 * row_h).max(40.0 * k);
        let sw = (3.5 * k).max(2.0);
        c.shade((sx, list_top_y, sx + sw, list_top_y + sb_h), palette::HAIRLINE, palette::HAIRLINE, 0.22, 0.22);
        let thumb_h = (sb_h * (shown_cap as f32 / total as f32)).clamp(26.0 * k, sb_h);
        let max_off = total.saturating_sub(shown_cap).max(1) as f32;
        let thumb_y = list_top_y + (sb_h - thumb_h) * (top as f32 / max_off);
        c.shade((sx, thumb_y, sx + sw, thumb_y + thumb_h), palette::TEXT_WHITE, palette::TEXT_WHITE, 0.78, 0.78);
    }

    // Bottom-left setting counter ("1 / 27") excluding section headings.
    let setting_indices: Vec<usize> = v
        .rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| matches!(r, MenuRow::Setting { .. }).then_some(i))
        .collect();
    if let Some(pos) = setting_indices.iter().position(|&i| i == v.picked) {
        let cnt = format!("{}  /  {}", pos + 1, setting_indices.len());
        c.text_mid(list_x0 as i32, (list_top_y + shown_cap as f32 * row_h + 24.0 * k) as i32, &cnt, cnt_face, palette::TEXT_MUTED, false);
    }

    // Right column: borderless description panel (Title + underline + wrapped description + status notes).
    draw_right_panel(&mut c, v, chinese, k, about_x0, right_edge, list_top_y, hf * 0.84, &font, &rect, &mut hits);

    // Bottom status note (left) and native key/pad prompts (right).
    let foot_y = hf * 0.935;
    if !v.note.is_empty() {
        let note_face = font(16.0, false);
        let note_room = (right_edge - list_x0 - 520.0 * k).max(160.0 * k) as i32;
        let note = cut(&mut c, &v.note, note_face, note_room);
        c.text_mid(list_x0 as i32, foot_y as i32, &note, note_face, palette::STATUS_AMBER, false);
    }
    draw_footer_actions(&mut c, v, pt, right_edge, foot_y, k, &mut hits);

    // Centered dialogs (reset confirmation or text box) reuse shared helpers from `dmenu`.
    let p = |x: f32| x * k;
    let px = |x: f32| (x * k).round() as i32;
    let gfont = |s: f32, b: bool| font(s, b);
    draw_modals(&mut c, v, wf / k, hf / k, k, &mut hits, &p, &px, &gfont);

    Some((c, hits))
}

#[allow(clippy::too_many_arguments)]
fn draw_tab_strip(
    c: &mut Canvas,
    v: &MenuView,
    chinese: bool,
    k: f32,
    list_x0: f32,
    right_edge: f32,
    font: &impl Fn(f32, bool) -> Face,
    rect: &impl Fn(f32, f32, f32, f32) -> [u32; 4],
    hits: &mut Hits,
) {
    let tab_top = 98.0 * k;
    let tab_bot = 132.0 * k;
    let tab_mid = ((tab_top + tab_bot) * 0.5).round() as i32;
    let n = v.tabs.len().max(1);
    let badge_face = font(13.0, true);
    let badge_w = (c.text_size(&v.prev_key, badge_face).0.max(c.text_size(&v.next_key, badge_face).0) as f32 + 16.0 * k).clamp(24.0 * k, 56.0 * k);

    let prev_to = (v.tab.min(n - 1) + n - 1) % n;
    let q_x0 = list_x0;
    let q_x1 = q_x0 + badge_w;
    c.round_rect((q_x0, tab_top + 4.0 * k, q_x1, tab_bot - 4.0 * k), 5.0 * k, palette::KEYCAP_BG, palette::KEYCAP_BG, 0.96, None);
    let qw = c.text_size(&v.prev_key, badge_face).0 as f32;
    c.text_mid(((q_x0 + q_x1 - qw) * 0.5) as i32, tab_mid, &v.prev_key, badge_face, palette::TEXT_BLACK, false);
    hits.tabs.push((prev_to, rect(q_x0, tab_top, q_x1, tab_bot)));

    let strip_x0 = q_x1 + 14.0 * k;
    let max_strip_x1 = right_edge - badge_w - 14.0 * k;
    let mut tab_size = 18.0_f32;
    let (tab_face, tab_widths) = loop {
        let f = font(tab_size, true);
        let widths: Vec<f32> = v
            .tabs
            .iter()
            .map(|t| c.text_size(&upper_if(t, chinese), f).0 as f32 + 24.0 * k)
            .collect();
        if widths.iter().sum::<f32>() + (n.saturating_sub(1) as f32) * 6.0 * k <= (max_strip_x1 - strip_x0) || tab_size <= 12.0 {
            break (f, widths);
        }
        tab_size -= 1.0;
    };

    let mut x = strip_x0;
    for (i, (raw_name, width)) in v.tabs.iter().zip(tab_widths.iter()).enumerate() {
        let label = upper_if(raw_name, chinese);
        let x1 = (x + *width).min(max_strip_x1);
        if x1 <= x + 8.0 * k {
            break;
        }
        let active = i == v.tab;
        if active {
            c.shade((x, tab_top + 1.0 * k, x1, tab_bot - 1.0 * k), palette::TAB_ACTIVE_BG, palette::TAB_ACTIVE_BG, 1.0, 1.0);
            let shown = cut(c, &label, tab_face, (x1 - x - 12.0 * k).max(12.0) as i32);
            let tw = c.text_size(&shown, tab_face).0 as f32;
            c.text_mid(((x + x1 - tw) * 0.5) as i32, tab_mid, &shown, tab_face, palette::TEXT_BLACK, false);
        } else {
            if v.hover_tab == Some(i) {
                c.shade((x, tab_top + 1.0 * k, x1, tab_bot - 1.0 * k), palette::HAIRLINE, palette::HAIRLINE, 0.16, 0.16);
            }
            let text_col = if v.hover_tab == Some(i) { palette::TEXT_WHITE } else { palette::TEXT_MUTED };
            let shown = cut(c, &label, tab_face, (x1 - x - 12.0 * k).max(12.0) as i32);
            let tw = c.text_size(&shown, tab_face).0 as f32;
            c.text_mid(((x + x1 - tw) * 0.5) as i32, tab_mid, &shown, tab_face, text_col, false);
        }
        hits.tabs.push((i, rect(x, tab_top, x1, tab_bot)));
        x = x1 + 6.0 * k;
    }

    let next_to = (v.tab.min(n - 1) + 1) % n;
    let e_x0 = (x + 8.0 * k).min(right_edge - badge_w);
    let e_x1 = e_x0 + badge_w;
    c.round_rect((e_x0, tab_top + 4.0 * k, e_x1, tab_bot - 4.0 * k), 5.0 * k, palette::KEYCAP_BG, palette::KEYCAP_BG, 0.96, None);
    let ew = c.text_size(&v.next_key, badge_face).0 as f32;
    c.text_mid(((e_x0 + e_x1 - ew) * 0.5) as i32, tab_mid, &v.next_key, badge_face, palette::TEXT_BLACK, false);
    hits.tabs.push((next_to, rect(e_x0, tab_top, e_x1, tab_bot)));
}

#[allow(clippy::too_many_arguments)]
fn draw_right_panel(
    c: &mut Canvas,
    v: &MenuView,
    chinese: bool,
    k: f32,
    left: f32,
    right: f32,
    top_start: f32,
    floor: f32,
    font: &impl Fn(f32, bool) -> Face,
    rect: &impl Fn(f32, f32, f32, f32) -> [u32; 4],
    hits: &mut Hits,
) {
    let room = (right - left).max(120.0 * k) as i32;
    let mut y = top_start;
    let h_face = font(21.5, true);
    let title = upper_if(&v.about_title, chinese);
    for line in wrapped(c, &title, h_face, room) {
        let lh = c.text_size(&line, h_face).1;
        if y + lh as f32 > floor {
            return;
        }
        c.text_mid(left as i32, y as i32 + lh / 2, &line, h_face, palette::TEXT_WHITE, false);
        y += lh as f32 + 2.0 * k;
    }
    y += 8.0 * k;
    vice_theme::draw_row_divider(c, left, y, right, (1.4 * k).max(1.0), 0.24);
    y += 18.0 * k;

    let body_face = font(17.5, false);
    for line in wrapped(c, &v.about, body_face, room) {
        let lh = c.text_size(&line, body_face).1.max((20.0 * k) as i32);
        if y + lh as f32 > floor - 16.0 * k {
            break;
        }
        c.text_mid(left as i32, y as i32 + lh / 2, &line, body_face, palette::TEXT_WHITE, false);
        y += lh as f32 + 4.0 * k;
    }

    if !v.notes.is_empty() && y + 36.0 * k < floor {
        y += 14.0 * k;
        let note_face = font(15.5, false);
        for raw_note in &v.notes {
            let (lead, plain) = raw_note.split_once('\t').unwrap_or((raw_note, ""));
            for (part, col) in [(lead, palette::STATUS_AMBER), (plain, palette::TEXT_MUTED)] {
                if part.trim().is_empty() {
                    continue;
                }
                for line in wrapped(c, part, note_face, room) {
                    let lh = c.text_size(&line, note_face).1.max((18.0 * k) as i32);
                    if y + lh as f32 > floor - 8.0 * k {
                        break;
                    }
                    c.text_mid(left as i32, y as i32 + lh / 2, &line, note_face, col, false);
                    y += lh as f32 + 3.0 * k;
                }
            }
        }
    }

    // Active multi-choice dropdown list only opens in the right panel while `choosing` is active.
    if let Some(chosen_idx) = v.choosing
        && v.values.len() >= 2
        && y + 54.0 * k < floor
    {
        y += 18.0 * k;
        let item_h = 34.0 * k;
        let fit = (((floor - y) / item_h).floor().max(1.0) as usize).min(v.values.len());
        let first = chosen_idx.saturating_sub(fit / 2).min(v.values.len().saturating_sub(fit));
        for (n, (val, is_now)) in v.values[first..first + fit].iter().enumerate() {
            let idx = first + n;
            let ry0 = y + n as f32 * item_h;
            let ry1 = ry0 + item_h - 2.0 * k;
            let focused = idx == chosen_idx;
            if focused {
                vice_theme::draw_selection_bar(c, left, ry0, right, ry1);
            } else if *is_now {
                c.shade((left, ry0, left + 4.0 * k, ry1), palette::ACCENT_PINK, palette::ACCENT_PINK, 1.0, 1.0);
            }
            let f = font(16.5, focused || *is_now);
            let txt = cut(c, val, f, (right - left - 20.0 * k) as i32);
            let col = if focused { palette::TEXT_BLACK } else { palette::TEXT_WHITE };
            c.text_mid((left + 12.0 * k) as i32, ((ry0 + ry1) * 0.5) as i32, &txt, f, col, false);
            hits.options.push((idx, rect(left, ry0, right, ry1)));
        }
    }
}

fn draw_footer_actions(c: &mut Canvas, v: &MenuView, pt: bool, right_edge: f32, foot_y: f32, k: f32, hits: &mut Hits) {
    let playstation = crate::panels::f1::base::modules::gameinput::playstation_pad_present();
    let pad = matches!(v.prev_key.as_str(), "LB" | "L1");
    let (k_back, k_sel, k_def, k_all) = if playstation && pad {
        ("○", "✕", "□", "△")
    } else if pad {
        ("B", "A", "X", "Y")
    } else {
        ("ESC", "ENTER", "R", "Y")
    };
    let is_trainer = v
        .tabs
        .get(v.tab)
        .is_some_and(|tab| tab == crate::panels::f1::base::core::i18n::text("look.tab.trainer"));
    let (l_back, l_sel, l_def, l_all) = if pt {
        (
            "VOLTAR",
            "SELECIONAR",
            "RESTAURAR PADRÃO",
            if is_trainer { "DEFINIR ATALHO" } else { "RESTAURAR TODAS" },
        )
    } else {
        (
            "BACK",
            "SELECT",
            "RESET DEFAULT",
            if is_trainer { "SET HOTKEY" } else { "RESET ALL" },
        )
    };
    let rects = vice_theme::draw_footer_prompts(
        c,
        right_edge,
        foot_y,
        k,
        &[(l_back, k_back), (l_sel, k_sel), (l_def, k_def), (l_all, k_all)],
    );
    if rects.len() == 4 {
        hits.shortcuts.push((Hit::FullscreenBack, rects[0]));
        hits.shortcuts.push((Hit::FullscreenReset, rects[2]));
        hits.shortcuts.push((Hit::FullscreenResetAll, rects[3]));
    }
}

fn concise_slider_value(value: &str, pt: bool) -> String {
    let lower = value.trim().to_lowercase();
    if lower.starts_with("padrão") || lower.starts_with("padrao") {
        "Padrão".to_owned()
    } else if lower.starts_with("default") || lower.starts_with("game default") {
        if pt { "Padrão".to_owned() } else { "Default".to_owned() }
    } else {
        value.to_owned()
    }
}

fn upper_if(text: &str, chinese: bool) -> String {
    if chinese {
        text.to_owned()
    } else {
        text.to_uppercase()
    }
}
