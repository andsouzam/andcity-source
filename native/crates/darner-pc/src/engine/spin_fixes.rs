//! Spin and lock contention fixes on three hot retail `1.0.2.1` paths, ported from PengVIn `spin_fixes.rs`
//! (GPL-3.0-or-later):
//!
//! 1. `sysCriticalSectionToken::Lock` (`+0x4B8A` inside `+0x4B40`): test-and-test-and-set + inline `pause`
//!    capped at `CRITICAL_SPIN_CAP` before the slow wait, avoiding cache-line ping-pong on futile `lock cmpxchg`.
//! 2. 2048-slot MPMC job queue pop (`+0x4D9_DA60`, 80 bytes): `pause` on retries and empty/lost exchanges.
//! 3. `g_frameheap` bump allocator (`+0x3_1E30`): eliminates two 64-bit `div` GCD/align loops and adds lock-free
//!    thread-local `PIECE` caching for small allocations (respecting 256-byte `on256` alignments through `delta`).
//!
//! Epoch rotation is driven safely from `render::hooks::heaps_turn` (no duplicate hook on `+0x267_84B0`).
//! Toggleable via `DARNER_SPIN_FIXES=0` (on by default).

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use super::image;

const SWITCH: &str = "DARNER_SPIN_FIXES";
pub const CRITICAL_SPIN_CAP: u32 = 1024;
const CS_FREE: u64 = 0xFFFF_FFFF_0000_0000;

const CRITICAL_SPIN_AT: usize = 0x4B8A;
const CRITICAL_SPIN: [u8; 33] = [
    0x85, 0xED, 0x74, 0x1D, 0x49, 0xBE, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x4C,
    0x89, 0xF0, 0xF0, 0x4C, 0x0F, 0xB1, 0x3E, 0x74, 0x3D, 0xE8, 0x79, 0x6A, 0xF4, 0x04, 0xFF,
    0xCD, 0x75, 0xED,
];
const CRITICAL_SLOW: usize = 0x4BAB;
const CRITICAL_ACQUIRED: usize = 0x4BDF;
const CRITICAL_SLOW_HEAD: [u8; 13] = [0x49, 0xBE, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x4C, 0x39, 0xF3];
const CRITICAL_ACQUIRED_CODE: [u8; 7] = [0xC7, 0x46, 0x10, 0x01, 0x00, 0x00, 0x00];

fn critical_spin_stub(base: usize) -> Vec<u8> {
    let mut code = vec![0x85, 0xED, 0x74, 0x00];
    let to_exhausted = code.len() - 1;
    code.push(0xB8);
    code.extend(CRITICAL_SPIN_CAP.to_le_bytes());
    code.extend([0x39, 0xC5, 0x0F, 0x47, 0xE8]);
    code.extend([0x49, 0xBE]);
    code.extend(CS_FREE.to_le_bytes());
    let spin = code.len();
    code.extend([0x48, 0x8B, 0x06]);
    code.extend([0x4C, 0x39, 0xF0, 0x75, 0x07]);
    code.extend([0xF0, 0x4C, 0x0F, 0xB1, 0x3E]);
    code.extend([0x74, 0x00]);
    let to_acquired = code.len() - 1;
    code.extend([0xF3, 0x90, 0xFF, 0xCD, 0x75]);
    code.push((spin as isize - (code.len() + 1) as isize) as i8 as u8);
    let exhausted = code.len();
    code.extend(darner_loader::absolute_jump(base + CRITICAL_SLOW));
    let acquired = code.len();
    code.extend(darner_loader::absolute_jump(base + CRITICAL_ACQUIRED));
    code[to_exhausted] = (exhausted - (to_exhausted + 1)) as u8;
    code[to_acquired] = (acquired - (to_acquired + 1)) as u8;
    code
}

