//! Adaptive frame generation (`frame_generation = auto`), ported from VODKA's `fgpace.rs`.
//!
//! A fixed multiplier under a VSync'd swap chain throttles the title's own
//! frames: at 60 Hz, 3x shows one real frame every three refreshes (20 real
//! FPS) even where the title could make 30 or more. NVIDIA's `eAuto` /
//! `eDynamic` modes would choose for us, but Streamline turns VSync off with
//! them and the dynamic one is Blackwell-only, so the renderer chooses itself.
//!
//! The controller keeps DLSS-G on and only changes its generated count
//! (1 = 2x, 2 = 3x, 3 = 4x) through `slDLSSGSetOptions`, which needs no
//! off -> on cycle. It prefers real frames: the lowest multiplier whose
//! budget (`multiplier x refresh interval`) the title's frames still meet.
//!
//! Under Streamline's DLSS-G proxy swap chain, `IDXGISwapChain::Present`
//! blocks for both GPU completion (including DLSS/RR/FG kernels) and VSync,
//! so subtracting `Present` from `dt` yields CPU preparation time rather than
//! GPU time. To prevent GPU-bound 3x -> 2x -> 3x oscillation:
//! - Every level switch drains [`DRAIN_FRAMES`] queued presents and warms up
//!   for [`WARMUP`] frames before evaluating step-up/step-down thresholds.
//! - Stepping up requires [`UP_FRAMES`] sustained over-budget frames after
//!   [`UP_HOLD_US`], so brief streaming hitches keep 2x locked at 30 FPS.
//! - Stepping up records the CPU and draw-call load where the lower tier fell
//!   short; while Streamline paces inside `Present`, stepping back down
//!   requires either true pre-render throttle slack (Reflex/frame-cap sleep)
//!   or a meaningful drop in draw/CPU load (or a long backoff probe that
//!   locks after [`MAX_BOUNCES`] failed probes until scene load drops).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::IDXGISwapChain3;

static ON: AtomicBool = AtomicBool::new(false);
static REFLEX_US: AtomicU64 = AtomicU64::new(0);
static WAIT_US: AtomicU64 = AtomicU64::new(0);
static PRESENT_US: AtomicU64 = AtomicU64::new(0);
static LAST_DRAWN: AtomicU64 = AtomicU64::new(0);
/// Generated frames per real frame the controller chose (1..=3).
static EACH: AtomicU32 = AtomicU32::new(1);
/// The display refresh rate the controller targets, Hz (0: not known yet).
static TARGET_HZ: AtomicU32 = AtomicU32::new(0);
/// The next sample does not continue the last one (a frame without
/// generation, a resize, focus loss).
static BROKEN: AtomicBool = AtomicBool::new(true);

/// `frame_generation = auto` was asked for (or not).
pub(crate) fn set(on: bool) {
    if ON.swap(on, Relaxed) != on {
        EACH.store(1, Relaxed);
        interrupt();
        *pacer() = Pacer::new();
        if on {
            tracing::info!("frame generation: adaptive mode on (2x preferred, 3x/4x only when sustained load requires)");
        } else {
            tracing::debug!("frame generation: adaptive mode off");
        }
    }
}

pub(crate) fn on() -> bool {
    ON.load(Relaxed)
}

/// The generated count the controller wants now, within `most`.
pub(crate) fn each(most: u32) -> u32 {
    EACH.load(Relaxed).clamp(1, most.max(1))
}

#[allow(dead_code)]
pub(crate) fn target_hz() -> u32 {
    TARGET_HZ.load(Relaxed)
}

/// Reflex's sleep before a game tick took `us`.
pub(crate) fn note_reflex_sleep(us: u64) {
    if on() {
        REFLEX_US.fetch_add(us, Relaxed);
    }
}

/// A blocking frame-event wait took `us`.
pub(crate) fn note_frame_wait(us: u64) {
    if on() {
        WAIT_US.fetch_add(us, Relaxed);
    }
}

