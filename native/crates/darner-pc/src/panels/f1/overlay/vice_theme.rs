//! Shared native GTA VI ("CONFIGURAÇÕES") dusk palette, backdrop, selection bars,
//! toggle pills, sliders, palm silhouettes, and bottom action badges used by both
//! the native Initial Menu (`start_menu`) and Fullscreen Menu AndCity (`fullscreen`).

use super::dfont::{Canvas, Face, Rgb, mix};

pub(in crate::panels) mod palette {
    use super::Rgb;

    // Vice City magenta-plum dusk backdrop stops.
    pub(in crate::panels) const BG_TOP_LEFT: Rgb = (88, 40, 86);
    pub(in crate::panels) const BG_TOP_RIGHT: Rgb = (140, 62, 120);
    pub(in crate::panels) const BG_BOT_LEFT: Rgb = (46, 20, 52);
    pub(in crate::panels) const BG_BOT_RIGHT: Rgb = (86, 36, 80);

    // Silhouette palms (muted deeper violet against the dusk wash).
    pub(in crate::panels) const PALM_BACK: Rgb = (68, 28, 66);
    pub(in crate::panels) const PALM_FRONT: Rgb = (52, 20, 54);

    // Text and chrome colors.
    pub(in crate::panels) const TEXT_WHITE: Rgb = (247, 245, 249);
    pub(in crate::panels) const TEXT_MUTED: Rgb = (212, 186, 208);
    pub(in crate::panels) const TEXT_DIM: Rgb = (158, 122, 152);
    pub(in crate::panels) const TEXT_BLACK: Rgb = (22, 14, 24);
    pub(in crate::panels) const HAIRLINE: Rgb = (230, 205, 226);

    // Selection gradient bar (bright white left -> soft lilac fade right).
    pub(in crate::panels) const SEL_LEFT: Rgb = (250, 249, 252);
    pub(in crate::panels) const SEL_MID: Rgb = (232, 222, 232);
    pub(in crate::panels) const SEL_RIGHT: Rgb = (176, 142, 170);

    // Active tab pill and controls.
    pub(in crate::panels) const TAB_ACTIVE_BG: Rgb = (246, 244, 248);
    pub(in crate::panels) const KEYCAP_BG: Rgb = (246, 244, 248);
    pub(in crate::panels) const ACCENT_PINK: Rgb = (238, 102, 154);
    pub(in crate::panels) const TRACK_DARK: Rgb = (62, 34, 62);
    pub(in crate::panels) const TRACK_OFF: Rgb = (104, 70, 102);
    pub(in crate::panels) const TRACK_BORDER: Rgb = (34, 16, 36);
    pub(in crate::panels) const STATUS_AMBER: Rgb = (255, 198, 92);
    pub(in crate::panels) const MODAL_BG: Rgb = (34, 16, 40);
}

/// Converts a finished `Canvas` into a full-opaque premultiplied ARGB `Vec<u32>` pane buffer.
pub(in crate::panels) fn canvas_to_texels(canvas: &mut Canvas) -> Vec<u32> {
    let (_, _, bgra) = canvas.pixels_bgra_mut();
    bgra.chunks_exact(4)
        .map(|px| 0xFF00_0000_u32 | u32::from(px[2]) << 16 | u32::from(px[1]) << 8 | u32::from(px[0]))
        .collect()
}

/// Draws the bilinear Vice City magenta-plum dusk gradient and bottom-right palm silhouettes.
pub(in crate::panels) fn draw_dusk_backdrop(c: &mut Canvas) {
    let (w, h, buf) = c.pixels_bgra_mut();
    let wf = (w.saturating_sub(1)).max(1) as f32;
    let hf = (h.saturating_sub(1)).max(1) as f32;
    for y in 0..h {
        let ty = y as f32 / hf;
        let left = mix(palette::BG_TOP_LEFT, palette::BG_BOT_LEFT, ty);
        let right = mix(palette::BG_TOP_RIGHT, palette::BG_BOT_RIGHT, ty);
        let row = (y * w) as usize * 4;
        for x in 0..w {
            let tx = x as f32 / wf;
            let (r, g, b) = mix(left, right, tx);
            let at = row + (x as usize) * 4;
            buf[at] = b;
            buf[at + 1] = g;
            buf[at + 2] = r;
            buf[at + 3] = 0xFF;
        }
    }
    draw_palms(c);
}

