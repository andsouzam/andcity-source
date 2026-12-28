//! A thread asks a frame pool for room before the pools are set up (`+0x31f50`, build b99f876b).
//!
//! The pools each frame's memory is taken from keep what they have left in a word each (`+0x77ae340`, six of them).
//! The boot writes the words on one thread, while others begin already: one that asks first reads 0, no pool at all,
//! takes the pool lock right before `+0x31f50`, and stops at `int3` (`+0x31f50`). The rest of the pool is written moments
//! later: its word, its base, its offset, and its first buffer, in that order. The thread waits here until the whole
//! pool is ready, computes `rbx`, clears `r14`/`r15`, and resumes right after `int3` (`+0x31f51`) so the title releases
//! its lock cleanly and retries with the word as it is. A pool that is set up and full is left to the title, and after
//! ten seconds without it so is this. (Darner's `pool_not_set_up_yet` + mandy / clancy `c09c2f7`, GPL-3.0-or-later.)

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{EXCEPTION_BREAKPOINT, GetLastError, SetLastError};
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD};

use crate::script_null::read;

/// The pools' words.
const WORDS: usize = 0x77a_e340;
const POOLS: u64 = 6;

/// The game's read of the word: `lea rax,[words]`, `mov r14,[rax+r12*8]`. Behind it a test of a flag that was set on the way to the stop.
const LOOK: usize = 0x3_1ee0;
const LOOK_CODE: [u8; 11] = [0x48, 0x8d, 0x05, 0x59, 0xc4, 0x77, 0x07, 0x4e, 0x8b, 0x34, 0xe0];
/// `mov rcx, rbp; call title+0x4b40` (lock), `int3` (`STOP`), `mov rcx, rbp; call title+0x4d9dab0` (unlock), `jmp title+0x31f1e` (retry).
const LOCK: usize = 0x3_1f48;
const STOP: usize = 0x3_1f50;
const GOES_ON: usize = STOP + 1;
const STOP_CODE: [u8; 19] = [
    0x48, 0x89, 0xe9, 0xe8, 0xf0, 0x2b, 0xfd, 0xff, 0xcc, 0x48, 0x89, 0xe9, 0xe8, 0x57, 0xbb, 0xd6, 0x04, 0xeb, 0xc3,
];
/// By pool: buffer count (`u32`), byte offset (`u32`), base pointer, and first buffer pointer (3 per pool).
const COUNTS: usize = 0x77a_e280;
const OFFSETS: usize = 0x77a_e2a0;
const BASES: usize = 0x77a_e310;
const BUFFERS: usize = 0x77a_e1d0;

const MOST: Duration = Duration::from_secs(10);
/// The log names so many.
const TOLD: u32 = 8;

static GUARDED_BASE: AtomicUsize = AtomicUsize::new(0);
static COUNT: AtomicU32 = AtomicU32::new(0);

/// Has it answered in the program mapped at `base`, if its code is the known one; whether it does. Call before any of its code runs.
pub fn wait_for_pools(base: usize) -> bool {
    let on = known(base);
    GUARDED_BASE.store(if on { base } else { 0 }, Relaxed);
    on
}

fn known(base: usize) -> bool {
    base != 0 && base.checked_add(LOOK).and_then(read) == Some(LOOK_CODE) && base.checked_add(LOCK).and_then(read) == Some(STOP_CODE)
}

/// For the exception handler: `true` if `ctx` now resumes behind the stop to release the lock and retry. `false` leaves everything as it was.
pub(crate) fn recover(fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let base = GUARDED_BASE.load(Relaxed);
    if base == 0 {
        return false;
    }
    // SAFETY: this thread's last error, which the game's code may ask for next.
    let last = unsafe { GetLastError() };
    let pool = ctx.R12;
    let waited = recover_for(base, fault, ctx, MOST, || std::thread::sleep(Duration::from_millis(1)));
    if let Some(waited) = waited {
        let times = COUNT.fetch_add(1, Relaxed) + 1;
        if times <= TOLD {
            tracing::warn!("a frame pool ({pool}) was asked before it was set up; waited {:.1} ms for it ({times} times)", waited.as_secs_f64() * 1e3);
        }
    }
    // SAFETY: as above.
    unsafe { SetLastError(last) };
    waited.is_some()
}

