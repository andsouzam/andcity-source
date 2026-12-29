//! Distance-, occlusion-, and frame-rate-aware entity simulation pacing (`PengVIn` `native_jobs/entity_rates.rs`, GPL-3.0-or-later).
//!
//! Toggleable via `DARNER_FAST_SIM=0` or `DARNER_FAST_SIMULATION=0` (on by default).

mod crowd;
mod distant;
mod drivers;
mod effects;
mod parked;
mod parts;
mod passes;
mod pool;
mod seen;
mod textures;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use darner_loader::{DetourError, call_site};

use super::image;

const SWITCH: &str = "DARNER_FAST_SIM";
const ALT_SWITCH: &str = "DARNER_FAST_SIMULATION";

const HERTZ: [f32; 2] = [30.0, 15.0];
const LEVEL_HERTZ: [f32; 3] = [20.0, 12.0, 7.5];
const REACH: [f32; 4] = [0.0, 16.0, 40.0, 100.0];
const UNSEEN: f32 = 40.0;
const NEAR: f32 = 14.0;

const FIGHT_SEEN: f32 = 100.0;
const FIGHT_UNSEEN: f32 = 50.0;
const SEEN: u8 = 0xfb;
const PED: u8 = 3;
const SECTOR: f32 = 32.0;
const TURN: usize = 0xa94_378c;
const VIEWED: usize = 0xab7_5fb0;
const CAMERA: u32 = 1;
const WIDE: f32 = 50.0;

#[repr(C)]
struct Manager {
    _head: [u8; 0x2c],
    nominal_step: f32,
    _scales: [u8; 0x38],
    slowest: f32,
    _waits: [u8; 0x28],
    rates: [f32; 4],
    _budget: [u8; 0x48],
    growth: f32,
    _shrink: [u8; 0x10],
    distances: [f32; 4],
}

#[repr(C)]
struct List {
    capacity: u32,
    count: u32,
    items: *mut Item,
}

#[repr(C)]
struct Item {
    entity: *const u8,
    cost: f32,
    _reserved: u32,
    score: f32,
    due: u8,
    seen: u8,
    _tail: [u8; 2],
}

const _: () = {
    assert!(std::mem::offset_of!(Manager, nominal_step) == 0x2c);
    assert!(std::mem::offset_of!(Manager, slowest) == 0x68);
    assert!(std::mem::offset_of!(Manager, rates) == 0x94);
    assert!(std::mem::offset_of!(Manager, growth) == 0xec);
    assert!(std::mem::offset_of!(Manager, distances) == 0x100);
    assert!(std::mem::offset_of!(List, items) == 8);
    assert!(std::mem::offset_of!(Item, score) == 0x10);
    assert!(std::mem::offset_of!(Item, seen) == 0x15);
    assert!(size_of::<Item>() == 0x18);
};

type Levels = unsafe extern "win64" fn(*mut Manager, *const List);
type PedData = unsafe extern "win64" fn(u32) -> *const u8;

struct Title {
    base: usize,
    levels: Levels,
    ped_data: PedData,
}

impl Title {
    fn camera(&self) -> *const u8 {
        (self.base + 0xa02_cf00) as *const u8
    }

    unsafe fn view(&self) -> f32 {
        // SAFETY: title camera struct in `.bss`.
        unsafe { read(self.camera(), 0x90) }
    }
}

static TITLE: OnceLock<Title> = OnceLock::new();
static STEP: AtomicU32 = AtomicU32::new(0);
static PERIODS: [AtomicU8; 2] = [const { AtomicU8::new(1) }; 2];
static LEVEL_PERIODS: [AtomicU8; 3] = [const { AtomicU8::new(1) }; 3];

unsafe fn read<T: Copy>(at: *const u8, offset: usize) -> T {
    // SAFETY: caller ensures valid readable entity/component offset.
    unsafe { at.add(offset).cast::<T>().read_unaligned() }
}

fn advance(step: f32) -> f32 {
    let step = step.clamp(0.002, 0.1);
    let held = f32::from_bits(STEP.load(Ordering::Relaxed));
    let smooth = if held > 0.0 { held + (step - held) * 0.05 } else { step };
    STEP.store(smooth.to_bits(), Ordering::Relaxed);
    smooth
}

fn step() -> f32 {
    f32::from_bits(STEP.load(Ordering::Relaxed))
}

fn zoom(view: f32) -> f32 {
    (WIDE / view).max(1.0)
}

unsafe fn scaled(title: &Title, step: f32) -> f32 {
    // SAFETY: retail globals for game/real time steps.
    unsafe {
        let at = |rva: usize| ((title.base + rva) as *const f32).read();
        let (game, real) = (at(0xabb_ef4c), at(0xa94_3774));
        if real > 0.0 { step * (game / real).clamp(0.02, 1.0) } else { step }
    }
}

fn periods(step: f32) -> [u8; 2] {
    steady(&PERIODS, HERTZ, step)
}

