//! Lock-free, SIMD, and prefetch job-system ports from PengVIn adapted for Windows + retail 1.0.2.1.

macro_rules! probe_total {
    ($($t:tt)*) => {};
}
pub(super) use probe_total;

mod alone;
mod batches;
mod body;
mod chores;
mod coronas;
mod decide;
mod draws;
mod image;
mod instance_indices;
mod light_volumes;
pub(crate) mod prepare;
mod ready_calls;
mod scene;
mod simulation;
mod single;
mod sweeps;
mod texture_table;
mod visibility;
mod visible;
mod waiters;

use std::arch::x86_64::*;

use darner_loader::near;
use darner_loader::replace::{Entry, ReplaceError, patch_group, replace_all};

const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

struct HookSite {
    rva: usize,
    entry: &'static [u8],
}

const INDEX_LOOKUP: HookSite = HookSite {
    rva: 0x4_7DC0,
    entry: &[0x56, 0x83, 0x79, 0x1C, 0x00],
};
const RELEASE_DEPENDENCIES: HookSite = HookSite {
    rva: 0x4E5_3AD0,
    entry: &[
        0x48, 0x0F, 0xBF, 0xC2, 0x48, 0xC7, 0xC2, 0xE0, 0xFD, 0xFF, 0xFF,
    ],
};
const RECYCLE_BUCKETS: HookSite = HookSite {
    rva: 0x55A_E100,
    entry: &[0x56, 0x48, 0x8B, 0x81, 0x10, 0x00, 0x0F, 0x00],
};
const SPHERE_SELECT: HookSite = HookSite {
    rva: 0x54C_03E0,
    entry: &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x48],
};

#[inline(always)]
pub(super) fn ready_identify(_at: usize) {}

#[inline(always)]
pub(super) fn ready_objects(_seen: u32, _more: u32) {}

fn enabled() -> bool {
    crate::engine::stays_on("DARNER_NATIVE_JOBS")
}

/// Installs all Windows-applicable `native_jobs` fast paths for retail `1.0.2.1`
/// before subsequent byte patches (`tupdate`, `entity_rates`, `prefetch_l2`, `render`).
pub(super) fn install(blake3_hex: &str, base: usize) {
    if !blake3_hex.eq_ignore_ascii_case(RETAIL_BUILD) || !enabled() {
        return;
    }
    if let Err(error) = unsafe { install_inner(base) } {
        tracing::error!(%error, "native_jobs: failed to install");
    }
}

unsafe fn install_inner(base: usize) -> Result<(), ReplaceError> {
    let place_one = |name: &'static str, site: HookSite, with: usize| -> Result<(), ReplaceError> {
        let entry = Entry {
            name,
            at: base + site.rva,
            expected: site.entry,
            with,
        };
        match unsafe { replace_all(&[entry], &[]) } {
            Ok(_) => Ok(()),
            Err(error @ ReplaceError::NotPutBack { .. }) => Err(error),
            Err(error) => {
                tracing::warn!(%error, name, "native_jobs: keeping the title's original job");
                Ok(())
            }
        }
    };

    image::mapped(base);
    place_one("index_lookup", INDEX_LOOKUP, lookup as *const () as usize)?;
    unsafe { simulation::install(base) }?;
    body::install(true)?;
    unsafe { batches::install(base) }?;
    unsafe { waiters::install(base) }?;
    unsafe { ready_calls::install(base) }?;
    draws::install()?;
    texture_table::install()?;
    instance_indices::install();
    coronas::install()?;
    light_volumes::install()?;
    prepare::install()?;

    if is_x86_feature_detected!("avx2") {
        alone::install()?;
        chores::install()?;
        unsafe { install_dependency_updates(base) }?;
        if is_x86_feature_detected!("popcnt") {
            unsafe { visibility::install(base) }?;
        }
        scene::install()?;
        sweeps::install()?;
        unsafe { visible::install(base) }?;
        single::install()?;
        decide::install();
        if is_x86_feature_detected!("fma") && is_x86_feature_detected!("popcnt") {
            place_one("sphere_select", SPHERE_SELECT, select as *const () as usize)?;
        }
        place_one(
            "recycle_buckets",
            RECYCLE_BUCKETS,
            recycle as *const () as usize,
        )?;
        place_one(
            "release_dependencies",
            RELEASE_DEPENDENCIES,
            release_dependencies as *const () as usize,
        )?;
    }

    tracing::info!("native_jobs: Group A + B Windows optimization jobs active");
    Ok(())
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Spheres {
    count: i32,
    x: *const f32,
    y: *const f32,
    z: *const f32,
    radius_squared: *const f32,
}