/// How long it waited. `ctx` is changed only for an answer.
fn recover_for(base: usize, fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT, most: Duration, mut pause: impl FnMut()) -> Option<Duration> {
    // (Windows says the `int3` or the byte behind it.)
    let stops = |at: usize| matches!(at.checked_sub(base), Some(rva) if rva == STOP || rva == STOP + 1);
    if fault.ExceptionCode != EXCEPTION_BREAKPOINT
        || fault.ExceptionFlags != 0
        || !stops(fault.ExceptionAddress as usize)
        || !stops(ctx.Rip as usize)
        // A word that was there is a pool with no room.
        || ctx.R14 != 0
        || ctx.R12 >= POOLS
        || !known(base)
    {
        return None;
    }
    let pool = ctx.R12 as usize;
    let long = |rva: usize| Some(u64::from_le_bytes(read(base.checked_add(rva)?)?));
    let word = |rva: usize| Some(u64::from(u32::from_le_bytes(read(base.checked_add(rva)?)?)));
    // Its base is written after its word: with a base and no word it is a pool that was used up.
    if long(BASES + 8 * pool)? != 0 && long(WORDS + 8 * pool)? == 0 {
        return None;
    }
    let began = Instant::now();
    loop {
        let (start, first) = (long(BASES + 8 * pool)?, long(BUFFERS + 24 * pool)?);
        if long(WORDS + 8 * pool)? != 0 && start != 0 && (first != 0 || word(COUNTS + 4 * pool)? == 0) {
            pause();
            ctx.Rbx = word(OFFSETS + 4 * pool)?.wrapping_add(start).wrapping_sub(first);
            (ctx.R14, ctx.R15, ctx.Rip) = (0, 0, (base + GOES_ON) as u64);
            return Some(began.elapsed());
        }
        if began.elapsed() >= most {
            return None;
        }
        pause();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_code_leads_to_these_places() {
        let rel = |code: &[u8], at: usize| i32::from_le_bytes(code[at..at + 4].try_into().unwrap()) as isize;
        assert_eq!((LOOK + 7).wrapping_add_signed(rel(&LOOK_CODE, 3)), WORDS);
        assert_eq!(STOP_CODE[STOP - LOCK], 0xCC);
        assert_eq!((LOCK + 8).wrapping_add_signed(rel(&STOP_CODE, 4)), 0x4b40, "lock");
        assert_eq!((LOCK + 17).wrapping_add_signed(rel(&STOP_CODE, 13)), 0x4d9_dab0, "unlock");
        assert_eq!((LOCK + 19).wrapping_add_signed(STOP_CODE[18] as i8 as isize), 0x3_1f1e, "retry");
    }

    #[test]
    fn a_thread_waits_for_the_pools_to_be_set_up_and_goes_on_with_its_word() {
        let mut image = vec![0u8; WORDS + 8 * POOLS as usize];
        let base = image.as_mut_ptr() as usize;
        image[LOOK..LOOK + LOOK_CODE.len()].copy_from_slice(&LOOK_CODE);
        assert!(!known(base) && !known(0));
        image[LOCK..LOCK + STOP_CODE.len()].copy_from_slice(&STOP_CODE);
        assert!(known(base));

        // SAFETY: plain data.
        let (mut ctx, mut fault): (CONTEXT, EXCEPTION_RECORD) = unsafe { std::mem::zeroed() };
        let stop = base + STOP;
        (ctx.Rip, ctx.R12, ctx.R15, ctx.Rbx) = (stop as u64, 1, 0x100, 5);
        fault.ExceptionCode = EXCEPTION_BREAKPOINT;
        fault.ExceptionAddress = stop as *mut _;
        let none = || panic!("no wait here");
        // Nobody sets it up: the crash report's.
        assert!(recover_for(base, &fault, &mut ctx, Duration::ZERO, none).is_none());
        assert_eq!((ctx.Rip, ctx.R14, ctx.R15, ctx.Rbx), (stop as u64, 0, 0x100, 5));

        const WORD: u64 = 0x0040_0000_0000_0000;
        let put64 = |at: usize, v: u64| unsafe { ((base + at) as *mut u64).write_unaligned(v) };
        let put32 = |at: usize, v: u32| unsafe { ((base + at) as *mut u32).write_unaligned(v) };
        put32(COUNTS + 4, 2);
        let mut pauses = 0;
        let waited = recover_for(base, &fault, &mut ctx, MOST, || {
            pauses += 1;
            match pauses {
                1 => put64(WORDS + 16, WORD),
                2 => put64(WORDS + 8, WORD),
                3 => put64(BASES + 8, 0x7000),
                4 => put32(OFFSETS + 4, 0x30),
                5 => put64(BUFFERS + 24, 0x1000),
                _ => {}
            }
        });
        assert!(waited.is_some());
        assert_eq!((pauses, ctx.Rip, ctx.R14, ctx.R15), (6, (stop + 1) as u64, 0, 0));
        assert_eq!(ctx.Rbx, 0x30 + 0x7000 - 0x1000);

        // Used up to the last byte, full, no pool of that number, another exception there.
        ctx.Rip = stop as u64;
        put64(WORDS + 8, 0);
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        put64(WORDS + 8, WORD);
        ctx.R14 = 7;
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        (ctx.R14, ctx.R12) = (0, POOLS);
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        ctx.R12 = 1;
        fault.ExceptionFlags = 1;
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        fault.ExceptionFlags = 0;
        fault.ExceptionAddress = (stop - 1) as *mut _;
        assert!(recover_for(base, &fault, &mut ctx, MOST, none).is_none());
        fault.ExceptionAddress = (stop + 1) as *mut _;
        ctx.Rip = stop as u64 + 1;

        // Through the handler of exceptions.
        assert!(wait_for_pools(base));
        let mut info = windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS { ExceptionRecord: &mut fault, ContextRecord: &mut ctx };
        // SAFETY: both records live here.
        assert_eq!(unsafe { crate::crash::handler(&mut info) }, -1);
        assert_eq!((ctx.Rip, ctx.R14, ctx.R15), ((base + GOES_ON) as u64, 0, 0));
        image[LOCK] = 0x90;
        assert!(!wait_for_pools(base));
        assert!(!recover(&fault, &mut ctx));
    }
}
