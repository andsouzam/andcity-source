//! Reference-counted audio-effect chain clears (`PengVIn` `title/mixer/chains.rs`, GPL-3.0-or-later).

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use darner_loader::{call_site, patch, restore_bytes};

use super::super::image;

const CLEAR: usize = 0x83_fc69;
const CLEARED: usize = 0x7_b99d;
const SWAP: usize = 0x83_fbc0;
const TUNE: usize = 0x50e_5c00;
const FIRST_SWAP: usize = 0x83_fb31;
const FIRST_TUNE: usize = 0x83_fb44;
const LATER_SWAP: usize = 0x50e_5bb6;

const CLEARS_ON_THE_WAY: usize = 0x80d;
const NUMBERS: usize = 0x38;
const IN_PLACE: usize = 0xd4;
const HOLDS_EARLIER: usize = 0xd5;

const SENDS_A_CLEAR: [u8; 23] = [
    0x48, 0x89, 0xf1, 0xba, 0x09, 0x00, 0x00, 0x00, 0x41, 0xb0, 0x01, 0xc6, 0x86, 0x0c, 0x08, 0x00,
    0x00, 0x00, 0xe8, 0x00, 0xbd, 0x83, 0xff,
];
const COUNTS_A_CLEAR: [u8; 23] = [
    0xc6, 0x86, 0x0c, 0x08, 0x00, 0x00, 0x00, 0xf0, 0xfe, 0x86, 0x0d, 0x08, 0x00, 0x00, 0x66, 0x0f,
    0x1f, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00,
];
const FORGETS_ALL_CLEARS: [u8; 7] = [0x44, 0x88, 0x81, 0x0d, 0x08, 0x00, 0x00];
const FORGETS_ONE_CLEAR: [u8; 7] = [0xf0, 0xfe, 0x89, 0x0d, 0x08, 0x00, 0x00];

type Step = unsafe extern "win64" fn(usize, usize, usize, usize);

static BASE: AtomicUsize = AtomicUsize::new(0);

unsafe extern "win64" fn swap(chain: usize, effects: usize, group: usize, values: usize) {
    // SAFETY: mirrors title call signature with valid chain/group pointers.
    unsafe {
        let holds_earlier = ((chain + HOLDS_EARLIER) as *const u8).read() != 0;
        let clears = AtomicU8::from_ptr((group + CLEARS_ON_THE_WAY) as *mut u8);
        if !holds_earlier && clears.load(Ordering::Acquire) != 0 {
            return;
        }
        let original: Step = std::mem::transmute(BASE.load(Ordering::Relaxed) + SWAP);
        original(chain, effects, group, values);
    }
}

unsafe extern "win64" fn tune(group: usize, values: usize, effects: usize, numbers: usize) {
    // SAFETY: mirrors title call signature with valid numbers pointer.
    unsafe {
        if ((numbers - NUMBERS + IN_PLACE) as *const u8).read() == 0 {
            return;
        }
        let original: Step = std::mem::transmute(BASE.load(Ordering::Relaxed) + TUNE);
        original(group, values, effects, numbers);
    }
}

fn call_bytes(at: usize, target: usize) -> [u8; 5] {
    let [a, b, c, d] = (target as i32 - at as i32 - 5).to_le_bytes();
    [0xe8, a, b, c, d]
}

/// # Safety
/// Retail `1.0.2.1` image mapped at `base` and idle.
pub(super) unsafe fn install(base: usize) {
    let swap_addr = swap as *const () as usize;
    let tune_addr = tune as *const () as usize;
    let call_defs = [
        (FIRST_SWAP, call_bytes(FIRST_SWAP, SWAP), swap_addr),
        (FIRST_TUNE, call_bytes(FIRST_TUNE, TUNE), tune_addr),
        (LATER_SWAP, call_bytes(LATER_SWAP, SWAP), swap_addr),
    ];

    let ok = image::matches(base, CLEAR, &SENDS_A_CLEAR)
        && image::matches(base, CLEARED, &FORGETS_ALL_CLEARS)
        && call_defs.iter().all(|&(at, ref exp, _)| image::matches(base, at, exp));
    if !ok {
        tracing::warn!("mixer chains: keeping title chains, bytes differ");
        return;
    }

    BASE.store(base, Ordering::Relaxed);
    // SAFETY: verified idle retail sites above.
    unsafe {
        if patch(base + CLEAR, &SENDS_A_CLEAR, &COUNTS_A_CLEAR).is_err() {
            return;
        }
        if patch(base + CLEARED, &FORGETS_ALL_CLEARS, &FORGETS_ONE_CLEAR).is_err() {
            let _ = restore_bytes(base + CLEAR, &SENDS_A_CLEAR);
            return;
        }
        let mut placed = 0usize;
        for &(at, ref exp, hook) in &call_defs {
            if call_site(base + at, exp, hook).is_err() {
                for &(prev_at, ref prev_exp, _) in &call_defs[..placed] {
                    let _ = restore_bytes(base + prev_at, prev_exp);
                }
                let _ = restore_bytes(base + CLEARED, &FORGETS_ALL_CLEARS);
                let _ = restore_bytes(base + CLEAR, &SENDS_A_CLEAR);
                return;
            }
            placed += 1;
        }
    }
}
