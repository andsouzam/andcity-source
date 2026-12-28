//! Three retail `b99f876b` dead ends ported from `clancy-larp` / `mandy` (GPL-3.0-or-later):
//! `broken_halves`, `list_search`, and `end_stop`. (`shared_shader`, `uploads`, and `requests`
//! are already handled by their dedicated modules in `engine/`.)

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

const HALVES: &str = "DARNER_BROKEN_HALVES";
const SEARCH: &str = "DARNER_LIST_SEARCH";
const STOP: &str = "DARNER_END_STOP";

type Code = (usize, &'static [u8]);

const BONE: Code = (
    0x4DA_1090,
    &[
        0x41, 0xC7, 0x00, 0x00, 0x00, 0x00, 0x00, 0x45, 0x31, 0xC9, 0x4C, 0x8B, 0x59, 0x18, 0x41, 0x0F, 0xB7, 0x43, 0x6C, 0x39,
        0xD0, 0x7F, 0x1B, 0x41, 0xBA, 0x04, 0x00, 0x00, 0x00, 0x4E, 0x8B, 0x1C, 0xD1, 0x41, 0x01, 0xC1, 0x29, 0xC2, 0x49, 0xFF,
        0xC2, 0x41, 0x0F, 0xB7, 0x43, 0x6C, 0x39, 0xC2, 0x7D, 0xEB, 0x49, 0x8B, 0x4B, 0x28, 0x48, 0x63, 0xC2, 0x48, 0x8D, 0x14,
        0x80, 0x48, 0xC1, 0xE2, 0x04, 0x48, 0x8D, 0x04, 0x11, 0x0F, 0xB7, 0x4C, 0x11, 0x4E, 0x44, 0x01, 0xC9, 0x41, 0x89, 0x08,
        0xC3,
    ],
);
const BONE_CALL: (usize, [u8; 5]) = (0x131_A8FA, [0xE8, 0x91, 0x67, 0xA8, 0x03]);

const NAMED: Code = (
    0x6_E840,
    &[
        0x56, 0x48, 0x83, 0xEC, 0x30, 0x44, 0x89, 0xC0, 0x48, 0x89, 0xD6, 0x4C, 0x8D, 0x44, 0x24, 0x2C, 0x89, 0xC2, 0xE8, 0x89,
        0x5E, 0x00, 0x00, 0x84, 0xC0, 0x74, 0x0B, 0x8B, 0x44, 0x24, 0x2C, 0x89, 0x46, 0x04, 0xB0, 0x01, 0xEB, 0x06, 0x31, 0xC0,
        0xC6, 0x46, 0x04, 0x00, 0x88, 0x06, 0x48, 0x83, 0xC4, 0x30, 0x5E, 0xC3,
    ],
);
const NAMED_CALL: (usize, [u8; 5]) = (0x131_A940, [0xE8, 0xFB, 0x3E, 0xD5, 0xFE]);

const LOOK: Code = (
    0x50E_B80F,
    &[
        0x44, 0x21, 0xD0, 0x48, 0x8D, 0x1C, 0xC0, 0x48, 0xC1, 0xE3, 0x04, 0xC5, 0xF9, 0x74, 0x0C, 0x1A, 0xC5, 0x79, 0xD7, 0xD9,
        0x45, 0x85, 0xDB, 0x0F, 0x84, 0xA5, 0x01, 0x00, 0x00, 0x48, 0x01, 0xD3, 0x45, 0x0F, 0xB7, 0xF3,
    ],
);
const LEAVE: Code = (
    0x50E_B910,
    &[0x48, 0x83, 0xC4, 0x28, 0x5B, 0x5D, 0x5F, 0x5E, 0x41, 0x5C, 0x41, 0x5D, 0x41, 0x5E, 0x41, 0x5F, 0xC3],
);
const NEXT: Code = (0x50E_B9D1, &[0xFF, 0xC0, 0xE9, 0x37, 0xFE, 0xFF, 0xFF]);
const NEXT_JUMP: usize = NEXT.0 + 2;

const END: Code = (
    0x3DD_E89C,
    &[
        0x83, 0x7E, 0x2C, 0x00, 0x74, 0x0B, 0x49, 0xC1, 0xE0, 0x02, 0x31, 0xD2, 0xE8, 0xD3, 0x1C, 0x16, 0x02, 0xCC, 0x8B, 0x3E,
        0x85, 0xFF, 0x74, 0x46,
    ],
);
const END_STOP: usize = 0x3DD_E8AD;

type Bone = unsafe extern "system" fn(*const u8, i32, *mut u32) -> *const u8;
type Named = unsafe extern "system" fn(*const u8, *mut u8, u32) -> u8;

static BONE_AT: AtomicUsize = AtomicUsize::new(0);
static NAMED_AT: AtomicUsize = AtomicUsize::new(0);
static LOOK_AT: AtomicUsize = AtomicUsize::new(0);
static LEAVE_AT: AtomicUsize = AtomicUsize::new(0);
static MISSING: AtomicU64 = AtomicU64::new(0);
static ENDED: AtomicU64 = AtomicU64::new(0);

const PIECES_AT: usize = 0x14;
const PIECE_AT: usize = 0x18;
const BONES_AT: usize = 0x1D4;
const PIECE_RECORDS_AT: usize = 0x28;
const PIECE_BONES_AT: usize = 0x6C;
const MOST_PIECES: u32 = 48;

#[repr(C, align(16))]
struct Record([u8; 80]);
static NO_BONE: Record = Record([0; 80]);

/// # Safety
/// `skeleton` must be null or a valid title skeleton matching the retail layout.
unsafe fn has(skeleton: *const u8, number: i32) -> bool {
    if skeleton.is_null() {
        return false;
    }
    unsafe {
        let pieces = skeleton.add(PIECES_AT).cast::<u32>().read();
        let bones = skeleton.add(BONES_AT).cast::<i32>().read();
        if !(1..=MOST_PIECES).contains(&pieces) || !(0..bones).contains(&number) {
            return false;
        }
        let mut left = number as u32;
        for i in 0..pieces as usize {
            let piece = skeleton.add(PIECE_AT + 8 * i).cast::<*const u8>().read();
            if piece.is_null() {
                return false;
            }
            let here = u32::from(piece.add(PIECE_BONES_AT).cast::<u16>().read());
            if left < here {
                return !piece.add(PIECE_RECORDS_AT).cast::<*const u8>().read().is_null();
            }
            left -= here;
        }
    }
    false
}

fn missing() {
    let n = MISSING.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::warn!("dead ends: bone out of broken object range; {n} so far ({HALVES})");
    }
}

