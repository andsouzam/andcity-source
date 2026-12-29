//! Drains pending async script callbacks and multi-pass GC finalizers during session shutdown
//! (`+0x29D_FAF0(8)`, retail `1.0.2.1`) before custom script-object pools are torn down at `+0x3E0_8E30`.
//!
//! Ported from `PengVIn` `script_shutdown_gc.rs` (GPL-3.0-or-later).
//! Toggleable via `DARNER_SCRIPT_SHUTDOWN_GC=0` (on by default).

use std::sync::atomic::{AtomicUsize, Ordering};

use super::image;

const SWITCH: &str = "DARNER_SCRIPT_SHUTDOWN_GC";

/// `ShutdownGC()`: `StartGC(1, 0); WaitGC(); return RunFinalizers();`.
const SHUTDOWN_GC_RVA: usize = 0x404_6C20;
/// Drains pending async script-callback entries from `+0xAAD_4540` back to `+0xAAD_4520`.
const DRAIN_ASYNC_QUEUE_RVA: usize = 0x67_1F60;

/// Tail of `+0x29D_FAF0(8)`.
const SHUTDOWN_CONTEXT_AT: usize = 0x29D_FB5A;
const SHUTDOWN_CONTEXT_BYTES: [u8; 35] = [
    0xB9, 0x08, 0x00, 0x00, 0x00, 0xE8, 0x7C, 0x94, 0x85, 0xFF, 0xE8, 0x77, 0x62, 0xFF, 0xFF,
    0xE8, 0xB2, 0x70, 0x66, 0x01, 0xE8, 0xBD, 0x92, 0x42, 0x01, 0xE8, 0xC8, 0x70, 0x66, 0x01,
    0xE8, 0xE3, 0x21, 0x44, 0x01,
];

/// `call +0x404_6C20` inside `SHUTDOWN_CONTEXT`.
const SHUTDOWN_GC_CALL_RVA: usize = 0x29D_FB69;
const SHUTDOWN_GC_CALL_BYTES: [u8; 5] = [0xE8, 0xB2, 0x70, 0x66, 0x01];

/// Full body of `+0x404_6C20` (`ShutdownGC`).
const SHUTDOWN_GC_FN_BYTES: [u8; 31] = [
    0x48, 0x83, 0xEC, 0x28, 0xB9, 0x01, 0x00, 0x00, 0x00, 0x31, 0xD2, 0xE8, 0xC0, 0xEB, 0x9B,
    0xFC, 0xE8, 0xBB, 0x64, 0xC9, 0xFC, 0x90, 0x48, 0x83, 0xC4, 0x28, 0xE9, 0x71, 0x9C, 0xD1,
    0xFD,
];

/// Prologue and empty-queue fast path of `+0x67_1F60` (`DrainPendingAsyncScriptCallbacks`).
const DRAIN_ASYNC_QUEUE_FN_BYTES: [u8; 32] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC,
    0x38, 0x8B, 0x05, 0xCE, 0x25, 0x46, 0x0A, 0x8B, 0x0D, 0xCC, 0x25, 0x46, 0x0A, 0x39, 0xC8,
    0x75, 0x11,
];

/// Full body of `+0x3E0_8E30` (tears down the five custom pools before unregistering `[+0x98C_1838]`).
const TEARDOWN_POOLS_FN_RVA: usize = 0x3E0_8E30;
const TEARDOWN_POOLS_FN_BYTES: [u8; 36] = [
    0x48, 0x83, 0xEC, 0x28, 0xE8, 0xD7, 0x76, 0xFD, 0xFF, 0xE8, 0x22, 0x00, 0x00, 0x00, 0x48,
    0x8B, 0x0D, 0xF3, 0x89, 0xAB, 0x05, 0xE8, 0x36, 0xD7, 0x81, 0xFD, 0x90, 0x48, 0x83, 0xC4,
    0x28, 0xE9, 0x1C, 0x00, 0x00, 0x00,
];

const SITES: [(usize, &[u8], &str); 4] = [
    (SHUTDOWN_CONTEXT_AT, &SHUTDOWN_CONTEXT_BYTES, "session shutdown ShutdownGC call"),
    (SHUTDOWN_GC_RVA, &SHUTDOWN_GC_FN_BYTES, "ShutdownGC helper"),
    (DRAIN_ASYNC_QUEUE_RVA, &DRAIN_ASYNC_QUEUE_FN_BYTES, "async script-callback drainer"),
    (TEARDOWN_POOLS_FN_RVA, &TEARDOWN_POOLS_FN_BYTES, "custom-pool teardown helper"),
];