#[repr(align(64))]
struct Lookup([[u8; 8]; 256]);

static PACK: Lookup = {
    let mut rows = [[0; 8]; 256];
    let mut mask = 0usize;
    while mask < 256 {
        let mut bits = mask;
        let mut row = [mask.trailing_ones() as u8; 8];
        let mut i = 0;
        while bits != 0 {
            row[i] = bits.trailing_zeros() as u8;
            bits &= bits - 1;
            i += 1;
        }
        rows[mask] = row;
        mask += 1;
    }
    Lookup(rows)
};

#[target_feature(enable = "avx2,fma,popcnt")]
unsafe extern "win64" fn select(
    indices: *mut u32,
    distances: *mut f32,
    written: u32,
    spheres: *const Spheres,
    first: u32,
    end: u32,
    center: *const f32,
) -> u32 {
    match end.checked_sub(first) {
        None | Some(0) => written,
        Some(1) => unsafe { compact::<1>(indices, distances, written, spheres, first, end, center) },
        Some(2) => unsafe {
            select_batches::<2>(indices, distances, written, spheres, first, end, center)
        },
        _ => unsafe { select_batches::<0>(indices, distances, written, spheres, first, end, center) },
    }
}

#[inline(never)]
#[target_feature(enable = "avx2,fma,popcnt")]
unsafe extern "win64" fn select_batches<const N: u32>(
    indices: *mut u32,
    distances: *mut f32,
    written: u32,
    spheres: *const Spheres,
    first: u32,
    end: u32,
    center: *const f32,
) -> u32 {
    unsafe { compact::<N>(indices, distances, written, spheres, first, end, center) }
}

#[target_feature(enable = "avx2,fma,popcnt")]
unsafe fn compact<const N: u32>(
    indices: *mut u32,
    distances: *mut f32,
    mut written: u32,
    spheres: *const Spheres,
    first: u32,
    end: u32,
    center: *const f32,
) -> u32 {
    unsafe {
        let spheres = *spheres;
        let count = _mm256_set1_epi32(spheres.count);
        let x = _mm256_set1_ps(*center);
        let y = _mm256_set1_ps(*center.add(1));
        let z = _mm256_set1_ps(*center.add(2));
        let lanes = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
        let mut ids = _mm256_or_si256(_mm256_set1_epi32((first << 3) as i32), lanes);
        let blocks = if N == 0 { end - first } else { N };
        for i in 0..blocks {
            let block = first + i;
            let start = block as usize * 8;
            let dx = _mm256_sub_ps(_mm256_loadu_ps(spheres.x.add(start)), x);
            let dy = _mm256_sub_ps(_mm256_loadu_ps(spheres.y.add(start)), y);
            let dz = _mm256_sub_ps(_mm256_loadu_ps(spheres.z.add(start)), z);
            let xy = _mm256_fmadd_ps(dy, dy, _mm256_mul_ps(dx, dx));
            let d2 = _mm256_fmadd_ps(dz, dz, xy);
            let radius = _mm256_loadu_ps(spheres.radius_squared.add(start));
            let inside = _mm256_cmp_ps::<_CMP_LE_OS>(d2, radius);
            let valid = _mm256_and_ps(inside, _mm256_castsi256_ps(_mm256_cmpgt_epi32(count, ids)));
            let mask = _mm256_movemask_ps(valid) as u8;
            if mask != 0 {
                let order = _mm256_cvtepu8_epi32(_mm_loadl_epi64(
                    PACK.0[usize::from(mask)].as_ptr().cast(),
                ));
                let positions = _mm256_and_si256(ids, _mm256_castps_si256(valid));
                let values = _mm256_and_ps(d2, valid);
                _mm256_storeu_si256(
                    indices.add(written as usize).cast(),
                    _mm256_permutevar8x32_epi32(positions, order),
                );
                _mm256_storeu_ps(
                    distances.add(written as usize),
                    _mm256_permutevar8x32_ps(values, order),
                );
                written = written.wrapping_add(mask.count_ones());
            }
            ids = _mm256_add_epi32(ids, _mm256_set1_epi32(8));
        }
    }
    written
}

