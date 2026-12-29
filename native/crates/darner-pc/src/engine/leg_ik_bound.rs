//! Null-bound guards for the Leg/Foot IK solvers (retail `1.0.2.1`).
//!
//! Ported from `PengVIn` `leg_ik_bound.rs` (GPL-3.0-or-later).
//! Toggleable via `DARNER_LEG_IK_BOUND=0` (on by default).

use darner_loader::{absolute_jump, jump_stub, restore_bytes};

use super::image;

const SWITCH: &str = "DARNER_LEG_IK_BOUND";

const ASYNC_PELVIS_CHECK_AT: usize = 0x202_15C5;
const ASYNC_PELVIS_CHECK: [u8; 11] = [0x48, 0x83, 0x7E, 0x08, 0x00, 0x0F, 0x84, 0x0D, 0x01, 0x00, 0x00];
const ASYNC_PELVIS_CONT: usize = ASYNC_PELVIS_CHECK_AT + ASYNC_PELVIS_CHECK.len();
const ASYNC_PELVIS_FALLBACK: usize = 0x202_16DD;

const ASYNC_PELVIS_DEREF_AT: usize = 0x202_1659;
const ASYNC_PELVIS_DEREF: [u8; 17] = [
    0x48, 0x8B, 0x80, 0x28, 0x09, 0x00, 0x00, 0xC4, 0xE2, 0x49, 0xAB, 0xC8, 0xC5, 0xF2, 0x58, 0x40, 0x28,
];
const ASYNC_PELVIS_DEREF_CONT: usize = ASYNC_PELVIS_DEREF_AT + ASYNC_PELVIS_DEREF.len();

const ASYNC_FOOT_CHECK_AT: usize = 0x340_A363;
const ASYNC_FOOT_CHECK: [u8; 7] = [0x48, 0x83, 0x7F, 0x08, 0x00, 0x74, 0x1C];
const ASYNC_FOOT_CONT: usize = ASYNC_FOOT_CHECK_AT + ASYNC_FOOT_CHECK.len();
const ASYNC_FOOT_FALLBACK: usize = 0x340_A386;

const ASYNC_FOOT_DEREF_AT: usize = 0x340_A482;
const ASYNC_FOOT_DEREF: [u8; 12] = [0x48, 0x8B, 0x80, 0x28, 0x09, 0x00, 0x00, 0xC5, 0x7A, 0x10, 0x58, 0x28];
const ASYNC_FOOT_DEREF_CONT: usize = ASYNC_FOOT_DEREF_AT + ASYNC_FOOT_DEREF.len();

const SYNC_PELVIS_CHECK_AT: usize = 0x00D_6243;
const SYNC_PELVIS_CHECK: [u8; 7] = [0x48, 0x83, 0x7E, 0x08, 0x00, 0x74, 0x18];
const SYNC_PELVIS_CONT: usize = SYNC_PELVIS_CHECK_AT + SYNC_PELVIS_CHECK.len();
const SYNC_PELVIS_FALLBACK: usize = 0x00D_6262;

const SYNC_PELVIS_DEREF_AT: usize = 0x00D_644C;
const SYNC_PELVIS_DEREF: [u8; 17] = [
    0x48, 0x8B, 0x80, 0x28, 0x09, 0x00, 0x00, 0xC4, 0xE2, 0x41, 0xAB, 0xC8, 0xC5, 0xF2, 0x58, 0x40, 0x28,
];
const SYNC_PELVIS_DEREF_CONT: usize = SYNC_PELVIS_DEREF_AT + SYNC_PELVIS_DEREF.len();

const SYNC_FOOT_CHECK_AT: usize = 0x00D_16FF;
const SYNC_FOOT_CHECK: [u8; 7] = [0x48, 0x83, 0x7F, 0x08, 0x00, 0x74, 0x19];
const SYNC_FOOT_CONT: usize = SYNC_FOOT_CHECK_AT + SYNC_FOOT_CHECK.len();
const SYNC_FOOT_FALLBACK: usize = 0x00D_171F;

const SYNC_FOOT_DEREF_AT: usize = 0x00D_181C;
const SYNC_FOOT_DEREF: [u8; 12] = [0x48, 0x8B, 0x80, 0x28, 0x09, 0x00, 0x00, 0xC5, 0x7A, 0x10, 0x50, 0x28];
const SYNC_FOOT_DEREF_CONT: usize = SYNC_FOOT_DEREF_AT + SYNC_FOOT_DEREF.len();

