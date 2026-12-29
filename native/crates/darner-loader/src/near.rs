//! Near-code allocation and 5-byte `rel32` jump emitters for title patching.

use std::ffi::c_void;
use std::ops::Range;
use std::sync::Mutex;

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
    VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

pub use crate::detour::absolute_jump;

const GRANULE: usize = 0x1_0000;
const SLAB_LEN: usize = 0x1_0000;
const MIN_ROOM: usize = 4096;
/// Margin inside +/- 2 GiB so `from + 5` and stub bytes stay comfortably reachable.
const MAX_REL32_SPAN: usize = 0x7FFF_0000;

struct Slab {
    base: usize,
    cap: usize,
    used: usize,
}

static SLABS: Mutex<Vec<Slab>> = Mutex::new(Vec::new());

/// Encodes a 5-byte `jmp rel32` (`E9`) from `from` to `to`, or `None` if out of range.
pub fn jump(from: usize, to: usize) -> Option<[u8; 5]> {
    let next = from.checked_add(5)?;
    let rel = i32::try_from(to as i128 - next as i128).ok()?;
    let [a, b, c, d] = rel.to_le_bytes();
    Some([0xE9, a, b, c, d])
}

/// Encodes a 5-byte `call rel32` (`E8`) from `from` to `to`, or `None` if out of range.
pub fn call_op(from: usize, to: usize) -> Option<[u8; 5]> {
    let mut op = jump(from, to)?;
    op[0] = 0xE8;
    Some(op)
}

fn aligned_up(addr: usize, align: usize) -> usize {
    (addr + (align - 1)) & !(align - 1)
}

fn within_reach(stub: usize, reach: &Range<usize>, target: usize) -> bool {
    jump(target, stub).is_some()
        && stub.abs_diff(reach.start) <= MAX_REL32_SPAN
        && stub.abs_diff(reach.end) <= MAX_REL32_SPAN
}

fn alloc_slab_near(reach: &Range<usize>, target: usize) -> Option<Slab> {
    let anchor = reach.start.min(target);
    let end = reach.end.max(target.saturating_add(1));
    let above = aligned_up(end, GRANULE);
    let steps = (MAX_REL32_SPAN / GRANULE).min(1 << 14);
    for k in 0..steps {
        let hints = [
            anchor.checked_sub(SLAB_LEN + k * GRANULE),
            Some(above + k * GRANULE),
        ];
        for hint in hints.into_iter().flatten() {
            if !within_reach(hint, reach, target) {
                continue;
            }
            // SAFETY: fresh private allocation at a candidate address near the target.
            let p = unsafe {
                VirtualAlloc(
                    hint as *const c_void,
                    SLAB_LEN,
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_READWRITE,
                )
            };
            if !p.is_null() {
                let mut old = 0;
                // SAFETY: `p` is our newly allocated `SLAB_LEN` region.
                if unsafe { VirtualProtect(p, SLAB_LEN, PAGE_EXECUTE_READ, &mut old) } != 0 {
                    return Some(Slab {
                        base: p as usize,
                        cap: SLAB_LEN,
                        used: 0,
                    });
                }
            }
        }
    }
    None
}

/// Allocates a near executable stub within `rel32` reach of `target`, passes its address
/// to `build`, and returns a `jmp rel32` from `target` to that stub.
///
/// # Safety
/// `target` must point to code bytes valid for a 5-byte relative branch once committed.
pub unsafe fn emit_near_stub(
    what: &str,
    target: usize,
    build: impl FnOnce(usize) -> Option<Vec<u8>>,
) -> Option<[u8; 5]> {
    unsafe { emit_near_stub_reaching(what, target, target..target.saturating_add(1), build) }
}

/// Allocates a near executable stub within `rel32` reach of both `target` and `reach`,
/// passes its address to `build`, writes the bytes under W^X transitions, and returns
/// the `jmp rel32` from `target` to that stub.
///
/// # Safety
/// `target` must point to code bytes valid for a 5-byte relative branch once committed.
pub unsafe fn emit_near_stub_reaching(
    what: &str,
    target: usize,
    reach: Range<usize>,
    build: impl FnOnce(usize) -> Option<Vec<u8>>,
) -> Option<[u8; 5]> {
    let mut slabs = SLABS.lock().unwrap_or_else(|e| e.into_inner());
    let index = slabs
        .iter()
        .position(|s| {
            let start = aligned_up(s.base + s.used, 16);
            let off = start.saturating_sub(s.base);
            off + MIN_ROOM <= s.cap && within_reach(start, &reach, target)
        })
        .or_else(|| {
            let slab = alloc_slab_near(&reach, target)?;
            slabs.push(slab);
            Some(slabs.len() - 1)
        })?;

    let stub = aligned_up(slabs[index].base + slabs[index].used, 16);
    let room = slabs[index].base + slabs[index].cap - stub;
    let bytes = build(stub)?;
    if bytes.is_empty() || bytes.len() > room || !within_reach(stub, &reach, target) {
        tracing::warn!(what, target, len = bytes.len(), room, "near stub did not fit");
        return None;
    }

    let mut old = 0;
    // SAFETY: `stub..stub + bytes.len()` belongs solely to this unpublished bump region.
    if unsafe { VirtualProtect(stub as *const c_void, bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) }
        == 0
    {
        tracing::warn!(what, "VirtualProtect RWX failed for near stub");
        return None;
    }
    // SAFETY: region is RWX for this copy; nothing executes it before we return the branch.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), stub as *mut u8, bytes.len());
        VirtualProtect(stub as *const c_void, bytes.len(), PAGE_EXECUTE_READ, &mut old);
        FlushInstructionCache(GetCurrentProcess(), stub as *const c_void, bytes.len());
    }
    slabs[index].used = (stub - slabs[index].base) + bytes.len();
    jump(target, stub)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};

    #[test]
    fn jump_encodes_signed_rel32_and_rejects_overflow() {
        assert_eq!(jump(0x1000, 0x1010), Some([0xE9, 0x0B, 0, 0, 0]));
        assert_eq!(
            jump(0x1010, 0x1000),
            Some([0xE9, 0xEB, 0xFF, 0xFF, 0xFF])
        );
        assert_eq!(jump(0x1000, 0x1000 + 0x1_0000_0000), None);
    }

    #[test]
    fn emit_near_stub_runs_within_rel32_reach() {
        // Allocate a tiny RX page with `VirtualAlloc` as the target code site.
        let page = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
        };
        assert!(!page.is_null());
        let target = page as usize;

        extern "win64" fn answer() -> u64 {
            0x1234_5678_9ABC_DEF0
        }

        let branch = unsafe {
            emit_near_stub("unit test stub", target, |_| {
                Some(absolute_jump(answer as *const () as usize).to_vec())
            })
        }
        .expect("stub should allocate within rel32");

        unsafe {
            std::ptr::copy_nonoverlapping(branch.as_ptr(), page as *mut u8, 5);
            FlushInstructionCache(GetCurrentProcess(), page, 5);
            let f: extern "win64" fn() -> u64 = std::mem::transmute(page);
            assert_eq!(f(), 0x1234_5678_9ABC_DEF0);
            VirtualFree(page, 0, MEM_RELEASE);
        }
    }
}