/// The swap chain's `Present` call took `us`.
pub(crate) fn note_present(us: u64) {
    if on() {
        PRESENT_US.fetch_add(us, Relaxed);
    }
}

/// The frames since the last sample were not generated to.
pub(crate) fn interrupt() {
    BROKEN.store(true, Relaxed);
}

fn pacer() -> std::sync::MutexGuard<'static, Pacer> {
    static PACER: Mutex<Pacer> = Mutex::new(Pacer::new());
    PACER.lock().unwrap_or_else(|e| e.into_inner())
}

/// One of the title's frames was handed to DLSS-G at `most` generated
/// frames at most: the count for the frames after it.
pub(crate) fn frame(swap_chain: &IDXGISwapChain3, most: u32) -> u32 {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let now = Instant::now();
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(now);
    let reflex = REFLEX_US.swap(0, Relaxed);
    let wait = WAIT_US.swap(0, Relaxed);
    let present = PRESENT_US.swap(0, Relaxed);
    let drawn_now = super::frames::drawn();
    let draws = drawn_now.saturating_sub(LAST_DRAWN.swap(drawn_now, Relaxed));
    let hz = refresh_hz(swap_chain);
    let mut p = pacer();
    let Some(last) = last.filter(|_| !BROKEN.swap(false, Relaxed)) else {
        p.pause();
        return EACH.load(Relaxed).clamp(1, most.max(1));
    };
    let dt_us = now.duration_since(last).as_micros() as u64;
    if dt_us > 250_000 {
        // A load, a hitch or a pause: not a frame of play.
        p.pause();
        return EACH.load(Relaxed).clamp(1, most.max(1));
    }
    let pre_throttle_us = reflex.max(wait);
    let present_wait_us = present.saturating_sub(1_500);
    let sample = Sample {
        dt_us,
        pre_throttle_us,
        present_wait_us,
        draws,
        vblank_us: 1_000_000 / u64::from(hz.max(1)),
        most,
    };
    let before = p.each;
    let prev_dt = p.ema_dt;
    let after = p.step(sample);
    EACH.store(after, Relaxed);
    if after != before {
        tracing::info!(
            from = before + 1,
            to = after + 1,
            target_hz = hz,
            real_frame_ms = format_args!("{:.1}", prev_dt / 1000.0),
            cpu_ms = format_args!("{:.1}", p.ema_cpu / 1000.0),
            draws = p.ema_draws.round() as u64,
            bounces = p.bounces,
            down_cooldown_ms = p.cooldown_us / 1000,
            "frame generation: adaptive step {}x -> {}x",
            before + 1,
            after + 1
        );
    }
    after
}

/// The refresh rate of the display the swap chain's window is on
/// (`DARNER_FG_TARGET_FPS` or `LARP_FG_TARGET_FPS` overrides it), looked up
/// every two seconds.
fn refresh_hz(swap_chain: &IDXGISwapChain3) -> u32 {
    static OVERRIDE: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    if let Some(hz) = *OVERRIDE.get_or_init(|| {
        std::env::var("DARNER_FG_TARGET_FPS")
            .or_else(|_| std::env::var("LARP_FG_TARGET_FPS"))
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|hz| (24..=500).contains(hz))
    }) {
        TARGET_HZ.store(hz, Relaxed);
        return hz;
    }
    static LOOKED: Mutex<Option<Instant>> = Mutex::new(None);
    let mut looked = LOOKED.lock().unwrap_or_else(|e| e.into_inner());
    let known = TARGET_HZ.load(Relaxed);
    if known != 0 && looked.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
        return known;
    }
    *looked = Some(Instant::now());
    // SAFETY: plain queries of our swap chain's window and its monitor.
    let hz = unsafe { monitor_hz(swap_chain) }.filter(|hz| (24..=500).contains(hz)).unwrap_or(60);
    if hz != known {
        tracing::info!(hz, "frame generation: adaptive mode targets the display's refresh rate");
    }
    TARGET_HZ.store(hz, Relaxed);
    hz
}