const MPMC_POP_AT: usize = 0x4D9_DA60;
const MPMC_POP: [u8; 80] = [
    0x8B, 0x41, 0x04, 0x41, 0x89, 0xC0, 0x89, 0xC2, 0x41, 0x81, 0xE0, 0xFF, 0x07, 0x00, 0x00, 0x8D,
    0x42, 0x01, 0x46, 0x8B, 0x4C, 0x81, 0x08, 0x41, 0x39, 0xC1, 0x75, 0x20, 0x89, 0xD0, 0xF0, 0x44,
    0x0F, 0xB1, 0x49, 0x04, 0x39, 0xC2, 0x75, 0xDB, 0x4A, 0x8B, 0x84, 0xC1, 0x08, 0x20, 0x00, 0x00,
    0x81, 0xC2, 0x00, 0x08, 0x00, 0x00, 0x42, 0x89, 0x54, 0x81, 0x08, 0xC3, 0x79, 0xC2, 0x31, 0xC0,
    0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC,
];
const MPMC_POP_PAUSED: [u8; 80] = [
    0x8B, 0x41, 0x04, 0x41, 0x89, 0xC0, 0x89, 0xC2, 0x41, 0x81, 0xE0, 0xFF, 0x07, 0x00, 0x00, 0x8D,
    0x42, 0x01, 0x46, 0x8B, 0x4C, 0x81, 0x08, 0x41, 0x39, 0xC1, 0x75, 0x20, 0x89, 0xD0, 0xF0, 0x44,
    0x0F, 0xB1, 0x49, 0x04, 0x39, 0xC2, 0x75, 0x1A, 0x4A, 0x8B, 0x84, 0xC1, 0x08, 0x20, 0x00, 0x00,
    0x81, 0xC2, 0x00, 0x08, 0x00, 0x00, 0x42, 0x89, 0x54, 0x81, 0x08, 0xC3, 0x78, 0x08, 0xF3, 0x90,
    0xEB, 0xBE, 0xF3, 0x90, 0xEB, 0xBD, 0x31, 0xC0, 0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC,
];

mod frameheap {
    use super::*;
    use std::cell::Cell;
    use std::sync::atomic::AtomicU64;