/// Renders three layered GTA VI-style palm silhouettes rising from the bottom-right corner.
fn draw_palms(c: &mut Canvas) {
    let (w, h) = (c.width as f32, c.height as f32);
    // Back smaller palm left of center-right, large main hero palm, and right-edge palm.
    let trees = [
        (w * 0.56, h * 0.72, h * 0.30, -0.06_f32, palette::PALM_BACK, 0.72_f32),
        (w * 0.75, h * 0.52, h * 0.50, -0.10_f32, palette::PALM_FRONT, 0.85_f32),
        (w * 0.93, h * 0.62, h * 0.42, -0.04_f32, palette::PALM_BACK, 0.78_f32),
    ];
    for &(cx, crown_y, trunk_len, lean, color, alpha) in &trees {
        let base_x = cx - lean * trunk_len;
        let base_y = h + 4.0;
        let steps = (trunk_len * 0.5).max(16.0) as usize;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let curve = (t * std::f32::consts::FRAC_PI_2).sin();
            let px = base_x + (cx - base_x) * curve;
            let py = base_y + (crown_y - base_y) * t;
            let radius = (h * 0.011) * (1.15 - 0.62 * t);
            fill_disc(c, px, py, radius.max(1.5), color, alpha);
        }
        // Nine arching palm fronds around the crown.
        let frond_len = trunk_len * 0.38;
        let angles = [-2.65_f32, -2.15, -1.60, -1.10, -0.55, 0.05, 0.52, 1.05, 2.55];
        for (idx, &ang) in angles.iter().enumerate() {
            let len = frond_len * if idx % 2 == 0 { 1.0 } else { 0.84 };
            let droop = trunk_len * 0.14;
            let segs = 28usize;
            for s in 1..=segs {
                let u = s as f32 / segs as f32;
                let fx = cx + ang.cos() * len * u;
                let fy = crown_y + ang.sin() * (len * 0.68) * u + droop * u * u;
                let leaflet_drop = (1.0 - (u - 0.35).abs().min(1.0)) * (trunk_len * 0.055);
                fill_disc(c, fx, fy, (h * 0.0045 * (1.1 - 0.7 * u)).max(1.2), color, alpha);
                // Drooping leaf blades hanging from each frond spine.
                let blades = ((1.0 - 0.45 * u) * leaflet_drop * 0.5).max(1.0) as usize;
                for b in 1..=blades {
                    let bx = fx + (if ang.cos() >= 0.0 { 1.0 } else { -1.0 }) * b as f32 * 0.7;
                    let by = fy + b as f32 * 1.45;
                    fill_disc(c, bx, by, (h * 0.0022).max(1.0), color, alpha * 0.92);
                }
            }
        }
    }
}

fn fill_disc(c: &mut Canvas, cx: f32, cy: f32, r: f32, col: Rgb, alpha: f32) {
    let (w, h, buf) = c.pixels_bgra_mut();
    let x0 = ((cx - r).floor() as i32).max(0);
    let x1 = ((cx + r).ceil() as i32).min(w as i32);
    let y0 = ((cy - r).floor() as i32).max(0);
    let y1 = ((cy + r).ceil() as i32).min(h as i32);
    let r2 = r * r;
    for py in y0..y1 {
        let dy = py as f32 + 0.5 - cy;
        for px in x0..x1 {
            let dx = px as f32 + 0.5 - cx;
            if dx * dx + dy * dy <= r2 {
                let idx = (py as usize * w as usize + px as usize) * 4;
                let a = alpha.clamp(0.0, 1.0);
                buf[idx] = (f32::from(buf[idx]) * (1.0 - a) + f32::from(col.2) * a).round() as u8;
                buf[idx + 1] = (f32::from(buf[idx + 1]) * (1.0 - a) + f32::from(col.1) * a).round() as u8;
                buf[idx + 2] = (f32::from(buf[idx + 2]) * (1.0 - a) + f32::from(col.0) * a).round() as u8;
                buf[idx + 3] = 0xFF;
            }
        }
    }
}

/// Draws the signature bright white-to-lilac selection bar for fullscreen/start rows.
pub(in crate::panels) fn draw_selection_bar(c: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32) {
    let split = x0 + (x1 - x0) * 0.42;
    c.shade((x0, y0, split, y1), palette::SEL_LEFT, palette::SEL_MID, 0.99, 0.96);
    c.shade((split, y0, x1, y1), palette::SEL_MID, palette::SEL_RIGHT, 0.96, 0.68);
}