const ROOT_HELPER_CHECK_AT: usize = 0x00C_AA2A;
const ROOT_HELPER_CHECK: [u8; 10] = [0x4D, 0x85, 0xF6, 0x0F, 0x94, 0xC1, 0x08, 0xC1, 0x75, 0x5F];
const ROOT_HELPER_CONT: usize = ROOT_HELPER_CHECK_AT + ROOT_HELPER_CHECK.len();
const ROOT_HELPER_FALLBACK: usize = 0x00C_AA93;

const ROOT_HELPER_DEREF_AT: usize = 0x00C_AA76;
const ROOT_HELPER_DEREF: [u8; 27] = [
    0x49, 0x8B, 0x86, 0x28, 0x09, 0x00, 0x00, 0xC5, 0xF8, 0x59, 0xC6, 0xC4, 0xE2, 0x79, 0x18,
    0x48, 0x28, 0xC5, 0xF8, 0x5C, 0xC9, 0xC4, 0xE3, 0x79, 0x0C, 0xF9, 0x04,
];
const ROOT_HELPER_DEREF_CONT: usize = ROOT_HELPER_DEREF_AT + ROOT_HELPER_DEREF.len();

const CONTACT_Z_DEREF_AT: usize = 0x202_6FD2;
const CONTACT_Z_DEREF: [u8; 17] = [
    0x48, 0x8B, 0x80, 0x28, 0x09, 0x00, 0x00, 0xC5, 0xC1, 0xC6, 0xC7, 0x01, 0xC5, 0xFA, 0x58, 0x40, 0x28,
];
const CONTACT_Z_INSERT_AT: usize = 0x202_6FE3;
const CONTACT_Z_INSERT: [u8; 6] = [0xC4, 0xE3, 0x41, 0x21, 0xF8, 0x20];
const CONTACT_Z_SKIP: usize = 0x202_6FE9;

const ANCHORS: [(usize, &[u8]); 12] = [
    (ASYNC_PELVIS_CHECK_AT, &ASYNC_PELVIS_CHECK),
    (ASYNC_PELVIS_DEREF_AT, &ASYNC_PELVIS_DEREF),
    (ASYNC_FOOT_CHECK_AT, &ASYNC_FOOT_CHECK),
    (ASYNC_FOOT_DEREF_AT, &ASYNC_FOOT_DEREF),
    (SYNC_PELVIS_CHECK_AT, &SYNC_PELVIS_CHECK),
    (SYNC_PELVIS_DEREF_AT, &SYNC_PELVIS_DEREF),
    (SYNC_FOOT_CHECK_AT, &SYNC_FOOT_CHECK),
    (SYNC_FOOT_DEREF_AT, &SYNC_FOOT_DEREF),
    (ROOT_HELPER_CHECK_AT, &ROOT_HELPER_CHECK),
    (ROOT_HELPER_DEREF_AT, &ROOT_HELPER_DEREF),
    (CONTACT_Z_DEREF_AT, &CONTACT_Z_DEREF),
    (CONTACT_Z_INSERT_AT, &CONTACT_Z_INSERT),
];

fn state_bound_check_stub(base: usize, load_modrm: u8, cont: usize, fallback: usize) -> Vec<u8> {
    let mut code = Vec::with_capacity(64);
    code.extend_from_slice(&[0x48, 0x8B, load_modrm, 0x08, 0x48, 0x85, 0xC0, 0x74, 0x00]);
    let je_null_comp = code.len() - 1;
    code.extend_from_slice(&[0x48, 0x83, 0xB8, 0x28, 0x09, 0x00, 0x00, 0x00, 0x74, 0x00]);
    let je_null_bound = code.len() - 1;
    code.extend_from_slice(&absolute_jump(base.wrapping_add(cont)));
    let fb = code.len();
    code.extend_from_slice(&absolute_jump(base.wrapping_add(fallback)));
    code[je_null_comp] = (fb - (je_null_comp + 1)) as u8;
    code[je_null_bound] = (fb - (je_null_bound + 1)) as u8;
    code
}