unsafe fn monitor_hz(swap_chain: &IDXGISwapChain3) -> Option<u32> {
    use windows::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MONITORINFOEXW, MonitorFromWindow,
    };
    // SAFETY: the caller's; every structure sized as its API asks.
    unsafe {
        let hwnd = swap_chain.GetHwnd().ok()?;
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()).as_bool() {
            return None;
        }
        let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        if !EnumDisplaySettingsW(windows::core::PCWSTR(info.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool() {
            return None;
        }
        (mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency)
    }
}

/// One of the title's frames, as the controller sees it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sample {
    /// Wall time since the title's last present.
    pub dt_us: u64,
    /// Pre-render throttle sleep (Reflex sleep or frame-cap wait) — guaranteed
    /// not to contain GPU execution time.
    pub pre_throttle_us: u64,
    /// Blocking time spent inside `Present` beyond 1.5 ms. Under Streamline's
    /// DLSS-G proxy swap chain this includes both remaining GPU work and VSync.
    pub present_wait_us: u64,
    /// Draw/dispatch calls submitted in this frame (0 when unknown).
    pub draws: u64,
    /// The display's refresh interval.
    pub vblank_us: u64,
    /// The most frames the generator can make to one of the title's.
    pub most: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    None,
    Up,
    Down,
}

/// Queued presents after `slDLSSGSetOptions` that may still carry the
/// previous multiplier's VSync cadence.
const DRAIN_FRAMES: u32 = 4;
const WARMUP: u32 = 12;
const UP_FRAMES: u32 = 18;
const DOWN_FRAMES: u32 = 36;
const UP_HOLD_US: u64 = 1_500_000;
const DOWN_COOLDOWN_US: u64 = 4_000_000;
const PROBE_COOLDOWN_US: u64 = 15_000_000;
const DOWN_COOLDOWN_MAX_US: u64 = 60_000_000;
const BOUNCE_US: u64 = 6_000_000;
const STABLE_US: u64 = 8_000_000;
const CLAMP_US: u64 = 120_000;
const MAX_BOUNCES: u32 = 2;

/// The adaptive controller's state; pure, so it can be tested.
#[derive(Debug, Clone)]
pub(crate) struct Pacer {
    /// Generated frames to each of the title's: 1 (2x) to 3 (4x).
    pub each: u32,
    pub ema_dt: f64,
    /// Frame time minus pre-render throttle (`pre_throttle_us`).
    pub ema_work: f64,
    /// CPU time outside both `pre_throttle_us` and `present_wait_us`.
    pub ema_cpu: f64,
    pub ema_draws: f64,
    samples: u32,
    up_run: u32,
    down_run: u32,
    since_switch_us: u64,
    last_dir: Dir,
    pub cooldown_us: u64,
    pub bounces: u32,
    /// Scene load (`(ema_cpu, ema_draws)`) recorded when `each` (index `1` for
    /// 2x, `2` for 3x) could not hold target refresh and had to step up.
    failed_cpu: [f64; 4],
    failed_draws: [f64; 4],
}

impl Pacer {
    pub(crate) const fn new() -> Self {
        Self {
            each: 1,
            ema_dt: 0.0,
            ema_work: 0.0,
            ema_cpu: 0.0,
            ema_draws: 0.0,
            samples: 0,
            up_run: 0,
            down_run: 0,
            since_switch_us: 0,
            last_dir: Dir::None,
            cooldown_us: DOWN_COOLDOWN_US,
            bounces: 0,
            failed_cpu: [0.0; 4],
            failed_draws: [0.0; 4],
        }
    }

    /// The frames after a break: averages start again, the level stays.
    pub(crate) fn pause(&mut self) {
        self.samples = 0;
        self.up_run = 0;
        self.down_run = 0;
    }