/// Draws a thin horizontal row separator line.
pub(in crate::panels) fn draw_row_divider(c: &mut Canvas, x0: f32, y: f32, x1: f32, thickness: f32, alpha: f32) {
    let t = thickness.max(1.0);
    c.shade((x0, y, x1, y + t), palette::HAIRLINE, palette::HAIRLINE, alpha, alpha * 0.65);
}

/// Draws a GTA VI pink/plum pill switch (`Sim` / `Não`).
pub(in crate::panels) fn draw_toggle_pill(c: &mut Canvas, x0: f32, mid_y: f32, w: f32, h: f32, on: bool) {
    let y0 = mid_y - h * 0.5;
    let y1 = y0 + h;
    let x1 = x0 + w;
    let r = h * 0.5;
    let track = if on { palette::ACCENT_PINK } else { palette::TRACK_OFF };
    c.round_rect((x0, y0, x1, y1), r, track, track, 0.98, None);
    c.round_rect((x0, y0, x1, y1), r, palette::TRACK_BORDER, palette::TRACK_BORDER, 0.85, Some((h * 0.08).max(1.0)));
    let knob_d = (h - 4.0).max(6.0);
    let knob_x0 = if on { x1 - knob_d - 2.0 } else { x0 + 2.0 };
    c.round_rect(
        (knob_x0, y0 + 2.0, knob_x0 + knob_d, y0 + 2.0 + knob_d),
        knob_d * 0.5,
        palette::TEXT_WHITE,
        palette::TEXT_WHITE,
        1.0,
        None,
    );
}

/// Draws a GTA VI pink progress slider bar (`frac` in `0.0..=1.0`) with vertical white thumb.
pub(in crate::panels) fn draw_slider_bar(c: &mut Canvas, x0: f32, mid_y: f32, w: f32, h: f32, frac: f32, border: f32) {
    let y0 = mid_y - h * 0.5;
    let y1 = y0 + h;
    let x1 = x0 + w;
    let frac = frac.clamp(0.0, 1.0);
    c.shade((x0, y0, x1, y1), palette::TRACK_DARK, palette::TRACK_DARK, 0.92, 0.92);
    let fill_x1 = x0 + w * frac;
    if fill_x1 > x0 + 1.0 {
        c.shade((x0, y0, fill_x1, y1), palette::ACCENT_PINK, palette::ACCENT_PINK, 0.98, 0.98);
    }
    let b = border.max(1.0);
    c.shade((x0, y0, x1, y0 + b), palette::TRACK_BORDER, palette::TRACK_BORDER, 0.9, 0.9);
    c.shade((x0, y1 - b, x1, y1), palette::TRACK_BORDER, palette::TRACK_BORDER, 0.9, 0.9);
    c.shade((x0, y0, x0 + b, y1), palette::TRACK_BORDER, palette::TRACK_BORDER, 0.9, 0.9);
    c.shade((x1 - b, y0, x1, y1), palette::TRACK_BORDER, palette::TRACK_BORDER, 0.9, 0.9);

    let thumb_w = (h * 0.42).max(4.0);
    let tx = (x0 + (w - thumb_w) * frac).clamp(x0, x1 - thumb_w);
    let ty0 = y0 - h * 0.25;
    let ty1 = y1 + h * 0.25;
    c.shade((tx - 1.0, ty0 - 1.0, tx + thumb_w + 1.0, ty1 + 1.0), palette::TRACK_BORDER, palette::TRACK_BORDER, 0.95, 0.95);
    c.shade((tx, ty0, tx + thumb_w, ty1), palette::TEXT_WHITE, palette::TEXT_WHITE, 1.0, 1.0);
}

