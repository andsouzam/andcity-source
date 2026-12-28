//! How large a picture the engine makes, and how large the one is the window is for: `resolution`, `aspect_ratio` and `supersampling` together.
//! From Darner's `picture.rs` and `supersample.rs` (GPL-3.0-or-later).
use darner_game::settings::{title_lists, TITLE_SIZES};

type Size = (u32, u32);

/// The engine's largest picture on either console. With supersampling it makes this one or none: at sizes between a window's and this one Darner's
/// players had it stop as it began (3200x1800, 2880x1620, 2400x1350).
const LARGEST: Size = (3840, 2160);
const LARGEST_ON_SMALL: Size = (2560, 1440);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shape {
    /// What the engine makes.
    pub(super) output: Size,
    /// What the window is for if that is smaller.
    pub(super) smaller: Option<Size>,
}

/// Computes the output width for `aspect` (`1=16:10`, `2=21:9`, `3=32:9`, `4=4:3`, `5=3:2`) at height `h`,
/// preserving Darner's canonical sizes at 1080p/1440p and scaling cleanly for all other heights.
fn aspect_width(h: u32, aspect: usize) -> Option<u32> {
    match (aspect, h) {
        (2, 1080) => Some(2560),
        (2, 1440) => Some(3440),
        (2, 2160) => Some(5120),
        (1, _) => Some((((u64::from(h) * 16 / 10) + 1) & !1) as u32),
        (2, _) => Some((((u64::from(h) * 43 / 18) + 1) & !1) as u32),
        (3, _) => Some((((u64::from(h) * 32 / 9) + 1) & !1) as u32),
        (4, _) => Some((((u64::from(h) * 4 / 3) + 1) & !1) as u32),
        (5, _) => Some((((u64::from(h) * 3 / 2) + 1) & !1) as u32),
        _ => None,
    }
}

/// The picture for the size the player chose, another shape for it (0: none) and how much larger the engine is to make it.
/// `small`: the engine has the smaller console's settings; aspect ratio selection remains completely free regardless of console preset.
pub(super) fn shape(chosen: Size, aspect: usize, factor: f64, small: bool) -> (Shape, Option<String>) {
    let plain = |output| Shape { output, smaller: None };
    let size = match aspect_width(chosen.1, aspect) {
        Some(width) => (width, chosen.1),
        None => chosen,
    };
    let mut why = None;
    if factor <= 1.0 {
        return (plain(size), why);
    }
    let largest = if small { LARGEST_ON_SMALL } else { LARGEST };
    let (w, h) = size;
    if u64::from(w) * 9 != u64::from(h) * 16 {
        why = Some(format!("supersampling needs a picture of 16:9, not {w}x{h}"));
    } else if h >= largest.1 {
        why = Some(format!("supersampling: {w}x{h} is as large as the engine's pictures get"));
    } else if f64::from(h) * factor < f64::from(largest.1) {
        let needs = f64::from(largest.1) / f64::from(h);
        why = Some(format!("supersampling by {factor}: the engine makes no picture between {w}x{h} and {}x{}, which takes {needs:.2}", largest.0, largest.1));
    } else {
        return (Shape { output: largest, smaller: Some(size) }, why);
    }
    (plain(size), why)
}

/// The largest of the engine's own sizes that fits in.
pub(super) fn listed((w, h): Size) -> Size {
    if title_lists(w, h) {
        return (w, h);
    }
    let fits = TITLE_SIZES.iter().copied().filter(|&(lw, lh)| lw <= w && lh <= h);
    fits.max_by_key(|&(lw, lh)| u64::from(lw) * u64::from(lh)).unwrap_or((1280, 720))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_has_the_shape_and_the_factor_asked_for_if_that_can_be() {
        let at = |chosen, aspect, factor, small| {
            let (s, why) = shape(chosen, aspect, factor, small);
            (s.output, s.smaller, why.is_some())
        };
        assert_eq!(at((2560, 1440), 0, 0.0, false), ((2560, 1440), None, false));
        assert_eq!(at((2560, 1080), 0, 0.0, false), ((2560, 1080), None, false));
        assert_eq!(at((3440, 1440), 0, 0.0, false), ((3440, 1440), None, false));
        assert_eq!(at((2560, 1440), 2, 0.0, false), ((3440, 1440), None, false));
        assert_eq!(at((2560, 1440), 5, 0.0, false), ((2160, 1440), None, false));
        assert_eq!(at((2560, 1440), 6, 0.0, false), ((2560, 1440), None, false));
        assert_eq!(at((1920, 1080), 2, 0.0, false), ((2560, 1080), None, false));
        assert_eq!(at((1920, 1080), 1, 0.0, false), ((1728, 1080), None, false));
        assert_eq!(at((2560, 1440), 3, 0.0, true), ((5120, 1440), None, false));
        assert_eq!(at((2560, 1080), 3, 0.0, true), ((3840, 1080), None, false));
        assert_eq!(at((3840, 2160), 1, 0.0, false), ((3456, 2160), None, false));
        // Larger than the window: the engine's largest, or not at all.
        assert_eq!(at((2560, 1440), 0, 1.5, false), ((3840, 2160), Some((2560, 1440)), false));
        assert_eq!(at((2560, 1440), 0, 2.0, false), ((3840, 2160), Some((2560, 1440)), false));
        assert_eq!(at((2560, 1440), 0, 1.25, false), ((2560, 1440), None, true));
        assert_eq!(at((1920, 1080), 0, 2.0, false), ((3840, 2160), Some((1920, 1080)), false));
        assert_eq!(at((1920, 1080), 0, 1.5, true), ((2560, 1440), Some((1920, 1080)), false));
        assert_eq!(at((3840, 2160), 0, 2.0, false), ((3840, 2160), None, true));
        assert_eq!(at((2560, 1440), 1, 2.0, false), ((2304, 1440), None, true));
        assert_eq!([(2560, 1440), (3000, 1600), (800, 600)].map(listed), [(2560, 1440), (2560, 1440), (1280, 720)]);
    }
}
