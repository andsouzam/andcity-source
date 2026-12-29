//! What is changed in the engine itself, apart from the functions that reached for the console (those are [`crate::render`]'s, [`crate::system`]'s
//! and the sound's): mistakes of its own that a PC brings out, sizes it has for one screen only, and what the player's settings ask of it.
//!
//! All of it is of one build of the game. Every change compares the bytes it replaces first; one that does not fit stops the start, for then the
//! program is not the one these tables are of.
use std::sync::atomic::AtomicUsize;

use darner_game::hooks::{Function, Hooks};

mod audio_cmd_ring;
pub(crate) mod bones;
pub mod budget;
mod buffer_deadline;
mod bvh_pool;
pub mod car_detail;
mod ccd_pair_lookup;
mod child_guard;
mod csm_tuning;
pub mod crowds;
pub mod cutscene_bars;
mod detail_points;
pub mod finer;
pub mod effects;
mod far_objects;
mod fence_polls;
pub mod first_person;
pub mod full_reflections;
mod hair;
mod image;
mod instance_list;
mod job_share;
pub(crate) mod jobs;
mod leg_ik_bound;
pub mod map_cursor;
mod map_types;
mod mixer;
mod node_lock;
pub(crate) mod object_room;
pub(crate) mod order;
mod patch_pair;
mod dead_ends;
mod entity_rates;
mod near_detail;
mod phase_room;
mod phone_exposure;
mod picture_fixes;
mod pool_empty;
mod prefetch_l2;
mod queue_put;
pub mod rain;
mod rain_range;
mod ranges;
mod ray_scene;
mod record_guard;
mod record_room;
mod reflection_tiles;
mod requests;
pub mod shapes;
mod script_shutdown_gc;
mod secmo_colliders;
mod shared_shader;
mod slot_pools;
mod small;
mod spare_jobs;
pub(crate) mod spin_fixes;
mod tables;
mod task_delete_sync;
mod textures;
pub mod threads;
mod tree_fade;
mod tree_keys;
mod tree_quality;
pub(crate) mod native_jobs;
mod tupdate;
mod uploads;
mod vehicle_pool;
pub mod view_angle;
pub mod water_order;
mod weather;
mod weathers;
pub mod wide_interface;
mod world_clear_sync;

pub use small::leave_out_levels;

/// Optional retail fixes apply by default. Explicit switch values use the same
/// vocabulary and diagnostics as the rest of Native.
fn enabled(name: &str) -> bool {
    std::env::var_os(name).is_none() || darner_core::switch::on(name)
}

/// Whether `name` leaves what it switches on: all but `0`, `off`, `false` and `no` do.
pub(crate) fn stays_on(name: &str) -> bool {
    !std::env::var(name).is_ok_and(|v| ["0", "off", "false", "no"].iter().any(|no| v.trim().eq_ignore_ascii_case(no)))
}

/// Where the engine has its functions and data.
pub fn places() -> Result<&'static Hooks, String> {
    darner_game::hooks::hooks(crate::title::BUILD).ok_or_else(|| "the engine: no table for this build of the game".into())
}

/// What a table must have for this build.
fn known<T>(entry: Option<T>, what: &str) -> Result<T, String> {
    entry.ok_or_else(|| format!("the engine: {what} is not in the table for this build"))
}

/// Puts `ours` before a function of the engine's, which can be called through `original` from then on.
///
/// # Safety
/// `f` is of the program mapped at `base`, of which nothing runs yet, and `ours` has the function's signature.
unsafe fn before(base: usize, f: &Function, ours: usize, original: &AtomicUsize, what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    unsafe { darner_loader::detour(base + f.rva, f.entry, f.rip_relative, ours, original) }.map_err(|e| format!("the engine: {what} at +{:#x}: {e}", f.rva))
}

/// Changes some bytes of the engine's code.
///
/// # Safety
/// `rva` is in the program mapped at `base`, and nobody runs that code now.
unsafe fn change(base: usize, rva: usize, old: &[u8], new: &[u8], what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    unsafe { darner_loader::patch(base + rva, old, new) }.map_err(|e| format!("the engine: {what} at +{rva:#x}: {e}"))
}

/// The same for what only keeps the engine from an error of its own, and on which nothing else of ours rests. Where a mod has changed the place already
/// (some mend the same errors), its change stays, and the game starts.
///
/// # Safety
/// As [`change`].
unsafe fn mend(base: usize, rva: usize, old: &[u8], new: &[u8], what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    match unsafe { darner_loader::patch(base + rva, old, new) } {
        Err(darner_loader::DetourError::OtherCode(_)) => {
            tracing::warn!("the engine: {what}: something, a mod perhaps, has changed the place at +{rva:#x} before us; that stays, ours is left out");
            Ok(())
        }
        done => done.map_err(|e| format!("the engine: {what} at +{rva:#x}: {e}")),
    }
}

