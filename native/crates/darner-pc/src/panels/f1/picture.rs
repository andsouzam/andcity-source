//! Unified Console & Quality Presets (`super::extra::STARTS`),
//! including the larp-more-better console profiles (`Series S`, `Series X`, `PS5`, `PS5 Pro`).
//!
//! PRESETS: left and right cycle presets, Enter applies the selected profile across base
//! console target (`series-s` / `series-x`), upscaler/RT settings, anisotropic filtering,
//! and the engine's Untested graphics quality fields. Display resolution, aspect ratio, and
//! window/fullscreen mode remain strictly independent of quality presets. Any subsequent
//! manual quality change returns the badge to Custom.

use std::sync::Mutex;

use super::State;
use super::extra::{self, STARTS};
use super::menu;

/// The PRESETS row's key, a `STARTS` entry.
pub(super) const PRESET: &str = "picture_preset";

/// Engine quality keys managed uniformly by console presets (resetting unstamped keys back to
/// `"default"` so switching between Series S, Series X, PS5, and PS5 Pro leaves no stale tweaks).
const ENGINE_PRESET_KEYS: &[&str] = &[
    "lighting_quality",
    "particle_quality",
    "subsurface_scatter_quality",
    "tessellation",
    "texture_quality",
    "volumetrics_quality",
    "water_quality",
    "async_compute_enabled",
    "damage_models_enabled",
    "decal_quality",
    "decoration_texture_shift",
    "deepsurface_quality",
    "fur_display_quality",
    "hair_gpu_memory_budget",
    "hair_simulation_quality",
    "texture_upgrades_a_frame",
    "texture_streaming_quality",
    "people_texture_limit",
    "people_props_texture_limit",
    "pom_quality",
    "shadow_alpha_shadow_quality",
    "shadow_alpha_tinted_shadows",
    "shadow_grass_shadows",
    "shadow_long_shadows",
    "shadow_particle_shadows",
    "vehicle_texture_limit",
    "vehicle_hd_count",
    "volumetrics_lighting_quality",
    "volumetrics_raymarch_resolution_unclamped",
    "water_lighting_quality",
    "water_simulation_quality",
    "water_surface_wave_sim_quality",
    "weapon_texture_limit",
    "map_msaa",
    "vrs_enabled",
    "timecycle_quality",
    "bvh_quality",
    "rt_directional_shadows",
    "rt_lod_light_shadows",
    "rt_dynamic_shadows",
    "global_illumination_quality",
    "reflection_quality",
    "mirror_quality",
    "directional_shadow_quality",
    "local_shadow_quality",
    "shadow_soft_shadows",
    "directional_screen_space_shadow_quality",
];

