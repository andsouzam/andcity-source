//! Synchronizes the ambient-entry pool (`0xA04_EC10`, retail `1.0.2.1`) against concurrent world clears
//! (`0x2E1_FE80` -> `0x1D0_E940` -> `0x1D0_EA20` -> `0x158_0F60` / `0x4A6_CD00`).
//!
//! Ported from `PengVIn` `world_clear_sync.rs` (GPL-3.0-or-later).
//! Toggleable via `DARNER_WORLD_CLEAR_SYNC=0` (on by default).

use darner_loader::{DetourError, absolute_jump, call_stub, patch, restore_bytes};

use super::image;

const SWITCH: &str = "DARNER_WORLD_CLEAR_SYNC";

const POOL_GLOBAL_RVA: usize = 0xA04_EC10;
const ADD_DEPENDENCY_RVA: usize = 0x190_2FD0;
const CURRENT_NODE_RVA: usize = 0x12E_C1F0;

const ALLOC_CONTEXT_AT: usize = 0xE5_0F86;
const ALLOC_CONTEXT_BYTES: [u8; 30] = [
    0xF0, 0x4C, 0x0F, 0xB1, 0x59, 0x20, 0x75, 0xD0, 0xF0, 0xFF, 0x41, 0x10, 0x8B, 0x41, 0x30,
    0x4C, 0x8B, 0x41, 0x28, 0x43, 0x09, 0x04, 0x88, 0x48, 0x8B, 0x39, 0x48, 0x85, 0xFF, 0x0F,
];
const ALLOC_PREMATURE_RVA: usize = 0xE5_0F92;
const ALLOC_PREMATURE_BYTES: [u8; 11] = [0x8B, 0x41, 0x30, 0x4C, 0x8B, 0x41, 0x28, 0x43, 0x09, 0x04, 0x88];

const ALLOC_TAIL_CONTEXT_AT: usize = 0xE5_1011;
const ALLOC_TAIL_CONTEXT_BYTES: [u8; 62] = [
    0x89, 0xC2, 0x48, 0x8B, 0x0D, 0xBE, 0x92, 0x30, 0x09, 0x48, 0x89, 0xD0, 0x48, 0xC1, 0xE0,
    0x04, 0x48, 0x01, 0xC1, 0x48, 0x89, 0x8F, 0x28, 0x0C, 0x00, 0x00, 0x48, 0x8D, 0x8F, 0x80,
    0x0A, 0x00, 0x00, 0x48, 0x03, 0x05, 0xAF, 0x92, 0x30, 0x09, 0x48, 0x89, 0x87, 0x30, 0x0C,
    0x00, 0x00, 0xE8, 0xBB, 0x2E, 0x05, 0x04, 0x48, 0x89, 0xF8, 0x48, 0x83, 0xC4, 0x28, 0x5F,
    0x5E, 0xC3,
];
const ALLOC_PUBLISH_CALL_RVA: usize = 0xE5_1040;
const ALLOC_PUBLISH_CALL_BYTES: [u8; 5] = [0xE8, 0xBB, 0x2E, 0x05, 0x04];

const STORE_A80_AT: usize = 0x4EA_3F00;
const STORE_A80_BYTES: [u8; 4] = [0x48, 0x89, 0x11, 0xC3];

const DAG_NODE13_SAVE_AT: usize = 0x2E1_DB5F;
const DAG_NODE13_SAVE_BYTES: [u8; 10] = [0x4C, 0x89, 0x64, 0x24, 0x50, 0xE8, 0x67, 0x54, 0xAE, 0xFE];
const CALLER_NODE13_RSP_OFFSET: u32 = 0x50;

const DAG_NODE18_CONTEXT_AT: usize = 0x2E1_DCFB;
const DAG_NODE18_CONTEXT_BYTES: [u8; 69] = [
    0x48, 0x8D, 0x05, 0x7E, 0x21, 0x00, 0x00, 0xBA, 0x33, 0xAB, 0x70, 0xC4, 0x45, 0x31, 0xC0,
    0x4C, 0x89, 0x35, 0x07, 0x89, 0xE1, 0x04, 0x4C, 0x89, 0x29, 0x48, 0x89, 0x41, 0x08, 0x48,
    0x8D, 0x05, 0x61, 0x66, 0x1E, 0xFD, 0x48, 0x89, 0x41, 0x10, 0x48, 0x8D, 0x05, 0x56, 0x66,
    0x1E, 0xFD, 0x48, 0x89, 0x41, 0x18, 0xE8, 0x5D, 0x88, 0xE6, 0xFE, 0x48, 0x89, 0x44, 0x24,
    0x30, 0xE8, 0xB3, 0xE4, 0x4C, 0xFE, 0x4C, 0x8B, 0xB0,
];
const DAG_NODE18_CURRENT_CALL_RVA: usize = 0x2E1_DD38;
const DAG_NODE18_CURRENT_CALL_BYTES: [u8; 5] = [0xE8, 0xB3, 0xE4, 0x4C, 0xFE];