fn pelvis_deref_stub(base: usize, vfmsub_bytes: &[u8; 5], cont: usize) -> Vec<u8> {
    let mut code = Vec::with_capacity(64);
    code.extend_from_slice(&[0x48, 0x8B, 0x80, 0x28, 0x09, 0x00, 0x00]);
    code.extend_from_slice(vfmsub_bytes);
    code.extend_from_slice(&[0x48, 0x85, 0xC0, 0x74, 0x00]);
    let je_null = code.len() - 1;
    code.extend_from_slice(&[0xC5, 0xF2, 0x58, 0x40, 0x28]);
    code.extend_from_slice(&absolute_jump(base.wrapping_add(cont)));
    let null_bound = code.len();
    code.extend_from_slice(&[0xC5, 0xF8, 0x28, 0xC1]);
    code.extend_from_slice(&absolute_jump(base.wrapping_add(cont)));
    code[je_null] = (null_bound - (je_null + 1)) as u8;
    code
}

fn foot_deref_stub(base: usize, vmovss_bytes: &[u8; 5], vxorps_bytes: &[u8; 5], cont: usize) -> Vec<u8> {
    let mut code = Vec::with_capacity(64);
    code.extend_from_slice(&[0x48, 0x8B, 0x80, 0x28, 0x09, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x74, 0x00]);
    let je_null = code.len() - 1;
    code.extend_from_slice(vmovss_bytes);
    code.extend_from_slice(&absolute_jump(base.wrapping_add(cont)));
    let null_bound = code.len();
    code.extend_from_slice(vxorps_bytes);
    code.extend_from_slice(&absolute_jump(base.wrapping_add(cont)));
    code[je_null] = (null_bound - (je_null + 1)) as u8;
    code
}

fn root_helper_check_stub(base: usize) -> Vec<u8> {
    let mut code = Vec::with_capacity(64);
    code.extend_from_slice(&[0x84, 0xC0, 0x75, 0x00]);
    let jne_al = code.len() - 1;
    code.extend_from_slice(&[0x4D, 0x85, 0xF6, 0x74, 0x00]);
    let je_r14 = code.len() - 1;
    code.extend_from_slice(&[0x49, 0x83, 0xBE, 0x28, 0x09, 0x00, 0x00, 0x00, 0x74, 0x00]);
    let je_bound = code.len() - 1;
    code.extend_from_slice(&absolute_jump(base.wrapping_add(ROOT_HELPER_CONT)));
    let fb = code.len();
    code.extend_from_slice(&absolute_jump(base.wrapping_add(ROOT_HELPER_FALLBACK)));
    code[jne_al] = (fb - (jne_al + 1)) as u8;
    code[je_r14] = (fb - (je_r14 + 1)) as u8;
    code[je_bound] = (fb - (je_bound + 1)) as u8;
    code
}

fn root_helper_deref_stub(base: usize) -> Vec<u8> {
    let mut code = Vec::with_capacity(64);
    code.extend_from_slice(&[0x49, 0x8B, 0x86, 0x28, 0x09, 0x00, 0x00, 0xC5, 0xF8, 0x59, 0xC6, 0x48, 0x85, 0xC0, 0x74, 0x00]);
    let je_null = code.len() - 1;
    code.extend_from_slice(&[
        0xC4, 0xE2, 0x79, 0x18, 0x48, 0x28,
        0xC5, 0xF8, 0x5C, 0xC9,
        0xC4, 0xE3, 0x79, 0x0C, 0xF9, 0x04,
    ]);
    code.extend_from_slice(&absolute_jump(base.wrapping_add(ROOT_HELPER_DEREF_CONT)));
    let null_bound = code.len();
    code.extend_from_slice(&[0xC5, 0xF8, 0x28, 0xF8]);
    code.extend_from_slice(&absolute_jump(base.wrapping_add(ROOT_HELPER_DEREF_CONT)));
    code[je_null] = (null_bound - (je_null + 1)) as u8;
    code
}