    const FRAMEHEAP_AT: usize = 0x3_1E30;
    const FRAMEHEAP_ENTRY: [u8; 16] = [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x38,
    ];
    const FRAMEHEAP_LEAS: [(usize, [u8; 7], usize); 5] = [
        (0x3_1E45, [0x48, 0x8D, 0x15, 0x74, 0x67, 0x1D, 0x06], 0x620_85C0),
        (0x3_1EB2, [0x48, 0x8D, 0x0D, 0xE7, 0xC3, 0x77, 0x07], 0x77A_E2A0),
        (0x3_1EB9, [0x48, 0x8D, 0x35, 0x50, 0xC4, 0x77, 0x07], 0x77A_E310),
        (0x3_1ECE, [0x48, 0x8D, 0x0D, 0xFB, 0xC2, 0x77, 0x07], 0x77A_E1D0),
        (0x3_1EE0, [0x48, 0x8D, 0x05, 0x59, 0xC4, 0x77, 0x07], 0x77A_E340),
    ];
    const FRAMEHEAP_BUFFER_STRIDE: usize = 0x18;

    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static TABLES: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];
    static EPOCH: AtomicU32 = AtomicU32::new(0);

    type Alloc = extern "system" fn(u64, u64, u64, u64, u64) -> u64;

    const PIECE: u32 = 8192;
    const SMALL: u32 = 1024;
    const HEAPS: usize = 6;

    #[derive(Clone, Copy)]
    struct Piece {
        epoch: u32,
        start: u32,
        end: u32,
    }

    thread_local! {
        static PIECES: [[Cell<Piece>; 2]; HEAPS] = const {
            [const { [const { Cell::new(Piece { epoch: 0, start: 0, end: 0 }) }; 2] }; HEAPS]
        };
    }

    impl Piece {
        #[inline(always)]
        fn take(&mut self, size: u32, reverse: bool, delta: u64, align: u64) -> Option<u32> {
            if reverse {
                let top = self.end.checked_sub(size)? & 0xFFFF_FF80;
                let placed = u32::try_from(align_down(u64::from(top), delta, align)).ok()?;
                if placed > top || placed < self.start {
                    return None;
                }
                self.end = placed;
                Some(placed)
            } else {
                let placed = u32::try_from(align_up(u64::from(self.start), delta, align)).ok()?;
                let end = placed.checked_add(size)?;
                if placed < self.start || end > self.end {
                    return None;
                }
                self.start = end;
                Some(placed)
            }
        }
    }

    #[inline(always)]
    fn small(state: &AtomicU64, heap: usize, size: u32, reverse: bool, delta: u64, align: u64) -> Option<u32> {
        if size == 0 || size > SMALL || align > u64::from(SMALL) || heap >= HEAPS {
            return None;
        }
        let epoch = EPOCH.load(Ordering::Acquire);
        if epoch == 0 {
            return None;
        }
        PIECES
            .try_with(|pieces| {
                let slot = &pieces[heap][usize::from(reverse)];
                let mut piece = slot.get();
                if piece.epoch == epoch
                    && let Some(placed) = piece.take(size, reverse, delta, align)
                {
                    slot.set(piece);
                    return Some(placed);
                }
                let start = bump(state, PIECE, reverse, delta, 256)?;
                piece = Piece { epoch, start, end: start + PIECE };
                let placed = piece.take(size, reverse, delta, align);
                slot.set(piece);
                placed
            })
            .ok()
            .flatten()
    }

    pub(crate) fn advance_epoch() {
        EPOCH.store(EPOCH.load(Ordering::Relaxed).wrapping_add(1).max(1), Ordering::Release);
    }

    fn gcd(mut u: u64, mut v: u64) -> u64 {
        if u == 0 || v == 0 {
            return u | v;
        }
        let shift = (u | v).trailing_zeros();
        u >>= u.trailing_zeros();
        loop {
            v >>= v.trailing_zeros();
            if u > v {
                std::mem::swap(&mut u, &mut v);
            }
            v -= u;
            if v == 0 {
                return u << shift;
            }
        }
    }

    #[inline(always)]
    pub(super) fn lcm(table: u64, caller: u64) -> Option<u64> {
        if table == 0 || caller == 0 {
            return None;
        }
        if table.is_power_of_two() && caller.is_power_of_two() && table.trailing_zeros() + caller.trailing_zeros() < 64 {
            return Some(table.max(caller));
        }
        if table == 0x30 && caller.is_power_of_two() && caller <= 1 << 57 {
            return Some(if caller <= 16 { 0x30 } else { caller * 3 });
        }
        let lcm = table.wrapping_mul(caller) / gcd(table, caller);
        (lcm != 0).then_some(lcm)
    }

    #[inline(always)]
    fn rem(x: u64, align: u64) -> u64 {
        if align.is_power_of_two() { x & (align - 1) } else { x % align }
    }

    #[inline(always)]
    pub(super) fn align_up(off: u64, delta: u64, align: u64) -> u64 {
        let sum = delta.wrapping_add(off);
        if rem(sum, align) == 0 {
            off
        } else {
            align.wrapping_add(off).wrapping_sub(1).wrapping_sub(rem(align.wrapping_add(sum).wrapping_sub(1), align))
        }
    }

    #[inline(always)]
    pub(super) fn align_down(off: u64, delta: u64, align: u64) -> u64 {
        off.wrapping_sub(rem(delta.wrapping_add(off), align))
    }

    pub(super) fn bump(state: &AtomicU64, size: u32, reverse: bool, delta: u64, align: u64) -> Option<u32> {
        const MAX_OFFSET: u32 = i32::MAX as u32;
        if size > MAX_OFFSET || align == 0 || align > u64::from(MAX_OFFSET) {
            return None;
        }
        let mut seen = state.load(Ordering::Relaxed);
        loop {
            let fwd = seen as u32;
            let rev = (seen >> 32) as u32;
            if fwd > MAX_OFFSET || rev > MAX_OFFSET || fwd > rev {
                return None;
            }
            let (placed, next) = if reverse {
                let top = rev.checked_sub(size)? & 0xFFFF_FF80;
                let aligned = align_down(u64::from(top), delta, align);
                if aligned > u64::from(top) {
                    return None;
                }
                let placed = u32::try_from(aligned).ok()?;
                if placed < fwd || placed > rev {
                    return None;
                }
                (placed, u64::from(fwd) | (u64::from(placed) << 32))
            } else {
                let aligned = align_up(u64::from(fwd), delta, align);
                if aligned < u64::from(fwd) {
                    return None;
                }
                let placed = u32::try_from(aligned).ok()?;
                let end = placed.checked_add(size)?;
                if end > MAX_OFFSET || end > rev {
                    return None;
                }
                (placed, u64::from(end) | (u64::from(rev) << 32))
            };
            match state.compare_exchange_weak(seen, next, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => return Some(placed),
                Err(now) => {
                    std::hint::spin_loop();
                    seen = now;
                }
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn original(size: u64, reverse: u64, class: u64, align: u64, heap: u64) -> u64 {
        // SAFETY: `detour` stored valid entry before the hook can be reached.
        let original = unsafe { std::mem::transmute::<usize, Alloc>(ORIGINAL.load(Ordering::Acquire)) };
        original(size, reverse, class, align, heap)
    }

    extern "system" fn alloc(size: u64, reverse: u64, class: u64, align: u64, heap: u64) -> u64 {
        let table = |i: usize| TABLES[i].load(Ordering::Relaxed);
        let (aligns, bias, bases, buffers, states) = (table(0), table(1), table(2), table(3), table(4));
        // SAFETY: title per-heap arrays verified at `FRAMEHEAP_LEAS` before detouring.
        let table = unsafe { *((aligns + (class as u32 as usize) * 8) as *const u64) };
        let Some(lcm) = lcm(table, align) else {
            return original(size, reverse, class, align, heap);
        };
        let heap_at = heap as u32 as usize;
        // SAFETY: caller indices into the title's 6 frame heaps.
        let (delta, heap_base, state) = unsafe {
            let bias = u64::from(*((bias + heap_at * 4) as *const u32));
            let heap_base = *((bases + heap_at * 8) as *const u64);
            let buffer = *((buffers + heap_at * FRAMEHEAP_BUFFER_STRIDE) as *const u64);
            let state = AtomicU64::from_ptr((states + heap_at * 8) as *mut u64);
            (bias.wrapping_add(heap_base).wrapping_sub(buffer), heap_base, state)
        };
        let Some(size32) = u32::try_from(size).ok().filter(|&s| s <= i32::MAX as u32) else {
            return original(size, reverse, class, align, heap);
        };
        let reverse_end = reverse as u8 != 0;
        if let Some(offset) = small(state, heap_at, size32, reverse_end, delta, lcm) {
            return u64::from(offset).wrapping_add(heap_base);
        }
        match bump(state, size32, reverse_end, delta, lcm) {
            Some(offset) => u64::from(offset).wrapping_add(heap_base),
            None => original(size, reverse, class, align, heap),
        }
    }

    fn lea_target(at: usize, lea: &[u8; 7]) -> usize {
        let disp = i32::from_le_bytes([lea[3], lea[4], lea[5], lea[6]]);
        (at + lea.len()).wrapping_add_signed(disp as isize)
    }

    pub(super) unsafe fn install(base: usize) -> bool {
        if !image::matches(base, FRAMEHEAP_AT, &FRAMEHEAP_ENTRY)
            || FRAMEHEAP_LEAS.iter().any(|&(at, lea, to)| !image::matches(base, at, &lea) || lea_target(at, &lea) != to)
        {
            return false;
        }
        for (slot, &(_, _, rva)) in TABLES.iter().zip(&FRAMEHEAP_LEAS) {
            slot.store(base + rva, Ordering::Relaxed);
        }
        // SAFETY: verified prologue without RIP-relative operands before title threads run.
        unsafe {
            darner_loader::detour(base + FRAMEHEAP_AT, &FRAMEHEAP_ENTRY, &[], alloc as *const () as usize, &ORIGINAL).is_ok()
        }
    }
}

pub(crate) fn advance_epoch() {
    frameheap::advance_epoch();
}

unsafe fn install_critical(base: usize) -> bool {
    if !image::matches(base, CRITICAL_SPIN_AT, &CRITICAL_SPIN)
        || !image::matches(base, CRITICAL_SLOW, &CRITICAL_SLOW_HEAD)
        || !image::matches(base, CRITICAL_ACQUIRED, &CRITICAL_ACQUIRED_CODE)
    {
        return false;
    }
    // SAFETY: verified spin phase replacement preserving live register contract.
    unsafe { darner_loader::jump_stub(base + CRITICAL_SPIN_AT, &CRITICAL_SPIN, &critical_spin_stub(base)).is_ok() }
}

unsafe fn install_mpmc(base: usize) -> bool {
    if !image::matches(base, MPMC_POP_AT, &MPMC_POP) {
        return false;
    }
    // SAFETY: full leaf + trailing `int3` padding verified above.
    unsafe { darner_loader::patch(base + MPMC_POP_AT, &MPMC_POP, &MPMC_POP_PAUSED).is_ok() }
}

/// # Safety
/// The retail `1.0.2.1` image is mapped at `base` and no title threads are executing yet.
pub(super) unsafe fn install(hash: &str, base: usize) {
    if hash != image::BUILD || !super::stays_on(SWITCH) {
        return;
    }
    // SAFETY: caller contract upheld.
    unsafe {
        let c = install_critical(base);
        let m = install_mpmc(base);
        let f = frameheap::install(base);
        tracing::info!("spin fixes: critical_ttas={c}, mpmc_pop_pause={m}, frameheap_bump={f}");
    }
}

#[cfg(test)]
mod tests {
    use super::frameheap::{align_down, align_up, bump, lcm};
    use super::*;
    use std::sync::atomic::AtomicU64;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

    #[test]
    fn critical_spin_ttas_stub_acquires_and_falls_back() {
        const SLOW_AT: usize = 0x100;
        let slow: &[u8] = &[0xB8, 1, 0, 0, 0, 0xC3];
        let acquired: &[u8] = &[0xB8, 2, 0, 0, 0, 0xC3];
        let total = 0x1000usize;
        // SAFETY: isolated RWX scratch page for unit test execution only.
        let page = unsafe { VirtualAlloc(std::ptr::null(), total, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
        assert_ne!(page, 0);
        let base = (page + SLOW_AT).wrapping_sub(CRITICAL_SLOW);
        let stub = critical_spin_stub(base);
        let stub_at = 0x200usize;
        unsafe {
            std::ptr::copy_nonoverlapping(slow.as_ptr(), (page + SLOW_AT) as *mut u8, slow.len());
            std::ptr::copy_nonoverlapping(acquired.as_ptr(), (page + SLOW_AT + CRITICAL_ACQUIRED - CRITICAL_SLOW) as *mut u8, acquired.len());
            std::ptr::copy_nonoverlapping(stub.as_ptr(), (page + stub_at) as *mut u8, stub.len());
        }
        let spin = |lock: &AtomicU64, want: u64, count: u32| -> (u64, u32) {
            let way: u64;
            let left: u64;
            unsafe {
                std::arch::asm!(
                    "push rbp",
                    "mov ebp, ecx",
                    "call rax",
                    "mov rdx, rbp",
                    "pop rbp",
                    in("ecx") count,
                    out("rdx") left,
                    in("rsi") lock.as_ptr(),
                    in("r15") want,
                    inlateout("rax") (page + stub_at) as u64 => way,
                    out("r14") _,
                );
            }
            (way, left as u32)
        };
        let lock = AtomicU64::new(CS_FREE);
        assert_eq!(spin(&lock, 42, 1000), (2, 1000));
        assert_eq!(lock.load(Ordering::Relaxed), 42);
        let held = AtomicU64::new(99);
        assert_eq!(spin(&held, 42, 10_000).0, 1);
    }

    #[test]
    fn frameheap_alignment_and_bump_match_rules() {
        assert_eq!(lcm(16, 256), Some(256));
        assert_eq!(lcm(0x30, 16), Some(0x30));
        assert_eq!(lcm(0x30, 256), Some(768));
        assert_eq!(lcm(0, 16), None);
        let delta = 0x100u64;
        assert_eq!(align_up(0, delta, 256), 0);
        assert_eq!(align_up(16, delta, 256), 256);
        assert_eq!(align_down(300, delta, 256), 256);
        let state = AtomicU64::new((4096u64) << 32);
        let fwd = bump(&state, 224, false, delta, 256).unwrap();
        assert_eq!((delta + u64::from(fwd)) % 256, 0);
        let rev = bump(&state, 256, true, delta, 256).unwrap();
        assert_eq!((delta + u64::from(rev)) % 256, 0);
    }
}
