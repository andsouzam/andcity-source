//! Synchronizes the title's `g_bAllowImmediateTaskDelete` flag (`0x6C6_FA55`, retail `1.0.2.1`)
//! across all four independent subsystems (`DAG refcount`, `Ped AI Phase 0`, `Simulation DAG`,
//! `Scoped guard`).
//!
//! Ported from `PengVIn` `task_delete_sync.rs` (GPL-3.0-or-later).
//! Toggleable via `DARNER_TASK_DELETE_SYNC=0` (on by default).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use darner_loader::{call_site, jmp_site, patch, replace, restore_bytes};

use super::image;

const SWITCH: &str = "DARNER_TASK_DELETE_SYNC";

const FLAG_RVA: usize = 0x6C6_FA55;
const REFCOUNT_RVA: usize = 0x712_77D8;
const SIM_DAG_FLAGS_OFFSET: usize = 0x480;

const SET_IMMEDIATE_RVA: usize = 0x51E_E620;
const SET_IMMEDIATE_BYTES: [u8; 7] = [0x88, 0x0D, 0x2F, 0x14, 0xA8, 0x01, 0xC3];

const DAG_ACQUIRE_RVA: usize = 0x51E_E600;
const DAG_ACQUIRE_BYTES: [u8; 25] = [
    0xB8, 0x01, 0x00, 0x00, 0x00, 0xF0, 0x0F, 0xC1, 0x05, 0xCB, 0x91, 0xF3, 0x01, 0x85, 0xC0, 0x74,
    0x01, 0xC3, 0x31, 0xC9, 0xE9, 0x07, 0x00, 0x00, 0x00,
];

const DAG_RELEASE_RVA: usize = 0x509_8920;
const DAG_RELEASE_BYTES: [u8; 17] = [
    0xF0, 0xFF, 0x0D, 0xB1, 0xEE, 0x08, 0x02, 0x74, 0x01, 0xC3, 0xB1, 0x01, 0xE9, 0xEF, 0x5C, 0x15,
    0x00,
];

const SIM_DAG_FLAGS_RVA: usize = 0x20A_6230;
const SIM_DAG_FLAGS_BYTES: [u8; 51] = [
    0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCF, 0x8B, 0x89, 0x80, 0x04, 0x00, 0x00, 0x89,
    0xD6, 0x83, 0xE1, 0x02, 0xD1, 0xE9, 0x40, 0xF6, 0xC6, 0x02, 0x0F, 0x94, 0xC0, 0x30, 0xC8, 0x75,
    0x05, 0xE8, 0xCA, 0x83, 0x14, 0x03, 0x89, 0xB7, 0x80, 0x04, 0x00, 0x00, 0x48, 0x83, 0xC4, 0x28,
    0x5F, 0x5E, 0xC3,
];

const PED_AI_ENTER_CONTEXT_RVA: usize = 0x9_383F;
const PED_AI_ENTER_CONTEXT_BYTES: [u8; 21] = [
    0x80, 0x3D, 0x0F, 0xC2, 0xBD, 0x06, 0x01, 0x75, 0x0C, 0x31, 0xC9, 0x48, 0x83, 0xC4, 0x30, 0x5E,
    0xE9, 0xCC, 0xAD, 0x15, 0x05,
];
const PED_AI_ENTER_JNE_RVA: usize = 0x9_3846;
const PED_AI_ENTER_JNE_PATCH: [u8; 2] = [0x90, 0x90];
const PED_AI_ENTER_JMP_RVA: usize = 0x9_384F;
const PED_AI_ENTER_JMP_BYTES: [u8; 5] = [0xE9, 0xCC, 0xAD, 0x15, 0x05];

const PED_AI_LEAVE_CALL_RVA: usize = 0x9_36DF;
const PED_AI_LEAVE_CALL_BYTES: [u8; 5] = [0xE8, 0x3C, 0xAF, 0x15, 0x05];

