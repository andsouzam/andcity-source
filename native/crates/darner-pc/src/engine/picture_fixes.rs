//! Picture fixes ported from `clancy-larp` (`coroq` & `mandy`, GPL-3.0-or-later) for retail `b99f876b`:
//! - `DARNER_FIRST_MOVE`: suppress bogus first/large drawable delta so RT shadows stay temporally filtered.
//! - `DARNER_WATER_GLASS`: keep scene behind underwater camera glass instead of blacking it out.

const MOVE: &str = "DARNER_FIRST_MOVE";
const GLASS: &str = "DARNER_WATER_GLASS";

type Code = (usize, &'static [u8]);

const WAY: Code = (
    0x8_FBCB,
    &[
        0x45, 0x09, 0xD3, 0x41, 0x81, 0xE3, 0x00, 0xFC, 0xFB, 0xFF, 0x44, 0x09, 0xD8, 0x89, 0x87, 0xF4, 0x00, 0x00, 0x00, 0xEB,
        0x05,
    ],
);
const WAY_STORE: Code = (0x8_FBD8, &[0x89, 0x87, 0xF4, 0x00, 0x00, 0x00]);
const FAR: u32 = 22 << 27;

#[rustfmt::skip]
const STORE: [u8; 46] = {
    let far = FAR.to_le_bytes();
    [
        0x9C,                                 // pushfq
        0x3D, far[0], far[1], far[2], far[3], // cmp eax, FAR
        0x73, 0x12,                           // jae still
        0x83, 0x7E, 0x30, 0x00, 0x75, 0x18,   // cmp dword [rsi+30h], 0; jne moved
        0x83, 0x7E, 0x34, 0x00, 0x75, 0x12,   // cmp dword [rsi+34h], 0; jne moved
        0x83, 0x7E, 0x38, 0x00, 0x75, 0x0C,   // cmp dword [rsi+38h], 0; jne moved
        // still:
        0xC7, 0x87, 0xF4, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // mov dword [rdi+0F4h], 0
        0x9D, 0xC3,                           // popfq; ret
        // moved:
        0x89, 0x87, 0xF4, 0x00, 0x00, 0x00,   // mov [rdi+0F4h], eax
        0x9D, 0xC3,                           // popfq; ret
    ]
};

const BLACK_BEHIND: Code = (0x20_5046, &[0x89, 0xF0, 0x83, 0xC8, 0x20, 0x83, 0xF8, 0x2B]);
const SCENE_BEHIND: [u8; 8] = [0x8D, 0x46, 0xF5, 0x24, 0xDF, 0x40, 0x08, 0xF8];
const GLASS_AROUND: [Code; 4] = [
    (0x20_4CC0, &[0x89, 0xD6]),
    (0x20_4CD8, &[0x44, 0x89, 0xCF, 0x44, 0x89, 0xC5]),
    BLACK_BEHIND,
    (0x20_504E, &[0x0F, 0x84, 0xEA, 0x02, 0x00, 0x00, 0x89, 0xE9, 0x89, 0xFA, 0x41, 0x89, 0xD8]),
];

fn may(switch: &'static str, base: usize, codes: &[Code]) -> bool {
    if !super::enabled(switch) {
        tracing::info!("picture fixes: disabled by switch ({switch})");
        return false;
    }
    codes.iter().all(|&(at, code)| super::image::matches(base, at, code))
}

/// Installs `DARNER_FIRST_MOVE` and `DARNER_WATER_GLASS` on retail `b99f876b`.
///
/// # Safety
/// The image mapped at `base` must match `crate::engine::image::BUILD` and no title code is running yet.
pub(super) unsafe fn install(hash: &str, base: usize) {
    if hash != super::image::BUILD || base == 0 {
        return;
    }
    let report = |switch: &str, res: Result<(), darner_loader::DetourError>| match res {
        Ok(()) => tracing::info!("picture fixes: active ({switch})"),
        Err(e) => tracing::warn!("picture fixes: skipped ({switch}): {e}"),
    };
    unsafe {
        if may(MOVE, base, &[WAY]) {
            report(MOVE, darner_loader::call_stub(base + WAY_STORE.0, WAY_STORE.1, &STORE));
        }
        if may(GLASS, base, &GLASS_AROUND) {
            report(GLASS, darner_loader::patch(base + BLACK_BEHIND.0, BLACK_BEHIND.1, &SCENE_BEHIND));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn page_of(code: &[u8]) -> usize {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
            page as usize
        }
    }

    #[cfg(windows)]
    #[test]
    fn glass_after_water_keeps_scene_behind_it() {
        let run = |test: &[u8], pass: u32, after: bool| {
            let code = [&[0x56, 0x57, 0x89, 0xCE, 0x89, 0xD7], test, &[0x0F, 0x94, 0xC0, 0x0F, 0xB6, 0xC0, 0x5F, 0x5E, 0xC3]].concat();
            let f: extern "system" fn(u32, u32) -> u32 = unsafe { std::mem::transmute(page_of(&code)) };
            f(pass, 0xA5A5_A500 | u32::from(after)) != 0
        };
        for pass in [0x0C, 0x0B, 0x2B] {
            let glass = pass == 0x0B || pass == 0x2B;
            for after in [false, true] {
                assert_eq!(run(&SCENE_BEHIND, pass, after), glass && !after);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn bogus_first_move_delta_zeros_velocity() {
        let code = page_of(&STORE);
        let mut zero_mat = [0i32; 16];
        zero_mat[15] = 0x1234;
        let mut drawable = [0xAAAA_AAAAu32; 0x40];
        let mut a = u64::from(1u32 << 20);
        unsafe {
            std::arch::asm!(
                "call {code}",
                code = in(reg) code,
                inout("rax") a,
                in("rsi") zero_mat.as_ptr(),
                in("rdi") drawable.as_mut_ptr(),
            );
        }
        assert_eq!(drawable[0xF4 / 4], 0);
        assert_eq!(a, u64::from(1u32 << 20));
    }
}