unsafe extern "system" fn bone(skeleton: *const u8, number: i32, out: *mut u32) -> *const u8 {
    unsafe {
        if has(skeleton, number) {
            return std::mem::transmute::<usize, Bone>(BONE_AT.load(Ordering::Relaxed))(skeleton, number, out);
        }
        missing();
        out.write(0);
    }
    NO_BONE.0.as_ptr()
}

unsafe extern "system" fn named(skeleton: *const u8, out: *mut u8, name: u32) -> u8 {
    unsafe {
        if !skeleton.is_null() {
            return std::mem::transmute::<usize, Named>(NAMED_AT.load(Ordering::Relaxed))(skeleton, out, name);
        }
        missing();
        out.write(0);
        out.add(4).write(0);
    }
    0
}

extern "system" fn ended() {
    let n = ENDED.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::warn!("dead ends: broken drawable table search terminated; {n} so far ({SEARCH})");
    }
}

#[unsafe(naked)]
unsafe extern "system" fn next_group() {
    core::arch::naked_asm!(
        "lea ebx, [rax - 1]",
        "lea rbx, [rbx + rbx*8]",
        "shl rbx, 4",
        "vmovdqu xmm1, xmmword ptr [rdx + rbx]",
        "vpsignb xmm1, xmm1, xmm1",
        "vpmovmskb r11d, xmm1",
        "test r11d, r11d",
        "jnz 2f",
        "jmp qword ptr [rip + {look}]",
        "2:",
        "call {ended}",
        "jmp qword ptr [rip + {leave}]",
        look = sym LOOK_AT,
        leave = sym LEAVE_AT,
        ended = sym ended,
    )
}

unsafe fn may(switch: &'static str, base: usize, codes: &[Code]) -> bool {
    if !super::enabled(switch) {
        tracing::info!("dead ends: disabled by switch ({switch})");
        return false;
    }
    codes.iter().all(|&(at, code)| super::image::matches(base, at, code))
}

