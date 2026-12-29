//! Code verification, typed memory reads, and patch installation helpers for `native_jobs`.

use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
use std::sync::OnceLock;
use std::sync::atomic::AtomicUsize;

use darner_loader::replace::{Call, Entry, ReplaceError, replace_all};

pub(super) struct Code(pub usize, pub usize, pub &'static str);

static BASE: OnceLock<usize> = OnceLock::new();

pub(super) fn mapped(base: usize) {
    let _ = BASE.set(base);
}

#[inline(always)]
pub(super) fn base() -> usize {
    *BASE.get().expect("native_jobs base initialized before use")
}

#[inline(always)]
pub(super) unsafe fn read<T: Copy>(at: usize) -> T {
    // SAFETY: caller ensures `at` holds a readable `T` within the title's address space.
    unsafe { (at as *const T).read_unaligned() }
}

#[inline(always)]
pub(super) unsafe fn write<T>(at: usize, value: T) {
    // SAFETY: caller ensures `at` is writable for `T`.
    unsafe { (at as *mut T).write_unaligned(value) }
}

#[inline(always)]
pub(super) unsafe fn title<F>(at: usize) -> F {
    let addr = base() + at;
    // SAFETY: caller verifies exact retail code/signature at `base + at` matching `F`.
    unsafe { std::mem::transmute_copy::<usize, F>(&addr) }
}

#[inline(always)]
pub(super) unsafe fn global<T: Copy>(at: usize) -> T {
    // SAFETY: caller ensures `base() + at` holds a readable global scalar `T`.
    unsafe { read(base() + at) }
}

#[inline(always)]
pub(super) fn fetch(at: usize) {
    // SAFETY: `_mm_prefetch` never faults on invalid addresses on x86-64.
    unsafe { _mm_prefetch::<_MM_HINT_T0>(at as *const i8) };
}

#[inline(always)]
pub(super) fn fetch_owned(at: usize) {
    // SAFETY: prefetch hint is non-faulting; brings line into L1 cache for upcoming write.
    unsafe { _mm_prefetch::<_MM_HINT_T0>(at as *const i8) };
}

pub(super) fn unchanged(start: usize, end: usize, expected: &str) -> bool {
    let base = base();
    // SAFETY: `[base + start, base + end)` is mapped read-only retail `.text` verified before hooks run.
    let code = unsafe { std::slice::from_raw_parts((base + start) as *const u8, end - start) };
    blake3::hash(code).to_hex().as_str() == expected
}

pub(super) fn same(what: &str, code: &[Code]) -> bool {
    let matches = code
        .iter()
        .all(|Code(start, end, expected)| unchanged(*start, *end, expected));
    if !matches {
        tracing::warn!(what, "native_jobs: keeping the title's code, instructions differ");
    }
    matches
}

pub(super) fn entry<'a>(name: &'a str, at: usize, expected: &'a [u8], with: usize) -> Entry<'a> {
    Entry {
        name,
        at: base() + at,
        expected,
        with,
    }
}

pub(super) fn called(at: usize) -> Option<usize> {
    // SAFETY: caller ensures `base() + at` holds at least 5 bytes of mapped code.
    let bytes = unsafe { read::<[u8; 5]>(base() + at) };
    if bytes[0] != 0xE8 {
        return None;
    }
    let disp = i32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
    Some((base() + at + 5).wrapping_add_signed(disp as isize))
}

pub(super) fn call<'a>(name: &'a str, at: usize, target: usize, with: usize) -> Call<'a> {
    let rel = (target as isize).wrapping_sub(at as isize + 5) as i32;
    let [a, b, c, d] = rel.to_le_bytes();
    Call {
        name,
        at: base() + at,
        expected: [0xE8, a, b, c, d],
        with,
    }
}

pub(super) fn calls<'a>(
    name: &'a str,
    sites: &[(usize, usize, usize)],
) -> Vec<Call<'a>> {
    sites
        .iter()
        .map(|&(at, target, with)| call(name, at, target, with))
        .collect()
}

pub(super) fn over(
    name: &str,
    at: usize,
    displaced: &[u8],
    rip_relative: &[usize],
    with: usize,
    original: &AtomicUsize,
) -> bool {
    // SAFETY: caller verified the bytes at `base + at` match `displaced` before execution starts.
    match unsafe { darner_loader::detour(base() + at, displaced, rip_relative, with, original) } {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(name, %error, "native_jobs: detour not placed, keeping title code");
            false
        }
    }
}

pub(super) fn kept<T>(name: &str, result: Result<T, ReplaceError>) -> Result<(), ReplaceError> {
    match result {
        Ok(_) => Ok(()),
        Err(error @ ReplaceError::NotPutBack { .. }) => Err(error),
        Err(error) => {
            tracing::warn!(name, %error, "native_jobs: keeping title code");
            Ok(())
        }
    }
}

pub(super) fn place(
    name: &str,
    entries: &[Entry<'_>],
    calls: &[Call<'_>],
) -> Result<(), ReplaceError> {
    // SAFETY: callers validate code hashes/signatures before calling `place`.
    kept(name, unsafe { replace_all(entries, calls) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_computes_expected_rel32_forward_and_backward() {
        let _ = BASE.set(0x1_0000_0000);
        let fwd = call("fwd", 0x100, 0x205, 0);
        assert_eq!(fwd.expected, [0xE8, 0x00, 0x01, 0x00, 0x00]);
        let back = call("back", 0x200, 0x105, 0);
        assert_eq!(back.expected, [0xE8, 0x00, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn kept_passes_non_fatal_errors_and_propagates_not_put_back() {
        let benign: Result<(), ReplaceError> = Err(ReplaceError::OtherCode {
            name: "x".into(),
            at: 0,
            expected: vec![1],
            found: vec![2],
        });
        assert!(kept("x", benign).is_ok());
        let fatal: Result<(), ReplaceError> = Err(ReplaceError::NotPutBack {
            name: "x".into(),
            at: 0,
            source: std::io::Error::other("io"),
        });
        assert!(matches!(kept("x", fatal), Err(ReplaceError::NotPutBack { .. })));
    }
}