const SCOPED_ENTER_CONTEXT_RVA: usize = 0x5BA_6ED7;
const SCOPED_ENTER_CONTEXT_BYTES: [u8; 20] = [
    0x40, 0x8A, 0x2D, 0x77, 0x8B, 0x0C, 0x01, 0x40, 0x80, 0xFD, 0x01, 0x75, 0x07, 0x31, 0xC9, 0xE8,
    0x35, 0x77, 0x64, 0xFF,
];
const SCOPED_ENTER_LOAD_RVA: usize = 0x5BA_6ED7;
const SCOPED_ENTER_LOAD_PATCH: [u8; 7] = [0x40, 0xB5, 0x01, 0x90, 0x90, 0x90, 0x90];
const SCOPED_ENTER_CALL_RVA: usize = 0x5BA_6EE6;
const SCOPED_ENTER_CALL_BYTES: [u8; 5] = [0xE8, 0x35, 0x77, 0x64, 0xFF];

const SCOPED_LEAVE_CONTEXT_RVA: usize = 0x5BA_6F78;
const SCOPED_LEAVE_CONTEXT_BYTES: [u8; 12] = [0x40, 0x84, 0xED, 0x74, 0x07, 0xB1, 0x01, 0xE8, 0x9C, 0x76, 0x64, 0xFF];
const SCOPED_LEAVE_CALL_RVA: usize = 0x5BA_6F7F;
const SCOPED_LEAVE_CALL_BYTES: [u8; 5] = [0xE8, 0x9C, 0x76, 0x64, 0xFF];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct GateState {
    dag_holds: u32,
    ped_ai_phase0: bool,
    sim_dag_disable: bool,
    scoped_holds: u32,
}

impl GateState {
    const fn new() -> Self {
        Self { dag_holds: 0, ped_ai_phase0: false, sim_dag_disable: false, scoped_holds: 0 }
    }

    #[inline]
    const fn allows_immediate_delete(&self) -> bool {
        self.dag_holds == 0 && !self.ped_ai_phase0 && !self.sim_dag_disable && self.scoped_holds == 0
    }

    #[inline]
    const fn sim_dag_disables(flags: u32) -> bool {
        (flags & 0x3) == 0x3
    }
}

struct Gate {
    state: Mutex<GateState>,
    underflows: AtomicU64,
}

impl Gate {
    const fn new() -> Self {
        Self { state: Mutex::new(GateState::new()), underflows: AtomicU64::new(0) }
    }

    fn update(&self, flag: &AtomicU8, refcount: &AtomicU32, mutate: impl FnOnce(&mut GateState) -> bool) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let underflow = mutate(&mut guard);
        refcount.store(guard.dag_holds, Ordering::Release);
        flag.store(u8::from(guard.allows_immediate_delete()), Ordering::Release);
        drop(guard);
        if underflow {
            let count = self.underflows.fetch_add(1, Ordering::Relaxed) + 1;
            if count == 1 || count.is_power_of_two() {
                tracing::warn!(count, "task delete sync: hold count underflow saturated at zero");
            }
        }
    }

    fn dag_acquire(&self, flag: &AtomicU8, refcount: &AtomicU32) {
        self.update(flag, refcount, |s| {
            s.dag_holds = s.dag_holds.saturating_add(1);
            false
        });
    }

    fn dag_release(&self, flag: &AtomicU8, refcount: &AtomicU32) {
        self.update(flag, refcount, |s| {
            if let Some(next) = s.dag_holds.checked_sub(1) {
                s.dag_holds = next;
                false
            } else {
                true
            }
        });
    }

    fn ped_ai_enter(&self, flag: &AtomicU8, refcount: &AtomicU32) {
        self.update(flag, refcount, |s| {
            s.ped_ai_phase0 = true;
            false
        });
    }

    fn ped_ai_leave(&self, flag: &AtomicU8, refcount: &AtomicU32) {
        self.update(flag, refcount, |s| {
            s.ped_ai_phase0 = false;
            false
        });
    }

    fn sim_dag_set_flags(&self, flag: &AtomicU8, refcount: &AtomicU32, new_flags: u32) {
        self.update(flag, refcount, |s| {
            s.sim_dag_disable = GateState::sim_dag_disables(new_flags);
            false
        });
    }

    fn scoped_acquire(&self, flag: &AtomicU8, refcount: &AtomicU32) {
        self.update(flag, refcount, |s| {
            s.scoped_holds = s.scoped_holds.saturating_add(1);
            false
        });
    }

    fn scoped_release(&self, flag: &AtomicU8, refcount: &AtomicU32) {
        self.update(flag, refcount, |s| {
            if let Some(next) = s.scoped_holds.checked_sub(1) {
                s.scoped_holds = next;
                false
            } else {
                true
            }
        });
    }
}

