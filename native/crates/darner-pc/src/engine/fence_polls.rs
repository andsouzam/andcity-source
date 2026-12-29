//! Replaces the title's `Sleep(0)` spin-polling inside its GPU fence poller (`+0x4FB_0AD0 -> +0x4FB_0C22`)
//! with OS `WaitOnAddress` waits on our tracked fence `Word`s (`PengVIn` `fence_polls.rs`, GPL-3.0-or-later).
//!
//! Toggleable via `DARNER_FENCE_POLLS=0` (on by default).

use super::image;

const SWITCH: &str = "DARNER_FENCE_POLLS";

const POLL: usize = 0x4FB_0AD0;
const POLL_LEN: usize = 0x161;
const POLL_BLAKE3: &str = "c485c725dad27f105203124e85fa25ec9a3ab85031718859db1fa8090179ad72";
const CONSOLE_STAND_INS: [(usize, [u8; 3], [u8; 3]); 2] = [
    (0x4FB_0BD7, [0x0f, 0x01, 0xfa], [0x0f, 0x1f, 0x00]),
    (0x4FB_0C00, [0x0f, 0x01, 0xfb], [0xf3, 0x90, 0x90]),
];

const REACHED_RVA: usize = 0x10_A330;
const REACHED_BYTES: [u8; 12] = [0x48, 0x29, 0xd1, 0x48, 0x0f, 0xba, 0xe1, 0x37, 0x0f, 0x93, 0xc0, 0xc3];

const SLEEP_0_RVA: usize = 0x4FB_0E90;
const SLEEP_0_BYTES: [u8; 9] = [0x31, 0xc9, 0x48, 0xff, 0x25, 0xff, 0x2c, 0x7e, 0x01];

const YIELD_RVA: usize = 0x4FB_0C22;
const YIELD_BYTES: [u8; 5] = [0xe8, 0x69, 0x02, 0x00, 0x00];

extern "win64" fn wait_polled(address: u64, target: u64) -> bool {
    crate::render::wait_polled(address, target)
}

fn mov_rax(value: usize) -> [u8; 10] {
    let mut out = [0x48, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0];
    out[2..].copy_from_slice(&(value as u64).to_le_bytes());
    out
}

fn stub(base: usize, wait: extern "win64" fn(u64, u64) -> bool) -> Vec<u8> {
    let mut waited = vec![0x48, 0x83, 0xec, 0x28, 0x48, 0x89, 0xf9, 0x48, 0x89, 0xf2];
    waited.extend(mov_rax(wait as usize));
    waited.extend([0xff, 0xd0, 0x48, 0x83, 0xc4, 0x28, 0x84, 0xc0, 0x74, 0x01, 0xc3]);
    let mut compared = mov_rax(base + REACHED_RVA).to_vec();
    compared.extend([0x49, 0x39, 0xc4, 0x75, waited.len() as u8]);
    let skipped = (compared.len() + waited.len()) as u8;
    let mut code = vec![0x4d, 0x85, 0xf6, 0x75, skipped];
    code.extend(compared);
    code.extend(waited);
    code.extend(mov_rax(base + SLEEP_0_RVA));
    code.extend([0xff, 0xe0]);
    code
}

fn recognized(base: usize) -> bool {
    let mut found = [0u8; POLL_LEN];
    if !image::read(base + POLL, &mut found) {
        return false;
    }
    for (at, console, stand_in) in CONSOLE_STAND_INS {
        let spot = &mut found[at - POLL..at - POLL + stand_in.len()];
        if *spot == stand_in {
            spot.copy_from_slice(&console);
        }
    }
    blake3::hash(&found).to_hex().as_str() == POLL_BLAKE3
}

/// # Safety
/// The retail `1.0.2.1` image is mapped at `base` and no title threads are executing yet.
pub(super) unsafe fn install(hash: &str, base: usize) {
    if hash != image::BUILD || !super::stays_on(SWITCH) {
        return;
    }
    if !recognized(base)
        || !image::matches(base, REACHED_RVA, &REACHED_BYTES)
        || !image::matches(base, SLEEP_0_RVA, &SLEEP_0_BYTES)
        || !image::matches(base, YIELD_RVA, &YIELD_BYTES)
    {
        tracing::warn!("fence polls: bytes differ from retail, left spinning");
        return;
    }
    // SAFETY: mapped verified retail sites, sealed near stub before title execution begins.
    let Some(mut call) = (unsafe { darner_loader::emit_near_stub(base + YIELD_RVA, |_| Some(stub(base, wait_polled))) }) else {
        tracing::warn!("fence polls: no stub within reach");
        return;
    };
    call[0] = 0xE8;
    // SAFETY: `YIELD_RVA` is the exact verified 5-byte `call` instruction replaced by `call <stub>`.
    match unsafe { darner_loader::patch(base + YIELD_RVA, &YIELD_BYTES, &call) } {
        Ok(()) => tracing::info!("fence polls: title fence poll sleeps via OS wait instead of Sleep(0)"),
        Err(why) => tracing::warn!("fence polls: patch failed: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_is_compact_and_well_formed() {
        let s = stub(0x1_4000_0000, wait_polled);
        assert!(s.len() < 128);
        assert!(s.ends_with(&[0xff, 0xe0]));
    }
}