const ADD_DEPENDENCY_BYTES: [u8; 16] = [
    0x56, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x85, 0xC9, 0x74, 0x28, 0x89, 0xD3, 0x48, 0x89, 0xCE,
];
const CURRENT_NODE_BYTES: [u8; 16] = [
    0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x00, 0x00, 0x00, 0x8B, 0x48, 0x3C, 0x48, 0x8B, 0x40, 0x40,
];

const SITES: [(usize, &[u8], &str); 7] = [
    (ALLOC_CONTEXT_AT, &ALLOC_CONTEXT_BYTES, "ambient pool premature active-flag store"),
    (ALLOC_TAIL_CONTEXT_AT, &ALLOC_TAIL_CONTEXT_BYTES, "ambient pool tail store"),
    (STORE_A80_AT, &STORE_A80_BYTES, "ambient pool +0xa80 store helper"),
    (DAG_NODE13_SAVE_AT, &DAG_NODE13_SAVE_BYTES, "DAG builder Node 13 spill"),
    (DAG_NODE18_CONTEXT_AT, &DAG_NODE18_CONTEXT_BYTES, "DAG builder Node 18 creation"),
    (ADD_DEPENDENCY_RVA, &ADD_DEPENDENCY_BYTES, "DAG AddDependency helper"),
    (CURRENT_NODE_RVA, &CURRENT_NODE_BYTES, "DAG CurrentNode helper"),
];

fn publish_slot_stub(pool_global: usize) -> Vec<u8> {
    let mut code = Vec::with_capacity(30);
    code.extend_from_slice(&[0x48, 0x89, 0x11]);
    code.extend_from_slice(&[0x48, 0xB8]);
    code.extend_from_slice(&(pool_global as u64).to_le_bytes());
    code.extend_from_slice(&[0x48, 0x8B, 0x00]);
    code.extend_from_slice(&[0x44, 0x8B, 0x40, 0x30]);
    code.extend_from_slice(&[0x48, 0x8B, 0x40, 0x28]);
    code.extend_from_slice(&[0xF0, 0x44, 0x09, 0x04, 0x90]);
    code.push(0xC3);
    code
}

fn dag_dependency_stub(add_dependency: usize, current_node: usize) -> Vec<u8> {
    const FRAME_SHIFT: u32 = 8 + 0x28;
    let node13_disp = CALLER_NODE13_RSP_OFFSET + FRAME_SHIFT;

    let mut code = Vec::with_capacity(47);
    code.extend_from_slice(&[0x48, 0x83, 0xEC, 0x28]);
    code.extend_from_slice(&[0x48, 0x8B, 0x8C, 0x24]);
    code.extend_from_slice(&node13_disp.to_le_bytes());
    code.extend_from_slice(&[0xBA, 0x01, 0x00, 0x00, 0x00]);
    code.extend_from_slice(&[0x48, 0xB8]);
    code.extend_from_slice(&(add_dependency as u64).to_le_bytes());
    code.extend_from_slice(&[0xFF, 0xD0]);
    code.extend_from_slice(&[0x48, 0x83, 0xC4, 0x28]);
    code.extend_from_slice(&absolute_jump(current_node));
    code
}

fn verify_sites(base: usize, size: usize) -> bool {
    if POOL_GLOBAL_RVA + 8 > size {
        tracing::warn!("world clear sync: pool global lies outside image; skipped");
        return false;
    }
    for &(rva, expected, what) in &SITES {
        if rva.checked_add(expected.len()).is_none_or(|end| end > size) || !image::matches(base, rva, expected) {
            tracing::warn!(what, rva = format_args!("{rva:#x}"), "world clear sync: bytes differ from retail");
            return false;
        }
    }
    true
}

