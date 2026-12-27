//! Reading and comparing the program's bytes before anything of it is changed.
//! From Tequila (`apps/larp/src/poolfix.rs`, `image`), after larp-more-better v0.6.3 (GPL-3.0-or-later).
use std::ffi::c_void;

use darner_game::hooks::Function;

pub(super) const BUILD: &str = crate::title::BUILD;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn ReadProcessMemory(
        process: *mut c_void,
        src: *const c_void,
        dst: *mut c_void,
        len: usize,
        copied: *mut usize,
    ) -> i32;
}

// Let Windows check the source, including when an optional sampler
// races shutdown. Never accept a short read.
pub(super) fn read(address: usize, bytes: &mut [u8]) -> bool {
    if address == 0 || address.checked_add(bytes.len()).is_none() {
        return false;
    }
    let mut copied = 0;
    // SAFETY: bytes is writable for the requested length.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const _,
            bytes.as_mut_ptr().cast(),
            bytes.len(),
            &mut copied,
        )
    };
    ok != 0 && copied == bytes.len()
}

pub(super) fn matches(base: usize, rva: usize, expected: &[u8]) -> bool {
    let Some(addr) = base.checked_add(rva) else {
        return false;
    };
    let mut got = vec![0; expected.len()];
    base != 0 && !expected.is_empty() && read(addr, &mut got) && got == expected
}

pub(super) fn verify_entries(base: usize, entries: &[Function]) -> bool {
    for f in entries {
        if !matches(base, f.rva, f.entry) {
            tracing::warn!(
                "pool hook: unreadable or unexpected bytes at title+{:#x}, skipping group",
                f.rva
            );
            return false;
        }
    }
    true
}