/// Draws bottom-right action prompt items `(action_label, key_badge)` right-to-left,
/// returning clickable `[x0, y0, x1, y1]` rectangles for each prompt in the same order.
pub(in crate::panels) fn draw_footer_prompts(
    c: &mut Canvas,
    right_edge: f32,
    mid_y: f32,
    k: f32,
    items: &[(&str, &str)],
) -> Vec<[u32; 4]> {
    let label_face = Face::ui((15.5 * k).round().max(11.0) as u32, true);
    let badge_face = Face::ui((13.0 * k).round().max(10.0) as u32, true);
    let badge_h = 24.0 * k;
    let gap = 22.0 * k;
    let pad_x = 9.0 * k;
    let mut rects = Vec::with_capacity(items.len());
    let mut x = right_edge;
    for &(label, key) in items {
        let kw = c.text_size(key, badge_face).0 as f32;
        let bw = (kw + pad_x * 2.0).max(badge_h);
        let bx1 = x;
        let bx0 = bx1 - bw;
        let by0 = mid_y - badge_h * 0.5;
        let by1 = by0 + badge_h;
        c.round_rect((bx0, by0, bx1, by1), badge_h * 0.28, palette::KEYCAP_BG, palette::KEYCAP_BG, 0.98, None);
        let tx = (bx0 + bx1 - kw) * 0.5;
        c.text_mid(tx.round() as i32, mid_y.round() as i32, key, badge_face, palette::TEXT_BLACK, false);
        let lx = bx0 - 8.0 * k;
        let lw = c.text_mid(lx.round() as i32, mid_y.round() as i32, label, label_face, palette::TEXT_WHITE, true) as f32;
        let hit_x0 = (lx - lw - 6.0 * k).max(0.0) as u32;
        let hit_y0 = (by0 - 4.0 * k).max(0.0) as u32;
        let hit_x1 = (bx1 + 4.0 * k).min(c.width as f32) as u32;
        let hit_y1 = (by1 + 4.0 * k).min(c.height as f32) as u32;
        rects.push([hit_x0, hit_y0, hit_x1, hit_y1]);
        x = lx - lw - gap;
    }
    rects
}

/// Decoded full-color official Grand Theft Auto VI logo (`width, height, straight_alpha_bgra`).
pub(in crate::panels) fn logo_color() -> Option<&'static (u32, u32, Vec<u8>)> {
    static CACHE: std::sync::OnceLock<Option<(u32, u32, Vec<u8>)>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| crate::achievements::pictures::decode_bytes(include_bytes!("../../assets/logo_color.png")))
        .as_ref()
}

/// Decoded white VI palm silhouette mark (`width, height, straight_alpha_bgra`).
pub(in crate::panels) fn logo_vi_white() -> Option<&'static (u32, u32, Vec<u8>)> {
    static CACHE: std::sync::OnceLock<Option<(u32, u32, Vec<u8>)>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| crate::achievements::pictures::decode_bytes(include_bytes!("../../assets/logo_vi_white.png")))
        .as_ref()
}