const MAX_GC_PASSES: u32 = 64;

type DrainAsyncQueue = unsafe extern "win64" fn();
type ShutdownGc = unsafe extern "win64" fn() -> u8;

static DRAIN_ASYNC_QUEUE: AtomicUsize = AtomicUsize::new(0);
static SHUTDOWN_GC: AtomicUsize = AtomicUsize::new(0);

fn run_drain(drain_addr: usize, gc_addr: usize) -> (u8, u32) {
    if drain_addr != 0 {
        // SAFETY: verified retail `+0x67_1F60`, called in GC context 2 after script threads were destroyed.
        let drain: DrainAsyncQueue = unsafe { std::mem::transmute(drain_addr) };
        // SAFETY: as above.
        unsafe { drain() };
    }
    if gc_addr == 0 {
        return (0, 0);
    }
    // SAFETY: verified retail `+0x404_6C20`, called with GC context 2 active.
    let shutdown_gc: ShutdownGc = unsafe { std::mem::transmute(gc_addr) };
    let mut passes = 0u32;
    let mut last = 0u8;
    while passes < MAX_GC_PASSES {
        passes += 1;
        // SAFETY: as above.
        last = unsafe { shutdown_gc() };
        if last == 0 {
            break;
        }
    }
    (last, passes)
}

extern "win64" fn drain_session_gc() -> u8 {
    let (last, passes) = run_drain(
        DRAIN_ASYNC_QUEUE.load(Ordering::Acquire),
        SHUTDOWN_GC.load(Ordering::Acquire),
    );
    if last != 0 {
        tracing::warn!(passes, "script shutdown GC: finalizers remained active after pass limit");
    } else if passes > 1 {
        tracing::info!(passes, "script shutdown GC: drained finalizer-rescued GC objects before pool teardown");
    }
    last
}

/// # Safety
/// The retail `1.0.2.1` image is mapped at `base` and no title threads are executing yet.
pub(super) unsafe fn install(hash: &str, base: usize, size: usize) -> bool {
    if hash != image::BUILD || !super::stays_on(SWITCH) {
        return false;
    }
    for &(rva, expected, what) in &SITES {
        if rva.checked_add(expected.len()).is_none_or(|end| end > size) || !image::matches(base, rva, expected) {
            tracing::warn!(what, rva = format_args!("{rva:#x}"), "script shutdown GC: bytes differ from retail, left out");
            return false;
        }
    }
    DRAIN_ASYNC_QUEUE.store(base + DRAIN_ASYNC_QUEUE_RVA, Ordering::Release);
    SHUTDOWN_GC.store(base + SHUTDOWN_GC_RVA, Ordering::Release);

    let hook = drain_session_gc as *const () as usize;
    // SAFETY: `+0x29D_FB69` was verified inside `SHUTDOWN_CONTEXT` and no title threads run yet.
    if let Err(error) = unsafe { darner_loader::call_site(base + SHUTDOWN_GC_CALL_RVA, &SHUTDOWN_GC_CALL_BYTES, hook) } {
        tracing::warn!(%error, "script shutdown GC: could not hook ShutdownGC call site");
        return false;
    }
    tracing::info!("script shutdown GC: draining pending async callbacks and GC finalizers before pool teardown");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn drain_runs_async_queue_once_and_loops_shutdown_gc_until_zero_or_cap() {
        static DRAINS: AtomicU32 = AtomicU32::new(0);
        static GC_CALLS: AtomicU32 = AtomicU32::new(0);

        unsafe extern "win64" fn fake_drain() {
            DRAINS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe extern "win64" fn three_passes() -> u8 {
            let n = GC_CALLS.fetch_add(1, Ordering::Relaxed) + 1;
            u8::from(n < 3)
        }
        unsafe extern "win64" fn always_dirty() -> u8 {
            GC_CALLS.fetch_add(1, Ordering::Relaxed);
            1
        }

        DRAINS.store(0, Ordering::Relaxed);
        GC_CALLS.store(0, Ordering::Relaxed);
        assert_eq!(run_drain(fake_drain as *const () as usize, three_passes as *const () as usize), (0, 3));
        assert_eq!((DRAINS.load(Ordering::Relaxed), GC_CALLS.load(Ordering::Relaxed)), (1, 3));

        GC_CALLS.store(0, Ordering::Relaxed);
        assert_eq!(run_drain(fake_drain as *const () as usize, always_dirty as *const () as usize), (1, MAX_GC_PASSES));
        assert_eq!(GC_CALLS.load(Ordering::Relaxed), MAX_GC_PASSES);
    }
}