fn contact_z_deref_stub(base: usize) -> Vec<u8> {
    let mut code = Vec::with_capacity(64);
    code.extend_from_slice(&[0x48, 0x85, 0xC0, 0x74, 0x00]);
    let je_comp = code.len() - 1;
    code.extend_from_slice(&[0x48, 0x8B, 0x80, 0x28, 0x09, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x74, 0x00]);
    let je_bound = code.len() - 1;
    code.extend_from_slice(&[0xC5, 0xC1, 0xC6, 0xC7, 0x01, 0xC5, 0xFA, 0x58, 0x40, 0x28]);
    code.extend_from_slice(&absolute_jump(base.wrapping_add(CONTACT_Z_INSERT_AT)));
    let skip = code.len();
    code.extend_from_slice(&absolute_jump(base.wrapping_add(CONTACT_Z_SKIP)));
    code[je_comp] = (skip - (je_comp + 1)) as u8;
    code[je_bound] = (skip - (je_bound + 1)) as u8;
    code
}

struct Patch {
    name: &'static str,
    rva: usize,
    old: &'static [u8],
    stub: Vec<u8>,
}

fn build_patches(base: usize) -> [Patch; 11] {
    [
        Patch {
            name: "async pelvis check",
            rva: ASYNC_PELVIS_CHECK_AT,
            old: &ASYNC_PELVIS_CHECK,
            stub: state_bound_check_stub(base, 0x46, ASYNC_PELVIS_CONT, ASYNC_PELVIS_FALLBACK),
        },
        Patch {
            name: "async pelvis deref",
            rva: ASYNC_PELVIS_DEREF_AT,
            old: &ASYNC_PELVIS_DEREF,
            stub: pelvis_deref_stub(base, &[0xC4, 0xE2, 0x49, 0xAB, 0xC8], ASYNC_PELVIS_DEREF_CONT),
        },
        Patch {
            name: "async foot check",
            rva: ASYNC_FOOT_CHECK_AT,
            old: &ASYNC_FOOT_CHECK,
            stub: state_bound_check_stub(base, 0x47, ASYNC_FOOT_CONT, ASYNC_FOOT_FALLBACK),
        },
        Patch {
            name: "async foot deref",
            rva: ASYNC_FOOT_DEREF_AT,
            old: &ASYNC_FOOT_DEREF,
            stub: foot_deref_stub(
                base,
                &[0xC5, 0x7A, 0x10, 0x58, 0x28],
                &[0xC4, 0x41, 0x20, 0x57, 0xDB],
                ASYNC_FOOT_DEREF_CONT,
            ),
        },
        Patch {
            name: "sync pelvis check",
            rva: SYNC_PELVIS_CHECK_AT,
            old: &SYNC_PELVIS_CHECK,
            stub: state_bound_check_stub(base, 0x46, SYNC_PELVIS_CONT, SYNC_PELVIS_FALLBACK),
        },
        Patch {
            name: "sync pelvis deref",
            rva: SYNC_PELVIS_DEREF_AT,
            old: &SYNC_PELVIS_DEREF,
            stub: pelvis_deref_stub(base, &[0xC4, 0xE2, 0x41, 0xAB, 0xC8], SYNC_PELVIS_DEREF_CONT),
        },
        Patch {
            name: "sync foot check",
            rva: SYNC_FOOT_CHECK_AT,
            old: &SYNC_FOOT_CHECK,
            stub: state_bound_check_stub(base, 0x47, SYNC_FOOT_CONT, SYNC_FOOT_FALLBACK),
        },
        Patch {
            name: "sync foot deref",
            rva: SYNC_FOOT_DEREF_AT,
            old: &SYNC_FOOT_DEREF,
            stub: foot_deref_stub(
                base,
                &[0xC5, 0x7A, 0x10, 0x50, 0x28],
                &[0xC4, 0x41, 0x28, 0x57, 0xD2],
                SYNC_FOOT_DEREF_CONT,
            ),
        },
        Patch {
            name: "root helper check",
            rva: ROOT_HELPER_CHECK_AT,
            old: &ROOT_HELPER_CHECK,
            stub: root_helper_check_stub(base),
        },
        Patch {
            name: "root helper deref",
            rva: ROOT_HELPER_DEREF_AT,
            old: &ROOT_HELPER_DEREF,
            stub: root_helper_deref_stub(base),
        },
        Patch {
            name: "contact Z deref",
            rva: CONTACT_Z_DEREF_AT,
            old: &CONTACT_Z_DEREF,
            stub: contact_z_deref_stub(base),
        },
    ]
}