fn sample_bgra(src: &[u8], sw: u32, sh: u32, u: f32, v: f32) -> (f32, f32, f32, f32) {
    let fx = (u * sw as f32 - 0.5).clamp(0.0, (sw.saturating_sub(1)) as f32);
    let fy = (v * sh as f32 - 0.5).clamp(0.0, (sh.saturating_sub(1)) as f32);
    let x0 = fx.floor() as u32;
    let y0 = fy.floor() as u32;
    let x1 = (x0 + 1).min(sw - 1);
    let y1 = (y0 + 1).min(sh - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let px = |x: u32, y: u32| -> [f32; 4] {
        let at = (y * sw + x) as usize * 4;
        [
            f32::from(src[at]),
            f32::from(src[at + 1]),
            f32::from(src[at + 2]),
            f32::from(src[at + 3]),
        ]
    };
    let p00 = px(x0, y0);
    let p10 = px(x1, y0);
    let p01 = px(x0, y1);
    let p11 = px(x1, y1);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let b = lerp(lerp(p00[0], p10[0], tx), lerp(p01[0], p11[0], tx), ty);
    let g = lerp(lerp(p00[1], p10[1], tx), lerp(p01[1], p11[1], tx), ty);
    let r = lerp(lerp(p00[2], p10[2], tx), lerp(p01[2], p11[2], tx), ty);
    let a = lerp(lerp(p00[3], p10[3], tx), lerp(p01[3], p11[3], tx), ty) / 255.0;
    (b, g, r, a)
}

/// Composites a straight-alpha BGRA image onto `c` with bilinear filtering.
#[allow(clippy::too_many_arguments)]
pub(in crate::panels) fn draw_bitmap(
    c: &mut Canvas,
    dst_x: f32,
    dst_y: f32,
    dst_w: f32,
    dst_h: f32,
    src_w: u32,
    src_h: u32,
    src_bgra: &[u8],
    alpha: f32,
) {
    if dst_w <= 0.5 || dst_h <= 0.5 || src_w == 0 || src_h == 0 || alpha <= 0.0 {
        return;
    }
    let expected = (src_w as usize) * (src_h as usize) * 4;
    if src_bgra.len() < expected {
        return;
    }
    let (cw, ch, buf) = c.pixels_bgra_mut();
    let x0 = (dst_x.floor() as i32).max(0);
    let y0 = (dst_y.floor() as i32).max(0);
    let x1 = ((dst_x + dst_w).ceil() as i32).min(cw as i32);
    let y1 = ((dst_y + dst_h).ceil() as i32).min(ch as i32);
    let alpha = alpha.clamp(0.0, 1.0);
    for py in y0..y1 {
        let v = ((py as f32 + 0.5 - dst_y) / dst_h).clamp(0.0, 1.0);
        for px in x0..x1 {
            let u = ((px as f32 + 0.5 - dst_x) / dst_w).clamp(0.0, 1.0);
            let (sb, sg, sr, sa) = sample_bgra(src_bgra, src_w, src_h, u, v);
            let a = (sa * alpha).clamp(0.0, 1.0);
            if a <= 0.002 {
                continue;
            }
            let at = (py as usize * cw as usize + px as usize) * 4;
            let inv = 1.0 - a;
            buf[at] = (f32::from(buf[at]) * inv + sb * a).round().clamp(0.0, 255.0) as u8;
            buf[at + 1] = (f32::from(buf[at + 1]) * inv + sg * a).round().clamp(0.0, 255.0) as u8;
            buf[at + 2] = (f32::from(buf[at + 2]) * inv + sr * a).round().clamp(0.0, 255.0) as u8;
            buf[at + 3] = 0xFF;
        }
    }
}

/// Draws a square straight-alpha BGRA portrait inside a smooth rounded box with an optional rim.
#[allow(clippy::too_many_arguments)]
pub(in crate::panels) fn draw_rounded_portrait(
    c: &mut Canvas,
    dst_x: f32,
    dst_y: f32,
    side: f32,
    radius: f32,
    src_w: u32,
    src_h: u32,
    src_bgra: &[u8],
    border_col: Option<Rgb>,
    border_px: f32,
) {
    if side <= 2.0 || src_w == 0 || src_h == 0 || src_bgra.len() < (src_w as usize * src_h as usize * 4) {
        return;
    }
    let (cw, ch, buf) = c.pixels_bgra_mut();
    let r = radius.min(side * 0.5).max(0.0);
    let cx = dst_x + side * 0.5;
    let cy = dst_y + side * 0.5;
    let half = side * 0.5 - r;
    let x0 = ((dst_x - border_px - 1.0).floor() as i32).max(0);
    let y0 = ((dst_y - border_px - 1.0).floor() as i32).max(0);
    let x1 = ((dst_x + side + border_px + 1.0).ceil() as i32).min(cw as i32);
    let y1 = ((dst_y + side + border_px + 1.0).ceil() as i32).min(ch as i32);
    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let v = ((fy - dst_y) / side).clamp(0.0, 1.0);
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let qx = (fx - cx).abs() - half;
            let qy = (fy - cy).abs() - half;
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
            let inside = (0.5 - outside).clamp(0.0, 1.0);
            if inside <= 0.002 {
                continue;
            }
            let at = (py as usize * cw as usize + px as usize) * 4;
            if border_px > 0.0
                && let Some(bcol) = border_col
                && outside > -border_px
            {
                let rim = ((outside + border_px + 0.5).clamp(0.0, 1.0) * inside).clamp(0.0, 1.0);
                let inv = 1.0 - rim;
                buf[at] = (f32::from(buf[at]) * inv + f32::from(bcol.2) * rim).round().clamp(0.0, 255.0) as u8;
                buf[at + 1] = (f32::from(buf[at + 1]) * inv + f32::from(bcol.1) * rim).round().clamp(0.0, 255.0) as u8;
                buf[at + 2] = (f32::from(buf[at + 2]) * inv + f32::from(bcol.0) * rim).round().clamp(0.0, 255.0) as u8;
                buf[at + 3] = 0xFF;
                continue;
            }
            let u = ((fx - dst_x) / side).clamp(0.0, 1.0);
            let (sb, sg, sr, sa) = sample_bgra(src_bgra, src_w, src_h, u, v);
            let a = (sa * inside).clamp(0.0, 1.0);
            let inv = 1.0 - a;
            buf[at] = (f32::from(buf[at]) * inv + sb * a).round().clamp(0.0, 255.0) as u8;
            buf[at + 1] = (f32::from(buf[at + 1]) * inv + sg * a).round().clamp(0.0, 255.0) as u8;
            buf[at + 2] = (f32::from(buf[at + 2]) * inv + sr * a).round().clamp(0.0, 255.0) as u8;
            buf[at + 3] = 0xFF;
        }
    }
}
