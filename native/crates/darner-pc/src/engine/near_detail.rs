//! Double-precision near-detail frustum far-corner calculation (`DARNER_STEADY_NEAR_DETAIL`)
//! ported from `clancy-larp` (`mandy`, GPL-3.0-or-later) for retail `b99f876b`.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const CORNER: (usize, usize, u64) = (0x55C_A220, 964, 0x50F0_F85C_1E64_7A6C);
const CALLS: [usize; 8] = [0xA1_C6C9, 0xA1_C6E6, 0xA1_C703, 0xA1_C720, 0xA1_C8AB, 0xA1_C8CD, 0xA1_C8EF, 0xA1_C914];
const CAMERA: usize = 0x40;
const LENS: usize = 0x80;
const SCREEN: usize = 0x200;
const SAY_AFTER: u32 = 30_000;

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3))
}

fn call_of(at: usize) -> [u8; 5] {
    let to = (CORNER.0 as i64 - (at as i64 + 5)) as i32;
    let mut code = [0xE8; 5];
    code[1..].copy_from_slice(&to.to_le_bytes());
    code
}

type Corner = unsafe extern "system" fn(*const u8, f32, f32, *mut [f32; 4], *mut [f32; 4]);
static TITLE: AtomicUsize = AtomicUsize::new(0);
static ASKED: AtomicU32 = AtomicU32::new(0);
static OFF: AtomicU32 = AtomicU32::new(0);

type Matrix = [[f64; 4]; 4];

unsafe fn matrix(view: *const u8, at: usize) -> Matrix {
    unsafe { view.add(at).cast::<[[f32; 4]; 4]>().read_unaligned() }.map(|row| row.map(f64::from))
}

fn product(first: &Matrix, then: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| first[r][k] * then[k][c]).sum()))
}

fn determinant(m: &Matrix) -> f64 {
    let pair = |r: usize, a: usize, b: usize| m[r][a] * m[r + 1][b] - m[r][b] * m[r + 1][a];
    pair(0, 0, 1) * pair(2, 2, 3) - pair(0, 0, 2) * pair(2, 1, 3)
        + pair(0, 0, 3) * pair(2, 1, 2)
        + pair(0, 1, 2) * pair(2, 0, 3)
        - pair(0, 1, 3) * pair(2, 0, 2)
        + pair(0, 2, 3) * pair(2, 0, 1)
}

fn seen_through(to_screen: &Matrix, on_screen: [f64; 4]) -> Option<[f32; 4]> {
    let [x, y, z, w] = std::array::from_fn(|row| {
        let mut replaced = *to_screen;
        replaced[row] = on_screen;
        determinant(&replaced)
    });
    let point = [x / w, y / w, z / w].map(|v| v as f32);
    point.iter().all(|v| v.is_finite()).then_some([point[0], point[1], point[2], 1.0])
}

unsafe fn far_point(view: *const u8, x: f32, y: f32) -> Option<[f32; 4]> {
    let [camera, lens, screen] = [CAMERA, LENS, SCREEN].map(|at| unsafe { matrix(view, at) });
    seen_through(&product(&product(&camera, &lens), &screen), [f64::from(x), f64::from(y), 1.0, 1.0])
}

fn note(asked: &AtomicU32, off: &AtomicU32, title: [f32; 4], ours: [f32; 4]) -> Option<String> {
    let apart = (0..3).map(|i| (title[i] - ours[i]).abs()).fold(0.0, f32::max);
    if apart.is_finite() {
        off.fetch_max(apart.to_bits(), Ordering::Relaxed);
    }
    (asked.fetch_add(1, Ordering::Relaxed) + 1 == SAY_AFTER).then(|| {
        format!(
            "near detail: over {SAY_AFTER} far corners the title drifted up to {:.0} units (DARNER_STEADY_NEAR_DETAIL)",
            f32::from_bits(off.load(Ordering::Relaxed))
        )
    })
}

unsafe extern "system" fn corner(view: *const u8, x: f32, y: f32, near: *mut [f32; 4], far: *mut [f32; 4]) {
    unsafe {
        std::mem::transmute::<usize, Corner>(TITLE.load(Ordering::Acquire))(view, x, y, near, far);
        let Some(point) = far_point(view, x, y) else {
            return;
        };
        if let Some(line) = note(&ASKED, &OFF, far.read_unaligned(), point) {
            tracing::info!("{line}");
        }
        far.write_unaligned(point);
    }
}