/// Installs the three dead-end crash/hang guards on retail `b99f876b`.
///
/// # Safety
/// The image mapped at `base` must match `crate::engine::image::BUILD` and no title code is running yet.
pub(super) unsafe fn install(hash: &str, base: usize) {
    if hash != super::image::BUILD || base == 0 {
        return;
    }
    let report = |switch: &str, res: Result<(), darner_loader::DetourError>| match res {
        Ok(()) => tracing::info!("dead ends: active ({switch})"),
        Err(e) => tracing::warn!("dead ends: skipped ({switch}): {e}"),
    };
    unsafe {
        if may(HALVES, base, &[BONE, NAMED]) {
            BONE_AT.store(base + BONE.0, Ordering::Relaxed);
            NAMED_AT.store(base + NAMED.0, Ordering::Relaxed);
            let first = darner_loader::call_site(base + BONE_CALL.0, &BONE_CALL.1, bone as *const () as usize);
            report(HALVES, first.and_then(|()| darner_loader::call_site(base + NAMED_CALL.0, &NAMED_CALL.1, named as *const () as usize)));
        }
        if may(SEARCH, base, &[LOOK, LEAVE, NEXT]) {
            LOOK_AT.store(base + LOOK.0, Ordering::Relaxed);
            LEAVE_AT.store(base + LEAVE.0, Ordering::Relaxed);
            let jump = NEXT.1.last_chunk::<5>().expect("5-byte jump");
            report(SEARCH, darner_loader::replace(base + NEXT_JUMP, jump, next_group as *const () as usize));
        }
        if may(STOP, base, &[END]) {
            report(STOP, darner_loader::patch(base + END_STOP, &[0xCC], &[0x90]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retail_offsets_match_branch_targets() {
        let to = |at: usize, code: &[u8]| (at + 5).wrapping_add_signed(i32::from_le_bytes(code[1..5].try_into().unwrap()) as isize);
        assert_eq!(to(BONE_CALL.0, &BONE_CALL.1), BONE.0);
        assert_eq!(to(NAMED_CALL.0, &NAMED_CALL.1), NAMED.0);
        assert_eq!(to(NEXT_JUMP, &NEXT.1[2..]), LOOK.0);
        assert_eq!(END.1[END_STOP - END.0], 0xCC);
    }

    #[test]
    fn skeleton_bounds_validation_catches_broken_halves() {
        let piece = |bones: u16, records: usize| {
            let mut p = [0u64; 16];
            p[PIECE_RECORDS_AT / 8] = records as u64;
            unsafe { p.as_mut_ptr().cast::<u8>().add(PIECE_BONES_AT).cast::<u16>().write(bones) };
            p
        };
        let (a, b, unread) = (piece(3, 1), piece(2, 1), piece(4, 0));
        let mut s = [0u64; 64];
        for (i, p) in [&a, &b, &unread].into_iter().enumerate() {
            s[PIECE_AT / 8 + i] = p.as_ptr() as u64;
        }
        unsafe {
            s.as_mut_ptr().cast::<u8>().add(PIECES_AT).cast::<u32>().write(2);
            s.as_mut_ptr().cast::<u8>().add(BONES_AT).cast::<i32>().write(5);
            assert!(super::has(s.as_ptr().cast(), 0));
            assert!(super::has(s.as_ptr().cast(), 4));
            assert!(!super::has(s.as_ptr().cast(), 5));
            assert!(!super::has(std::ptr::null(), 0));
            let mut out = 7u32;
            assert_eq!(bone(std::ptr::null(), 0, &mut out).add(0x1C).cast::<u32>().read(), 0);
            assert_eq!(out, 0);
        }
    }

    #[repr(C, align(16))]
    #[derive(Clone, Copy)]
    struct Group([u8; 16], [u64; 16]);

    #[cfg(windows)]
    #[test]
    fn list_search_breaks_when_bucket_contains_unused_sentinel() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
        let page = unsafe {
            let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            assert!(!page.is_null());
            let (look, leave) = ([0x41u8, 0xFF, 0xE7], [0xB8u8, 0, 0, 0, 0x80, 0x41, 0xFF, 0xE7]);
            std::ptr::copy_nonoverlapping(look.as_ptr(), page, look.len());
            std::ptr::copy_nonoverlapping(leave.as_ptr(), page.add(0x10), leave.len());
            page as usize
        };
        LOOK_AT.store(page, Ordering::Relaxed);
        LEAVE_AT.store(page + 0x10, Ordering::Relaxed);
        let full = Group([0x11; 16], [0; 16]);
        let mut ends = full;
        ends.0[15] = 0x80;
        let groups = [full, ends];
        let exec = |next: u32| -> u32 {
            let group: u32;
            unsafe {
                std::arch::asm!(
                    "mov r12, rbx",
                    "mov r14, rsp",
                    "and rsp, -16",
                    "sub rsp, 0x40",
                    "lea r15, [rip + 2f]",
                    "jmp r13",
                    "2:",
                    "mov rsp, r14",
                    "mov rbx, r12",
                    inout("eax") next => group,
                    in("rdx") groups.as_ptr(),
                    in("r13") next_group as *const () as usize,
                    out("r12") _,
                    out("r14") _,
                    out("r15") _,
                    clobber_abi("system"),
                );
            }
            group
        };
        assert_eq!([exec(1), exec(2)], [1, 1 << 31]);
        unsafe { VirtualFree(page as *mut _, 0, MEM_RELEASE) };
    }
}
