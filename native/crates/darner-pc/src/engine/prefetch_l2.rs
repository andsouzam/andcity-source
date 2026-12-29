//! Upgrades `PREFETCHNTA` hints on reusable scene/material data to `PREFETCHT0` so lines stay
//! in L2 instead of bypassing cache (`PengVIn` `ahead/sites.rs::KEPT_IN_L2`, GPL-3.0-or-later).
//!
//! Toggleable via `DARNER_PREFETCH_L2=0` (on by default). Must run AFTER `entity_rates` / hash checks.

use darner_loader::patch;

use super::image;

const SWITCH: &str = "DARNER_PREFETCH_L2";

const KEPT_IN_L2: &[(usize, &[u8])] = &[
    (0x96909, &[0x41, 0x0f, 0x18, 0x40, 0x28]),
    (0x11100a, &[0x41, 0x0f, 0x18, 0x07]),
    (0x1111ce, &[0x41, 0x0f, 0x18, 0x07]),
    (0x221c283, &[0x0f, 0x18, 0x01]),
    (0x2570be0, &[0x0f, 0x18, 0x01]),
    (0x2628180, &[0x41, 0x0f, 0x18, 0x41, 0x20]),
    (0x267868e, &[0x0f, 0x18, 0x40, 0x20]),
    (0x35b726d, &[0x41, 0x0f, 0x18, 0x00]),
    (0x4e29753, &[0x0f, 0x18, 0x00]),
    (0x4e2975a, &[0x0f, 0x18, 0x00]),
    (0x4e66dd2, &[0x0f, 0x18, 0x01]),
    (0x4e67c26, &[0x0f, 0x18, 0x00]),
    (0x546c7ed, &[0x0f, 0x18, 0x00]),
];

fn to_t0(bytes: &[u8]) -> Option<(usize, u8)> {
    let opcode = bytes.windows(2).position(|w| w == [0x0f, 0x18])?;
    let modrm = opcode + 2;
    (modrm < bytes.len()).then(|| (modrm, bytes[modrm] | 0x08))
}

/// # Safety
/// The retail `1.0.2.1` image is mapped at `base` and no title threads are executing yet.
pub(super) unsafe fn install(hash: &str, base: usize) {
    if hash != image::BUILD || !super::stays_on(SWITCH) {
        return;
    }
    let mut patched = 0usize;
    for &(rva, old) in KEPT_IN_L2 {
        if !image::matches(base, rva, old) {
            continue;
        }
        let Some((modrm, new_modrm)) = to_t0(old) else { continue };
        let mut new = old.to_vec();
        new[modrm] = new_modrm;
        // SAFETY: verified single `PREFETCHNTA` instruction; switching `/0` -> `/1` (`PREFETCHT0`).
        if unsafe { patch(base + rva, old, &new) }.is_ok() {
            patched += 1;
        }
    }
    if patched > 0 {
        tracing::info!(patched, "prefetch L2: converted PREFETCHNTA sites to PREFETCHT0");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kept_site_decodes_prefetchnta_to_t0() {
        for &(rva, old) in KEPT_IN_L2 {
            let (modrm, byte) = to_t0(old).unwrap_or_else(|| panic!("bad encoding at {rva:#x}"));
            assert_eq!(old[modrm] & 0x38, 0, "expected /0 (NTA) at {rva:#x}");
            assert_eq!(byte & 0x38, 0x08, "expected /1 (T0) at {rva:#x}");
        }
    }
}