#[repr(C)]
struct Buckets {
    slots: *mut *mut Node,
    capacity: u32,
    _reserved: u32,
    count: u32,
    _storage: [u8; 20],
    free: *mut Node,
}

#[repr(C)]
struct Node {
    free_next: *mut Node,
    _payload: [u8; 24],
    next: *mut Node,
}

const _: () = {
    assert!(std::mem::offset_of!(Buckets, count) == 0x10);
    assert!(std::mem::offset_of!(Buckets, free) == 0x28);
    assert!(std::mem::offset_of!(Node, next) == 0x20);
};

#[target_feature(enable = "avx2")]
unsafe extern "win64" fn recycle(owner: *mut u8) -> *mut Buckets {
    unsafe {
        let table = owner.add(0xf0010).cast::<*mut Buckets>().read();
        let capacity = (*table).capacity as usize;
        let mut left = (*table).count;
        if left != 0 && capacity != 0 {
            let slots = (*table).slots;
            let mut head = (*table).free;
            let mut i = 0;
            while left != 0 && capacity - i >= 16 {
                let mut used = 0;
                for j in (0..16).step_by(4) {
                    let row = _mm256_loadu_si256(slots.add(i + j).cast());
                    let empty = _mm256_cmpeq_epi64(row, _mm256_setzero_si256());
                    used |= (!(_mm256_movemask_pd(_mm256_castsi256_pd(empty)) as u32) & 15) << j;
                }
                while used != 0 && left != 0 {
                    let at = i + used.trailing_zeros() as usize;
                    used &= used - 1;
                    release_chain(slots.add(at), &mut head, &mut left);
                }
                i += 16;
            }
            while left != 0 && i < capacity {
                if !slots.add(i).read().is_null() {
                    release_chain(slots.add(i), &mut head, &mut left);
                }
                i += 1;
            }
            (*table).free = head;
        }
        (*table).count = 0;
        owner.add(0xf001c).cast::<u32>().write(0x3000);
        table
    }
}