static GATE: Gate = Gate::new();
static FLAG_ADDR: AtomicUsize = AtomicUsize::new(0);
static REFCOUNT_ADDR: AtomicUsize = AtomicUsize::new(0);

#[inline]
fn guest_targets() -> (&'static AtomicU8, &'static AtomicU32) {
    let flag_ptr = FLAG_ADDR.load(Ordering::Acquire) as *mut u8;
    let refcount_ptr = REFCOUNT_ADDR.load(Ordering::Acquire) as *mut u32;
    // SAFETY: `install` checks bounds & alignment and stores both with `Release` before patching.
    unsafe { (AtomicU8::from_ptr(flag_ptr), AtomicU32::from_ptr(refcount_ptr)) }
}

extern "win64" fn dag_acquire_hook() {
    let (flag, refcount) = guest_targets();
    GATE.dag_acquire(flag, refcount);
}

extern "win64" fn dag_release_hook() {
    let (flag, refcount) = guest_targets();
    GATE.dag_release(flag, refcount);
}

extern "win64" fn ped_ai_enter_hook(_allow: u8) {
    let (flag, refcount) = guest_targets();
    GATE.ped_ai_enter(flag, refcount);
}

extern "win64" fn ped_ai_leave_hook(_allow: u8) {
    let (flag, refcount) = guest_targets();
    GATE.ped_ai_leave(flag, refcount);
}

extern "win64" fn sim_dag_set_flags_hook(dag: *mut u8, new_flags: u32) {
    let (flag, refcount) = guest_targets();
    GATE.sim_dag_set_flags(flag, refcount, new_flags);
    if !dag.is_null() {
        // SAFETY: `dag` is the simulation DAG instance `[0xAB7_60A0]`.
        unsafe { dag.add(SIM_DAG_FLAGS_OFFSET).cast::<u32>().write(new_flags) };
    }
}

extern "win64" fn scoped_acquire_hook(_allow: u8) {
    let (flag, refcount) = guest_targets();
    GATE.scoped_acquire(flag, refcount);
}

extern "win64" fn scoped_release_hook(_allow: u8) {
    let (flag, refcount) = guest_targets();
    GATE.scoped_release(flag, refcount);
}

const VERIFY_ALL: [(usize, &[u8], &str); 10] = [
    (SET_IMMEDIATE_RVA, &SET_IMMEDIATE_BYTES, "SetImmediateDelete"),
    (DAG_ACQUIRE_RVA, &DAG_ACQUIRE_BYTES, "dag_acquire"),
    (DAG_RELEASE_RVA, &DAG_RELEASE_BYTES, "dag_release"),
    (SIM_DAG_FLAGS_RVA, &SIM_DAG_FLAGS_BYTES, "sim_dag_flags"),
    (PED_AI_ENTER_CONTEXT_RVA, &PED_AI_ENTER_CONTEXT_BYTES, "Ped AI Phase 0 enter"),
    (PED_AI_LEAVE_CALL_RVA, &PED_AI_LEAVE_CALL_BYTES, "Ped AI Phase 0 leave"),
    (SCOPED_ENTER_CONTEXT_RVA, &SCOPED_ENTER_CONTEXT_BYTES, "scoped guard enter"),
    (SCOPED_ENTER_CALL_RVA, &SCOPED_ENTER_CALL_BYTES, "scoped guard enter call"),
    (SCOPED_LEAVE_CONTEXT_RVA, &SCOPED_LEAVE_CONTEXT_BYTES, "scoped guard leave"),
    (SCOPED_LEAVE_CALL_RVA, &SCOPED_LEAVE_CALL_BYTES, "scoped guard leave call"),
];

const _: () = {
    assert!(REFCOUNT_RVA.is_multiple_of(4));
    assert!(SIM_DAG_FLAGS_OFFSET.is_multiple_of(4));
};

