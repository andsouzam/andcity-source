//! Top-center pill showing the live Online Co-Op session status while a session is active.
use std::sync::Arc;

use darner_coop::coop;

use super::super::Pane;
use super::draw::{Face, Sheet, border, layout_scale, s, scale_for, shadow, text_px, theme};

/// Cached rasterized pill to avoid re-drawing on unchanged frames.
#[derive(Default)]
pub(in super::super) struct OnlineHud {
    before: Option<(String, [u32; 2], Arc<Pane>)>,
}

fn bar_text() -> Option<String> {
    if !crate::online::active() || !coop::should_draw_session_bar() {
        return None;
    }
    let pt = darner_core::i18n::language().starts_with("pt");
    let snap = coop::hud_snapshot();
    let raw = if !snap.session_pill_line.trim().is_empty() {
        snap.session_pill_line.clone()
    } else {
        crate::online::status()
    };
    let clean = darner_coop::display_pt::localize_text(raw, pt);
    (!clean.trim().is_empty()).then_some(clean)
}

fn paint(text: &str, pct: u32) -> Result<([u32; 2], Vec<u32>), String> {
    let of = |base| s(base, layout_scale(pct));
    let (room, high, pad, face) = (of(720), of(30), of(12), Face(text_px(13, pct), true));
    let wide = (Sheet::new([room, high])?.width(text, face).max(0) as u32 + 2 * pad).min(room);
    let mut c = Sheet::new([wide, high])?;
    let bar = of(2).max(2);
    c.ground(border(pct), bar);
    let fitted = c.fitted(text, face, wide.saturating_sub(2 * pad) as i32);
    c.text([pad as i32, (bar + of(5)) as i32], fitted, face, theme::TEXT, shadow(pct), false);
    Ok(([wide, high], c.texels(0.92)))
}

impl OnlineHud {
    pub(in super::super) fn pane(&mut self, picture: [u32; 2]) -> Option<Arc<Pane>> {
        let text = bar_text()?;
        if let Some((prev, over, pane)) = &self.before
            && (prev, over) == (&text, &picture)
        {
            return Some(pane.clone());
        }
        let pct = scale_for(picture[1]);
        let (size, texels) = match paint(&text, pct) {
            Ok(painted) => painted,
            Err(why) => {
                tracing::debug!("panels: online hud: {why}");
                return None;
            }
        };
        let margin = s(10, layout_scale(pct));
        let x = picture[0].saturating_sub(size[0]) / 2;
        let y = margin.min(picture[1].saturating_sub(size[1]));
        let pane = Arc::new(Pane { at: [x, y], size, texels });
        self.before = Some((text, picture, pane.clone()));
        Some(pane)
    }
}