fn steady<const N: usize>(held: &[AtomicU8; N], hertz: [f32; N], step: f32) -> [u8; N] {
    std::array::from_fn(|i| {
        let wanted = 1.0 / (step * hertz[i]);
        let kept = held[i].load(Ordering::Relaxed);
        if (wanted - f32::from(kept)).abs() <= 0.65 {
            return kept;
        }
        let period = wanted.round().clamp(1.0, 63.0) as u8;
        held[i].store(period, Ordering::Relaxed);
        period
    })
}

unsafe fn distance_squared(a: *const u8, b: *const u8) -> f32 {
    // SAFETY: valid entity pointers with sector/position fields.
    unsafe {
        let within = [read::<[f32; 3]>(a, 0x70), read::<[f32; 3]>(b, 0x70)];
        let sector = [read::<[i16; 2]>(a, 0x7c), read::<[i16; 2]>(b, 0x7c)];
        let mut apart = 0.0;
        for i in 0..3 {
            let mut along = within[0][i] - within[1][i];
            if i < 2 {
                along += (f32::from(sector[0][i]) - f32::from(sector[1][i])) * SECTOR;
            }
            apart += along * along;
        }
        apart
    }
}

unsafe fn viewed(title: &Title, entity: *const u8, views: u32) -> bool {
    // SAFETY: valid entity pointer & visibility bitmap arrays.
    unsafe {
        let kind = usize::from(read::<u8>(entity, 0x30) & 31);
        let marks = ((title.base + VIEWED + kind * 16) as *const *const u32).read_volatile();
        if marks.is_null() {
            return true;
        }
        let index = read::<u32>(entity, 0x9c) as usize & 0x1_ffff;
        marks.add(index / 8).read_volatile() >> (index % 8 * 4) & views != 0
    }
}

unsafe fn fighting(title: &Title, entity: *const u8) -> Option<bool> {
    // SAFETY: valid ped entity & mind pointers when non-null.
    unsafe {
        if read::<u8>(entity, 0x30) != PED {
            return None;
        }
        let ped = (title.ped_data)(read(entity, 0x9c));
        if ped.is_null() {
            return None;
        }
        let mind: *const u8 = read(ped, 0x1078);
        if mind.is_null() {
            return Some(false);
        }
        let now = ((title.base + 0xa95_5174) as *const u32).read();
        let until: u32 = read(mind, 0x180);
        Some(until.wrapping_sub(now) as i32 > 0 || read::<u32>(mind, 0x1a0).wrapping_add(read(mind, 0x1ac)) != 0)
    }
}

unsafe fn player(title: &Title) -> *const u8 {
    // SAFETY: title player pointer global.
    unsafe { ((title.base + 0xab5_6e38) as *const *const u8).read() }
}

unsafe fn aimed_at(title: &Title, player: *const u8) -> [*const u8; 2] {
    // SAFETY: valid player entity pointer.
    unsafe {
        let ped = (title.ped_data)(read(player, 0x9c));
        let aim: *const u8 = if ped.is_null() { std::ptr::null() } else { read(ped, 0x10b0) };
        if aim.is_null() { [std::ptr::null(); 2] } else { [read(aim, 0x4e0), read(aim, 0xf70)] }
    }
}

unsafe fn keep_close(title: &Title, items: &mut [Item]) {
    // SAFETY: valid items slice & entity pointers.
    unsafe {
        let player = player(title);
        if player.is_null() {
            return;
        }
        let targets = aimed_at(title, player);
        let unseen = (REACH[1] / UNSEEN) * (REACH[1] / UNSEEN);
        let every = REACH[1] * REACH[1];
        let often = REACH[2] * REACH[2] * 0.99;
        for item in items {
            if item.entity.is_null() {
                continue;
            }
            let seen = item.seen & SEEN != 0;
            if !seen {
                item.score *= unseen;
            }
            if item.score < every {
                continue;
            }
            if item.entity == player || targets.contains(&item.entity) {
                item.score = 0.0;
                continue;
            }
            let apart = distance_squared(item.entity, player);
            if seen && apart < NEAR * NEAR {
                item.score = 0.0;
            } else if seen && apart < FIGHT_SEEN * FIGHT_SEEN {
                if fighting(title, item.entity) == Some(true) {
                    item.score = 0.0;
                }
            } else if !seen
                && item.score > often
                && apart < FIGHT_UNSEEN * FIGHT_UNSEEN
                && fighting(title, item.entity) == Some(true)
            {
                item.score = often;
            }
        }
    }
}

unsafe fn items<'a>(list: *const List) -> &'a mut [Item] {
    // SAFETY: `list` points to valid simulation item list.
    unsafe {
        match (*list).count as usize {
            0 => &mut [],
            count => std::slice::from_raw_parts_mut((*list).items, count),
        }
    }
}