/// # Safety
/// The retail `1.0.2.1` image is mapped at `base..base + size` and no title threads are executing yet.
pub(super) unsafe fn install(hash: &str, base: usize, size: usize) -> bool {
    if hash != image::BUILD || !super::stays_on(SWITCH) {
        return false;
    }
    if !verify_sites(base, size) {
        return false;
    }
    let publish_stub = publish_slot_stub(base + POOL_GLOBAL_RVA);
    let dag_stub = dag_dependency_stub(base + ADD_DEPENDENCY_RVA, base + CURRENT_NODE_RVA);

    // SAFETY: verified retail call site; no title thread executes yet.
    if let Err(error) = unsafe { call_stub(base + ALLOC_PUBLISH_CALL_RVA, &ALLOC_PUBLISH_CALL_BYTES, &publish_stub) } {
        let _ = error;
        let _ = unsafe { restore_bytes(base + ALLOC_PUBLISH_CALL_RVA, &ALLOC_PUBLISH_CALL_BYTES) };
        tracing::warn!("world clear sync: could not install deferred pool publication stub");
        return false;
    }

    // SAFETY: verified retail call site; rolls back previous stub on error.
    if let Err(error) = unsafe { call_stub(base + DAG_NODE18_CURRENT_CALL_RVA, &DAG_NODE18_CURRENT_CALL_BYTES, &dag_stub) } {
        let _: DetourError = error;
        // SAFETY: restoring idle verified call sites.
        unsafe {
            let _ = restore_bytes(base + DAG_NODE18_CURRENT_CALL_RVA, &DAG_NODE18_CURRENT_CALL_BYTES);
            let _ = restore_bytes(base + ALLOC_PUBLISH_CALL_RVA, &ALLOC_PUBLISH_CALL_BYTES);
        }
        tracing::warn!("world clear sync: could not order world-clear node after ambient spawner");
        return false;
    }

    // SAFETY: verified 11-byte premature publish inside `ALLOC_CONTEXT`.
    if let Err(error) = unsafe { patch(base + ALLOC_PREMATURE_RVA, &ALLOC_PREMATURE_BYTES, &[0x90; 11]) } {
        let _: DetourError = error;
        // SAFETY: restoring idle verified sites.
        unsafe {
            let _ = restore_bytes(base + ALLOC_PREMATURE_RVA, &ALLOC_PREMATURE_BYTES);
            let _ = restore_bytes(base + DAG_NODE18_CURRENT_CALL_RVA, &DAG_NODE18_CURRENT_CALL_BYTES);
            let _ = restore_bytes(base + ALLOC_PUBLISH_CALL_RVA, &ALLOC_PUBLISH_CALL_BYTES);
        }
        tracing::warn!("world clear sync: could not remove premature pool active-bit store");
        return false;
    }

    tracing::info!("world clear sync: deferred ambient pool publication and ordered world-clear DAG node");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

    fn alloc_code(bytes: &[u8]) -> usize {
        // SAFETY: allocates a process-lifetime RWX test buffer and populates executable code.
        unsafe {
            let p = VirtualAlloc(std::ptr::null(), bytes.len().max(16), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(p, 0);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
            p
        }
    }

    #[repr(C)]
    struct SyntheticPool {
        storage: usize,
        stride: u32,
        capacity: u32,
        used: u32,
        pad14: u32,
        page_refs: usize,
        head: u64,
        flags: *mut u32,
        active_mask: u32,
    }

    #[test]
    fn publish_slot_stub_stores_slot_and_sets_only_target_active_bits() {
        let mut flags = [0x0002_0001u32, 0x0004_03BC, 0x0006_03BD, 0x0008_03BE];
        let mut pool = SyntheticPool {
            storage: 0,
            stride: 0xCB0,
            capacity: flags.len() as u32,
            used: 1,
            pad14: 0,
            page_refs: 0,
            head: 0,
            flags: flags.as_mut_ptr(),
            active_mask: 0x0001_FFFF,
        };
        let mut pool_global: *mut SyntheticPool = &mut pool;
        let stub_bytes = publish_slot_stub((&raw mut pool_global) as usize);
        let mapped = alloc_code(&stub_bytes);
        // SAFETY: `publish_slot_stub` uses Win64 ABI `(rcx: *mut u64, rdx: u64)`.
        let stub_fn: unsafe extern "win64" fn(*mut u64, u64) = unsafe { std::mem::transmute(mapped) };

        for (slot, before, expected_after) in [(0u64, 0x0002_0001u32, 0x0003_FFFFu32), (1, 0x0004_03BC, 0x0005_FFFF), (3, 0x0008_03BE, 0x0009_FFFF)] {
            flags = [0x0002_0001, 0x0004_03BC, 0x0006_03BD, 0x0008_03BE];
            assert_eq!(flags[slot as usize], before);
            let mut field_a80 = u64::MAX;
            // SAFETY: valid pointer and slot index.
            unsafe { stub_fn(&mut field_a80, slot) };
            assert_eq!(field_a80, slot);
            assert_eq!(flags[slot as usize], expected_after);
        }
    }

    static RECORDED_PREREQ: AtomicU64 = AtomicU64::new(0);
    static RECORDED_FLAG: AtomicU64 = AtomicU64::new(0);
    static RECORDED_CALL_ORDER: AtomicUsize = AtomicUsize::new(0);
    static ADD_DEP_ORDER: AtomicUsize = AtomicUsize::new(0);
    static CURRENT_NODE_ORDER: AtomicUsize = AtomicUsize::new(0);
    static ADD_DEP_ENTRY_RSP: AtomicUsize = AtomicUsize::new(0);
    static CURRENT_NODE_ENTRY_RSP: AtomicUsize = AtomicUsize::new(0);

    const NODE13_SENTINEL: u64 = 0x1122_3344_5566_7788;
    const NODE18_SENTINEL: u64 = 0x8877_6655_4433_2211;

    #[unsafe(naked)]
    unsafe extern "win64" fn fake_add_dependency(_prereq: u64, _flag: u64) {
        core::arch::naked_asm!("mov r8, rsp", "jmp {inner}", inner = sym fake_add_dependency_inner);
    }

    unsafe extern "win64" fn fake_add_dependency_inner(prereq: u64, flag: u64, entry_rsp: usize) {
        ADD_DEP_ENTRY_RSP.store(entry_rsp, Ordering::SeqCst);
        RECORDED_PREREQ.store(prereq, Ordering::SeqCst);
        RECORDED_FLAG.store(flag, Ordering::SeqCst);
        ADD_DEP_ORDER.store(RECORDED_CALL_ORDER.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
    }

    #[unsafe(naked)]
    unsafe extern "win64" fn fake_current_node() -> u64 {
        core::arch::naked_asm!("mov rcx, rsp", "jmp {inner}", inner = sym fake_current_node_inner);
    }

    unsafe extern "win64" fn fake_current_node_inner(entry_rsp: usize) -> u64 {
        CURRENT_NODE_ENTRY_RSP.store(entry_rsp, Ordering::SeqCst);
        CURRENT_NODE_ORDER.store(RECORDED_CALL_ORDER.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        NODE18_SENTINEL
    }

    #[test]
    fn dag_dependency_stub_passes_spilled_node13_and_tail_calls_current_node() {
        RECORDED_PREREQ.store(0, Ordering::SeqCst);
        RECORDED_FLAG.store(0, Ordering::SeqCst);
        RECORDED_CALL_ORDER.store(0, Ordering::SeqCst);
        ADD_DEP_ORDER.store(0, Ordering::SeqCst);
        CURRENT_NODE_ORDER.store(0, Ordering::SeqCst);

        let stub_bytes = dag_dependency_stub(fake_add_dependency as *const () as usize, fake_current_node as *const () as usize);
        let stub_page = alloc_code(&stub_bytes);

        let mut caller = Vec::new();
        caller.extend_from_slice(&[0x48, 0x83, 0xEC, 0x78]);
        caller.extend_from_slice(&[0x48, 0x89, 0x4C, 0x24, 0x50]);
        caller.extend_from_slice(&[0x48, 0xB8]);
        caller.extend_from_slice(&(stub_page as u64).to_le_bytes());
        caller.extend_from_slice(&[0xFF, 0xD0]);
        caller.extend_from_slice(&[0x48, 0x83, 0xC4, 0x78, 0xC3]);

        let caller_page = alloc_code(&caller);
        // SAFETY: valid Win64 caller frame invoking `dag_dependency_stub`.
        let run: unsafe extern "win64" fn(u64) -> u64 = unsafe { std::mem::transmute(caller_page) };
        let got = unsafe { run(NODE13_SENTINEL) };

        assert_eq!(got, NODE18_SENTINEL);
        assert_eq!(RECORDED_PREREQ.load(Ordering::SeqCst), NODE13_SENTINEL);
        assert_eq!(RECORDED_FLAG.load(Ordering::SeqCst), 1);
        assert_eq!(ADD_DEP_ORDER.load(Ordering::SeqCst), 1);
        assert_eq!(CURRENT_NODE_ORDER.load(Ordering::SeqCst), 2);
        assert_eq!(ADD_DEP_ENTRY_RSP.load(Ordering::SeqCst) % 16, 8);
        assert_eq!(CURRENT_NODE_ENTRY_RSP.load(Ordering::SeqCst) % 16, 8);
    }
}