/// Stabilizes near-detail frustum corners on retail `b99f876b`.
///
/// # Safety
/// The image mapped at `base` must match `crate::engine::image::BUILD` and no title code is running yet.
pub(super) unsafe fn install(hash: &str, base: usize) {
    if !super::enabled("DARNER_STEADY_NEAR_DETAIL") {
        tracing::info!("near detail: disabled by switch (DARNER_STEADY_NEAR_DETAIL)");
        return;
    }
    if hash != super::image::BUILD || base == 0 {
        return;
    }
    let code = |at: usize, len: usize| unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) };
    if fnv(code(CORNER.0, CORNER.1)) != CORNER.2 || CALLS.iter().any(|&at| !super::image::matches(base, at, &call_of(at))) {
        tracing::warn!("near detail: unexpected retail signature; left unchanged (DARNER_STEADY_NEAR_DETAIL)");
        return;
    }
    TITLE.store(base + CORNER.0, Ordering::Release);
    for at in CALLS {
        if let Err(e) = unsafe { darner_loader::call_site(base + at, &call_of(at), corner as *const () as usize) } {
            tracing::warn!("near detail: title+{at:#x}: {e}");
            return;
        }
    }
    tracing::info!("near detail: stabilized frustum corners (DARNER_STEADY_NEAR_DETAIL)");
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [2560.0, 1440.0];
    const CORNERS: [[f32; 2]; 4] = [[0.0, 0.0], [SIZE[0], 0.0], SIZE, [0.0, SIZE[1]]];
    const NEAR: f64 = 0.05;
    const FAR: f64 = 10_000.0;
    const HALF: [f64; 2] = [0.8, 0.45];

    #[repr(C, align(16))]
    struct View([u8; 0x240]);

    fn view(eye: [f64; 3], turn: f64, jitter: [f64; 2]) -> View {
        let (sin, cos) = turn.sin_cos();
        let axes = [[cos, sin, 0.0], [0.0, 0.0, 1.0], [sin, -cos, 0.0]];
        let mut camera = [[0.0; 4]; 4];
        for (c, axis) in axes.iter().enumerate() {
            for r in 0..3 {
                camera[r][c] = axis[r];
                camera[3][c] -= axis[r] * eye[r];
            }
        }
        camera[3][3] = 1.0;
        let size = SIZE.map(f64::from);
        let [jx, jy] = [2.0 * jitter[0] / size[0], 2.0 * jitter[1] / size[1]];
        let deep = FAR / (NEAR - FAR);
        let lens = [
            [1.0 / HALF[0], 0.0, 0.0, 0.0],
            [0.0, 1.0 / HALF[1], 0.0, 0.0],
            [jx, jy, deep, -1.0],
            [0.0, 0.0, deep * NEAR, 0.0],
        ];
        let [w, h] = size.map(|v| v / 2.0);
        let screen = [
            [w, 0.0, 0.0, 0.0],
            [0.0, -h, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [w, h, 0.0, 1.0],
        ];
        let mut bytes = [0xA5; 0x240];
        for (at, m) in [(CAMERA, camera), (LENS, lens), (SCREEN, screen)] {
            for (i, value) in m.iter().flatten().enumerate() {
                bytes[at + 4 * i..at + 4 * i + 4].copy_from_slice(&(*value as f32).to_le_bytes());
            }
        }
        View(bytes)
    }

    #[test]
    fn still_camera_far_corners_hold_steady_under_jitter() {
        let jitters = [[0.0, 0.0], [0.25, -0.17], [-0.375, 0.28], [0.125, 0.39]];
        let eye = [-3805.5, -6096.5, 12.5];
        let mut most = 0.0f32;
        for turn in [0.3, 1.9, 4.4] {
            for at in CORNERS {
                let seen: Vec<_> = jitters.iter().map(|&j| unsafe { far_point(view(eye, turn, j).0.as_ptr(), at[0], at[1]).unwrap() }).collect();
                for axis in 0..3 {
                    let max_v = seen.iter().map(|p| p[axis]).fold(f32::MIN, f32::max);
                    let min_v = seen.iter().map(|p| p[axis]).fold(f32::MAX, f32::min);
                    most = most.max(max_v - min_v);
                }
            }
        }
        assert!(most < 10.0, "drift was {most}");
    }
}