/// # Safety
/// The retail `1.0.2.1` image is mapped at `base..base + size` and no title threads are executing yet.
pub(super) unsafe fn install(hash: &str, base: usize, size: usize) -> bool {
    if hash != image::BUILD || !super::stays_on(SWITCH) {
        return false;
    }
    let in_image = |rva: usize, len: usize| rva.checked_add(len).is_some_and(|end| end <= size);
    if !in_image(FLAG_RVA, 1) || !in_image(REFCOUNT_RVA, 4) {
        return false;
    }
    for &(rva, expected, what) in &VERIFY_ALL {
        if !in_image(rva, expected.len()) || !image::matches(base, rva, expected) {
            tracing::warn!(what, rva = format_args!("{rva:#x}"), "task delete sync: bytes differ from retail");
            return false;
        }
    }

    FLAG_ADDR.store(base + FLAG_RVA, Ordering::Release);
    REFCOUNT_ADDR.store(base + REFCOUNT_RVA, Ordering::Release);

    let mut placed: Vec<(usize, &'static [u8])> = Vec::with_capacity(9);
    let rollback = |placed: Vec<(usize, &'static [u8])>| {
        for (addr, old) in placed.into_iter().rev() {
            // SAFETY: rolling back idle sites placed earlier in this call.
            let _ = unsafe { restore_bytes(addr, old) };
        }
    };

    let replacements: [(usize, &'static [u8], usize); 3] = [
        (DAG_ACQUIRE_RVA, &DAG_ACQUIRE_BYTES[..5], dag_acquire_hook as *const () as usize),
        (DAG_RELEASE_RVA, &DAG_RELEASE_BYTES, dag_release_hook as *const () as usize),
        (SIM_DAG_FLAGS_RVA, &SIM_DAG_FLAGS_BYTES[..6], sim_dag_set_flags_hook as *const () as usize),
    ];
    for (rva, entry, hook) in replacements {
        let addr = base + rva;
        // SAFETY: exact retail function entry verified above.
        if let Err(error) = unsafe { replace(addr, entry, hook) } {
            tracing::warn!(%error, rva = format_args!("{rva:#x}"), "task delete sync: replace failed, rolling back");
            rollback(placed);
            return false;
        }
        placed.push((addr, entry));
    }

    // SAFETY: exact retail tail jump verified above.
    if let Err(error) = unsafe { jmp_site(base + PED_AI_ENTER_JMP_RVA, &PED_AI_ENTER_JMP_BYTES, ped_ai_enter_hook as *const () as usize) } {
        tracing::warn!(%error, "task delete sync: jmp_site failed, rolling back");
        rollback(placed);
        return false;
    }
    placed.push((base + PED_AI_ENTER_JMP_RVA, &PED_AI_ENTER_JMP_BYTES));

    let calls: [(usize, &'static [u8], usize); 3] = [
        (PED_AI_LEAVE_CALL_RVA, &PED_AI_LEAVE_CALL_BYTES, ped_ai_leave_hook as *const () as usize),
        (SCOPED_ENTER_CALL_RVA, &SCOPED_ENTER_CALL_BYTES, scoped_acquire_hook as *const () as usize),
        (SCOPED_LEAVE_CALL_RVA, &SCOPED_LEAVE_CALL_BYTES, scoped_release_hook as *const () as usize),
    ];
    for (rva, old, hook) in calls {
        let addr = base + rva;
        let arr: &[u8; 5] = old.try_into().expect("5-byte call");
        // SAFETY: exact retail call site verified above.
        if let Err(error) = unsafe { call_site(addr, arr, hook) } {
            tracing::warn!(%error, rva = format_args!("{rva:#x}"), "task delete sync: call_site failed, rolling back");
            rollback(placed);
            return false;
        }
        placed.push((addr, old));
    }

    let ped_ai_jne_old = &PED_AI_ENTER_CONTEXT_BYTES[7..9];
    let scoped_load_old = &SCOPED_ENTER_CONTEXT_BYTES[..7];
    for (rva, old, new) in [
        (PED_AI_ENTER_JNE_RVA, ped_ai_jne_old, &PED_AI_ENTER_JNE_PATCH[..]),
        (SCOPED_ENTER_LOAD_RVA, scoped_load_old, &SCOPED_ENTER_LOAD_PATCH[..]),
    ] {
        let addr = base + rva;
        // SAFETY: non-overlapping verified branch/load instructions.
        if let Err(error) = unsafe { patch(addr, old, new) } {
            tracing::warn!(%error, rva = format_args!("{rva:#x}"), "task delete sync: branch patch failed, rolling back");
            rollback(placed);
            return false;
        }
        placed.push((addr, old));
    }

    tracing::info!("task delete sync: unified all four g_bAllowImmediateTaskDelete holders");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[test]
    fn dag_release_keeps_immediate_delete_disabled_while_ped_ai_phase0_is_active() {
        let gate = Gate::new();
        let flag = AtomicU8::new(1);
        let refcount = AtomicU32::new(0);

        gate.sim_dag_set_flags(&flag, &refcount, 3);
        gate.dag_acquire(&flag, &refcount);
        assert_eq!((flag.load(Ordering::Acquire), refcount.load(Ordering::Acquire)), (0, 1));

        gate.sim_dag_set_flags(&flag, &refcount, 0);
        assert_eq!(flag.load(Ordering::Acquire), 0);
        gate.ped_ai_enter(&flag, &refcount);
        assert_eq!(flag.load(Ordering::Acquire), 0);

        gate.dag_release(&flag, &refcount);
        assert_eq!(refcount.load(Ordering::Acquire), 0);
        assert_eq!(flag.load(Ordering::Acquire), 0);

        gate.ped_ai_leave(&flag, &refcount);
        assert_eq!(flag.load(Ordering::Acquire), 1);
    }

    #[test]
    fn sim_dag_transitions_across_frames_preserve_other_holds_and_never_leak() {
        let gate = Gate::new();
        let flag = AtomicU8::new(1);
        let refcount = AtomicU32::new(0);

        for _frame in 0..3 {
            gate.sim_dag_set_flags(&flag, &refcount, 3);
            gate.dag_acquire(&flag, &refcount);
            assert_eq!(flag.load(Ordering::Acquire), 0);

            gate.sim_dag_set_flags(&flag, &refcount, 0);
            gate.ped_ai_enter(&flag, &refcount);
            gate.ped_ai_leave(&flag, &refcount);
            assert_eq!(flag.load(Ordering::Acquire), 0);

            gate.sim_dag_set_flags(&flag, &refcount, 3);
            gate.dag_release(&flag, &refcount);
            assert_eq!(flag.load(Ordering::Acquire), 0);
            gate.sim_dag_set_flags(&flag, &refcount, 2);
            assert_eq!(flag.load(Ordering::Acquire), 1);
        }
    }

    #[test]
    fn concurrent_transitions_never_publish_allow_while_ped_ai_holds_gate() {
        let gate = Arc::new(Gate::new());
        let flag = Arc::new(AtomicU8::new(1));
        let refcount = Arc::new(AtomicU32::new(0));
        let start = Arc::new(Barrier::new(4));

        gate.ped_ai_enter(&flag, &refcount);
        let observed_one = Arc::new(AtomicU8::new(0));

        let mut handles = Vec::new();
        for kind in 0..3 {
            let (gate, flag, refcount, start) =
                (Arc::clone(&gate), Arc::clone(&flag), Arc::clone(&refcount), Arc::clone(&start));
            handles.push(std::thread::spawn(move || {
                start.wait();
                for _ in 0..4_000 {
                    match kind {
                        0 => {
                            gate.dag_acquire(&flag, &refcount);
                            gate.dag_release(&flag, &refcount);
                        }
                        1 => {
                            gate.sim_dag_set_flags(&flag, &refcount, 3);
                            gate.sim_dag_set_flags(&flag, &refcount, 0);
                            gate.sim_dag_set_flags(&flag, &refcount, 2);
                        }
                        _ => {
                            gate.scoped_acquire(&flag, &refcount);
                            gate.scoped_release(&flag, &refcount);
                        }
                    }
                }
            }));
        }

        start.wait();
        for _ in 0..8_000 {
            if flag.load(Ordering::Acquire) != 0 {
                observed_one.store(1, Ordering::Relaxed);
            }
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(observed_one.load(Ordering::Relaxed), 0);
        gate.ped_ai_leave(&flag, &refcount);
        assert_eq!((flag.load(Ordering::Acquire), refcount.load(Ordering::Acquire)), (1, 0));
    }
}