#[inline(always)]
unsafe fn release_chain(slot: *mut *mut Node, head: &mut *mut Node, left: &mut u32) {
    unsafe {
        let mut node = slot.read();
        while !node.is_null() {
            let next = (*node).next;
            (*node).free_next = *head;
            *head = node;
            *left = left.wrapping_sub(1);
            node = next;
        }
        slot.write(std::ptr::null_mut());
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Pair {
    key: u32,
    value: u32,
}

#[repr(C)]
struct Indices {
    _header: [u8; 24],
    capacity: u32,
    entries: u32,
    slots: *const Pair,
    single: *const u8,
    _rest: [u8; 60],
    count: u16,
}

const _: () = {
    assert!(std::mem::offset_of!(Indices, slots) == 0x20);
    assert!(std::mem::offset_of!(Indices, single) == 0x28);
    assert!(std::mem::offset_of!(Indices, count) == 0x6c);
};

unsafe extern "win64" fn lookup(map: *const Indices, key: u32, result: *mut u32) -> bool {
    unsafe {
        if (*map).entries == 0 {
            let count = (*map).count as u32;
            if key < count {
                result.write_unaligned(key);
                return true;
            }
            if count == 1 && (*map).single.add(0x1c).cast::<u32>().read() == key {
                result.write_unaligned(0);
                return true;
            }
            return false;
        }
        let capacity = (*map).capacity;
        if key == u32::MAX || capacity == 0 {
            return false;
        }
        let mask = capacity - 1;
        let mut index = key & mask;
        let slots = (*map).slots;
        loop {
            let pair = slots.add(index as usize);
            let found = (*pair).key;
            if found == key {
                result.write_unaligned((*pair).value);
                return true;
            }
            if found == u32::MAX {
                return false;
            }
            index = (index + 1) & mask;
        }
    }
}

#[target_feature(enable = "avx2")]
unsafe extern "win64" fn release_dependencies(graph: *mut u8, job: i16) {
    unsafe { update_dependencies::<false>(graph, job as u32) };
}

#[target_feature(enable = "avx2")]
unsafe extern "win64" fn add_dependencies(graph: *mut u8, job: u32) {
    unsafe { update_dependencies::<true>(graph, job) };
}

const STRIDE: usize = 0x220;

#[target_feature(enable = "avx2")]
unsafe fn update_dependencies<const ADD: bool>(graph: *mut u8, job: u32) {
    unsafe {
        let rows = graph.add(0x1aa0).cast::<*const u8>().read();
        let row = rows.add(job as usize * STRIDE);
        let counts = graph.add(0x310);
        let update = |offset: usize, half: bool| {
            let load = |p: *const u8| {
                if half {
                    _mm256_zextsi128_si256(_mm_loadu_si128(p.cast()))
                } else {
                    _mm256_loadu_si256(p.cast())
                }
            };
            let store = |p: *mut u8, value| {
                if half {
                    _mm_storeu_si128(p.cast(), _mm256_castsi256_si128(value));
                } else {
                    _mm256_storeu_si256(p.cast(), value);
                }
            };
            let mut carry = load(row.add(offset));
            let mut pending = _mm256_setzero_si256();
            if _mm256_testz_si256(carry, carry) != 0 {
                for bit in 0..7 {
                    pending = _mm256_or_si256(pending, load(counts.add(bit * STRIDE + offset)));
                }
                store(counts.add(7 * STRIDE + offset), pending);
                return;
            }
            for bit in 0..7 {
                let plane = counts.add(bit * STRIDE + offset);
                let old = load(plane);
                let next = _mm256_xor_si256(old, carry);
                carry = if ADD {
                    _mm256_and_si256(old, carry)
                } else {
                    _mm256_andnot_si256(old, carry)
                };
                pending = _mm256_or_si256(pending, next);
                store(plane, next);
            }
            store(counts.add(7 * STRIDE + offset), pending);
        };
        let head = counts.addr() & 16;
        if head != 0 {
            update(0, true);
        }
        for offset in (head..STRIDE - head).step_by(32) {
            update(offset, false);
        }
        if head != 0 {
            update(STRIDE - 16, true);
        }
        if !ADD {
            graph.add(0x1850).write(1);
        }
    }
}

#[target_feature(enable = "avx2")]
unsafe extern "win64" fn merge_pending(out: *mut u8, pending: *const u8) {
    unsafe {
        for offset in (0..STRIDE).step_by(32) {
            let active = _mm256_loadu_si256(pending.add(offset).cast());
            let blocked = _mm256_loadu_si256(out.add(STRIDE + offset).cast());
            _mm256_storeu_si256(out.add(offset).cast(), _mm256_or_si256(active, blocked));
        }
    }
}

unsafe fn install_dependency_updates(base: usize) -> Result<(), ReplaceError> {
    let increment = base + 0x4e5_4025;
    let combine = base + 0x4e5_421e;
    let matches = |at: usize, len: usize, digest: &str| {
        let original = unsafe { std::slice::from_raw_parts(at as *const u8, len) };
        blake3::hash(original).to_hex().as_str() == digest
    };
    if !matches(
        increment,
        0x110,
        "3a4b78fb2563100f6be6e4e2d8270e01d4f676c85fb86f05776803399c2a5c70",
    ) || !matches(
        combine,
        0x3aa,
        "d1adfa199fa78e72c655613be52b0135679f6a102fbbd861927ec96e4b34f38c",
    ) {
        tracing::warn!("job dependencies: keeping the title's loops, instructions differ");
        return Ok(());
    }
    let mut add = vec![
        0x50, 0x51, 0x52, 0x41, 0x50, 0x41, 0x51, 0x48, 0x83, 0xec, 0x28, 0x89, 0xc2, 0x48, 0xb8,
    ];
    add.extend((add_dependencies as *const () as usize).to_le_bytes());
    add.extend([
        0xff, 0xd0, 0x48, 0x83, 0xc4, 0x28, 0x41, 0x59, 0x41, 0x58, 0x5a, 0x59, 0x58,
    ]);
    let Some(add_jmp) = near::jump(increment + add.len(), increment + 0x110) else {
        return Ok(());
    };
    add.extend(add_jmp);

    let mut merge = vec![0x48, 0xb8];
    merge.extend((merge_pending as *const () as usize).to_le_bytes());
    merge.extend([
        0xff, 0xd0, 0x4c, 0x89, 0xf1, 0x4c, 0x89, 0xe2, 0x49, 0x89, 0xd8, 0x45, 0x89, 0xe9, 0x48,
        0x89, 0xf8,
    ]);
    let Some(merge_jmp) = near::jump(combine + merge.len(), combine + 0x3aa) else {
        return Ok(());
    };
    merge.extend(merge_jmp);

    let loops = [(increment, add.as_slice()), (combine, merge.as_slice())];
    match unsafe { patch_group("job dependencies", loops) } {
        Ok(()) => Ok(()),
        Err(error @ ReplaceError::NotPutBack { .. }) => Err(error),
        Err(error) => {
            tracing::warn!(%error, "job dependencies: keeping the title's loops");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_lookup_maps_active_lanes_to_contiguous_indices() {
        assert_eq!(PACK.0[0b0000_0000], [0; 8]);
        assert_eq!(PACK.0[0b0000_0001][0], 0);
        assert_eq!(&PACK.0[0b1010_0101][..4], &[0, 2, 5, 7]);
        assert_eq!(PACK.0[0b1111_1111], [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn update_dependencies_add_and_release_invert_bit_planes() {
        if !is_x86_feature_detected!("avx2") {
            return;
        }
        // Graph layout: 0x310..0x310+8*STRIDE (counts+pending), 0x1850 (flag), 0x1aa0 (rows ptr).
        #[repr(align(32))]
        struct Aligned([u8; 0x2000]);
        let mut graph = Aligned([0u8; 0x2000]);
        let mut row = Aligned([0u8; 0x2000]);
        // Set dependency bit 0 and bit 9 in job 0's row.
        row.0[0] = 0b0000_0001;
        row.0[1] = 0b0000_0010;
        unsafe {
            graph
                .0
                .as_mut_ptr()
                .add(0x1aa0)
                .cast::<*const u8>()
                .write(row.0.as_ptr());
            let g = graph.0.as_mut_ptr();
            // Add twice -> bit 1 (value 2) in counts, pending set in plane 7.
            add_dependencies(g, 0);
            add_dependencies(g, 0);
            assert_eq!(g.add(0x310).read(), 0);
            assert_eq!(g.add(0x310 + STRIDE).read(), 0b0000_0001);
            assert_eq!(g.add(0x310 + 7 * STRIDE).read(), 0b0000_0001);
            assert_eq!(g.add(0x310 + 7 * STRIDE + 1).read(), 0b0000_0010);

            // Release twice -> back to zero across all planes and pending cleared.
            release_dependencies(g, 0);
            release_dependencies(g, 0);
            for plane in 0..8 {
                assert_eq!(g.add(0x310 + plane * STRIDE).read(), 0);
                assert_eq!(g.add(0x310 + plane * STRIDE + 1).read(), 0);
            }
            assert_eq!(g.add(0x1850).read(), 1);
        }
    }

    #[test]
    fn install_bails_cleanly_on_non_retail_or_zero_buffer() {
        install("0000", 0);
    }
}