const SERIES_S_ENGINE: &[(&str, &str)] = &[
    ("lighting_quality", "medium"),
    ("particle_quality", "medium"),
    ("subsurface_scatter_quality", "low"),
    ("tessellation", "low"),
    ("texture_quality", "medium"),
    ("volumetrics_quality", "low"),
    ("water_quality", "medium"),
    ("async_compute_enabled", "off"),
    ("damage_models_enabled", "on"),
    ("decal_quality", "medium"),
    ("deepsurface_quality", "low"),
    ("fur_display_quality", "low"),
    ("hair_gpu_memory_budget", "medium"),
    ("hair_simulation_quality", "medium"),
    ("texture_streaming_quality", "medium"),
    ("pom_quality", "low"),
    ("shadow_alpha_shadow_quality", "low"),
    ("shadow_grass_shadows", "low"),
    ("shadow_long_shadows", "off"),
    ("shadow_particle_shadows", "off"),
    ("vehicle_hd_count", "1"),
    ("volumetrics_lighting_quality", "low"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("water_lighting_quality", "medium"),
    ("water_simulation_quality", "medium"),
    ("water_surface_wave_sim_quality", "medium"),
    ("map_msaa", "off"),
    ("vrs_enabled", "on"),
    ("timecycle_quality", "low"),
    ("bvh_quality", "low"),
    ("rt_directional_shadows", "low"),
    ("rt_lod_light_shadows", "off"),
    ("rt_dynamic_shadows", "off"),
    ("global_illumination_quality", "medium"),
    ("reflection_quality", "low"),
    ("mirror_quality", "low"),
    ("directional_shadow_quality", "medium"),
    ("local_shadow_quality", "low"),
    ("shadow_soft_shadows", "medium"),
    ("directional_screen_space_shadow_quality", "1"),
];

const SERIES_X_ENGINE: &[(&str, &str)] = &[
    ("lighting_quality", "medium"),
    ("particle_quality", "high"),
    ("subsurface_scatter_quality", "medium"),
    ("tessellation", "medium"),
    ("texture_quality", "high"),
    ("volumetrics_quality", "medium"),
    ("water_quality", "high"),
    ("async_compute_enabled", "off"),
    ("damage_models_enabled", "on"),
    ("decal_quality", "high"),
    ("deepsurface_quality", "medium"),
    ("fur_display_quality", "medium"),
    ("hair_gpu_memory_budget", "high"),
    ("hair_simulation_quality", "medium"),
    ("texture_streaming_quality", "high"),
    ("pom_quality", "medium"),
    ("shadow_grass_shadows", "medium"),
    ("shadow_long_shadows", "on"),
    ("shadow_particle_shadows", "off"),
    ("vehicle_hd_count", "2"),
    ("volumetrics_lighting_quality", "medium"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("water_lighting_quality", "high"),
    ("water_simulation_quality", "high"),
    ("water_surface_wave_sim_quality", "medium"),
    ("map_msaa", "on"),
    ("vrs_enabled", "off"),
    ("timecycle_quality", "medium"),
    ("bvh_quality", "medium"),
    ("rt_directional_shadows", "low"),
    ("rt_lod_light_shadows", "off"),
    ("rt_dynamic_shadows", "off"),
    ("global_illumination_quality", "high"),
    ("reflection_quality", "medium"),
    ("mirror_quality", "medium"),
    ("directional_shadow_quality", "high"),
    ("local_shadow_quality", "medium"),
    ("shadow_soft_shadows", "high"),
    ("directional_screen_space_shadow_quality", "2"),
];

const PS5_ENGINE: &[(&str, &str)] = &[
    ("lighting_quality", "high"),
    ("particle_quality", "high"),
    ("subsurface_scatter_quality", "medium"),
    ("tessellation", "high"),
    ("texture_quality", "high"),
    ("volumetrics_quality", "medium"),
    ("water_quality", "high"),
    ("async_compute_enabled", "off"),
    ("damage_models_enabled", "on"),
    ("decal_quality", "high"),
    ("decoration_texture_shift", "0"),
    ("deepsurface_quality", "high"),
    ("fur_display_quality", "high"),
    ("hair_gpu_memory_budget", "high"),
    ("hair_simulation_quality", "high"),
    ("texture_streaming_quality", "high"),
    ("people_texture_limit", "high"),
    ("people_props_texture_limit", "high"),
    ("pom_quality", "high"),
    ("shadow_alpha_shadow_quality", "high"),
    ("shadow_grass_shadows", "high"),
    ("shadow_long_shadows", "on"),
    ("shadow_particle_shadows", "on"),
    ("vehicle_texture_limit", "high"),
    ("vehicle_hd_count", "2"),
    ("volumetrics_lighting_quality", "medium"),
    ("volumetrics_raymarch_resolution_unclamped", "off"),
    ("water_lighting_quality", "high"),
    ("water_simulation_quality", "high"),
    ("water_surface_wave_sim_quality", "high"),
    ("weapon_texture_limit", "high"),
    ("map_msaa", "on"),
    ("vrs_enabled", "off"),
    ("timecycle_quality", "medium"),
    ("bvh_quality", "high"),
    ("rt_directional_shadows", "low"),
    ("rt_lod_light_shadows", "on"),
    ("rt_dynamic_shadows", "off"),
    ("global_illumination_quality", "high"),
    ("reflection_quality", "high"),
    ("mirror_quality", "high"),
    ("directional_shadow_quality", "high"),
    ("local_shadow_quality", "medium"),
    ("shadow_soft_shadows", "high"),
    ("directional_screen_space_shadow_quality", "2"),
];

const PS5_PRO_ENGINE: &[(&str, &str)] = &[
    ("lighting_quality", "high"),
    ("particle_quality", "high"),
    ("subsurface_scatter_quality", "high"),
    ("tessellation", "high"),
    ("texture_quality", "high"),
    ("volumetrics_quality", "high"),
    ("water_quality", "high"),
    ("async_compute_enabled", "off"),
    ("damage_models_enabled", "on"),
    ("decal_quality", "high"),
    ("decoration_texture_shift", "0"),
    ("deepsurface_quality", "high"),
    ("fur_display_quality", "high"),
    ("hair_gpu_memory_budget", "high"),
    ("hair_simulation_quality", "high"),
    ("texture_upgrades_a_frame", "20"),
    ("texture_streaming_quality", "high"),
    ("people_texture_limit", "ultra"),
    ("people_props_texture_limit", "ultra"),
    ("pom_quality", "high"),
    ("shadow_alpha_shadow_quality", "high"),
    ("shadow_alpha_tinted_shadows", "on"),
    ("shadow_grass_shadows", "high"),
    ("shadow_long_shadows", "on"),
    ("shadow_particle_shadows", "on"),
    ("vehicle_texture_limit", "ultra"),
    ("vehicle_hd_count", "2"),
    ("volumetrics_lighting_quality", "medium"),
    ("volumetrics_raymarch_resolution_unclamped", "on"),
    ("water_lighting_quality", "high"),
    ("water_simulation_quality", "high"),
    ("water_surface_wave_sim_quality", "high"),
    ("weapon_texture_limit", "high"),
    ("map_msaa", "on"),
    ("vrs_enabled", "off"),
    ("timecycle_quality", "medium"),
    ("bvh_quality", "ultra"),
    ("rt_directional_shadows", "low"),
    ("rt_lod_light_shadows", "on"),
    ("rt_dynamic_shadows", "on"),
    ("global_illumination_quality", "high"),
    ("reflection_quality", "high"),
    ("mirror_quality", "high"),
    ("directional_shadow_quality", "high"),
    ("local_shadow_quality", "medium"),
    ("shadow_soft_shadows", "high"),
    ("directional_screen_space_shadow_quality", "2"),
];

const PRESETS: &[(&str, Preset)] = &[
    (
        "series_s",
        Preset {
            series_s: true,
            upscaler: "dlss",
            upscaler_mode: "balanced",
            reflex: "on",
            rt: "off",
            rr: "0",
            rr_raw: "0",
            aniso: "16",
            engine: SERIES_S_ENGINE,
        },
    ),
    (
        "series_x",
        Preset {
            series_s: false,
            upscaler: "dlss",
            upscaler_mode: "quality",
            reflex: "boost",
            rt: "software",
            rr: "0",
            rr_raw: "0",
            aniso: "16",
            engine: SERIES_X_ENGINE,
        },
    ),
    (
        "ps5",
        Preset {
            series_s: false,
            upscaler: "dlss",
            upscaler_mode: "quality",
            reflex: "boost",
            rt: "hardware",
            rr: "0",
            rr_raw: "0",
            aniso: "16",
            engine: PS5_ENGINE,
        },
    ),
    (
        "ps5_pro",
        Preset {
            series_s: false,
            upscaler: "dlss",
            upscaler_mode: "balanced",
            reflex: "boost",
            rt: "hardware",
            rr: "1",
            rr_raw: "0",
            aniso: "16",
            engine: PS5_PRO_ENGINE,
        },
    ),
];

/// Console graphics preset definition mapped onto engine and launcher settings,
/// keeping user display resolution and screen mode independent.
#[derive(Clone, Copy, Debug)]
struct Preset {
    series_s: bool,
    upscaler: &'static str,
    upscaler_mode: &'static str,
    reflex: &'static str,
    rt: &'static str,
    rr: &'static str,
    rr_raw: &'static str,
    aniso: &'static str,
    engine: &'static [(&'static str, &'static str)],
}

/// What a preset sets in this menu.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Set {
    /// The console of the next start (true: Series S).
    Console(bool),
    /// A title or layer option, by its key, to the choice of this text (`"default"` clears it).
    Opt(&'static str, &'static str),
    /// The start row whose variable this is, to this value.
    Start(&'static str, &'static str),
}

impl Preset {
    fn core_sets(&self) -> [Set; 8] {
        [
            Set::Console(self.series_s),
            Set::Opt("upscaler", self.upscaler),
            Set::Opt("upscaler_mode", self.upscaler_mode),
            Set::Opt("reflex", self.reflex),
            Set::Opt("texture_detail", "default"),
            Set::Start("DARNER_MENU_RT", self.rt),
            Set::Start("DARNER_RR", self.rr),
            Set::Start("DARNER_RR_RAW", self.rr_raw),
        ]
    }

    fn sets(&self) -> Vec<Set> {
        let mut all = self.core_sets().to_vec();
        all.push(Set::Start("DARNER_ANISO", self.aniso));
        for &key in ENGINE_PRESET_KEYS {
            let val = self.engine.iter().find(|&&(k, _)| k == key).map_or("default", |&(_, v)| v);
            all.push(Set::Opt(key, val));
        }
        all
    }
}

/// The start row of variable `var` and the index of `value` among its values.
fn start_of(var: &str, value: &str) -> Option<(usize, usize)> {
    let i = STARTS.iter().position(|o| o.first == Some(var))?;
    Some((i, STARTS[i].values.iter().position(|(v, _)| *v == value)?))
}

/// Whether `set` currently holds; `None` if fixed externally or unavailable.
fn holds(s: &State, set: &Set) -> Option<bool> {
    match *set {
        Set::Console(series_s) => (!menu::console_fixed()).then(|| menu::series_s(s) == series_s),
        Set::Opt(key, text) => {
            let o = s.opts.iter().position(|o| o.def.key == key)?;
            let opt = &s.opts[o];
            if opt.env.is_some() || !opt.ready {
                return None;
            }
            Some(opt.wanted == super::parse(opt.def, text)?)
        }
        Set::Start(var, value) => {
            let (i, at) = start_of(var, value)?;
            (!extra::fixed(i) && super::base::ready::start(STARTS[i].key)).then(|| extra::current(s, i) == at)
        }
    }
}

fn apply(s: &mut State, set: &Set) {
    if holds(s, set) != Some(false) {
        return;
    }
    match *set {
        Set::Console(_) => menu::switch_console(s),
        Set::Opt(key, text) => {
            if let Some(o) = s.opts.iter().position(|o| o.def.key == key)
                && let Some(pick) = super::parse(s.opts[o].def, text)
            {
                menu::change(s, o, pick);
            }
        }
        Set::Start(var, value) => {
            if let Some((i, at)) = start_of(var, value) {
                extra::set(s, i, at);
            }
        }
    }
}

/// The preset shown while browsing (`Left`/`Right`) before pressing `Enter`.
static PENDING: Mutex<Option<usize>> = Mutex::new(None);

pub(super) fn pending() -> Option<usize> {
    *PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn set_pending(to: Option<usize>) {
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = to;
}

/// Returns the active or previewed preset index for `picture_preset`.
pub(super) fn current(s: &State, i: usize) -> usize {
    if STARTS[i].key != PRESET {
        return extra::current(s, i);
    }
    if let Some(p) = pending() {
        return p;
    }
    let kept = extra::current(s, i);
    let Some((_, preset)) = STARTS[i].values.get(kept).and_then(|(v, _)| PRESETS.iter().find(|(n, _)| n == v)) else {
        return 0;
    };
    if preset.sets().iter().all(|set| holds(s, set) != Some(false)) { kept } else { 0 }
}

/// Whether start row `i` is PRESETS.
pub(super) fn is_preset(i: usize) -> bool {
    STARTS[i].key == PRESET
}

/// Left or right on PRESETS: previews the previous/next console profile until Enter applies it.
pub(super) fn step_preset(s: &mut State, i: usize, back: bool) {
    let n = STARTS[i].values.len();
    let now = current(s, i);
    set_pending(Some(if back { (now + n - 1) % n } else { (now + 1) % n }));
    s.menu.note = Some(crate::panels::f1::base::core::i18n::text("look.start.picture_preset.ask").to_owned());
}

/// Enter on PRESETS: applies the selected console preset (`custom` makes no change).
pub(super) fn apply_preset(s: &mut State, i: usize, at: usize) {
    set_pending(None);
    let Some(&(name, _)) = STARTS[i].values.get(at) else { return };
    extra::set(s, i, at);
    let Some((_, preset)) = PRESETS.iter().find(|(n, _)| *n == name) else {
        return;
    };
    for set in preset.sets() {
        apply(s, &set);
    }
    tracing::info!("settings       menu: console preset {name} applied");
    s.menu.note = Some(crate::panels::f1::base::core::i18n::text("look.start.picture_preset.done").to_owned());
}

/// Reset on PRESETS: restores preview to currently active preset.
pub(super) fn reset_preset(s: &mut State) {
    set_pending(None);
    s.menu.note = None;
}

/// Live-apply hooks for start rows that take effect immediately.
pub(super) fn after_set(key: &str, value: &str) {
    match key {
        "sharpener" => crate::panels::f1::base::gpu::sharpen::set_sharpener(value),
        "mip_bias" => crate::panels::f1::base::gpu::mip_bias::set(value),
        _ => {}
    }
}

/// Whether start row `key` acts at once (no "at the next start" note).
pub(super) fn live(key: &str) -> bool {
    matches!(key, "sharpener" | "mip_bias" | "dlss_preset" | "picture_preset")
}

/// The display name for a start row value.
pub(super) fn value_name(key: &str, value: &str, name: &'static str) -> String {
    if key == "adapter"
        && let Some(n) = value.strip_prefix('#').and_then(|n| n.parse::<usize>().ok())
    {
        return match crate::panels::f1::base::gpu::adapter::cards().get(n.wrapping_sub(1)) {
            Some(card) => card.clone(),
            None => crate::panels::f1::base::core::i18n::format("look.start.adapter.none", &[&n]),
        };
    }
    if key == "monitor"
        && let Some(n) = value.strip_prefix('#').and_then(|n| n.parse::<usize>().ok())
    {
        use crate::panels::f1::base::core::i18n::format;
        return match crate::system::screens::all().get(n.wrapping_sub(1)) {
            Some(screen) => {
                let [w, h] = screen.size();
                format(if screen.main() { "look.start.monitor.main" } else { "look.start.monitor.there" }, &[&n, &w, &h])
            }
            None => format("look.start.monitor.none", &[&n]),
        };
    }
    extra::name(name).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::f1::base::game::settings::SETTINGS;

    #[test]
    fn every_console_preset_key_and_value_exists_in_registries() {
        let preset_idx = extra::start("picture_preset").expect("picture_preset row exists");
        for &(name, preset) in PRESETS {
            assert!(
                STARTS[preset_idx].values.iter().any(|(v, _)| *v == name),
                "preset {name} missing from STARTS"
            );
            for set in preset.sets() {
                match set {
                    Set::Console(_) => {}
                    Set::Opt(key, val) => {
                        assert_ne!(key, "resolution", "preset {name} must not alter display resolution");
                        let def = SETTINGS
                            .iter()
                            .find(|d| d.key == key)
                            .unwrap_or_else(|| panic!("preset {name}: unknown Opt key {key}"));
                        assert!(
                            super::super::parse(def, val).is_some(),
                            "preset {name}: invalid value {val:?} for Opt {key}"
                        );
                    }
                    Set::Start(var, val) => {
                        assert!(
                            start_of(var, val).is_some(),
                            "preset {name}: invalid Start ({var}, {val:?})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn resolution_and_display_mode_remain_independent_from_console_presets() {
        let at = std::env::temp_dir().join(format!("larp-preset-indep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        let ini = at.join("settings.ini");

        let opts: Vec<super::super::Opt> = SETTINGS
            .iter()
            .map(|def| {
                let wanted = match def.key {
                    "resolution" => super::super::parse(def, "2560x1080").flatten(),
                    _ => None,
                };
                super::super::Opt { def, wanted, running: wanted, title: None, env: None, ready: true }
            })
            .collect();
        let mut s = State {
            file: super::super::file::File::parse("resolution = 2560x1080\n"),
            path: ini.clone(),
            opts,
            menu: super::super::menu::Menu::default(),
            live: true,
        };
        let preset_idx = extra::start("picture_preset").unwrap();
        let aspect_idx = extra::start("aspect_ratio").unwrap();
        let mode_idx = extra::start("display_mode").unwrap();
        let series_s_idx = STARTS[preset_idx].values.iter().position(|(v, _)| *v == "series_s").unwrap();
        let ps5_idx = STARTS[preset_idx].values.iter().position(|(v, _)| *v == "ps5").unwrap();
        let ps5_pro_idx = STARTS[preset_idx].values.iter().position(|(v, _)| *v == "ps5_pro").unwrap();
        let aspect_21_9 = STARTS[aspect_idx].values.iter().position(|(v, _)| *v == "21:9").unwrap();
        let aspect_32_9 = STARTS[aspect_idx].values.iter().position(|(v, _)| *v == "32:9").unwrap();
        let mode_borderless = STARTS[mode_idx].values.iter().position(|(v, _)| *v == "borderless").unwrap();
        menu::set_value(&mut s, "aspect_ratio", Some(STARTS[aspect_idx].values[aspect_21_9].0));
        menu::set_value(&mut s, "display_mode", Some(STARTS[mode_idx].values[mode_borderless].0));

        for idx in [series_s_idx, ps5_idx, ps5_pro_idx] {
            apply_preset(&mut s, preset_idx, idx);
            assert_eq!(current(&s, preset_idx), idx);
            assert_eq!(current(&s, aspect_idx), aspect_21_9);
            assert_eq!(current(&s, mode_idx), mode_borderless);
        }

        // Changing resolution or aspect ratio afterwards must keep PS5 Pro active rather than reverting to Custom.
        let res_opt = s.opts.iter().position(|o| o.def.key == "resolution").unwrap();
        s.opts[res_opt].wanted = super::super::parse(s.opts[res_opt].def, "3440x1440").flatten();
        menu::set_value(&mut s, "aspect_ratio", Some(STARTS[aspect_idx].values[aspect_32_9].0));
        assert_eq!(current(&s, preset_idx), ps5_pro_idx);

        apply_preset(&mut s, preset_idx, ps5_idx);
        assert_eq!(current(&s, preset_idx), ps5_idx);
        // Resolution and aspect ratio stay untouched when switching presets.
        assert_eq!(s.opts[res_opt].wanted, super::super::parse(s.opts[res_opt].def, "3440x1440").flatten());
        assert_eq!(current(&s, aspect_idx), aspect_32_9);
        let _ = std::fs::remove_dir_all(&at);
    }
}