unsafe extern "win64" fn levels(manager: *mut Manager, list: *const List) {
    let title = TITLE.get().unwrap();
    // SAFETY: retail `+0x14_12a0` manager/list pointers are valid on entry.
    unsafe {
        let step = advance(((title.base + 0xa94_3774) as *const f32).read());
        keep_close(title, items(list));
        let periods = steady(&LEVEL_PERIODS, LEVEL_HERTZ, step);
        let rates = (*manager).rates;
        let distances = (*manager).distances;
        let growth = (*manager).growth;
        let nominal = (*manager).nominal_step;
        for (i, period) in periods.into_iter().enumerate() {
            (*manager).rates[i + 1] = 1.0 / ((f32::from(period) + 0.5) * nominal);
        }
        (*manager).distances = REACH;
        (*manager).growth = 1.0;
        (title.levels)(manager, list);
        (*manager).rates = rates;
        (*manager).distances = distances;
        (*manager).growth = growth;
    }
}

pub(super) fn same(base: usize, start: usize, end: usize, expected: &str) -> bool {
    let mut code = vec![0u8; end - start];
    if !image::read(base + start, &mut code) {
        return false;
    }
    blake3::hash(&code).to_hex().as_str() == expected
}

pub(super) struct CallSite {
    pub(super) name: &'static str,
    pub(super) at: usize,
    pub(super) expected: [u8; 5],
    pub(super) with: usize,
}

pub(super) fn call(base: usize, name: &'static str, at: usize, target: usize, with: usize) -> CallSite {
    let [a, b, c, d] = (target as i32 - at as i32 - 5).to_le_bytes();
    CallSite { name, at: base + at, expected: [0xe8, a, b, c, d], with }
}

pub(super) fn place(what: &str, calls: &[CallSite]) -> bool {
    for c in calls {
        // SAFETY: `c.at` verified inside retail image before calling `place`; no title thread runs yet.
        if let Err(error) = unsafe { call_site(c.at, &c.expected, c.with) } {
            let _: DetourError = error;
            tracing::warn!(name = c.name, "{what}: call site could not be patched, keeping title's own");
            return false;
        }
    }
    true
}

unsafe fn rate_of(title: &Title, director: *const u8) -> *mut u8 {
    // SAFETY: valid director pointer.
    unsafe {
        let kind = ((title.base + 0xabb_e8d0) as *const u8).read();
        let first = director.add(0x18 + usize::from(kind) * 6);
        for i in 0..6 {
            let slot = first.add(i).read();
            if slot != 0x1e {
                return read(director, 0xa0 + usize::from(slot) * 8);
            }
        }
        std::ptr::null_mut()
    }
}

/// # Safety
/// The retail `1.0.2.1` image is mapped at `base` and no title threads are executing yet.
pub(super) unsafe fn install(hash: &str, base: usize) {
    if hash != image::BUILD || !super::stays_on(SWITCH) || !super::stays_on(ALT_SWITCH) {
        return;
    }
    let known = same(base, 0x500_7760, 0x500_7875, "426c465d876f13ef0887d91b1f7c25ff33ccb1b4cbf487217aae6f3025e46059")
        && same(base, 0x500_7880, 0x500_7aa7, "91e9bc05a7a0227079a806c9378a5479f66f7ed594044ecb27ac77c3edc79947")
        && same(base, 0x14_12a0, 0x14_16b7, "4508f7f6c587e329ae8a1595bd988568cd7efb83abb06690c1e9672ae68469da")
        && same(base, 0x54a_67a0, 0x54a_6db9, "618892912bbcbf85aa1b49469af80ee91d92c6493592b4841e67550a0e9de1cb")
        && same(base, 0x4da_6540, 0x4da_658b, "bc7112e28a700645c1f575a9e0a076650def43900f16fad7897e014ae489f2f2");
    if !known {
        tracing::warn!("entity rates: bytes differ from retail, keeping title's own");
        return;
    }
    // SAFETY: verified retail functions at `0x14_12a0` and `0x4da_6540`.
    let title = unsafe {
        Title {
            base,
            levels: std::mem::transmute::<usize, Levels>(base + 0x14_12a0),
            ped_data: std::mem::transmute::<usize, PedData>(base + 0x4da_6540),
        }
    };
    if TITLE.set(title).is_err() {
        return;
    }
    let root = CallSite {
        name: "entity_rates",
        at: base + 0x500_77b1,
        expected: [0xe8, 0xea, 0x9a, 0x13, 0xfb],
        with: levels as *const () as usize,
    };
    if !place("entity rates", &[root]) {
        return;
    }
    // SAFETY: retail image verified and idle.
    unsafe {
        crowd::install(base);
        drivers::install(base);
        parts::install(base);
        passes::install(base);
        distant::install(base);
        textures::install(base);
        effects::install(base);
        seen::install(base);
        parked::install(base);
    }
    tracing::info!("entity rates: frame-rate-aware simulation pacing placed");
}
