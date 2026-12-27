//! Enables the title's native "Exit Game" entry in Pause > Game and exits cleanly on confirmation.
//!
//! Offsets and byte signatures match title build `1.0.2.1` (`b99f876b74d4a77f`), as documented in
//! `larp-more-better/larp-more-better` (`native_pause/exitgame.rs`, GPL-3.0-or-later). Set
//! `DARNER_EXIT_GAME=0` to leave the title's pause menu untouched.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering::*};

use windows_sys::Win32::System::Memory::{
    MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
};

const ENV_OPT: &str = "DARNER_EXIT_GAME";

const EVENT_SLOT: usize = 0x062f_1010;
const ENTER_RVA: usize = 0x027d_d320;
const ENTER_PROLOGUE: [u8; 11] = [0x56, 0x57, 0x48, 0x83, 0xec, 0x38, 0x48, 0x8d, 0x7c, 0x24, 0x20];
const HASH_AT: usize = 0x20;
const EXIT_GAME: u32 = 0xf352_993a; // joaat_lower("EXIT_GAME")

const EXIT_ARGUMENT: usize = 0x0235_6cc2;
const EXIT_SETTER: usize = 0x023a_d380;
const EXIT_SETTER_BYTES: [u8; 15] =
    [0x48, 0x83, 0xc1, 0x0c, 0x41, 0xb8, 0xd2, 0x6a, 0xc4, 0x01, 0xe9, 0xb1, 0xfe, 0xff, 0xff];
const EXIT_CALL: [u8; 8] = [0x44, 0x89, 0xf2, 0xe8, 0xb6, 0x66, 0x05, 0x00];
const ALWAYS_SHOW_EXIT: [u8; 8] = [0xb2, 0x01, 0x90, 0xe8, 0xb6, 0x66, 0x05, 0x00];

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

fn disabled_by(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
}

fn readable(address: usize, len: usize) -> bool {
    if address == 0 || len == 0 {
        return false;
    }
    let mut info = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: `info` is stack-allocated and matches the queried structure size.
    let got = unsafe { VirtualQuery(address as *const c_void, &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
    if got == 0 || info.State != MEM_COMMIT || info.Protect == 0 || (info.Protect & (PAGE_NOACCESS | PAGE_GUARD)) != 0 {
        return false;
    }
    let end = (info.BaseAddress as usize).saturating_add(info.RegionSize);
    address.saturating_add(len) <= end
}

fn matches_bytes(address: usize, expected: &[u8]) -> bool {
    if !readable(address, expected.len()) {
        return false;
    }
    // SAFETY: `readable` confirmed committed, accessible memory for `expected.len()` bytes.
    unsafe { std::slice::from_raw_parts(address as *const u8, expected.len()) == expected }
}

unsafe extern "system" fn entered(state: *mut u8) {
    if !state.is_null() {
        // SAFETY: `state` is the title script-event struct passed to `ENTER_RVA`; `+HASH_AT` holds the event hash.
        let hash = unsafe { state.add(HASH_AT).cast::<u32>().read_unaligned() };
        if hash == EXIT_GAME {
            crate::system::ending::end("Exit Game in the pause menu");
            return;
        }
    }
    let next = ORIGINAL.load(Acquire);
    if next != 0 {
        // SAFETY: `ORIGINAL` holds the verified `base + ENTER_RVA` address.
        let original: unsafe extern "system" fn(*mut u8) = unsafe { std::mem::transmute(next) };
        unsafe { original(state) };
    }
}

/// Enables Pause > Game > Exit Game on build `1.0.2.1` and routes `EXIT_GAME` to clean process shutdown.
pub(crate) fn install(build: &str, base: usize) {
    if disabled_by(std::env::var(ENV_OPT).ok().as_deref()) {
        tracing::info!("pause: Exit Game disabled by {ENV_OPT}");
        return;
    }
    if !build.starts_with(crate::scripthook::BUILD_B99F876B) {
        tracing::info!(build, "pause: Exit Game skipped (unknown title build)");
        return;
    }
    if base == 0
        || !matches_bytes(base + EXIT_SETTER, &EXIT_SETTER_BYTES)
        || !matches_bytes(base + EXIT_ARGUMENT, &EXIT_CALL)
        || !matches_bytes(base + ENTER_RVA, &ENTER_PROLOGUE)
    {
        tracing::warn!("pause: Exit Game skipped (signature mismatch)");
        return;
    }
    let enter_addr = base + ENTER_RVA;
    let slot_addr = base + EVENT_SLOT;
    let old_slot = enter_addr.to_le_bytes();
    if !matches_bytes(slot_addr, &old_slot) {
        tracing::warn!("pause: Exit Game skipped (script event slot mismatch)");
        return;
    }
    ORIGINAL.store(enter_addr, Release);
    // SAFETY: every target range was verified against 1.0.2.1 bytes and holds valid machine code / aligned pointer.
    if let Err(err) = unsafe { darner_loader::patch(base + EXIT_ARGUMENT, &EXIT_CALL, &ALWAYS_SHOW_EXIT) } {
        ORIGINAL.store(0, Release);
        tracing::warn!("pause: Exit Game could not patch UI flag: {err}");
        return;
    }
    let hook_slot = (entered as *const () as usize).to_le_bytes();
    // SAFETY: `slot_addr` holds `old_slot`; replacing it installs our filter around `enter_addr`.
    if let Err(err) = unsafe { darner_loader::patch(slot_addr, &old_slot, &hook_slot) } {
        // SAFETY: rollback UI flag patch on failure.
        let _ = unsafe { darner_loader::patch(base + EXIT_ARGUMENT, &ALWAYS_SHOW_EXIT, &EXIT_CALL) };
        ORIGINAL.store(0, Release);
        tracing::warn!("pause: Exit Game could not hook event slot: {err}");
        return;
    }
    tracing::info!("pause: Exit Game enabled in Pause > Game menu");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joaat_lower(s: &str) -> u32 {
        let mut h = 0u32;
        for b in s.bytes() {
            h = h.wrapping_add(u32::from(b.to_ascii_lowercase()));
            h = h.wrapping_add(h << 10);
            h ^= h >> 6;
        }
        h = h.wrapping_add(h << 3);
        h ^= h >> 11;
        h.wrapping_add(h << 15)
    }

    #[test]
    fn exit_game_hash_matches_joaat() {
        assert_eq!(joaat_lower("EXIT_GAME"), EXIT_GAME);
        assert!(crate::title::BUILD.starts_with(crate::scripthook::BUILD_B99F876B));
    }

    #[test]
    fn env_opt_out_parses_falsey_values() {
        assert!(!disabled_by(None));
        assert!(!disabled_by(Some("1")));
        assert!(disabled_by(Some("0")));
        assert!(disabled_by(Some("off")));
        assert!(disabled_by(Some("FALSE")));
    }

    #[test]
    fn always_show_exit_keeps_call_displacement() {
        assert_eq!(EXIT_ARGUMENT + 8 + 0x0005_66b6, EXIT_SETTER);
        assert_eq!(&ALWAYS_SHOW_EXIT[3..], &EXIT_CALL[3..]);
        assert_eq!(&ALWAYS_SHOW_EXIT[..3], &[0xb2, 0x01, 0x90]);
    }
}