/// The calling thread's block of the program's thread-local data (nought: it has none).
pub(crate) fn thread_block() -> usize {
    let array: usize;
    // SAFETY: the thread's own pointer to its array of blocks.
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
    match darner_loader::title_tls_index() {
        // SAFETY: the array has a place for every module with such data.
        Some(slot) if array != 0 => unsafe { ((array + slot as usize * 8) as *const usize).read() },
        _ => 0,
    }
}

/// The stub for [`darner_loader::call_stub`] that goes on into `code`: a jump by the address behind it.
fn jump_to(code: usize) -> [u8; 14] {
    let mut stub = [0xFF, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    stub[6..].copy_from_slice(&code.to_le_bytes());
    stub
}

/// Puts all of them in place.
///
/// # Safety
/// The program of this build ([`crate::title::BUILD`]) is mapped at `base` and nothing of it runs yet; the settings are loaded.
pub unsafe fn install(base: usize) -> Result<(), String> {
    let hooks = places()?;
    // SAFETY: by contract.
    unsafe {
        audio_cmd_ring::start(crate::title::BUILD, base)?;
        buffer_deadline::install(crate::title::BUILD, base)?;
        bvh_pool::install(crate::title::BUILD, base, crate::render::card_memory());
        far_objects::install(crate::title::BUILD, base);
        ray_scene::install(base);
        phone_exposure::install(crate::title::BUILD, base)?;
        ranges::install(base, hooks)?;
        tables::install(base, hooks)?;
        bones::install(base)?;
        textures::install(base)?;
        small::install(base, hooks)?;
        jobs::install(base)?;
        job_share::install(base);
        order::install(base, hooks)?;
        effects::install(base)?;
        first_person::install(base, hooks)?;
        view_angle::install(base)?;
        crowds::install(base, hooks)?;
        car_detail::install(base, hooks)?;
        rain_range::install(base, hooks)?;
        reflection_tiles::install(base, hooks)?;
        full_reflections::install(base);
        weathers::install(base)?;
        requests::install(base)?;
        uploads::install(base)?;
        object_room::install(base)?;
        shared_shader::install(base)?;
    }
    cutscene_bars::install(base);
    // SAFETY: by contract.
    unsafe { finer::install(base) };
    // (Ends of the game players met, kept from happening.)
    record_guard::install(crate::title::BUILD, base);
    record_room::install(crate::title::BUILD, base);
    hair::install(base, 0x0B06_D000);
    // SAFETY: by contract.
    unsafe { child_guard::install(crate::title::BUILD, base) };
    // SAFETY: by contract.
    unsafe { tree_quality::install(crate::title::BUILD, base) }?;
    // SAFETY: by contract.
    unsafe { tree_fade::install(crate::title::BUILD, base) };
    instance_list::install(crate::title::BUILD, base);
    csm_tuning::install(crate::title::BUILD, base);
    // SAFETY: image at `base` matches `crate::title::BUILD` and title code is not running yet.
    unsafe {
        dead_ends::install(crate::title::BUILD, base);
        picture_fixes::install(crate::title::BUILD, base);
        near_detail::install(crate::title::BUILD, base);
    }
    pool_empty::install(crate::title::BUILD, base);
    slot_pools::install(crate::title::BUILD, base);
    vehicle_pool::install(crate::title::BUILD, base);
    queue_put::install(crate::title::BUILD, base);
    phase_room::install(crate::title::BUILD, base);
    node_lock::install(crate::title::BUILD, base);
    detail_points::install(crate::title::BUILD, base);
    spare_jobs::install(crate::title::BUILD, base);
    // SAFETY: verified retail image sites installed before any title threads begin.
    unsafe {
        const RETAIL_IMAGE_SIZE: usize = 0x0B06_D000;
        native_jobs::install(crate::title::BUILD, base);
        tupdate::install(crate::title::BUILD, base);
        spin_fixes::install(crate::title::BUILD, base);
        fence_polls::install(crate::title::BUILD, base);
        script_shutdown_gc::install(crate::title::BUILD, base, RETAIL_IMAGE_SIZE);
        ccd_pair_lookup::install(crate::title::BUILD, base, RETAIL_IMAGE_SIZE);
        secmo_colliders::install(crate::title::BUILD, base, RETAIL_IMAGE_SIZE);
        task_delete_sync::install(crate::title::BUILD, base, RETAIL_IMAGE_SIZE);
        world_clear_sync::install(crate::title::BUILD, base, RETAIL_IMAGE_SIZE);
        leg_ik_bound::install(crate::title::BUILD, base, RETAIL_IMAGE_SIZE);
        mixer::install(crate::title::BUILD, base);
        map_types::install(crate::title::BUILD, base);
        entity_rates::install(crate::title::BUILD, base);
        prefetch_l2::install(crate::title::BUILD, base);
    }
    // (These two only if they are asked for: `DARNER_WEATHER_FIX=1`, `DARNER_RAIN_FIX=1` or the setting.)
    weather::install(base);
    rain::install(base, weather::installed());
    tracing::info!("the engine: every change is in place");
    Ok(())
}
