//! Atomic, reversible code-byte replacements and call/entry redirections.

use std::ffi::c_void;
use std::io;
use std::sync::Mutex;

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{
    PAGE_EXECUTE_READWRITE, VirtualProtect,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::near::{absolute_jump, call_op, emit_near_stub, emit_near_stub_reaching, jump};

static REPLACE_LOCK: Mutex<()> = Mutex::new(());

/// Replacement of a function entry (at least 5 bytes).
#[derive(Clone, Copy)]
pub struct Entry<'a> {
    pub name: &'a str,
    pub at: usize,
    pub expected: &'a [u8],
    pub with: usize,
}

/// Replacement of a 5-byte `call rel32` (`E8`) instruction.
#[derive(Clone, Copy)]
pub struct Call<'a> {
    pub name: &'a str,
    pub at: usize,
    pub expected: [u8; 5],
    pub with: usize,
}

/// Record of a patched location and its previous bytes.
#[derive(Clone, Debug)]
pub struct Replaced {
    pub name: String,
    pub at: usize,
    pub before: Vec<u8>,
    pub to: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum ReplaceError {
    #[error("{name} at {at:#x}: expected {len} bytes, need at least 5 for a jump")]
    Length { name: String, at: usize, len: usize },
    #[error("{name} at {at:#x}: expected call opcode 0xe8, got {bytes:02x?}")]
    NotACall {
        name: String,
        at: usize,
        bytes: [u8; 5],
    },
    #[error("{name} at {at:#x} + {len:#x} overflows address space")]
    PastTheEnd { name: String, at: usize, len: usize },
    #[error("{name} at {at:#x} overlaps with {other}")]
    Overlap {
        name: String,
        at: usize,
        other: String,
    },
    #[error("{name} at {at:#x}: bytes differ (expected {expected:02x?}, found {found:02x?})")]
    OtherCode {
        name: String,
        at: usize,
        expected: Vec<u8>,
        found: Vec<u8>,
    },
    #[error("{name} at {at:#x}: could not allocate a near stub within rel32 reach")]
    NoRoom { name: String, at: usize },
    #[error("{name} at {at:#x}: failed to write code bytes: {source}")]
    Write {
        name: String,
        at: usize,
        #[source]
        source: io::Error,
    },
    #[error("{name} at {at:#x}: rollback failed after earlier write error: {source}")]
    NotPutBack {
        name: String,
        at: usize,
        #[source]
        source: io::Error,
    },
}

fn check_ranges(spans: &[(&str, usize, usize)]) -> Result<(), ReplaceError> {
    let mut ordered: Vec<(&str, usize, usize)> = Vec::with_capacity(spans.len());
    for &(name, at, len) in spans {
        let end = at.checked_add(len).ok_or_else(|| ReplaceError::PastTheEnd {
            name: name.to_owned(),
            at,
            len,
        })?;
        ordered.push((name, at, end));
    }
    ordered.sort_by_key(|&(_, at, _)| at);
    for pair in ordered.windows(2) {
        let (a_name, _a_start, a_end) = pair[0];
        let (b_name, b_start, _b_end) = pair[1];
        if a_end > b_start {
            return Err(ReplaceError::Overlap {
                name: b_name.to_owned(),
                at: b_start,
                other: a_name.to_owned(),
            });
        }
    }
    Ok(())
}

unsafe fn write_code(at: usize, bytes: &[u8]) -> Result<(), io::Error> {
    if bytes.is_empty() {
        return Ok(());
    }
    let mut old = 0;
    // SAFETY: caller ensures `[at, at + bytes.len())` is valid mapped code.
    if unsafe { VirtualProtect(at as *const c_void, bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: memory is now RWX; restore previous protection and flush I-cache before returning.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len());
        let restored = VirtualProtect(at as *const c_void, bytes.len(), old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), at as *const c_void, bytes.len());
        if restored == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

unsafe fn apply_group<'a>(
    sites: Vec<(&'a str, usize, Vec<u8>, usize)>,
) -> Result<Vec<Replaced>, ReplaceError> {
    let mut applied: Vec<Replaced> = Vec::with_capacity(sites.len());
    for (name, at, new_bytes, to) in sites {
        // SAFETY: caller verified `[at, at + new_bytes.len())` is mapped readable code.
        let before = unsafe { std::slice::from_raw_parts(at as *const u8, new_bytes.len()) }.to_vec();
        // SAFETY: single-writer phase under `REPLACE_LOCK`.
        if let Err(source) = unsafe { write_code(at, &new_bytes) } {
            for undo in applied.into_iter().rev() {
                // SAFETY: rolling back bytes we just read from mapped code.
                if let Err(rb_err) = unsafe { write_code(undo.at, &undo.before) } {
                    return Err(ReplaceError::NotPutBack {
                        name: undo.name,
                        at: undo.at,
                        source: rb_err,
                    });
                }
            }
            return Err(ReplaceError::Write {
                name: name.to_owned(),
                at,
                source,
            });
        }
        applied.push(Replaced {
            name: name.to_owned(),
            at,
            before,
            to,
        });
    }
    Ok(applied)
}

/// Validates every entry and call expectation without modifying memory.
///
/// # Safety
/// Every `at` in `entries` and `calls` must be readable for its expected slice length.
pub unsafe fn check_all(entries: &[Entry<'_>], calls: &[Call<'_>]) -> Result<(), ReplaceError> {
    let mut spans = Vec::with_capacity(entries.len() + calls.len());
    for entry in entries {
        if entry.expected.len() < 5 {
            return Err(ReplaceError::Length {
                name: entry.name.to_owned(),
                at: entry.at,
                len: entry.expected.len(),
            });
        }
        spans.push((entry.name, entry.at, entry.expected.len()));
    }
    for call in calls {
        if call.expected[0] != 0xE8 {
            return Err(ReplaceError::NotACall {
                name: call.name.to_owned(),
                at: call.at,
                bytes: call.expected,
            });
        }
        spans.push((call.name, call.at, 5));
    }
    check_ranges(&spans)?;

    for entry in entries {
        // SAFETY: caller guarantees `entry.at..entry.at + expected.len()` is mapped readable code.
        let found = unsafe { std::slice::from_raw_parts(entry.at as *const u8, entry.expected.len()) };
        if found != entry.expected {
            return Err(ReplaceError::OtherCode {
                name: entry.name.to_owned(),
                at: entry.at,
                expected: entry.expected.to_vec(),
                found: found.to_vec(),
            });
        }
    }
    for call in calls {
        // SAFETY: caller guarantees 5 readable bytes at `call.at`.
        let found = unsafe { std::slice::from_raw_parts(call.at as *const u8, 5) };
        if found != call.expected {
            return Err(ReplaceError::OtherCode {
                name: call.name.to_owned(),
                at: call.at,
                expected: call.expected.to_vec(),
                found: found.to_vec(),
            });
        }
    }
    Ok(())
}

/// Applies arbitrary byte patches across `items` atomically, rolling back prior writes if
/// any write fails.
///
/// # Safety
/// Every `(at, bytes)` span must point to writable/patchable idle code pages.
pub unsafe fn patch_group<'a>(
    name: &str,
    items: impl IntoIterator<Item = (usize, &'a [u8])>,
) -> Result<(), ReplaceError> {
    let _guard = REPLACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let collected: Vec<(usize, &[u8])> = items.into_iter().collect();
    let spans: Vec<(&str, usize, usize)> = collected
        .iter()
        .map(|&(at, bytes)| (name, at, bytes.len()))
        .collect();
    check_ranges(&spans)?;
    let sites = collected
        .into_iter()
        .map(|(at, bytes)| (name, at, bytes.to_vec(), 0))
        .collect();
    // SAFETY: spans checked non-overlapping and idle per caller contract.
    unsafe { apply_group(sites) }.map(drop)
}

/// Verifies expected machine bytes for all `entries` and `calls`, prepares any needed near
/// jump stubs, and commits all patches atomically. On error, prior writes are rolled back.
///
/// # Safety
/// Every `at` in `entries` and `calls` must be idle mapped title code matching `expected`.
pub unsafe fn replace_all(
    entries: &[Entry<'_>],
    calls: &[Call<'_>],
) -> Result<Vec<Replaced>, ReplaceError> {
    let _guard = REPLACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: caller upholds `check_all` contract.
    unsafe { check_all(entries, calls)? };

    let mut sites = Vec::with_capacity(entries.len() + calls.len());
    for entry in entries {
        let branch = jump(entry.at, entry.with).or_else(|| {
            // SAFETY: `entry.at` is mapped code verified by `check_all`.
            unsafe {
                emit_near_stub(entry.name, entry.at, |_| {
                    Some(absolute_jump(entry.with).to_vec())
                })
            }
        });
        let Some(branch) = branch else {
            return Err(ReplaceError::NoRoom {
                name: entry.name.to_owned(),
                at: entry.at,
            });
        };
        let mut new_bytes = vec![0x90u8; entry.expected.len()];
        new_bytes[..5].copy_from_slice(&branch);
        sites.push((entry.name, entry.at, new_bytes, entry.with));
    }

    for call in calls {
        let branch = call_op(call.at, call.with).or_else(|| {
            // SAFETY: `call.at` is mapped code verified by `check_all`.
            let mut jmp = unsafe {
                emit_near_stub_reaching(call.name, call.at, call.at..call.at + 5, |_| {
                    Some(absolute_jump(call.with).to_vec())
                })?
            };
            jmp[0] = 0xE8;
            Some(jmp)
        });
        let Some(branch) = branch else {
            return Err(ReplaceError::NoRoom {
                name: call.name.to_owned(),
                at: call.at,
            });
        };
        sites.push((call.name, call.at, branch.to_vec(), call.with));
    }

    // SAFETY: all sites validated and non-overlapping.
    unsafe { apply_group(sites) }
}

/// Convenience wrapper for a single [`Entry`].
///
/// # Safety
/// Same as [`replace_all`].
pub unsafe fn replace_entry(entry: Entry<'_>) -> Result<Replaced, ReplaceError> {
    // SAFETY: delegates directly.
    unsafe { replace_all(&[entry], &[]) }.map(|mut r| r.remove(0))
}

/// Convenience wrapper for a single [`Call`].
///
/// # Safety
/// Same as [`replace_all`].
pub unsafe fn replace_call(call: Call<'_>) -> Result<Replaced, ReplaceError> {
    // SAFETY: delegates directly.
    unsafe { replace_all(&[], &[call]) }.map(|mut r| r.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree};

    #[test]
    fn replace_all_refuses_other_code_without_touching_memory() {
        let page = unsafe { VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) };
        assert!(!page.is_null());
        let at = page as usize;
        unsafe { std::ptr::write_bytes(page.cast::<u8>(), 0x90, 16) };

        let entry = Entry {
            name: "mismatch",
            at,
            expected: &[0xCC, 0xCC, 0xCC, 0xCC, 0xCC],
            with: at + 64,
        };
        let err = unsafe { replace_all(&[entry], &[]) }.unwrap_err();
        assert!(matches!(err, ReplaceError::OtherCode { .. }));
        assert_eq!(unsafe { std::slice::from_raw_parts(page.cast::<u8>(), 5) }, &[0x90; 5]);

        unsafe { VirtualFree(page, 0, MEM_RELEASE) };
    }

    #[test]
    fn replace_all_redirects_entry_and_call_on_windows() {
        let page = unsafe { VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) };
        assert!(!page.is_null());
        let p = page.cast::<u8>();

        // 0x00: entry target (8 nops)
        // 0x20: sub rsp, 0x28; mov ecx, 7; E8 00 00 00 00 (placeholder call); add rsp, 0x28; ret
        unsafe {
            std::ptr::write_bytes(p, 0x90, 0x40);
            let call_seq: [u8; 19] = [
                0x48, 0x83, 0xEC, 0x28, // sub rsp, 0x28
                0xB9, 0x07, 0x00, 0x00, 0x00, // mov ecx, 7
                0xE8, 0x00, 0x00, 0x00, 0x00, // call +0
                0x48, 0x83, 0xC4, 0x28, // add rsp, 0x28
                0xC3, // ret
            ];
            std::ptr::copy_nonoverlapping(call_seq.as_ptr(), p.add(0x20), call_seq.len());
        }

        extern "win64" fn entry_target() -> u32 {
            111
        }
        extern "win64" fn callee_target(x: u32) -> u32 {
            x * 6
        }

        let entry = Entry {
            name: "test_entry",
            at: page as usize,
            expected: &[0x90; 8],
            with: entry_target as *const () as usize,
        };
        let call = Call {
            name: "test_call",
            at: page as usize + 0x29,
            expected: [0xE8, 0, 0, 0, 0],
            with: callee_target as *const () as usize,
        };
        let applied = unsafe { replace_all(&[entry], &[call]) }.expect("replace_all succeeds");
        assert_eq!(applied.len(), 2);

        unsafe {
            let f_entry: extern "win64" fn() -> u32 = std::mem::transmute(page);
            let f_caller: extern "win64" fn() -> u32 = std::mem::transmute(p.add(0x20));
            assert_eq!(f_entry(), 111);
            assert_eq!(f_caller(), 42);
            VirtualFree(page, 0, MEM_RELEASE);
        }
    }

    #[test]
    fn patch_group_rejects_overlap_without_writing() {
        let page = unsafe { VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) };
        assert!(!page.is_null());
        unsafe { std::ptr::write_bytes(page.cast::<u8>(), 0xAA, 16) };
        let at = page as usize;
        let err = unsafe { patch_group("overlap", [(at, &[1u8, 2, 3, 4][..]), (at + 2, &[5u8, 6][..])]) }.unwrap_err();
        assert!(matches!(err, ReplaceError::Overlap { .. }));
        assert_eq!(unsafe { std::slice::from_raw_parts(page.cast::<u8>(), 4) }, &[0xAA; 4]);
        unsafe { VirtualFree(page, 0, MEM_RELEASE) };
    }
}