/// # Safety
/// The retail `1.0.2.1` image is mapped at `base..base + size` and no title threads are executing yet.
pub(super) unsafe fn install(hash: &str, base: usize, size: usize) -> bool {
    if hash != image::BUILD || !super::stays_on(SWITCH) {
        return false;
    }
    let fits = ANCHORS.iter().all(|&(rva, bytes)| {
        rva.checked_add(bytes.len()).is_some_and(|end| end <= size) && image::matches(base, rva, bytes)
    });
    if !fits {
        tracing::warn!("leg IK bound guard: bytes differ from retail, left unplaced");
        return false;
    }

    let patches = build_patches(base);
    let mut placed: Vec<(usize, &'static [u8])> = Vec::with_capacity(patches.len());
    for patch in &patches {
        let addr = base.wrapping_add(patch.rva);
        // SAFETY: exact retail sequences verified above; stubs preserve all live registers.
        if let Err(error) = unsafe { jump_stub(addr, patch.old, &patch.stub) } {
            tracing::warn!(site = patch.name, rva = format_args!("{:#x}", patch.rva), %error, "leg IK bound guard: failed, rolling back");
            for (prev_addr, prev_old) in placed.into_iter().rev() {
                // SAFETY: rolling back idle sites placed earlier in this call.
                let _ = unsafe { restore_bytes(prev_addr, prev_old) };
            }
            return false;
        }
        placed.push((addr, patch.old));
    }
    tracing::info!("leg IK bound guard: 11 stubs placed across 6 sites");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualProtect,
    };

    #[repr(C)]
    struct FakeComp32 {
        _pad: [u8; 0x928],
        bound: *const FakeBound,
    }

    #[repr(C)]
    struct FakeBound {
        _pad: [u8; 0x28],
        offset_z: f32,
    }

    #[repr(C)]
    struct FakeIkState {
        _pad: u64,
        comp: *const FakeComp32,
    }

    fn make_comp(bound: *const FakeBound) -> FakeComp32 {
        FakeComp32 { _pad: [0; 0x928], bound }
    }

    fn make_bound(offset_z: f32) -> FakeBound {
        FakeBound { _pad: [0; 0x28], offset_z }
    }

    fn map_and_patch_window(
        window_start: usize,
        window_len: usize,
        site_rva: usize,
        old_bytes: &[u8],
        cont_rva: usize,
        cont_code: &[u8],
        alt: Option<(usize, &[u8])>,
        stub_builder: impl FnOnce(usize) -> Vec<u8>,
    ) -> usize {
        // SAFETY: allocates a process-lifetime executable test window and installs a stub.
        unsafe {
            let addr = VirtualAlloc(std::ptr::null(), window_len, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(addr, 0);
            let buf = std::slice::from_raw_parts_mut(addr as *mut u8, window_len);
            buf.fill(0xCC);
            let put = |buf: &mut [u8], rva: usize, bytes: &[u8]| {
                let off = rva - window_start;
                buf[off..off + bytes.len()].copy_from_slice(bytes);
            };
            put(buf, site_rva, old_bytes);
            put(buf, cont_rva, cont_code);
            if let Some((alt_rva, alt_code)) = alt {
                put(buf, alt_rva, alt_code);
            }
            let mut old_prot = 0u32;
            VirtualProtect(addr as *const _, window_len, PAGE_EXECUTE_READ, &mut old_prot);
            let virtual_base = addr.wrapping_sub(window_start);
            let stub = stub_builder(virtual_base);
            jump_stub(virtual_base.wrapping_add(site_rva), old_bytes, &stub).expect("jump_stub places near stub");
            virtual_base.wrapping_add(site_rva)
        }
    }

    #[test]
    fn entry_check_stubs_route_null_comp_and_null_bound_to_fallback() {
        let ret_cont: [u8; 6] = [0xB8, 0x01, 0x00, 0x00, 0x00, 0xC3];
        let ret_fb: [u8; 6] = [0xB8, 0x02, 0x00, 0x00, 0x00, 0xC3];
        let bound = make_bound(0.45);
        let comp_valid = make_comp(&bound);
        let comp_null_bound = make_comp(std::ptr::null());
        let state_null_comp = FakeIkState { _pad: 0, comp: std::ptr::null() };
        let state_null_bound = FakeIkState { _pad: 0, comp: &comp_null_bound };
        let state_valid = FakeIkState { _pad: 0, comp: &comp_valid };

        for (name, rva, old, modrm, cont, fb) in [
            ("async pelvis", ASYNC_PELVIS_CHECK_AT, ASYNC_PELVIS_CHECK.as_slice(), 0x46u8, ASYNC_PELVIS_CONT, ASYNC_PELVIS_FALLBACK),
            ("async foot", ASYNC_FOOT_CHECK_AT, ASYNC_FOOT_CHECK.as_slice(), 0x47u8, ASYNC_FOOT_CONT, ASYNC_FOOT_FALLBACK),
            ("sync pelvis", SYNC_PELVIS_CHECK_AT, SYNC_PELVIS_CHECK.as_slice(), 0x46u8, SYNC_PELVIS_CONT, SYNC_PELVIS_FALLBACK),
            ("sync foot", SYNC_FOOT_CHECK_AT, SYNC_FOOT_CHECK.as_slice(), 0x47u8, SYNC_FOOT_CONT, SYNC_FOOT_FALLBACK),
        ] {
            let win_start = rva & !0xFFF;
            let entry = map_and_patch_window(
                win_start,
                0x1000,
                rva,
                old,
                cont,
                &ret_cont,
                Some((fb, &ret_fb)),
                |base| state_bound_check_stub(base, modrm, cont, fb),
            );
            let run = |state: &FakeIkState| -> u32 {
                let mut res: u64;
                // SAFETY: `entry` reads `[rsi|rdi + 0x8]` and returns 1 or 2 via `ret`.
                unsafe {
                    if modrm == 0x46 {
                        std::arch::asm!("call {entry}", entry = in(reg) entry, in("rsi") state as *const FakeIkState, out("rax") res);
                    } else {
                        std::arch::asm!("call {entry}", entry = in(reg) entry, in("rdi") state as *const FakeIkState, out("rax") res);
                    }
                }
                res as u32
            };
            assert_eq!(run(&state_null_comp), 2, "{name}");
            assert_eq!(run(&state_null_bound), 2, "{name}");
            assert_eq!(run(&state_valid), 1, "{name}");
        }

        let win_start = ROOT_HELPER_CHECK_AT & !0xFFF;
        let entry = map_and_patch_window(
            win_start,
            0x1000,
            ROOT_HELPER_CHECK_AT,
            &ROOT_HELPER_CHECK,
            ROOT_HELPER_CONT,
            &ret_cont,
            Some((ROOT_HELPER_FALLBACK, &ret_fb)),
            root_helper_check_stub,
        );
        let run_root = |al: u64, r14: *const FakeComp32| -> u32 {
            let mut res: u64;
            // SAFETY: executes root helper check stub and returns 1 or 2 via `ret`.
            unsafe {
                std::arch::asm!("call {entry}", entry = in(reg) entry, inout("rax") al => res, in("r14") r14);
            }
            res as u32
        };
        assert_eq!(run_root(1, &comp_valid), 2);
        assert_eq!(run_root(0, std::ptr::null()), 2);
        assert_eq!(run_root(0, &comp_null_bound), 2);
        assert_eq!(run_root(0, &comp_valid), 1);
    }

    #[test]
    fn pelvis_foot_root_and_contact_deref_stubs_handle_null_bounds_safely() {
        let ret_only: [u8; 1] = [0xC3];
        let bound = make_bound(0.75);
        let comp_valid = make_comp(&bound);
        let comp_null = make_comp(std::ptr::null());

        let async_pelvis = map_and_patch_window(
            ASYNC_PELVIS_DEREF_AT & !0xFFF,
            0x1000,
            ASYNC_PELVIS_DEREF_AT,
            &ASYNC_PELVIS_DEREF,
            ASYNC_PELVIS_DEREF_CONT,
            &ret_only,
            None,
            |base| pelvis_deref_stub(base, &[0xC4, 0xE2, 0x49, 0xAB, 0xC8], ASYNC_PELVIS_DEREF_CONT),
        );
        let run_async = |comp: &FakeComp32, x1: f32, x6: f32, x0: f32| -> f32 {
            let mut out = x0;
            // SAFETY: executes patched async pelvis deref and returns via `ret`.
            unsafe {
                std::arch::asm!(
                    "call {entry}",
                    entry = in(reg) async_pelvis,
                    inout("rax") comp as *const FakeComp32 => _,
                    inout("xmm0") out,
                    inout("xmm1") x1 => _,
                    in("xmm6") x6,
                );
            }
            out
        };
        assert_eq!(run_async(&comp_valid, 2.0, 3.0, 1.5), 5.25);
        assert_eq!(run_async(&comp_null, 2.0, 3.0, 1.5), 4.5);

        let async_foot = map_and_patch_window(
            ASYNC_FOOT_DEREF_AT & !0xFFF,
            0x1000,
            ASYNC_FOOT_DEREF_AT,
            &ASYNC_FOOT_DEREF,
            ASYNC_FOOT_DEREF_CONT,
            &ret_only,
            None,
            |base| foot_deref_stub(base, &[0xC5, 0x7A, 0x10, 0x58, 0x28], &[0xC4, 0x41, 0x20, 0x57, 0xDB], ASYNC_FOOT_DEREF_CONT),
        );
        let run_async_foot = |comp: &FakeComp32| -> f32 {
            let mut out: f32 = -99.0;
            // SAFETY: executes patched async foot deref and returns via `ret`.
            unsafe { std::arch::asm!("call {entry}", entry = in(reg) async_foot, inout("rax") comp as *const FakeComp32 => _, inout("xmm11") out) };
            out
        };
        assert_eq!(run_async_foot(&comp_valid), 0.75);
        assert_eq!(run_async_foot(&comp_null), 0.0);

        let root_deref = map_and_patch_window(
            ROOT_HELPER_DEREF_AT & !0xFFF,
            0x1000,
            ROOT_HELPER_DEREF_AT,
            &ROOT_HELPER_DEREF,
            ROOT_HELPER_DEREF_CONT,
            &ret_only,
            None,
            root_helper_deref_stub,
        );
        let run_root_deref = |comp: &FakeComp32, v: [f32; 4], scale: [f32; 4]| -> [f32; 4] {
            let mut out = [0.0f32; 4];
            // SAFETY: executes patched root helper deref and returns via `ret`.
            unsafe {
                std::arch::asm!(
                    "vmovups xmm0, [{v}]",
                    "vmovups xmm6, [{s}]",
                    "call {entry}",
                    "vmovups [{out}], xmm7",
                    v = in(reg) v.as_ptr(),
                    s = in(reg) scale.as_ptr(),
                    out = in(reg) out.as_mut_ptr(),
                    entry = in(reg) root_deref,
                    in("r14") comp as *const FakeComp32,
                    out("rax") _, out("xmm0") _, out("xmm1") _, out("xmm6") _, out("xmm7") _,
                );
            }
            out
        };
        assert_eq!(run_root_deref(&comp_valid, [1.0, 2.0, 3.0, 4.0], [2.0; 4]), [2.0, 4.0, 5.25, 8.0]);
        assert_eq!(run_root_deref(&comp_null, [1.0, 2.0, 3.0, 4.0], [2.0; 4]), [2.0, 4.0, 6.0, 8.0]);

        let mut insert_then_ret = Vec::from(CONTACT_Z_INSERT);
        insert_then_ret.push(0xC3);
        let contact_deref = map_and_patch_window(
            CONTACT_Z_DEREF_AT & !0xFFF,
            0x1000,
            CONTACT_Z_DEREF_AT,
            &CONTACT_Z_DEREF,
            CONTACT_Z_INSERT_AT,
            &insert_then_ret,
            None,
            contact_z_deref_stub,
        );
        let run_contact = |comp: *const FakeComp32, v: [f32; 4]| -> [f32; 4] {
            let mut out = [0.0f32; 4];
            // SAFETY: executes patched contact Z deref and returns via `ret`.
            unsafe {
                std::arch::asm!(
                    "vmovups xmm7, [{v}]",
                    "call {entry}",
                    "vmovups [{out}], xmm7",
                    v = in(reg) v.as_ptr(),
                    out = in(reg) out.as_mut_ptr(),
                    entry = in(reg) contact_deref,
                    inout("rax") comp => _,
                    out("xmm0") _, out("xmm7") _,
                );
            }
            out
        };
        assert_eq!(run_contact(&comp_valid, [1.0, 2.0, 3.0, 4.0]), [1.0, 2.0, 3.75, 4.0]);
        assert_eq!(run_contact(&comp_null, [1.0, 2.0, 3.0, 4.0]), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(run_contact(std::ptr::null(), [1.0, 2.0, 3.0, 4.0]), [1.0, 2.0, 3.0, 4.0]);
    }
}