    fn switch(&mut self, each: u32, dir: Dir, vblank: f64) {
        if dir == Dir::Up {
            let prev = (self.each as usize).min(3);
            self.failed_cpu[prev] = self.ema_cpu;
            self.failed_draws[prev] = self.ema_draws;
            if self.last_dir == Dir::Down && self.since_switch_us < BOUNCE_US {
                self.bounces = self.bounces.saturating_add(1);
                let base = self.cooldown_us.max(PROBE_COOLDOWN_US);
                self.cooldown_us = (base.saturating_mul(2)).min(DOWN_COOLDOWN_MAX_US);
            }
        }
        self.each = each;
        self.last_dir = dir;
        self.since_switch_us = 0;
        self.samples = 0;
        self.up_run = 0;
        self.down_run = 0;
        self.ema_dt = f64::from(each + 1) * vblank;
    }

    pub(crate) fn step(&mut self, s: Sample) -> u32 {
        let most = s.most.clamp(1, 3);
        self.each = self.each.clamp(1, most);
        let vblank = s.vblank_us.max(1) as f64;
        let dt = s.dt_us.min(CLAMP_US) as f64;
        let work = s.dt_us.saturating_sub(s.pre_throttle_us).min(CLAMP_US) as f64;
        let total_wait = s.pre_throttle_us.max(s.present_wait_us);
        let cpu = s.dt_us.saturating_sub(total_wait).min(CLAMP_US) as f64;
        let draws = s.draws as f64;

        self.since_switch_us = self.since_switch_us.saturating_add(s.dt_us);
        let idx = self.samples;
        self.samples = self.samples.saturating_add(1);

        // Drain queued presents from before `slDLSSGSetOptions` took effect so
        // leftover 50 ms 3x intervals never poison 2x's EMA and cause a 400 ms snap-back.
        if idx < DRAIN_FRAMES {
            if idx == 0 {
                self.ema_cpu = cpu;
                self.ema_draws = draws;
            } else {
                self.ema_cpu += 0.20 * (cpu - self.ema_cpu);
                self.ema_draws += 0.20 * (draws - self.ema_draws);
            }
            return self.each;
        }
        if idx == DRAIN_FRAMES {
            self.ema_dt = dt;
            self.ema_work = work;
            self.ema_cpu = cpu;
            self.ema_draws = draws;
        } else {
            self.ema_dt += 0.18 * (dt - self.ema_dt);
            self.ema_work += 0.15 * (work - self.ema_work);
            self.ema_cpu += 0.15 * (cpu - self.ema_cpu);
            self.ema_draws += 0.15 * (draws - self.ema_draws);
        }

        if self.last_dir == Dir::Down && self.since_switch_us >= STABLE_US {
            self.cooldown_us = DOWN_COOLDOWN_US;
            self.bounces = 0;
            let cur = (self.each as usize).min(3);
            self.failed_cpu[cur] = 0.0;
            self.failed_draws[cur] = 0.0;
        }
        if self.samples < WARMUP {
            return self.each;
        }

        let budget = |m: u32| f64::from(m) * vblank;
        let m = self.each + 1;
        let over = 1.10;
        if self.each < most && self.ema_dt > budget(m) * over {
            self.up_run += 1;
        } else {
            self.up_run = 0;
        }
        if self.up_run >= UP_FRAMES && self.since_switch_us >= UP_HOLD_US {
            self.switch(self.each + 1, Dir::Up, vblank);
            return self.each;
        }

        if self.each > 1 {
            let lower = (self.each - 1) as usize;
            let lower_budget = budget(m - 1);
            // Path 1: Pre-render Reflex / frame-cap sleep directly proves unthrottled room.
            let proven_room = s.pre_throttle_us > 0 && self.ema_work <= lower_budget * 0.88;
            // Path 2: Streamline paces inside `Present`, so only CPU/draw load is visible.
            let f_draws = self.failed_draws[lower];
            let f_cpu = self.failed_cpu[lower];
            let scene_lightened = (f_draws > 0.0 && self.ema_draws <= f_draws * 0.72)
                || (f_cpu > 0.0 && self.ema_cpu <= f_cpu * 0.70);
            let never_failed = f_draws == 0.0 && f_cpu == 0.0;
            let can_probe = self.bounces < MAX_BOUNCES && self.since_switch_us >= self.cooldown_us.max(PROBE_COOLDOWN_US);
            let proxy_room = s.pre_throttle_us == 0
                && self.ema_cpu <= lower_budget * 0.72
                && (scene_lightened || never_failed || can_probe);

            let required_cooldown = if proven_room || scene_lightened || never_failed {
                DOWN_COOLDOWN_US
            } else {
                self.cooldown_us.max(PROBE_COOLDOWN_US)
            };

            if proven_room || proxy_room {
                self.down_run += 1;
            } else {
                self.down_run = 0;
            }
            if self.down_run >= DOWN_FRAMES && self.since_switch_us >= required_cooldown {
                if scene_lightened {
                    self.bounces = 0;
                }
                self.switch(self.each - 1, Dir::Down, vblank);
            }
        }
        self.each
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VBLANK_60: u64 = 16_667;

    fn run(p: &mut Pacer, frames: usize, dt_us: u64, pre_throttle_us: u64, most: u32) -> u32 {
        for _ in 0..frames {
            p.step(Sample {
                dt_us,
                pre_throttle_us,
                present_wait_us: 0,
                draws: 7_000,
                vblank_us: VBLANK_60,
                most,
            });
        }
        p.each
    }

    fn run_proxy(p: &mut Pacer, frames: usize, dt_us: u64, present_wait_us: u64, draws: u64, most: u32) -> u32 {
        for _ in 0..frames {
            p.step(Sample {
                dt_us,
                pre_throttle_us: 0,
                present_wait_us,
                draws,
                vblank_us: VBLANK_60,
                most,
            });
        }
        p.each
    }

    /// Frames until the level is `each` (at most 2000).
    fn until(p: &mut Pacer, each: u32, dt_us: u64, pre_throttle_us: u64) -> usize {
        let mut frames = 0;
        while p.each != each && frames < 2000 {
            p.step(Sample {
                dt_us,
                pre_throttle_us,
                present_wait_us: 0,
                draws: 7_000,
                vblank_us: VBLANK_60,
                most: 3,
            });
            frames += 1;
        }
        assert_eq!(p.each, each);
        frames
    }

    #[test]
    fn steady_thirty_real_frames_and_brief_hitches_stay_at_2x() {
        let mut p = Pacer::new();
        assert_eq!(run(&mut p, 300, 33_333, 4_000, 3), 1);
        // Three streaming hitch frames at 55 ms must NOT yank 2x up to 3x.
        assert_eq!(run(&mut p, 3, 55_000, 0, 3), 1);
        assert_eq!(run(&mut p, 120, 33_333, 4_000, 3), 1);
    }

    #[test]
    fn leftover_50ms_queue_drain_after_step_down_does_not_snap_back_to_3x() {
        let mut p = Pacer { each: 2, ..Pacer::new() };
        until(&mut p, 1, 50_000, 24_000);
        // Streamline drains 3 leftover 50 ms presents, then settles at 33.8 ms (~29.6 FPS).
        assert_eq!(run_proxy(&mut p, 3, 50_000, 35_000, 7_000, 3), 1);
        assert_eq!(run_proxy(&mut p, 240, 33_800, 20_000, 7_000, 3), 1);
    }

    #[test]
    fn sustained_real_frames_under_27_fps_step_up_to_3x_and_not_further() {
        let mut p = Pacer::new();
        assert_eq!(run(&mut p, 90, 39_000, 0, 3), 2);
        // At 3x VSync locks the title at 50 ms with ~12 ms left in Reflex's sleep.
        assert_eq!(run(&mut p, 300, 50_000, 12_000, 3), 2);
    }

    #[test]
    fn a_vsync_locked_3x_with_proven_reflex_room_steps_back_down_to_2x() {
        let mut p = Pacer { each: 2, ..Pacer::new() };
        // 50 ms per real frame, 24 ms of it spent asleep in Reflex: 26 ms of work.
        assert!(until(&mut p, 1, 50_000, 24_000) < 120);
        assert_eq!(run(&mut p, 300, 33_333, 6_000, 3), 1);
    }

    #[test]
    fn streamline_proxy_gpu_bound_scene_stops_oscillating_and_recovers_when_scene_lightens() {
        let mut p = Pacer::new();
        // Heavy GPU-bound scene at 7,500 draws: CPU takes 14 ms, GPU takes 39 ms -> misses 2x (50 ms VSync).
        assert_eq!(run_proxy(&mut p, 90, 42_000, 28_000, 7_500, 3), 2);
        // At 3x: dt = 50 ms, Present blocks 36 ms (CPU = 14 ms). Must NOT bounce every 4.8 s!
        // Run 6 seconds (120 frames at 50 ms): still stays smoothly at 3x without probing!
        assert_eq!(run_proxy(&mut p, 120, 50_000, 36_000, 7_500, 3), 2);
        // Simulate MAX_BOUNCES failed probes at 7,500 draws:
        for _ in 0..MAX_BOUNCES {
            let mut waited = 0;
            while p.each != 1 && waited < 2_000 {
                run_proxy(&mut p, 1, 50_000, 36_000, 7_500, 3);
                waited += 1;
            }
            assert_eq!(p.each, 1, "probed 2x after backoff");
            // Still GPU-bound at 42 ms when 2x tries to run -> bounces back to 3x.
            run_proxy(&mut p, 90, 42_000, 28_000, 7_500, 3);
            assert_eq!(p.each, 2);
        }
        assert_eq!(p.bounces, MAX_BOUNCES);
        // Once MAX_BOUNCES is reached at 7,500 draws, even 120 seconds (2,400 frames) at the same load NEVER probes!
        for _ in 0..2_400 {
            assert_eq!(
                p.step(Sample {
                    dt_us: 50_000,
                    pre_throttle_us: 0,
                    present_wait_us: 36_000,
                    draws: 7_500,
                    vblank_us: VBLANK_60,
                    most: 3,
                }),
                2,
                "must stay locked at 3x while GPU-bound scene load has not dropped"
            );
        }
        // Player enters a lighter area / interior (draws drop from 7,500 -> 2,500): steps down to 2x!
        let mut waited = 0;
        while p.each != 1 && waited < 200 {
            run_proxy(&mut p, 1, 50_000, 42_000, 2_500, 3);
            waited += 1;
        }
        assert_eq!(p.each, 1, "lighter scene recovers 2x (30 real FPS)");
        // Once at 2x, the light scene runs at 33.3 ms (30 real FPS) and resets bounce state cleanly.
        run_proxy(&mut p, 300, 33_333, 25_000, 2_500, 3);
        assert_eq!(p.each, 1);
        assert_eq!(p.bounces, 0);
    }

    #[test]
    fn four_x_only_on_severe_drops_and_only_where_offered() {
        let mut p = Pacer::new();
        assert_eq!(run(&mut p, 200, 52_000, 0, 3), 2, "19 fps: 3x is enough");
        assert_eq!(run(&mut p, 200, 60_000, 0, 3), 3, "16.7 fps: 4x");
        let mut capped = Pacer::new();
        assert_eq!(run(&mut capped, 400, 60_000, 0, 2), 2, "a 3x cap holds");
        let mut fsr = Pacer::new();
        assert_eq!(run(&mut fsr, 400, 60_000, 0, 1), 1, "FSR is 2x only");
    }

    #[test]
    fn loading_spikes_and_pauses_do_not_switch() {
        let mut p = Pacer::new();
        run(&mut p, 100, 33_333, 4_000, 3);
        p.step(Sample {
            dt_us: 900_000,
            pre_throttle_us: 0,
            present_wait_us: 0,
            draws: 7_000,
            vblank_us: VBLANK_60,
            most: 3,
        });
        assert_eq!(run(&mut p, 10, 33_333, 4_000, 3), 1);
        p.pause();
        assert_eq!(run(&mut p, 10, 80_000, 0, 3), 1, "warming up after a pause");
    }
}
