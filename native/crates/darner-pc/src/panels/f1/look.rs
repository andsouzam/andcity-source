//! The settings menu's look, as Darner's F1 menu draws it (`crate::panels::f1::base::gpu::overlay::dmenu`, from
//! Darner's own menu): the tabs along the top, the rows of the tab on the left, what the row
//! picked does and the values it takes on the right. The rows, their values and what
//! changing them does are the menu's (`super::menu`); this file says which tab and section a
//! row is in and hands what the box shows to Darner's painter, which paints a picture the
//! size of the box only when something changes; the overlay blends it over the middle of the
//! game's picture. M switches to the classic panel; if the picture cannot be painted the
//! classic panel is shown instead.

use super::base::ready::not_ready;
use std::sync::Arc;
#[path = "studio.rs"]
pub(super) mod studio;

use crate::panels::f1::base::game::settings::{Page, When};

use crate::panels::f1::base::gpu::overlay::dmenu::{self, BarSpot};

use crate::panels::f1::base::modules::gameinput::bindings::{self, Action};
use crate::panels::f1::base::modules::gameinput::mouse;

use super::{State, neural, online, textbox};
use super::menu::{self, BACK, CONFIRM, DOWN, LEFT, NEXT_PAGE, PREV_PAGE, RESET, RESET_ALL, RIGHT, UP};

/// Where the cursor is in the new look.
#[derive(Default)]
pub(super) struct Place {
    pub(super) shortcut: Option<dmenu::Hit>,
    studio: studio::Studio,
    pub(super) expert: bool,
    /// Fullscreen integrated pause menu presentation (`Pause > Menu AndCity`).
    pub(super) fullscreen: bool,
    /// Expands curated advanced graphics options inside `Gráficos` (`Menu AndCity`).
    pub(super) graphics_advanced: bool,
    /// A bar menu (Profile, or the save button's chevron) opened from the simple view's
    /// footer: it is drawn over the footer, and closing it gives the footer its focus back.
    footer_menu: bool,
    tab: usize,
    /// Per tab: the row picked (an index into the tab's rows).
    row: Vec<usize>,
    /// Asking whether to reset the tab's options to their defaults.
    ask_reset: bool,
    /// Asking whether to turn Don't tempt me on.
    ask_tempt: bool,
    /// Asking whether to restart the game to apply pending restart-required options.
    pub(super) ask_restart: bool,
    /// Fingerprint of restart-pending changes dismissed with "Later" so we don't re-prompt unless edited again.
    acknowledged_restart_sig: u64,
    /// Choosing a value of the row from its list (Enter opened it): the
    /// value the cursor is on.
    pub(super) choosing: Option<usize>,
    /// The last input came from a pad: its buttons are shown at the foot.
    pub(super) pad: bool,
    /// Where the mouse was at the last poll: hover picks a row only when it moved.
    last_cursor: Option<(u32, u32)>,
    /// The tab under the mouse (lit).
    hover_tab: Option<usize>,
    /// The list's first row on a tab, as last painted or as the wheel put it, and whether the
    /// picked row may be off it (the wheel moved the page): `dmenu::MenuView::top`.
    top: Option<(usize, usize, bool)>,
    /// The search box: the words typed while it is open ('/' opens it, Esc closes it), and
    /// the tab it was opened from (the results are a tab of their own, the last).
    search: Option<String>,
    search_from: usize,
    /// When the live card was last read (it is read again every second while F1 shows).
    pub(super) live_at: Option<std::time::Instant>,
    /// A QUICK card taken with Enter / A / Cross: left and right change its value until
    /// Enter or back lets it go (the arrows otherwise move between the cards).
    pub(super) editing: bool,
    /// The action bar under the list has the focus: the place on it (none: the list).
    pub(super) bar: Option<BarSpot>,
    /// The bar's menu that is open (from which place) and its entry with the focus, an
    /// index into [`entries`].
    pub(super) open: Option<(BarSpot, usize)>,
    /// CONTROLLER BINDINGS' FIND A BUTTON is waiting for a pad button ([`find_poll`]):
    /// whether for everything to be let go first, and since when.
    finding: Option<(bool, std::time::Instant)>,
    /// The Trainer tab's Set hotkey is waiting for a combination ([`capture_poll`]).
    capture: Option<Capture>,
    /// MAP CONTROLLER BUTTONS is asking for a generic pad's buttons one by one ([`map_poll`]).
    mapping: Option<Mapping>,
    /// The text box is open ([`text_poll`]): a row needed words.
    typing: Option<textbox::TextBox>,
}

impl Place {
    pub(super) fn asking(&self) -> bool {
        self.ask_reset || self.ask_tempt || self.ask_restart
    }

    pub(super) fn clear_questions(&mut self) {
        self.ask_restart = false;
        self.ask_reset = false;
        self.ask_tempt = false;
    }
}

/// Returns whether an HDR row (`hdr`, `hdr_paper_white`, `hdr_max_nits`) should be visible.
/// All three stay hidden unless Windows HDR is available on the display (or HDR is already enabled).
fn hdr_visible(s: &State, key: &str) -> bool {
    if !matches!(key, "hdr" | "hdr_paper_white" | "hdr_max_nits") {
        return true;
    }
    let avail = crate::render::hdr::available();
    let hdr_on_here = crate::render::hdr::on();
    let hdr_wanted = super::extra::start("hdr")
        .is_some_and(|i| super::extra::current(s, i) != 0)
        || std::env::var_os("DARNER_HDR").is_some_and(|v| {
            !matches!(v.to_string_lossy().trim().to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no")
        });
    match key {
        "hdr" => avail || hdr_wanted || hdr_on_here,
        _ => (avail && hdr_wanted) || hdr_on_here,
    }
}

/// Computes a non-zero fingerprint over all currently modified restart-required options, or `None`.
fn restart_pending_signature(s: &State) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut count = 0usize;

    for (idx, o) in s.opts.iter().enumerate() {
        if o.env.is_none()
            && o.wanted != o.running
            && matches!(s.opt_when(idx), When::Start(_))
        {
            count += 1;
            1u8.hash(&mut hasher);
            o.def.key.hash(&mut hasher);
            o.wanted.hash(&mut hasher);
        }
    }
    let running_series_s = s.menu.initial_console.unwrap_or_else(|| {
        crate::panels::f1::base::console::current() == crate::panels::f1::base::console::Console::SeriesS
    });
    if !menu::console_fixed() && s.menu.initial_console.is_some() && menu::series_s(s) != running_series_s {
        count += 1;
        2u8.hash(&mut hasher);
        menu::series_s(s).hash(&mut hasher);
    }
    if let Some(ref orig_folders) = s.menu.initial_folders {
        for cache in [false, true] {
            if !super::tools::folder_fixed(cache)
                && !super::tools::folder_picked(cache).eq_ignore_ascii_case(&orig_folders[usize::from(cache)])
                && super::tools::folder_pending(cache)
            {
                count += 1;
                3u8.hash(&mut hasher);
                cache.hash(&mut hasher);
            }
        }
    }
    if let Some(orig_kd) = s.menu.initial_keyboard_driving
        && mouse::keyboard_driving_wanted() != orig_kd
    {
        count += 1;
        4u8.hash(&mut hasher);
        mouse::keyboard_driving_wanted().hash(&mut hasher);
    }
    if mnk_fixed().is_none()
        && let Some(orig_mnk) = s.menu.initial_mnk
        && mouse::live_enabled() != orig_mnk
    {
        count += 1;
        5u8.hash(&mut hasher);
        mouse::live_enabled().hash(&mut hasher);
    }
    if let Some(mb) = super::extra::asked()
        && Some(Some(mb)) != super::extra::heap()
    {
        count += 1;
        6u8.hash(&mut hasher);
        mb.hash(&mut hasher);
    }
    for (i, &orig) in s.menu.running_starts.iter().enumerate() {
        if !super::extra::fixed(i) && super::extra::needs_restart(i) {
            let now = super::extra::current(s, i);
            if now != orig {
                count += 1;
                7u8.hash(&mut hasher);
                super::extra::STARTS[i].key.hash(&mut hasher);
                now.hash(&mut hasher);
            }
        }
    }

    (count > 0).then(|| hasher.finish().max(1))
}

/// If any restart-required settings differ from startup and weren't dismissed yet, opens
/// the confirmation prompt (`ask_restart`) and returns `true`.
pub(super) fn prompt_restart_if_pending(s: &mut State) -> bool {
    let Some(sig) = restart_pending_signature(s) else {
        return false;
    };
    if s.menu.look.acknowledged_restart_sig == sig {
        return false;
    }
    s.menu.look.open = None;
    s.menu.look.bar = None;
    s.menu.look.shortcut = None;
    s.menu.look.choosing = None;
    s.menu.look.ask_restart = true;
    true
}

/// MAP CONTROLLER BUTTONS under way: the step (an index into [`MAP_STEPS`]), the
/// button numbers taken so far (0 none), whether it waits for everything to be let
/// go, and since when the step waits for a press.
#[derive(Clone, Copy, Debug)]
pub(super) struct Mapping {
    step: usize,
    taken: [u16; 20],
    wait: bool,
    since: std::time::Instant,
    /// The pad's D-pad is a hat (read as the D-pad already): its four steps are left out.
    skip_dpad: bool,
}

/// MAP_STEPS' D-pad steps.
const MAP_DPAD: std::ops::Range<usize> = 12..16;

/// What MAP CONTROLLER BUTTONS asks for, in `DARNER_PAD_BUTTONS`' order.
const MAP_STEPS: [&str; 20] = [
    "A", "B", "X", "Y", "LB", "RB", "LT", "RT", "View / Back / Select", "Menu / Start", "LS (left stick click)",
    "RS (right stick click)", "D-pad up", "D-pad down", "D-pad left", "D-pad right", "R4 / right back paddle",
    "L4 / left back paddle", "PR / second right paddle", "PL / second left paddle",
];

/// How long a step waits for a press before it is left empty.
const MAP_SKIP_AFTER: std::time::Duration = std::time::Duration::from_secs(8);

/// A trainer option's hotkey: a pad combination or a key combination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hotkey {
    Pad(bindings::Combo),
    Key(u16),
}

/// Set hotkey, waiting: for which option, since when, whether for everything
/// to be let go first, what was down at the last poll, and a combination
/// already in use that a second press of takes over.
#[derive(Clone, Debug)]
struct Capture {
    option: usize,
    since: std::time::Instant,
    wait: bool,
    pad: u32,
    keys: Vec<u8>,
    replace: Option<Hotkey>,
}

/// How long Set hotkey waits.
const CAPTURE_FOR: std::time::Duration = std::time::Duration::from_secs(15);

/// The rows changed while the game runs, oldest first: QUICK's CHANGED THIS SESSION.
static RECENT: std::sync::Mutex<Vec<Item>> = std::sync::Mutex::new(Vec::new());
const RECENT_MAX: usize = 6;

/// A row was changed: it joins CHANGED THIS SESSION (where it stays put, so the cursor on
/// it does not jump).
fn note_recent(item: Item) {
    let setting = matches!(
        item,
        Item::Opt(_) | Item::Start(_) | Item::Text | Item::Heap | Item::See | Item::Console | Item::KeyboardDriving | Item::Mnk | Item::Profile
    );
    let mut recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    if setting && !recent.contains(&item) {
        recent.push(item);
        if recent.len() > RECENT_MAX {
            recent.remove(0);
        }
    }
}

/// A row of a tab: an option (an index into the state's) or the menu's style.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Item {
    Opt(usize),
    Console,
    See,
    /// The size of the new look's text.
    Text,
    /// NVIDIA's shader heap.
    Heap,
    Neural(&'static str),
    /// A row of the Online tab (`super::online`).
    Online(online::Row),
    /// A row of the Map tab (`crate::map`).
    Map(crate::map::Row),
    /// One of `super::extra::STARTS`.
    Start(usize),
    /// Writes every F10 setting to a shareable `.ini` (`super::share`).
    Export,
    /// Reads such a file, chosen in a dialog, and applies it.
    Import,
    /// Writes only the key bindings and the controller's bindings and macros (`super::share`).
    ExportControls,
    /// Reads such a file (or a whole settings export) and applies only those.
    ImportControls,
    /// Starts the game again (two presses): at once (`look.restart`), after
    /// preloading the shaders (`look.preload`) or after clearing them
    /// (`look.clear_shaders`); the text keys' prefix.
    Restart(&'static str),
    /// Keyboard driving (takes effect after a restart).
    KeyboardDriving,
    /// Darner's DARNER FOLDER (`false`) and SHADER CACHE FOLDER (`true`) rows
    /// (`super::tools`, `crate::panels::f1::base::core::folders`).
    Folder(bool),
    /// Darner's Tools actions (`super::tools`): reset all to play defaults,
    /// export and import the game's save, auto-detect run again, zip logs
    /// for a bug report, close, save and close the game, save.
    ResetAll,
    ExportSave,
    ImportSave,
    AutoDetect,
    ZipLogs,
    /// Opens the settings advisor (`super::studio`), where the benchmark is.
    Benchmark,
    /// Player profiles (`crate::panels::f1::base::profiles`): add one, and restart to choose who plays.
    AddPlayer,
    SwitchPlayer,
    Close,
    SaveQuit,
    SaveNow,
    /// Opens Homestead property menu (`mods/homestead.dll`) from F1 / Quick menu.
    Homestead,
    /// Expands/collapses curated advanced graphics options under Fullscreen Graphics.
    GraphicsAdvanced,
    /// Shows or hides the Trainer tab (`trainer.ini`'s `dont_tempt_me`) from Game tab / Tools.
    ShowTrainer,
    /// Darner's MOUSE AND KEYBOARD: `enabled` in `controls.ini`, at once.
    Mnk,
    /// One of Darner's KEY BINDINGS: a control of `mouse::CONTROLS`; Enter,
    /// then a key or mouse button puts it on it.
    Bind(usize),
    /// The key layout (`mouse::Profile`: classic, modern, custom), at once.
    Profile,
    /// KEYBIND PRESETS: Enter lists the saved and shared presets (`super::keybinds`).
    KeybindPresets,
    /// An action: every key, the mouse's sensitivity and its switches back to
    /// their defaults (`mouse::reset_defaults`), on a second press.
    ResetControls,
    /// One of the trainer's options (`super::trainer`, an index into
    /// `crate::panels::f1::base::trainer::ACTIONS`): a switch, or an action Enter runs.
    Trainer(usize),
    /// One of the Trainer tab's sections (`crate::panels::f1::base::trainer::Section::ALL`' index, or Bound
    /// hotkeys), a card: Enter opens its page, back returns to the cards.
    TrainerFold(usize),
    /// Spawn's row of a class of vehicle (`crate::panels::f1::base::trainer::VEHICLE_CLASSES`' index): left and
    /// right pick one, Enter lists them and spawns the one taken.
    TrainerVehicle(usize),
    /// Don't tempt me: on (asked first) takes the Trainer tab away until `trainer.ini` has
    /// it off again.
    TrainerTempt,
    /// CONTROLLER BINDINGS: Enter, then a pad button takes the cursor to its row.
    PadFind,
    /// OTHER CONTROLLERS' MAP CONTROLLER BUTTONS: Enter asks for a generic pad's buttons
    /// one by one (kept in `controls.ini`); reset goes back to the pad's own layout.
    PadMap,
    /// A pad button's binding (`bindings::BUTTONS`' index): what it does, one of
    /// `bindings::ACTIONS`, kept in `settings.ini`'s `[controller]`.
    PadBind(usize),
}

struct Section {
    title: &'static str,
    items: Vec<Item>,
}

struct Tab {
    name: &'static str,
    sections: Vec<Section>,
}

/// The tested options' places: tab, then its sections and their keys. A
/// key that is not an option is passed over; `*style` is the menu's style.
const LAYOUT: &[(&str, &[(&str, &[&str])])] = &[
    // QUICK: the rows players change most, drawn as cards (each still in its own tab), then
    // the rows changed this session (`tabs`).
    (
        QUICK,
        &[("look.section.quick", &["+picture_preset", "resolution", "frame_rate", "+vsync", "upscaler", "upscaler_mode", "frame_generation", "+ray_tracing", "reflex"])],
    ),
    // Darner's F1 order: picture, screen effects, lighting, memory, frame
    // generation, display and info, stats panel, controls, tools.
    (
        "look.tab.picture",
        // Darner's Picture rows in Darner's order (`super::picture`): PRESETS, RESOLUTION, CONSOLE, ASPECT
        // RATIO, DLSS, FRAME RATE CAP, REFLEX, GPU, DLSS MODEL, SHARPEN AMOUNT,
        // SHARPENER, TEXTURE LOD BIAS; the base's own beside the Darner row
        // nearest them.
        &[
            ("look.section.presets", &["+picture_preset", "+vram_mode"]),
            (
                "look.section.output",
                &["resolution", "+aspect_ratio", "+ultrawide", "+ultrawide_scale", "+supersampling", "+stretch", "+pause_bars", "+cutscene_bars", "upscaler", "upscaler_mode", "scaling_mode", "frame_rate", "reflex", "frame_warp", "frame_warp_reach", "+adapter"],
            ),
            ("look.section.upscaler", &["+dlss_preset", "upscaler_sharpening", "+sharpener"]),
            ("look.section.detail", &["+mip_bias", "+aniso", "taa", "draw_distance", "car_detail_distance"]),
            ("look.section.world", &["crowd_density", "traffic_density"]),
            ("look.section.ray_tracing", &["+ray_tracing", "+ray_reconstruction", "+rr_preset", "+rr_raw", "+water_filter", "reflection_quality", "full_reflections", "+rt_far_objects", "+hw_rt_host", "+hw_rt_positions", "+hw_rt_compact"]),
        ],
    ),
    (
        "look.tab.effects",
        &[
            (
                "look.section.effects",
                &["+vignette", "+aim_vignette", "+darkening_strength", "+screen_gradient", "+screen_overlay", "+lens_flare", "+depth_of_field", "+heat_haze", "+fog_filter", "+weather"],
            ),
            ("look.section.blur", &["motion_blur", "motion_blur_limit", "motion_blur_scale"]),
        ],
    ),
    (
        "look.tab.lighting",
        &[(
            "look.section.image",
            &[
                "+light_estimate",
                "+shadow_lift",
                "exposure",
                "color_temperature",
                "gamma",
                "+neutral_probe",
                "+reflection_estimate",
                "+fog_cap",
                "+water_light",
                "+leave_out",
                "+repainted_textures",
                "+chroma_scrub",
                "+mirror_light",
            ],
        )],
    ),
    // Shadows: the ray-traced ones here, the title's own shadow settings (untested) under them.
    ("look.tab.shadows", &[("look.section.rt_shadows", &["+distant_rt_shadows"]), ("look.section.lighting", &["+sharp_shadows"])]),
    (
        "look.tab.memory",
        &[
            ("look.section.memory", &["+card_budget", "+stream_budget", "*heap", "+rebar", "+rrb", "nvapi_cvv"]),
            // Darner's Memory rows: its texture quality is the base's texture
            // detail (one row); the rest from `extra::STARTS`.
            ("look.section.copies", &["+wc_no_back", "+inplace_view", "+soft_views", "+texture_no_wait"]),
            ("look.section.texture_memory", &["texture_detail", "sharper_textures", "+texture_pass_budget"]),
            ("look.section.ram", &["+host_cache", "+ram_trim", "+pipeline_release", "+audio_heap_lock"]),
        ],
    ),
    (
        "look.tab.frames",
        &[
            ("look.section.generation", &["frame_generation", "frame_generator", "*fetch_xess", "stay_under_screen", "+fg_backend", "+fsr4_int8", "+cutscene_gate", "+movie_gate"]),
            ("look.section.compat", &["+mfg_unlocker", "+force_mfg_rtx40"]),
        ],
    ),
    (
        "look.tab.display",
        &[
            // Darner's order: what is on the screen, then the window, the start and the rest.
            ("look.section.indicators", &["+what_limits_fps", "+fps_line", "+panel_corner", "+advisor"]),
            ("look.section.hud", &["hud_placement", "hud_scale"]),
            ("look.section.language", &["language"]),
            ("look.section.output", &["+display_mode", "+monitor", "+vsync", "+hdr", "+hdr_paper_white", "+hdr_max_nits", "sync_interval", "+tearing", "+pace"]),
            ("look.section.start", &["+skip_intro", "+skip_start", "+dark_title"]),
            ("look.section.power", &["+keep_awake", "+pause_idle", "+record_side", "+cores"]),
            ("look.section.achievements", &["+achievements", "+pause_entries"]),
            ("look.section.screenshots", &["+screenshot_folder"]),
            ("look.section.sound", &["+dsp_gain"]),
        ],
    ),
    (
        "look.tab.stats",
        &[
            (
                "look.section.panels",
                &[
                    "+panel_shown",
                    "+building_notice",
                    "+perf_overlay",
                    "+stats_see",
                    "+stats_fps",
                    "+stats_game",
                    "+stats_picture",
                    "+stats_gpu",
                    "+stats_gpu_temp",
                    "+stats_memory",
                    "+stats_cpu",
                    "+stats_specs",
                    "+stats_graphs",
                    "+stats_cost",
                    "+panel_scale",
                    "+panel_opacity",
                    "+panel_color",
                ],
            ),
            ("look.section.panel_small", &["+panel_small_detail"]),
        ],
    ),
    (
        "look.tab.controls",
        &[
            // Darner's Controls page: CONTROLS, MOUSE AND KEYBOARD, MOUSE CAPTURE,
            // ENGLISH KEYBOARD; the mouse's rows with DIRECT MOUSE AIM and MAP KEY
            // SPEED; the pads' with OTHER CONTROLLERS and STADIA CONTROLLER; and
            // KEY BINDINGS' list (`fill_bindings`).
            (SHARE_CONTROLS, &[]),
            ("look.section.input", &["+controls", "*mnk", "+pc_controls", "+game_keyboard", "+mouse_capture", "+english_keyboard"]),
            (
                "look.section.mouse",
                &["+sensitivity", "+native_mouse", "+invert_y", "+lmb_melee", "+menu_mouse", "+wheel_invert",
                    "+mouse_linear_look", "+wheel_sensitivity", "+map_drag_invert", "+map_drag_sensitivity", "+map_key_speed"],
            ),
            (
                "look.section.camera",
                &[
                    "first_person",
                    "+view_notice",
                    "+view_key",
                    "first_person_fov",
                    "first_person_vehicle_fov",
                    "third_person_fov",
                    "third_person_vehicle_fov",
                    "+vehicle_auto_center",
                ],
            ),
            ("look.section.vehicle", &["*keyboard_driving", "+gas_rise", "+wheel_hold"]),
            ("look.section.binding_options", &["+bindings_only"]),
            (
                "look.section.pad",
                &[
                    "+prompts",
                    "+dualsense",
                    "+ds_link",
                    "+generic_pads",
                    "*pad_map",
                    "+hid_pads",
                    "+sc_haptics",
                    "+sc_gyro",
                ],
            ),
            (
                "look.section.dualsense",
                &[
                    "+ds_haptics", "+ds_haptics_boost", "+ds_triggers", "+ds_speed_limiter", "+ds_trigger_strength", "+ds_aim_trigger", "+ds_shoot_trigger", "+ds_brake_trigger",
                    "+ds_gas_trigger", "+ds_stiffness", "+ds_speaker", "+ds_speaker_volume", "+ds_phone", "+ds_police_radio", "+ds_mute_button", "+ds_lightbar",
                    "+ds_lightbar_first", "+ds_lightbar_second", "+ds_police_lights", "+ds_wanted_stars",
                ],
            ),
            (
                "look.section.touchpad",
                &[
                    "+ds_touchpad", "+ds_touch_speed", "+ds_touch_invert", "+ds_swipe_up", "+ds_swipe_down", "+ds_swipe_left", "+ds_swipe_right",
                    "+ds_swipe_up_hold", "+ds_swipe_down_hold", "+ds_swipe_left_hold", "+ds_swipe_right_hold",
                ],
            ),
            (
                "look.section.vibration",
                &[
                    "+vibration_strength",
                    "+trigger_vibration_strength",
                    "+vibration_game",
                    "+vibration_braking",
                    "+vibration_traction",
                    "+vibration_shifts",
                    "+vibration_damage",
                    "+vibration_crashes",
                    "+vibration_landings",
                ],
            ),
            (PAD_BINDINGS, &[]),
            ("look.section.key_strength", &["+lt_strength", "+rt_strength", "+strength_step"]),
            (BINDINGS, &[]),
        ],
    ),
    (
        "look.tab.tools",
        // What the menu does (profiles, export, preload, save...) is on the action bar under
        // every tab ([`entries`]), not here.
        &[
            ("look.section.mods", &["*homestead"]),
            ("look.section.menu", &["*benchmark", "*see", "*text", "+menu_layout", "+menu_graphs", "*show_trainer"]),
            ("look.section.folders", &["*home_folder", "*cache_folder", "*zip_logs"]),
            ("look.section.shaders", &["+preload_workers"]),
        ],
    ),
    // Darner's last tab (`super::advanced`), its rows in Darner's order.
    (
        "look.tab.advanced",
        &[
            ("look.section.ownership", &["+dlc_owned"]),
            (
                "look.section.renderer",
                &[
                    "+early_depth",
                    "+relay",
                    "+card_steps",
                    "+placed_fills",
                    "+narrow_barriers",
                    "+indirect_batch",
                    "+card_buffers_min_kb",
                    "+port_constants",
                    "+thin",
                    "+join_parts",
                    "+async_submit",
                    "+recording_threads",
                    "+bake_flush_narrow",
                ],
            ),
            ("look.section.title_fixes", &["+rain_range", "+record_guard", "+skip_title_asserts"]),
        ],
    ),
];

/// Streamlined categories shown in Fullscreen integrated mode (`Pause > Menu AndCity` or
/// `Start Menu > Opções`), omitting granular shadows/lighting/textures/debug tabs and
/// redundant Pause buttons (Conquistas, Mapa, Homestead) while keeping overlay mode untouched.
const FULLSCREEN_LAYOUT: &[(&str, &[(&str, &[&str])])] = &[
    (
        "look.tab.display",
        &[
            (
                "look.section.output",
                &[
                    "resolution",
                    "+aspect_ratio",
                    "+ultrawide",
                    "+ultrawide_scale",
                    "+display_mode",
                    "+monitor",
                    "+supersampling",
                    "+stretch",
                    "+pause_bars",
                    "+cutscene_bars",
                ],
            ),
            (
                "look.section.latency",
                &["+vsync", "sync_interval", "frame_rate", "reflex", "frame_warp", "frame_warp_reach"],
            ),
            ("look.section.hdr", &["+hdr", "+hdr_paper_white", "+hdr_max_nits"]),
            ("look.section.image", &["exposure", "gamma", "color_temperature", "hud_placement", "hud_scale"]),
        ],
    ),
    (
        "look.tab.picture",
        &[
            ("look.section.presets", &["+picture_preset", "+vram_mode"]),
            (
                "look.section.upscaler",
                &[
                    "upscaler",
                    "upscaler_mode",
                    "scaling_mode",
                    "+dlss_preset",
                    "upscaler_sharpening",
                    "+sharpener",
                ],
            ),
            (
                "look.section.dlss5",
                &[
                    "*neural_enabled",
                    "*neural_style",
                    "*neural_passes",
                    "neural_rendering_scale",
                ],
            ),
            (
                "look.section.generation",
                &["frame_generation", "frame_generator", "*fetch_xess", "stay_under_screen", "+mfg_unlocker", "+force_mfg_rtx40"],
            ),
            ("look.section.ray_tracing", &["+ray_tracing", "+ray_reconstruction", "+rr_preset", "+rr_raw", "+water_filter"]),
            ("look.section.world", &["crowd_density", "traffic_density", "draw_distance", "car_detail_distance"]),
            (
                "look.section.effects",
                &[
                    "+vignette",
                    "+aim_vignette",
                    "+darkening_strength",
                    "+screen_gradient",
                    "+screen_overlay",
                    "+lens_flare",
                    "+depth_of_field",
                    "+heat_haze",
                    "+fog_filter",
                    "motion_blur",
                ],
            ),
            ("look.section.advanced_graphics", &["*graphics_advanced"]),
        ],
    ),
    (
        "look.tab.controls",
        &[
            (SHARE_CONTROLS, &[]),
            ("look.section.input", &["+controls", "*mnk", "+pc_controls", "+game_keyboard", "+mouse_capture", "+english_keyboard"]),
            (
                "look.section.mouse",
                &["+sensitivity", "+native_mouse", "+invert_y", "+lmb_melee", "+menu_mouse", "+wheel_invert", "+mouse_linear_look"],
            ),
            (
                "look.section.camera",
                &[
                    "first_person",
                    "first_person_fov",
                    "first_person_vehicle_fov",
                    "third_person_fov",
                    "third_person_vehicle_fov",
                    "+view_notice",
                    "+view_key",
                    "+vehicle_auto_center",
                ],
            ),
            ("look.section.vehicle", &["*keyboard_driving", "+gas_rise", "+wheel_hold"]),
            (
                "look.section.pad",
                &["+prompts", "+dualsense", "+ds_link", "+generic_pads", "*pad_map", "+hid_pads"],
            ),
            ("look.section.dualsense", &["+ds_haptics", "+ds_triggers", "+ds_speed_limiter", "+ds_trigger_strength", "+ds_speaker", "+ds_lightbar", "+ds_touchpad"]),
            ("look.section.vibration", &["+vibration_strength", "+trigger_vibration_strength", "+vibration_game"]),
            (PAD_BINDINGS, &[]),
            ("look.section.key_strength", &["+lt_strength", "+rt_strength", "+strength_step"]),
            (BINDINGS, &[]),
        ],
    ),
    (
        "look.tab.saves",
        &[
            ("look.section.saves", &["*import_save", "*export_save", "*save_now"]),
            ("look.section.profiles", &["*add_player", "*switch_player"]),
        ],
    ),
    (
        "look.tab.game",
        &[
            ("look.section.language", &["language", "+skip_intro", "+skip_start", "*benchmark", "*auto_detect"]),
            ("look.section.gameplay", &["*show_trainer", "+building_notice"]),
            ("look.section.power", &["+cores"]),
            ("look.section.game_exit", &["*reset_all", "*restart", "*save_quit"]),
        ],
    ),
];

/// The section of KEY BINDINGS (Darner's): a row per control of
/// `mouse::CONTROLS`, filled in by [`fill_bindings`].
const BINDINGS: &str = "look.section.bindings";

/// CONTROLLER BINDINGS: FIND A BUTTON, then a row per pad button
/// (`bindings::BUTTONS`), filled in by [`fill_pad_bindings`].
const PAD_BINDINGS: &str = "look.section.pad_bindings";
/// The Controls page's first section: Import controls and Export controls (key bindings and
/// the controller's bindings and macros only), filled in by [`fill_share_controls`].
const SHARE_CONTROLS: &str = "look.section.share_controls";

fn fill_share_controls(tabs: &mut [Tab]) {
    for section in tabs.iter_mut().flat_map(|t| t.sections.iter_mut()).filter(|s| s.title == SHARE_CONTROLS) {
        section.items = vec![Item::ImportControls, Item::ExportControls];
    }
}

/// The Trainer tab's one section: the cards (a section each) and Don't tempt me; or, with a
/// section's page open, its rows under the section's name.
const TRAINER_OPTIONS: &str = "trainer.section.options";

fn trainer_rows() -> Vec<Item> {
    match super::trainer::page() {
        None => (0..=super::trainer::BOUND).map(Item::TrainerFold).chain(std::iter::once(Item::TrainerTempt)).collect(),
        Some(k) if super::trainer::is_spawn(k) => (0..super::trainer::vehicle_classes()).map(Item::TrainerVehicle).collect(),
        Some(k) if super::trainer::is_weapons(k) => super::trainer::weapon_classes()
            .chain(std::iter::once(super::trainer::loadout_row()))
            .map(Item::TrainerVehicle)
            .chain(super::trainer::fold_items(k).into_iter().map(Item::Trainer))
            .collect(),
        Some(k) => super::trainer::fold_items(k).into_iter().map(Item::Trainer).collect(),
    }
}

/// How many of the Trainer tab's rows are cards (the cards page; none on a section's).
fn trainer_cards() -> usize {
    if super::trainer::page().is_none() { super::trainer::BOUND + 1 } else { 0 }
}

/// How many leading Trainer items currently render as a 3-column card grid (never in fullscreen).
fn trainer_cards_for(s: &State, tab_name: &str) -> usize {
    if !s.menu.look.fullscreen && tab_name == TRAINER {
        trainer_cards()
    } else {
        0
    }
}

fn fill_pad_bindings(tabs: &mut [Tab]) {
    for section in tabs.iter_mut().flat_map(|t| t.sections.iter_mut()).filter(|s| s.title == PAD_BINDINGS) {
        section.items = std::iter::once(Item::PadFind).chain((0..bindings::BUTTONS.len()).map(Item::PadBind)).collect();
    }
}

/// How long FIND A BUTTON waits for a press.
const FIND_FOR: std::time::Duration = std::time::Duration::from_secs(10);

/// A pad button's name in the language shown.
fn pad_button_name(i: usize) -> String {
    t(&format!("look.padbind.button.{}", bindings::BUTTONS[i].key)).to_owned()
}

/// An action's name in the language shown.
fn pad_action_name(a: Action) -> String {
    match a {
        Action::Title => t("look.padbind.action.default").to_owned(),
        Action::Off => t("look.padbind.action.none").to_owned(),
        Action::Menu => t("look.padbind.action.menu").to_owned(),
        Action::StatsPanel => t("look.padbind.action.stats_panel").to_owned(),
        Action::FirstPerson => t("look.padbind.action.first_person").to_owned(),
        Action::Screenshot => t("look.padbind.action.screenshot").to_owned(),
        Action::Macro(m) => crate::panels::f1::base::core::i18n::format("look.padbind.action.macro", &[&(m + 1)]),
        Action::Pad(bit) => {
            let name = bindings::BUTTONS.iter().position(|b| b.bit == bit).map(pad_button_name).unwrap_or_default();
            crate::panels::f1::base::core::i18n::format("look.padbind.action.pad", &[&name])
        }
        Action::Trainer(k) => {
            let name = trainer_option(k).map_or_else(|| k.to_owned(), super::trainer::label);
            crate::panels::f1::base::core::i18n::format("look.padbind.action.trainer", &[&name])
        }
    }
}

/// Which of the trainer's options has that name.
fn trainer_option(key: &str) -> Option<usize> {
    crate::panels::f1::base::trainer::action_index(key)
}

/// The action that runs option `i`.
fn trainer_action(i: usize) -> Action {
    Action::Trainer(crate::panels::f1::base::trainer::ACTIONS[i].key)
}

/// Whether a pad's button, or some held together, run option `i`.
pub(super) fn has_pad_hotkey(i: usize) -> bool {
    !bindings::combos_of(trainer_action(i)).is_empty()
}

/// The index in `bindings::ACTIONS` of what button `i` is bound to.
fn pad_action_index(i: usize) -> usize {
    let now = bindings::binding(i);
    bindings::ACTIONS.iter().position(|&a| a == now).unwrap_or(0)
}

/// Button `i` bound to `bindings::ACTIONS[to]`: at once, and kept in `settings.ini`.
fn set_pad_binding(s: &mut State, i: usize, to: usize) {
    let Some(&action) = bindings::ACTIONS.get(to) else { return };
    if bindings::binding(i) == action || !super::file_again(s) {
        return;
    }
    bindings::set_binding(i, action);
    s.file.set_in(&bindings::key_of(i), &action.text(), bindings::SECTION);
    match super::save(&s.path, &s.file.text()) {
        Ok(()) => tracing::info!(
            "settings       menu: controller {} -> {} ({})",
            bindings::key_of(i),
            action.text(),
            s.path.display()
        ),
        Err(e) => s.menu.note = Some(crate::panels::f1::base::core::i18n::format("look.padbind.not_saved", &[&e])),
    }
}

/// Keeps `tab` pointed at the same named tab after toggling dynamic tabs like Trainer.
fn keep_tab_by_name(s: &mut State, name: Option<&'static str>, row: usize) {
    let updated = tabs(s);
    if let Some(name) = name
        && let Some(idx) = updated.iter().position(|t| t.name == name)
    {
        s.menu.look.tab = idx;
        s.menu.look.row.resize(updated.len(), 0);
        s.menu.look.row[idx] = row;
    }
}

/// Option `i`'s hotkeys as its row shows them: its pad combinations, then its key.
fn hotkey_shown(i: usize, playstation: bool) -> String {
    let pad = bindings::combos_of(trainer_action(i)).into_iter().map(|c| c.shown(playstation));
    let key = Some(crate::panels::f1::base::trainer::key(i)).filter(|&k| k != 0).map(|k| super::trainer::key_name(k).to_uppercase());
    pad.chain(key).collect::<Vec<_>>().join("  /  ")
}

/// What a hotkey is shown as.
fn hotkey_name(h: Hotkey) -> String {
    match h {
        Hotkey::Pad(c) => c.shown(crate::panels::f1::base::modules::gameinput::playstation_pad_present()),
        Hotkey::Key(k) => super::trainer::key_name(k),
    }
}

/// Darner's own keys: the menus and panels they open, never a trainer key.
const DARNERS_KEYS: [u8; 6] = [0x1B, 0x70, 0x72, 0x76, 0x79, 0x7A];

/// Who has `h` now, but option `i` (a locale-ready name), or why it cannot be had (`Err`).
fn hotkey_owner(h: Hotkey, i: usize) -> Result<Option<String>, String> {
    match h {
        Hotkey::Pad(c) => {
            if let Some(why) = bindings::refusal(c) {
                return Err(t(why).to_owned());
            }
            Ok(match bindings::bound_at(c) {
                Action::Title => None,
                Action::Trainer(k) if trainer_option(k) == Some(i) => None,
                Action::Trainer(k) => trainer_option(k).map(super::trainer::label),
                other => Some(pad_action_name(other)),
            })
        }
        Hotkey::Key(k) if k & 0xFF00 == 0 && DARNERS_KEYS.contains(&(k as u8)) => Err(t("trainer.combo.darner_key").to_owned()),
        Hotkey::Key(k) => Ok(crate::panels::f1::base::trainer::key_owner(k, i).map(super::trainer::label)),
    }
}

/// The Trainer tab's Set hotkey for option `i` (Triangle / Y, F or H on its row).
pub(super) fn start_capture(s: &mut State, i: usize) {
    s.menu.look.capture =
        Some(Capture { option: i, since: std::time::Instant::now(), wait: true, pad: 0, keys: Vec::new(), replace: None });
    // The menu's own pad bindings do not act while it listens.
    bindings::finding(true);
    s.menu.note = Some(crate::panels::f1::base::core::i18n::format("trainer.hotkey.prompt", &[&super::trainer::label(i)]));
}

fn stop_capture(s: &mut State, note: String) {
    s.menu.look.capture = None;
    bindings::finding(false);
    s.menu.note = Some(note);
}

/// Option `i`'s pad combinations all unbound (in force and in the file).
fn clear_pad_hotkeys(s: &mut State, i: usize) -> bool {
    if !super::file_again(s) {
        return false;
    }
    for c in bindings::combos_of(trainer_action(i)) {
        bindings::set(c, Action::Title);
        s.file.set_in(&c.key(), "default", bindings::SECTION);
    }
    true
}

/// `h` given to option `i` (its old one of the same kind let go), and saved: the note.
fn bind_hotkey(s: &mut State, i: usize, h: Hotkey) -> String {
    match h {
        Hotkey::Pad(c) => {
            if !clear_pad_hotkeys(s, i) {
                return s.menu.note.clone().unwrap_or_default();
            }
            let action = trainer_action(i);
            bindings::set(c, action);
            s.file.set_in(&c.key(), &action.text(), bindings::SECTION);
            if let Err(e) = super::save(&s.path, &s.file.text()) {
                return crate::panels::f1::base::core::i18n::format("look.padbind.not_saved", &[&e]);
            }
            tracing::info!("settings       trainer: {} = {}", c.key(), action.text());
        }
        Hotkey::Key(k) => {
            if let Err(e) = super::trainer::bind_key(&s.path, i, k) {
                return e;
            }
        }
    }
    crate::panels::f1::base::core::i18n::format("trainer.hotkey.bound", &[&super::trainer::label(i), &hotkey_name(h)])
}

/// What a poll's newly pressed input asks of Set hotkey.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    Nothing,
    Cancel,
    Clear,
    /// A lone title button: it needs a modifier.
    NeedsModifier,
    Set(Hotkey),
}

/// Reads one poll for Set hotkey: `pad` and `keys` held now, `pad_before` and
/// `keys_before` at the last poll (the bits are `bindings::BUTTONS`').
fn capture_step(pad: u32, pad_before: u32, keys: &[u8], keys_before: &[u8]) -> Asked {
    use crate::panels::f1::base::modules::gameinput::bindings::{BUTTONS, MODIFIERS};
    // A key: Esc cancels, Delete or Backspace clears, any other with the Ctrl, Shift, Alt held.
    if let Some(&vk) = keys.iter().find(|&&vk| !keys_before.contains(&vk) && crate::panels::f1::base::trainer::modifier_of(vk) == 0) {
        return match vk {
            0x1B => Asked::Cancel,
            0x2E | 0x08 => Asked::Clear,
            vk => Asked::Set(Hotkey::Key(u16::from(mouse::normalize_rebind_vk(vk)) | crate::panels::f1::base::trainer::modifiers_held(keys, vk))),
        };
    }
    let newly = pad & !pad_before;
    let is_modifier = |b: usize| MODIFIERS.iter().any(|&(m, _)| m == b);
    // The newest press that is no modifier (the touchpad's click over the View it gives).
    let Some(button) = (0..BUTTONS.len()).rev().find(|&b| newly & BUTTONS[b].bit != 0 && !is_modifier(b)) else {
        return Asked::Nothing;
    };
    let held_before = pad & !newly;
    let modifier = MODIFIERS.iter().position(|&(m, _)| held_before & BUTTONS[m].bit != 0);
    let combo = bindings::Combo { modifier, button };
    match (modifier, BUTTONS[button].key) {
        (None, "b") => Asked::Cancel,
        (None, "x") => Asked::Clear,
        _ if modifier.is_none() && bindings::refusal(combo).is_some() => Asked::NeedsModifier,
        _ => Asked::Set(Hotkey::Pad(combo)),
    }
}

/// One poll while Set hotkey listens: none when it does not, else whether the
/// menu is to be drawn again (and the press kept from it).
pub(super) fn capture_poll(s: &mut State, held: u32, raw_vks: &[u8], now: std::time::Instant) -> Option<bool> {
    let c = s.menu.look.capture.clone()?;
    let pad = bindings::raw_held();
    if now.duration_since(c.since) >= CAPTURE_FOR {
        stop_capture(s, t("trainer.hotkey.timeout").to_owned());
        return Some(true);
    }
    if c.wait {
        if pad == 0 && raw_vks.is_empty() && held & (CONFIRM | RESET_ALL) == 0 {
            s.menu.look.capture = Some(Capture { wait: false, pad: 0, keys: Vec::new(), ..c });
        }
        return Some(false);
    }
    let asked = capture_step(pad, c.pad, raw_vks, &c.keys);
    if let Some(live) = s.menu.look.capture.as_mut() {
        live.pad = pad;
        live.keys = raw_vks.to_vec();
    }
    let i = c.option;
    match asked {
        Asked::Nothing => Some(false),
        Asked::Cancel => {
            stop_capture(s, t("trainer.hotkey.cancelled").to_owned());
            Some(true)
        }
        Asked::Clear => {
            let written = clear_pad_hotkeys(s, i).then(|| super::save(&s.path, &s.file.text()).map_err(|e| e.to_string()));
            let note = match written.unwrap_or_else(|| Err(s.menu.note.clone().unwrap_or_default())).and_then(|()| super::trainer::bind_key(&s.path, i, 0)) {
                Ok(()) => crate::panels::f1::base::core::i18n::format("trainer.hotkey.cleared", &[&super::trainer::label(i)]),
                Err(e) => e,
            };
            stop_capture(s, note);
            Some(true)
        }
        Asked::NeedsModifier => {
            s.menu.note = Some(t("trainer.combo.needs_modifier").to_owned());
            Some(true)
        }
        Asked::Set(h) => match hotkey_owner(h, i) {
            Err(why) => {
                s.menu.note = Some(crate::panels::f1::base::core::i18n::format("trainer.hotkey.refused", &[&hotkey_name(h), &why]));
                Some(true)
            }
            Ok(Some(owner)) if c.replace != Some(h) => {
                if let Some(live) = s.menu.look.capture.as_mut() {
                    live.replace = Some(h);
                }
                s.menu.note = Some(crate::panels::f1::base::core::i18n::format("trainer.hotkey.taken", &[&hotkey_name(h), &owner]));
                Some(true)
            }
            Ok(_) => {
                let note = bind_hotkey(s, i, h);
                stop_capture(s, note);
                Some(true)
            }
        },
    }
}

/// H on a trainer option's row: Set hotkey, as Triangle / Y / F.
pub(super) fn hotkey_key(s: &mut State, fresh: &[u8]) -> bool {
    if !fresh.contains(&0x48) || s.menu.look.capture.is_some() || s.menu.look.bar.is_some() || s.menu.look.choosing.is_some() {
        return false;
    }
    let tabs = tabs(s);
    let tab = s.menu.look.tab.min(tabs.len() - 1);
    if tabs[tab].name != TRAINER {
        return false;
    }
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row.get(tab).copied().unwrap_or(0).min(list.len().saturating_sub(1));
    match list.get(at) {
        Some(&item @ Item::Trainer(i)) if not_ready(s, item).is_none() => {
            start_capture(s, i);
            true
        }
        _ => false,
    }
}

/// Whether MAP CONTROLLER BUTTONS is asking.
pub(super) fn mapping_now(s: &State) -> bool {
    s.menu.look.mapping.is_some()
}

/// MAP CONTROLLER BUTTONS starts: with a generic pad open, it asks for A first.
fn start_mapping(s: &mut State) {
    use crate::panels::f1::base::modules::gameinput::generic_count;
    if generic_count() == 0 {
        s.menu.note = Some(t("look.padmap.no_pad").to_owned());
        return;
    }
    let skip_dpad = crate::panels::f1::base::modules::gameinput::generic_has_hat();
    s.menu.look.mapping = Some(Mapping { step: 0, taken: [0; 20], wait: true, since: std::time::Instant::now(), skip_dpad });
    bindings::finding(true);
    s.menu.note = Some(map_prompt(0));
}

fn map_prompt(step: usize) -> String {
    crate::panels::f1::base::core::i18n::format("look.padmap.prompt", &[&MAP_STEPS[step], &(step + 1)])
}

/// The map's end: kept when anything was taken (`save`), the note given.
fn finish_mapping(s: &mut State, taken: [u16; 20], save: bool) {
    s.menu.look.mapping = None;
    bindings::finding(false);
    if !save || taken.iter().all(|&n| n == 0) {
        s.menu.note = Some(t("look.padmap.cancelled").to_owned());
        return;
    }
    let text = crate::panels::f1::base::modules::gameinput::generic_text_of(&taken);
    tracing::info!("controls       generic pad buttons mapped: {text}");
    s.menu.note = Some(match mouse::set_pad_buttons(Some(&text)) {
        Ok(_) if std::env::var_os("DARNER_PAD_BUTTONS").is_some() => crate::panels::f1::base::core::i18n::format("look.padmap.env_wins", &[&text]),
        Ok(_) => crate::panels::f1::base::core::i18n::format("look.padmap.done", &[&text]),
        Err(e) => crate::panels::f1::base::core::i18n::format("look.padmap.not_saved", &[&e]),
    });
}

/// One poll while MAP CONTROLLER BUTTONS asks: none when it does not; else whether the
/// menu needs drawing again. Each step waits for everything to be let go, then takes
/// the next generic pad button pressed (one already taken is refused); Backspace, or
/// [`MAP_SKIP_AFTER`] without a press, leaves the step empty; Enter keeps what was
/// taken and ends; Esc ends without keeping anything.
pub(super) fn map_poll(s: &mut State, raw_vks: &[u8], now: std::time::Instant) -> Option<bool> {
    let mut m = s.menu.look.mapping?;
    let pad = crate::panels::f1::base::modules::gameinput::generic_held();
    let step = map_step(&mut m, &pad, raw_vks, now);
    s.menu.look.mapping = Some(m);
    match step {
        MapStep::Waiting => Some(false),
        MapStep::Cancel => {
            finish_mapping(s, m.taken, false);
            Some(true)
        }
        MapStep::Done => {
            finish_mapping(s, m.taken, true);
            Some(true)
        }
        MapStep::Taken(other) => {
            s.menu.note = Some(crate::panels::f1::base::core::i18n::format("look.padmap.taken", &[&MAP_STEPS[other], &MAP_STEPS[m.step]]));
            Some(true)
        }
        MapStep::Next => {
            s.menu.note = Some(map_prompt(m.step));
            Some(true)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum MapStep {
    Waiting,
    Cancel,
    Done,
    /// The button pressed is already the one for that step.
    Taken(usize),
    Next,
}

/// [`map_poll`]'s steps on their own: `pad` the generic buttons held, `keys` the keys.
fn map_step(m: &mut Mapping, pad: &[u16], keys: &[u8], now: std::time::Instant) -> MapStep {
    if keys.contains(&0x1B) {
        return MapStep::Cancel;
    }
    if m.wait {
        if pad.is_empty() && keys.is_empty() {
            m.wait = false;
            m.since = now;
        }
        return MapStep::Waiting;
    }
    if keys.contains(&0x0D) {
        return MapStep::Done;
    }
    let number = if keys.contains(&0x08) || now.duration_since(m.since) >= MAP_SKIP_AFTER {
        0
    } else if let Some(&b) = pad.first() {
        if let Some(other) = m.taken.iter().position(|&n| n == b) {
            m.wait = true;
            return MapStep::Taken(other);
        }
        b
    } else {
        return MapStep::Waiting;
    };
    m.taken[m.step] = number;
    m.step += 1;
    if m.skip_dpad && MAP_DPAD.contains(&m.step) {
        m.step = MAP_DPAD.end;
    }
    m.wait = true;
    m.since = now;
    if m.step >= MAP_STEPS.len() { MapStep::Done } else { MapStep::Next }
}

/// FIND A BUTTON no longer waits (F1 closed, or it found one).
pub(super) fn stop_finding(s: &mut State) {
    s.menu.look.finding = None;
    // MAP CONTROLLER BUTTONS too (F1 closed): nothing is kept.
    s.menu.look.mapping = None;
    // Set hotkey too (F1 closed): nothing is bound.
    s.menu.look.capture = None;
    bindings::finding(false);
}

/// One poll while FIND A BUTTON waits: none when it does not; else whether it is over (a
/// button found, Esc, or [`FIND_FOR`] passed). It waits for everything to be let go, then
/// takes the cursor to the row of the next pad button pressed: the most particular of
/// what is down (the touchpad's click over the View it also gives).
pub(super) fn find_poll(s: &mut State, held: u32, raw_vks: &[u8], now: std::time::Instant) -> Option<bool> {
    let (wait, since) = s.menu.look.finding?;
    let down = bindings::raw_held();
    if raw_vks.contains(&0x1B) || now.duration_since(since) >= FIND_FOR {
        stop_finding(s);
        s.menu.note = Some(t("look.padbind.find.none").to_owned());
        return Some(true);
    }
    if wait {
        if down == 0 && held & CONFIRM == 0 {
            s.menu.look.finding = Some((false, since));
        }
        return Some(false);
    }
    let Some(i) = bindings::BUTTONS.iter().rposition(|b| down & b.bit != 0) else {
        return Some(false);
    };
    stop_finding(s);
    let tabs = tabs(s);
    let found = tabs.iter().enumerate().filter(|(_, tab)| tab.name != QUICK && tab.name != SEARCH).find_map(|(ti, tab)| {
        rows(tab).iter().position(|&item| item == Item::PadBind(i)).map(|ri| (ti, ri))
    });
    if let Some((ti, ri)) = found {
        s.menu.look.tab = ti;
        s.menu.look.row.resize(tabs.len().max(ti + 1), 0);
        s.menu.look.row[ti] = ri;
        s.menu.look.top = None;
        s.menu.look.bar = None;
    }
    s.menu.note = Some(crate::panels::f1::base::core::i18n::format("look.padbind.find.found", &[&pad_button_name(i)]));
    Some(true)
}

/// The rows of KEY BINDINGS' section: the key layout (the classic F10
/// Controls tab's profile), every control the keys and mouse buttons can be
/// put on, then the action that resets them all (its Reset defaults).
fn fill_bindings(tabs: &mut [Tab], profile: mouse::Profile) {
    for section in tabs.iter_mut().flat_map(|t| t.sections.iter_mut()).filter(|s| s.title == BINDINGS) {
        section.items = [Item::Profile, Item::KeybindPresets].into_iter()
            .chain(mouse::CONTROLS.iter().enumerate()
                .filter(|(_, meta)| mouse::supports_binding(profile, meta.key))
                .map(|(i, _)| Item::Bind(i)))
            .chain(std::iter::once(Item::ResetControls))
            .collect();
    }
}

/// The key layouts' names, in `mouse::Profile::ALL`'s order.
fn profile_name(p: mouse::Profile) -> &'static str {
    t(match p {
        mouse::Profile::Darner => "look.profile.darner",
        mouse::Profile::Classic => "look.profile.classic",
        mouse::Profile::Modern => "look.profile.modern",
        mouse::Profile::Custom => "look.profile.custom",
    })
}

fn profile_index() -> usize {
    mouse::Profile::ALL.iter().position(|&p| p == mouse::profile()).unwrap_or(0)
}

/// The key layout set (live, kept in `controls.ini`), as the classic tab does.
fn set_profile(s: &mut State, to: usize) {
    let p = mouse::Profile::ALL[to.min(mouse::Profile::ALL.len() - 1)];
    if p == mouse::profile() {
        return;
    }
    match mouse::set_profile(p) {
        Ok(path) => tracing::info!("settings       menu: key layout -> {} ({})", p.as_str(), path.display()),
        Err(e) => s.menu.note = Some(crate::panels::f1::base::core::i18n::format("look.mnk.not_saved", &[&e])),
    }
}

/// Whether MOUSE AND KEYBOARD is fixed by what goes first: `DARNER_CONTROLS`
/// (pad or mnk) or `DARNER_MNK`.
fn mnk_fixed() -> Option<&'static str> {
    if mouse::controls_mode() != mouse::ControlsMode::Auto {
        Some("DARNER_CONTROLS")
    } else if std::env::var_os("DARNER_MNK").is_some_and(|v| !v.is_empty()) && !super::by_menu("DARNER_MNK") {
        Some("DARNER_MNK")
    } else {
        None
    }
}

/// A control's keys as KEY BINDINGS shows them: none in the language shown.
fn binding_shown(control: usize) -> String {
    let shown = mouse::format_binding(mouse::CONTROLS[control].key);
    if shown == "(unbound)" { t("look.bind.none").to_owned() } else { shown }
}

/// The untested options' tabs, by their keys.
const UNTESTED_TABS: [&str; 4] = ["look.tab.quality", "look.tab.shadows", "look.tab.textures", "look.tab.water"];

/// The Darner tab each group of untested options sits in (as [`UNTESTED_TABS`]): the
/// title's quality settings under Picture, its shadows and water under Lighting, its
/// textures under Memory (where Darner keeps texture quality), each a section of its own
/// named by the group.
const UNTESTED_INTO: [&str; 4] = ["look.tab.picture", "look.tab.shadows", "look.tab.memory", "look.tab.lighting"];

/// The trainer's tab (`super::trainer`).
const TRAINER: &str = "look.tab.trainer";
const ONLINE: &str = "online.tab";
pub(super) const MAP: &str = "look.tab.map";
/// The trainer tab's credit line: Darner's trainer is a small part of worldsmith's.
const TRAINER_CREDIT: &str = "Based on worldsmith by worldsmithh (git.gtahub.st/WorldSmith/WorldSmithTrainerVI). \
    For a full trainer, we recommend using theirs.";
/// The same credit line in Chinese, keeping the attribution name and link.
const TRAINER_CREDIT_ZH: &str = "基于 worldsmith by worldsmithh（git.gtahub.st/WorldSmith/WorldSmithTrainerVI）制作。完整版修改器推荐使用他们的作品。";

/// The QUICK tab, first: its first section's rows drawn as cards.
const QUICK: &str = "look.tab.quick";
/// The search's results: a tab after the others, shown while the box is open.
const SEARCH: &str = "look.tab.search";
/// The results' section (its heading says how many match).
const RESULTS: &str = "look.section.results";

fn untested_tab(key: &str) -> usize {
    if key.contains("shadow") || key.starts_with("rt_") {
        1
    } else if key.starts_with("water") || key.starts_with("volumetrics") {
        3
    } else if key.starts_with("tex_")
        || key.contains("lod")
        || key.contains("texture")
        || key.contains("mip")
        || key.contains("cull")
        || key.contains("decoration")
        || key == "object_detail_distance"
    {
        2
    } else {
        0
    }
}

/// Curated extra graphics options revealed inside `look.tab.picture` when `*graphics_advanced` is expanded.
const FULLSCREEN_GRAPHICS_ADVANCED: &[(&str, &[&str])] = &[
    (
        "look.section.rt_shadows",
        &[
            "+distant_rt_shadows",
            "rt_directional_shadows",
            "rt_dynamic_shadows",
            "rt_lod_light_shadows",
            "rt_local_shadows",
        ],
    ),
    (
        "look.section.lighting",
        &[
            "lighting_quality",
            "global_illumination_quality",
            "reflection_quality",
            "full_reflections",
            "+rt_far_objects",
            "+reflection_estimate",
            "+light_estimate",
            "shadow_soft_shadows",
            "directional_shadow_quality",
            "local_shadow_quality",
            "+sharp_shadows",
            "volumetrics_quality",
            "volumetrics_lighting_quality",
        ],
    ),
    (
        "look.section.world_distance",
        &[
            "object_detail_distance",
            "grass_lod",
            "imposter_quality",
            "small_cull_threshold",
            "vehicle_lod_bias",
            "vehicle_hd_count",
        ],
    ),
    (
        "look.section.geometry_render",
        &[
            "tessellation",
            "tree_tessellation_enabled",
            "tree_quality",
            "pom_quality",
            "deepsurface_quality",
            "particle_quality",
            "decal_quality",
            "damage_models_enabled",
            "subsurface_scatter_quality",
            "alpha_transmission",
            "bvh_quality",
            "vrs_enabled",
            "async_compute_enabled",
            "transfer_queues_enabled",
        ],
    ),
    (
        "look.section.water",
        &[
            "water_quality",
            "water_simulation_quality",
            "water_surface_wave_sim_quality",
            "water_tessellation_quality",
            "water_lighting_quality",
            "water_reflection_ssr",
            "water_reflection_res_x",
            "water_reflection_res_y",
        ],
    ),
    (
        "look.section.texture_memory",
        &[
            "texture_quality",
            "texture_detail",
            "sharper_textures",
            "texture_streaming_quality",
            "+aniso",
            "+mip_bias",
            "texture_level_bias",
        ],
    ),
];

/// Builds sections for a layout table, sharing key resolution across base and expandable sections.
fn build_layout_sections(
    s: &State,
    sections: &[(&'static str, &[&'static str])],
    placed: &mut [bool],
) -> Vec<Section> {
    let find = |key: &str| s.opts.iter().position(|o| o.def.key == key);
    sections
        .iter()
        .map(|(title, keys)| Section {
            title,
            items: keys
                .iter()
                .filter_map(|&k| {
                    if k == "*see" {
                        return Some(Item::See);
                    }
                    if k == "*text" {
                        return Some(Item::Text);
                    }
                    if k == "*fetch_xess" {
                        let picked = opt_of(s, "frame_generator").and_then(value_of) == Some(5.0);
                        return (picked && crate::render::xess::to_fetch()).then_some(Item::Restart("look.fetch_xess"));
                    }
                    if k == "*heap" {
                        return Some(Item::Heap);
                    }
                    if let Some(item) = tools_item(k) {
                        return Some(item);
                    }
                    if k == "*keyboard_driving" {
                        return Some(Item::KeyboardDriving);
                    }
                    if k == "*mnk" {
                        return Some(Item::Mnk);
                    }
                    if k == "*pad_map" {
                        return Some(Item::PadMap);
                    }
                    if let Some(key) = k.strip_prefix('+') {
                        if key == "ultrawide_scale" && !crate::engine::budget::wide() {
                            return None;
                        }
                        if !hdr_visible(s, key) {
                            return None;
                        }
                        return super::extra::start(key).map(Item::Start);
                    }
                    if k == "*console" {
                        return Some(Item::Console);
                    }
                    let o = find(k).filter(|&o| matches!(s.opts[o].def.page, Page::Picture | Page::Untested))?;
                    placed[o] = true;
                    if matches!(k, "hud_placement" | "hud_scale") && crate::engine::budget::wide() {
                        return None;
                    }
                    if (k == "frame_warp" || k == "frame_warp_reach")
                        && !s.menu.look.fullscreen
                        && !crate::panels::f1::base::gpu::dlss::framewarp::offered()
                    {
                        return None;
                    }
                    Some(Item::Opt(o))
                })
                .collect(),
        })
        .collect()
}

/// Shared layout builder used by both Fullscreen Menu AndCity and classic Overlay mode.
fn build_layout_tabs(
    s: &State,
    layout: &[(&'static str, &[(&'static str, &[&'static str])])],
    placed: &mut [bool],
) -> Vec<Tab> {
    layout
        .iter()
        .map(|(name, sections)| Tab {
            name,
            sections: build_layout_sections(s, sections, placed),
        })
        .collect()
}

/// Inserts Online and optional Trainer tabs and filters control sections for the active input mode.
fn finalize_tabs(s: &State, tabs: &mut Vec<Tab>, include_map: bool) {
    let after_controls = tabs.iter().position(|t| t.name == "look.tab.controls").map_or(tabs.len(), |i| i + 1);
    if !crate::panels::f1::base::trainer::locked() {
        let title = super::trainer::page().map_or(TRAINER_OPTIONS, super::trainer::section_key);
        tabs.insert(after_controls, Tab { name: TRAINER, sections: vec![Section { title, items: trainer_rows() }] });
    }
    let after_trainer = tabs
        .iter()
        .position(|t| t.name == TRAINER)
        .or_else(|| tabs.iter().position(|t| t.name == "look.tab.controls"))
        .map_or(tabs.len(), |i| i + 1);
    tabs.insert(
        after_trainer,
        Tab {
            name: ONLINE,
            sections: vec![Section { title: online::section(online::page()), items: online::rows(&s.path).into_iter().map(Item::Online).collect() }],
        },
    );
    if include_map {
        tabs.insert(
            after_trainer + 1,
            Tab { name: MAP, sections: vec![Section { title: crate::map::section_title(), items: crate::map::rows().into_iter().map(Item::Map).collect() }] },
        );
    }
    fill_bindings(tabs, mouse::profile());
    fill_pad_bindings(tabs);
    if s.menu.look.search.is_none() {
        let mode = menu::value(s, "controls").or_else(|| std::env::var("DARNER_CONTROLS").ok()).unwrap_or_default();
        let (no_keys, no_pad) = match mode.trim() {
            "pad" | "dualsense" => (true, false),
            "mnk" => (false, true),
            _ => (s.menu.look.pad, false),
        };
        if let Some(controls) = tabs.iter_mut().find(|t| t.name == "look.tab.controls") {
            for sec in &mut controls.sections {
                sec.items.retain(|&item| !super::base::ready::left_out(item));
            }
            controls.sections.retain(|sec| !sec.items.is_empty() || sec.title == SHARE_CONTROLS);
            controls.sections.retain(|sec| {
                let keys = matches!(sec.title, BINDINGS | "look.section.mouse" | "look.section.key_strength" | "look.section.binding_options");
                let pad = matches!(sec.title, PAD_BINDINGS | "look.section.pad" | "look.section.vibration");
                !(keys && no_keys || pad && no_pad)
            });
        }
    }
    fill_share_controls(tabs);
}

/// The tabs with the options there are, every option in one of them.
fn tabs(s: &State) -> Vec<Tab> {
    let mut placed = vec![false; s.opts.len()];
    if s.menu.look.fullscreen {
        let mut tabs = build_layout_tabs(s, FULLSCREEN_LAYOUT, &mut placed);
        if (s.menu.look.graphics_advanced || s.menu.look.search.is_some())
            && let Some(picture) = tabs.iter_mut().find(|t| t.name == "look.tab.picture")
        {
            picture.sections.extend(build_layout_sections(s, FULLSCREEN_GRAPHICS_ADVANCED, &mut placed));
        }
        finalize_tabs(s, &mut tabs, false);
        for t in &mut tabs {
            t.sections.retain(|sec| !sec.items.is_empty());
        }
        tabs.retain(|t| !t.sections.is_empty());
        if let Some(words) = &s.menu.look.search {
            let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
            let mut found = Vec::new();
            for t in &tabs {
                for section in &t.sections {
                    for &item in &section.items {
                        if !found.contains(&item) && named(&words, || format!("{} {}", label_of(s, item), t_section(section.title))) {
                            found.push(item);
                        }
                    }
                }
            }
            tabs.push(Tab { name: SEARCH, sections: vec![Section { title: RESULTS, items: found }] });
        }
        return tabs;
    }
    let mut tabs = build_layout_tabs(s, LAYOUT, &mut placed);
    let after_picture = tabs.iter().position(|t| t.name == "look.tab.picture").map_or(1, |i| i + 1);
    tabs.insert(after_picture, Tab {
        name: "DLSS 5",
        sections: vec![Section {
            title: "Neural rendering",
            items: neural::rows().map(Item::Neural).collect(),
        }],
    });
    finalize_tabs(s, &mut tabs, true);
    // Tested options this layout does not name: under "Other" in the first tab.
    let other: Vec<Item> = (0..s.opts.len())
        .filter(|&o| !placed[o] && s.opts[o].def.page == Page::Picture)
        .map(Item::Opt)
        .collect();
    if let Some(picture) = tabs.iter_mut().find(|t| t.name == "look.tab.picture") {
        picture.sections.push(Section { title: "look.section.other", items: other });
    }
    let mut untested: Vec<Vec<Item>> = vec![Vec::new(); UNTESTED_TABS.len()];
    for (o, opt) in s.opts.iter().enumerate() {
        if opt.def.page == Page::Untested && !placed[o] {
            untested[untested_tab(opt.def.key)].push(Item::Opt(o));
        }
    }
    for ((title, into), items) in UNTESTED_TABS.iter().zip(UNTESTED_INTO).zip(untested) {
        match tabs.iter_mut().find(|t| t.name == into) {
            Some(tab) => tab.sections.push(Section { title, items }),
            None => tabs.push(Tab { name: title, sections: vec![Section { title, items }] }),
        }
    }
    for t in &mut tabs {
        t.sections.retain(|s| !s.items.is_empty());
    }
    tabs.retain(|t| !t.sections.is_empty());
    if !s.menu.look.expert {
        // Preserve each section and its settings, including dynamically populated bindings.
        let mut pages: Vec<Tab> = Vec::new();
        for page in tabs {
            let name = match page.name {
                "look.tab.effects" | "look.tab.lighting" | "look.tab.shadows"
                | "look.tab.frames" | "look.tab.memory" => "look.tab.picture",
                "look.tab.stats" => "look.tab.display",
                "look.tab.tools" => "look.tab.advanced",
                other => other,
            };
            if let Some(group) = pages.iter_mut().find(|g| g.name == name) {
                group.sections.extend(page.sections);
            } else {
                pages.push(Tab { name, sections: page.sections });
            }
        }
        let order = [QUICK, "look.tab.picture", "DLSS 5", "look.tab.controls", "look.tab.display", "look.tab.advanced", TRAINER, ONLINE, MAP];
        pages.sort_by_key(|p| order.iter().position(|&k| k == p.name).unwrap_or(order.len()));
        tabs = pages;
    }
    // Search keeps the full catalog. Outside search, keep specialized controls in Expert.
    if !s.menu.look.expert && s.menu.look.search.is_none() {
        for page in &mut tabs {
            if page.name == "look.tab.controls" {
                for section in &mut page.sections {
                    section.items.retain(|i| !matches!(*i, Item::Start(n) if super::extra::FINE.contains(&super::extra::STARTS[n].key)));
                }
            }
            if !matches!(page.name,"look.tab.picture"|"look.tab.advanced"|"DLSS 5") {continue}
            for section in &mut page.sections {
                section.items.retain(|i|match *i {
                    Item::Opt(o)=>simple(s.opts[o].def.key)&&!unused(s,&s.opts[o]),
                    Item::Start(n)=>matches!(super::extra::STARTS[n].key,
                        "picture_preset"|"vram_mode"|"aspect_ratio"|"ultrawide"|"ultrawide_scale"|"ray_tracing"|"ray_reconstruction"|"sharpener"|"shadow_lift"
                        // The menu's own layout: never only in Expert, or a column with its
                        // switch out of reach leaves no way back (anth_iv, 12-17).
                        |"menu_layout"|"menu_graphs")
                        // (Without it such a card makes no DLSS frames, or 2x at the most.)
                        || super::extra::STARTS[n].key == "mfg_unlocker" && crate::render::mfg::is_for_this_card(),
                    Item::Neural(_)=>true,
                    Item::Heap=>false,
                    _=>true,
                });
            }
            page.sections.retain(|sec|!sec.items.is_empty());
            if page.sections.is_empty(){page.sections.push(Section{title:"look.section.presets",items:vec![Item::Text,Item::See]});}
        }
    }
    // QUICK's second part: the rows changed this session that are not cards already.
    if let Some(quick) = tabs.iter_mut().find(|t| t.name == QUICK) {
        if let Some(first) = quick.sections.first_mut() {
            first.items.insert(6.min(first.items.len()), Item::Neural("enabled"));
        }
        let cards: Vec<Item> = quick.sections.first().map(|s| s.items.clone()).unwrap_or_default();
        if crate::mods::homestead_loaded() {
            quick.sections.push(Section { title: "look.section.mods", items: vec![Item::Homestead] });
        }
        let pinned:Vec<_>=studio::pins(s).iter().copied().filter(|i|!cards.contains(i)).collect();
        if !pinned.is_empty(){quick.sections.push(Section{title:"look.simple.favorites",items:pinned.clone()});}
        let recent: Vec<Item> = RECENT.lock().unwrap_or_else(|e| e.into_inner()).iter().copied().filter(|i| !cards.contains(i) && !pinned.contains(i)).collect();
        if !recent.is_empty() {
            quick.sections.push(Section { title: "look.section.recent", items: recent });
        }
    }
    // The search's results: every row whose name has all the words typed, once, in the
    // order of the tabs (not QUICK's copies). The English names count too: a language typed
    // through an input method (Chinese, Japanese, Korean) reaches the box as plain letters.
    if let Some(words) = &s.menu.look.search {
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        let mut found: Vec<Item> = Vec::new();
        for t in tabs.iter().filter(|t| t.name != QUICK) {
            for section in &t.sections {
                for &item in &section.items {
                    if !found.contains(&item) && named(&words, || format!("{} {}", label_of(s, item), t_section(section.title))) {
                        found.push(item);
                    }
                }
            }
        }
        // The trainer's options too, their section's page open or not: by name, section and hotkey.
        for (i, d) in crate::panels::f1::base::trainer::ACTIONS.iter().enumerate().filter(|&(i, _)| !crate::panels::f1::base::trainer::locked() && !crate::panels::f1::base::trainer::in_group(i)) {
            let name = || format!("{} {} {}", super::trainer::label(i), t(d.section.locale_key()), hotkey_shown(i, false));
            if !found.contains(&Item::Trainer(i)) && named(&words, name) {
                found.push(Item::Trainer(i));
            }
        }
        tabs.push(Tab { name: SEARCH, sections: vec![Section { title: RESULTS, items: found }] });
    }
    tabs
}

/// Whether the search's `words` (small letters) are all in `name`, in the language shown or
/// all in English; no words, no match.
fn named(words: &[String], name: impl Fn() -> String) -> bool {
    use crate::panels::f1::base::core::i18n;
    let has = |name: String| {
        let name = name.to_lowercase();
        words.iter().all(|w| name.contains(w.as_str()))
    };
    !words.is_empty() && (has(name()) || (i18n::language() != "en" && has(i18n::in_english(&name))))
}

/// The letter a key puts in the search box: the keyboard layout's own where it is a letter
/// or a digit (Cyrillic, umlauts), else the key's plain one.
fn search_letter(vk: u8) -> Option<char> {
    let plain = match vk {
        0x30..=0x39 | 0x41..=0x5A => Some((vk as char).to_ascii_lowercase()),
        0x60..=0x69 => Some((b'0' + (vk - 0x60)) as char),
        0x20 => Some(' '),
        0xBD | 0x6D => Some('-'),
        _ => None,
    };
    let own = if matches!(vk, 0x41..=0x5A | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2) { textbox::typed(vk) } else { None };
    own.filter(|c| c.is_alphanumeric()).and_then(|c| c.to_lowercase().next()).or(plain)
}

/// A section's heading in the language shown (the untested groups are named by tab keys).
fn t_section(title: &'static str) -> &'static str {
    t(title)
}

/// Which page is shown.
#[cfg(test)]
pub(super) fn page_now(s: &State) -> usize {
    s.menu.look.tab
}

/// Whether the settings advisor (or another page of the tools) is open.
#[cfg(test)]
pub(super) fn tools_open(s: &State) -> bool {
    studio::active(s)
}

/// What is in the search box, if it is open.
#[cfg(test)]
pub(super) fn searched(s: &State) -> Option<String> {
    s.menu.look.search.clone()
}

/// The names of the rows the search has found.
#[cfg(test)]
pub(super) fn found(s: &State) -> Vec<String> {
    let all = tabs(s);
    let results = all.iter().find(|tab| tab.name == SEARCH);
    results.iter().flat_map(|tab| &tab.sections).flat_map(|section| &section.items).map(|&item| label_of(s, item)).collect()
}

/// Every row that does nothing here: its page, its name and why.
#[cfg(test)]
pub(super) fn dim_rows(s: &State) -> Vec<(String, String, &'static str)> {
    let of = |tab: &Tab| -> Vec<_> {
        let items = tab.sections.iter().flat_map(|section| &section.items);
        items.filter_map(|&item| Some((t(tab.name).to_owned(), label_of(s, item), not_ready(s, item)?))).collect()
    };
    tabs(s).iter().flat_map(of).collect()
}

/// A row's name as the list shows it (for the search).
fn label_of(s: &State, item: Item) -> String {
    match item {
        Item::Opt(o) => menu::setting_label(s.opts[o].def).to_owned(),
        Item::Start(i) => super::extra::words(super::extra::STARTS[i].key, "label").to_owned(),
        Item::Bind(i) => t(&mouse::name_key(mouse::CONTROLS[i].key)).to_owned(),
        Item::Text => t("look.text.label").to_owned(),
        Item::GraphicsAdvanced => t("look.graphics_advanced.label").to_owned(),
        Item::ShowTrainer => t("look.show_trainer.label").to_owned(),
        Item::Neural(k) => neural::label(k),
        Item::Online(r) => online::label(&s.path, r),
        Item::Map(r) => crate::map::label(r),
        Item::Trainer(i) => super::trainer::label(i),
        Item::TrainerFold(k) => super::trainer::fold_label(k),
        Item::TrainerVehicle(c) => super::trainer::class_label(c),
        Item::TrainerTempt => t("trainer.tempt.label").to_owned(),
        Item::Heap => t("look.heap.label").to_owned(),
        Item::See => t("look.see.label").to_owned(),
        Item::Console => t("look.console.label").to_owned(),
        Item::KeyboardDriving => t("controls.keyboard_driving.label").to_owned(),
        Item::Mnk => t("look.mnk.label").to_owned(),
        Item::Profile => t("look.profile.label").to_owned(),
        Item::ResetControls => t("look.reset_controls.label").to_owned(),
        Item::PadFind => t("look.padbind.find.label").to_owned(),
        Item::PadMap => t("look.padmap.label").to_owned(),
        Item::PadBind(i) => pad_button_name(i),
        Item::Folder(cache) => t(if cache { "look.cache_folder.label" } else { "look.home_folder.label" }).to_owned(),
        item => action_key(item).map(|key| t(&format!("{key}.label")).to_owned()).unwrap_or_default(),
    }
}

/// Whether the search box is open (its letters are not the menu's keys then).
pub(super) fn searching(s: &State) -> bool {
    s.menu.look.search.is_some()
}

/// The keys pressed this poll (down now, not at the last), for the search box: '/' opens
/// it; while open, letters, digits and spaces type, Backspace takes one back and Esc
/// closes it. Whether the menu is to be painted again.
pub(super) fn search_input(s: &mut State, pressed: &[u8]) -> bool {
    if s.menu.look.choosing.is_some() || s.menu.look.asking() || super::tools::list_open() {
        return false;
    }
    let Some(mut words) = s.menu.look.search.clone() else {
        if pressed.iter().any(|&vk| vk == 0xBF || vk == 0x6F) {
            s.menu.look.shortcut = None;
            s.menu.look.search_from = s.menu.look.tab;
            s.menu.look.search = Some(String::new());
            s.menu.look.tab = tabs(s).len() - 1;
            s.menu.look.row.resize(s.menu.look.tab + 1, 0);
            s.menu.look.row[s.menu.look.tab] = 0;
            s.menu.look.top = None;
            return true;
        }
        return false;
    };
    // A tab clicked while searching: the search is left for it.
    let results = tabs(s).len() - 1;
    if s.menu.look.tab != results {
        s.menu.look.search = None;
        return true;
    }
    let mut changed = false;
    for &vk in pressed {
        let typed = match vk {
            0x1B => {
                s.menu.look.search = None;
                s.menu.look.tab = s.menu.look.search_from;
                s.menu.look.top = None;
                return true;
            }
            0x08 => {
                changed |= words.pop().is_some();
                continue;
            }
            _ => match search_letter(vk) {
                Some(c) => c,
                None => continue,
            },
        };
        changed |= into_search(&mut words, typed);
    }
    if changed {
        search_for(s, words);
    }
    changed
}

/// One more letter for the search box, if there is room.
fn into_search(words: &mut String, letter: char) -> bool {
    let room = words.chars().count() < 32;
    if room {
        words.push(letter);
    }
    room
}

/// The search box has these words now: its first result is picked.
fn search_for(s: &mut State, words: String) {
    s.menu.look.search = Some(words);
    let results = tabs(s).len() - 1;
    s.menu.look.tab = results;
    s.menu.look.row.resize(results + 1, 0);
    s.menu.look.row[results] = 0;
    s.menu.look.top = None;
}

/// Words the player's input method (Chinese, Japanese, Korean) has finished: they go into
/// the text box or the search box, whichever is open. Whether the menu is to be painted again.
pub(super) fn typed(s: &mut State, text: &str) -> bool {
    if let Some(tb) = s.menu.look.typing.as_mut() {
        return text.chars().fold(false, |any, c| tb.push(c) | any);
    }
    if s.menu.look.choosing.is_some() || s.menu.look.asking() || super::tools::list_open() {
        return false;
    }
    let Some(mut words) = s.menu.look.search.clone() else { return false };
    let mut changed = false;
    for c in text.chars().filter(|c| !c.is_control()).flat_map(char::to_lowercase) {
        // (An input method's space is as wide as its letters.)
        changed |= into_search(&mut words, if c.is_whitespace() { ' ' } else { c });
    }
    if changed {
        search_for(s, words);
    }
    changed
}

/// The note of a `STARTS` row this build cannot act on yet (Darner's feature not in it):
/// shown dimmed, with the note in place of its help; none for a row that works.
/// Lighting rows that do nothing with the ray tracing the menu shows are dimmed too, live:
/// they open as soon as the Ray tracing row is set OFF.
fn waiting(s: &State, i: usize) -> Option<&'static str> {
    let key = super::extra::STARTS[i].key;
    if key == "ds_speed_limiter" {
        let triggers = super::extra::start("ds_triggers")?;
        let shown = super::extra::STARTS[triggers].values.get(super::extra::shown(s, triggers))?.0;
        return (shown == "0").then_some("look.start.ds_speed_limiter.needs_triggers");
    }
    if super::base::ready::start(key) {
        return None;
    }
    if let Some(why) = not_ready(s, Item::Start(i)) {
        return Some(why);
    }
    if super::advanced::waiting(i) {
        return Some("look.start.waiting");
    }
    let key = super::extra::STARTS[i].key;
    super::extra::not_in_build(key)
        .or_else(|| super::lighting::locked_note(key))
        .or_else(|| super::lighting::rays_note(s, key))
}

#[test]
fn aspect_ratio_remains_unlocked_for_all_resolutions_and_console_presets() {
    let aspect_idx = super::extra::start("aspect_ratio").expect("aspect_ratio row exists");
    for small in [false, true] {
        for res in [None, Some("1920x1080"), Some("2560x1080"), Some("2560x1440"), Some("3840x2160")] {
            let mut opts: Vec<super::Opt> = super::SETTINGS
                .iter()
                .map(|def| {
                    let wanted = if def.key == "resolution" {
                        res.and_then(|v| super::parse(def, v).flatten())
                    } else {
                        None
                    };
                    super::Opt { def, wanted, running: wanted, title: None, env: None, ready: true }
                })
                .collect();
            let mut m = super::menu::Menu::default();
            let mut map = std::collections::BTreeMap::new();
            map.insert("console".to_owned(), if small { "series-s" } else { "series-x" }.to_owned());
            map.insert("aspect_ratio".to_owned(), "16:9".to_owned());
            m.values = Some(map);
            let s = State {
                file: super::file::File::parse(""),
                path: std::path::PathBuf::from("settings.ini"),
                opts: std::mem::take(&mut opts),
                menu: m,
                live: true,
            };
            assert_eq!(waiting(&s, aspect_idx), None, "small={small} res={res:?}");
            assert!(values_of(&s, &Item::Start(aspect_idx)).is_some(), "small={small} res={res:?}");
        }
    }
}

/// Darner's Tools and Fullscreen Save/System rows by their `LAYOUT` / `FULLSCREEN_LAYOUT` keys.
fn tools_item(key: &str) -> Option<Item> {
    Some(match key {
        "*homestead" => return crate::mods::homestead_loaded().then_some(Item::Homestead),
        "*home_folder" => Item::Folder(false),
        "*cache_folder" => Item::Folder(true),
        "*zip_logs" => Item::ZipLogs,
        "*import_save" => Item::ImportSave,
        "*export_save" => Item::ExportSave,
        "*save_now" => Item::SaveNow,
        "*save_quit" => Item::SaveQuit,
        "*reset_all" => Item::ResetAll,
        "*auto_detect" => Item::AutoDetect,
        "*add_player" => Item::AddPlayer,
        "*switch_player" => Item::SwitchPlayer,
        "*restart" => Item::Restart("look.save_restart"),
        "*neural_enabled" => Item::Neural("enabled"),
        "*neural_style" => Item::Neural("style"),
        "*neural_passes" => Item::Neural("passes"),
        "*graphics_advanced" => Item::GraphicsAdvanced,
        "*show_trainer" => Item::ShowTrainer,
        // (Else only behind T, Tools, where nobody looks for it and the search does not go.)
        "*benchmark" => Item::Benchmark,
        _ => return None,
    })
}

/// The label, value and help key prefix of a Darner Tools action.
fn tools_action(item: Item) -> Option<&'static str> {
    Some(match item {
        Item::ResetAll => "look.reset_all",
        Item::ExportSave => "look.export_save",
        Item::ImportSave => "look.import_save",
        Item::ExportControls => "look.share.export_controls",
        Item::ImportControls => "look.share.import_controls",
        Item::KeybindPresets => "look.keybinds",
        Item::AutoDetect => "look.auto",
        Item::ZipLogs => "look.zip_logs",
        Item::Benchmark => "look.benchmark",
        Item::AddPlayer => "look.add_player",
        Item::SwitchPlayer => "look.switch_player",
        Item::Close => "look.close",
        Item::SaveQuit => "look.save_quit",
        Item::SaveNow => "look.save_now",
        Item::Homestead => "look.homestead",
        _ => return None,
    })
}

/// The text keys' prefix of anything the menu does (its `.label`, `.value`, `.about`).
fn action_key(item: Item) -> Option<&'static str> {
    match item {
        Item::Export => Some("look.share.export"),
        Item::Import => Some("look.share.import"),
        Item::Restart(key) => Some(key),
        item => tools_action(item),
    }
}

// ---------------------------------------------------------------- the action bar

/// What an entry of a bar menu does: an action (the handler its old button called), or a
/// profile of the list (the one playing, or another to switch to).
#[derive(Clone, Debug, PartialEq)]
enum Entry {
    Run(Item),
    Profile { name: String, playing: bool },
}

/// The bar's menus by name, for the few places one behaves on its own (the Profile menu).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BarMenuId {
    Profile,
    Settings,
    SaveData,
    Shaders,
}

/// A menu of the bar: its trigger's text key, the panel's least width in units (the
/// design's), and its entries in order (`None`: a divider).
struct BarMenuRow {
    id: BarMenuId,
    label: &'static str,
    min_width: f32,
    entries: &'static [Option<Item>],
}

/// The bar's menus, left to right, each a trigger with its menu. Everything about them (the
/// triggers' labels, the menus' entries, the description, Left and Right) is read from
/// here, so a menu is one row (and its label in `locales/`) and an entry is one item of its
/// row. The Profile menu lists the profiles before its own entries ([`entries`]).
const BAR_MENUS: &[BarMenuRow] = &[
    BarMenuRow { id: BarMenuId::Profile, label: "look.bar.profile", min_width: 210.0, entries: &[Some(Item::AddPlayer)] },
    BarMenuRow {
        id: BarMenuId::Settings,
        label: "look.bar.settings",
        min_width: 250.0,
        entries: &[
            Some(Item::Import),
            Some(Item::Export),
            Some(Item::ImportControls),
            Some(Item::ExportControls),
            Some(Item::AutoDetect),
            None,
            Some(Item::ResetAll),
        ],
    },
    BarMenuRow { id: BarMenuId::SaveData, label: "look.bar.save_data", min_width: 290.0, entries: &[Some(Item::ImportSave), Some(Item::ExportSave)] },
    BarMenuRow {
        id: BarMenuId::Shaders,
        label: "look.section.shaders",
        min_width: 210.0,
        entries: &[Some(Item::Restart("look.preload")), Some(Item::Restart("look.clear_shaders"))],
    },
];

/// The save button's chevron menu and its least width: the bar's right group is the
/// design's fixed one, not a row of [`BAR_MENUS`].
const SAVE_MORE: &[Option<Item>] = &[Some(Item::Restart("look.save_restart")), Some(Item::SaveQuit)];
const SAVE_MORE_WIDTH: f32 = 230.0;

/// The row of [`BAR_MENUS`] a bar place triggers (none for the right group).
fn bar_menu(spot: BarSpot) -> Option<&'static BarMenuRow> {
    match spot {
        BarSpot::Menu(i) => BAR_MENUS.get(i),
        _ => None,
    }
}

/// Whether a bar place is the Profile menu's trigger.
fn is_profile(spot: BarSpot) -> bool {
    bar_menu(spot).is_some_and(|m| m.id == BarMenuId::Profile)
}

/// A bar menu's entries, from the place `from` (`None`: a divider); `profiles` is each
/// profile's name and whether it plays (only the Profile menu lists them, then a divider).
fn entries(from: BarSpot, profiles: &[(String, bool)]) -> Vec<Option<Entry>> {
    let own = match from {
        BarSpot::SaveMore => SAVE_MORE,
        spot => bar_menu(spot).map_or(&[][..], |m| m.entries),
    };
    let own = own.iter().map(|e| e.map(Entry::Run));
    if !is_profile(from) {
        return own.collect();
    }
    let names = profiles.iter().map(|(name, playing)| Some(Entry::Profile { name: name.clone(), playing: *playing }));
    let divider = (!profiles.is_empty()).then_some(None);
    names.chain(divider).chain(own).collect()
}

/// What a place of the bar does at once (none: it opens a menu).
fn spot_item(spot: BarSpot) -> Option<Item> {
    match spot {
        BarSpot::Zip => Some(Item::ZipLogs),
        BarSpot::Close => Some(Item::Close),
        BarSpot::Save => Some(Item::SaveNow),
        _ => None,
    }
}

/// The Profile menu's place on the bar.
fn profile_spot() -> BarSpot {
    BarSpot::Menu(BAR_MENUS.iter().position(|m| m.id == BarMenuId::Profile).unwrap_or(0))
}

/// The simple view's footer, left to right: the profile playing (its menu: switch, add),
/// the tools, Close, Save changes and its chevron (save and restart, save and quit).
fn footer() -> [dmenu::Hit; 6] {
    use dmenu::Hit::{Bar, More};
    [Bar(profile_spot()), Bar(save_data_spot()), More, Bar(BarSpot::Close), Bar(BarSpot::Save), Bar(BarSpot::SaveMore)]
}

/// The Save data menu's place: in the simple footer too, so importing a save is found
/// without the full bar (Albagon, 12-17).
fn save_data_spot() -> BarSpot {
    BarSpot::Menu(BAR_MENUS.iter().position(|m| m.id == BarMenuId::SaveData).unwrap_or(0))
}

/// Opens a footer menu (Profile, or the save chevron) over the simple view's footer.
fn open_footer_menu(s: &mut State, spot: BarSpot) {
    s.menu.look.choosing = None;
    s.menu.look.shortcut = None;
    s.menu.look.footer_menu = true;
    open_menu(s, spot);
}

/// A footer menu that closed (picked, back, clicked shut): the footer has the focus again
/// on its trigger, and the full bar stays shut.
fn settle_footer(s: &mut State) {
    if s.menu.look.footer_menu && s.menu.look.open.is_none() {
        s.menu.look.footer_menu = false;
        if let Some(spot) = s.menu.look.bar.take() {
            s.menu.look.shortcut = Some(dmenu::Hit::Bar(spot));
        }
    }
}

/// The profiles (`crate::panels::f1::base::profiles`), each one's name and whether it plays: read from the
/// list's file, so only while the Profile menu is open.
fn profiles() -> Vec<(String, bool)> {
    let list = super::tools::profiles_data().map(|data| crate::panels::f1::base::profiles::load(&data)).unwrap_or_default();
    let playing = crate::panels::f1::base::profiles::active().map_or_else(|| crate::panels::f1::base::profiles::MAIN.to_owned(), |p| p.id);
    list.into_iter()
        .map(|p| {
            let on = p.id == playing;
            (p.name, on)
        })
        .collect()
}

/// The entries of the menu open from `from` (the profiles read only for the Profile menu).
fn entries_of(from: BarSpot) -> Vec<Option<Entry>> {
    entries(from, &if is_profile(from) { profiles() } else { Vec::new() })
}

/// What the bar's focus stands for, for the description beside the list and a restart's
/// second press: the entry focused in the open menu, else the place (the Profile trigger is
/// the old SWITCH PROFILE); none for a trigger with nothing of its own.
fn bar_subject(s: &State) -> Option<Item> {
    let spot = s.menu.look.bar?;
    match s.menu.look.open {
        Some((from, at)) => match entries_of(from).get(at)? {
            Some(Entry::Run(item)) => Some(*item),
            Some(Entry::Profile { .. }) => Some(Item::SwitchPlayer),
            None => None,
        },
        None if is_profile(spot) => Some(Item::SwitchPlayer),
        None => spot_item(spot),
    }
}

/// The next entry of `list` after (or, `!down`, before) `at`, round the ends, past dividers.
fn step_entry(list: &[Option<Entry>], at: usize, down: bool) -> usize {
    let n = list.len();
    (1..=n)
        .map(|d| if down { (at + d) % n } else { (at + n - d) % n })
        .find(|&i| list[i].is_some())
        .unwrap_or(at)
}

/// Opens the menu of `spot`, its focus on the profile playing (Profile) or the first entry.
fn open_menu(s: &mut State, spot: BarSpot) {
    let list = entries_of(spot);
    let at = list
        .iter()
        .position(|e| matches!(e, Some(Entry::Profile { playing: true, .. })))
        .or_else(|| list.iter().position(Option::is_some))
        .unwrap_or(0);
    s.menu.look.bar = Some(spot);
    s.menu.look.open = Some((spot, at));
}

/// An entry picked. The menu closes, except where the old button asked for a second press
/// (a restart, switching profile): it stays open for that press, the note saying so.
fn pick(s: &mut State, entry: Option<Entry>, armed: bool) {
    match entry {
        Some(Entry::Profile { playing: true, .. }) => s.menu.look.open = None,
        // Another profile: switches live before gameplay or restarts mid-game.
        Some(Entry::Profile { name, .. }) => {
            super::tools::switch_player(s, Some(&name));
            if !super::tools::switch_armed() {
                s.menu.look.open = None;
            }
        }
        Some(Entry::Run(item)) => {
            if !matches!(item, Item::Restart(_)) || armed {
                s.menu.look.open = None;
            }
            run_action(s, item, armed);
        }
        None => {}
    }
}

/// Does what the action's old button did; `armed`: a restart was pressed once already.
fn run_action(s: &mut State, item: Item, armed: bool) {
    if let Some(why) = not_ready(s, item) {
        s.menu.note = Some(why.to_owned());
        return;
    }
    match item {
        Item::Export => s.menu.note = Some(super::share::export(s)),
        Item::Import => s.menu.note = Some(super::share::start_import(s)),
        Item::ExportControls => s.menu.note = Some(super::share::export_controls(s)),
        Item::ImportControls => s.menu.note = Some(super::share::start_import_controls(s)),
        Item::Restart("look.fetch_xess") if super::extra::fetches_xess() => s.menu.note = Some(t("look.fetch_xess.running").to_owned()),
        Item::Restart(key) if !armed => s.menu.note = Some(t(&format!("{key}.again")).to_owned()),
        Item::Restart(key) => {
            let done = match key {
                "look.preload" => super::extra::restart_to_preload(),
                "look.clear_shaders" => super::extra::restart_to_clear_shaders(),
                "look.fetch_xess" => {
                    super::tools::save_now(s);
                    let begun = super::extra::fetch_xess_and_restart();
                    if begun {
                        s.menu.note = Some(t("look.fetch_xess.running").to_owned());
                    }
                    begun
                }
                "look.save_restart" => {
                    super::tools::save_now(s);
                    super::extra::restart()
                }
                _ => super::extra::restart(),
            };
            if !done {
                s.menu.note = Some(t(&format!("{key}.failed")).to_owned());
            }
        }
        Item::ResetAll => super::tools::reset_all(s),
        Item::ExportSave => super::tools::export_save(s),
        Item::ImportSave => super::tools::open_import(s),
        Item::KeybindPresets => super::tools::open_keybinds(),
        Item::AutoDetect => super::tools::run_auto(s),
        Item::ZipLogs => super::tools::zip_logs(s),
        Item::Benchmark => {
            // (The page takes the keys: an open search box would have its letters.)
            if s.menu.look.search.take().is_some() {
                s.menu.look.tab = s.menu.look.search_from;
            }
            studio::launch(s, true);
        }
        Item::AddPlayer => super::tools::add_player(s),
        Item::SwitchPlayer => super::tools::switch_player(s, None),
        Item::Close => menu::request_close(s),
        Item::SaveQuit => super::tools::save_and_quit(s),
        Item::SaveNow => super::tools::save_now(s),
        Item::Homestead => {
            let from_pause = s.menu.look.fullscreen;
            menu::close(s);
            if from_pause {
                crate::mods::trigger_homestead_from_pause();
            } else {
                crate::mods::trigger_homestead();
            }
        }
        _ => {}
    }
    if super::tools::list_open() {
        dmenu::forget();
    }
}

/// Into the bar from the list: at its first place going down, at the save button going up
/// (where the old buttons' wrap from the top landed).
fn enter_bar(s: &mut State, up: bool) {
    if !s.menu.look.expert && !searching(s) {
        s.menu.look.shortcut = Some(if up { dmenu::Hit::Bar(BarSpot::Save) } else { dmenu::Hit::More });
        s.menu.look.editing = false;
        return;
    }
    enter_full_bar(s, up);
}

fn enter_full_bar(s: &mut State, up: bool) {
    s.menu.look.bar = Some(if up { BarSpot::Save } else { BarSpot::order(BAR_MENUS.len())[0] });
    s.menu.look.open = None;
    s.menu.look.editing = false;
}

/// A press while the bar has the focus. Left and Right move along it, Enter opens a menu or
/// acts, Up goes back to the list's last row and Down to its first (the bar sits between
/// them, as the old buttons did), back closes the settings. With a menu open, Up and Down
/// move in it, Enter picks, and back (Esc, the pad's B) closes only the menu.
fn bar_act(s: &mut State, act: u32, armed: bool, rows: usize, tabs: usize) {
    let Some(spot) = s.menu.look.bar else { return };
    if let Some((from, at)) = s.menu.look.open {
        let list = entries_of(from);
        if act & BACK != 0 {
            s.menu.look.open = None;
        } else if act & (UP | DOWN) != 0 {
            s.menu.look.open = Some((from, step_entry(&list, at, act & DOWN != 0)));
        } else if act & CONFIRM != 0 {
            pick(s, list.get(at).cloned().flatten(), armed);
        }
        return;
    }
    let order = BarSpot::order(BAR_MENUS.len());
    let place = order.iter().position(|&b| b == spot).unwrap_or(0);
    let tab = s.menu.look.tab;
    if act & LEFT != 0 {
        s.menu.look.bar = Some(order[place.saturating_sub(1)]);
    } else if act & RIGHT != 0 {
        s.menu.look.bar = Some(order[(place + 1).min(order.len() - 1)]);
    } else if act & (UP | DOWN) != 0 {
        s.menu.look.bar = None;
        s.menu.look.row[tab] = if act & UP != 0 { rows.saturating_sub(1) } else { 0 };
    } else if act & CONFIRM != 0 {
        match spot_item(spot) {
            Some(item) => run_action(s, item, armed),
            None => open_menu(s, spot),
        }
    } else if act & PREV_PAGE != 0 {
        s.menu.look.tab = (tab + tabs - 1) % tabs;
    } else if act & NEXT_PAGE != 0 {
        s.menu.look.tab = (tab + 1) % tabs;
    } else if act & RESET_ALL != 0 {
        s.menu.look.ask_reset = true;
    } else if act & BACK != 0 {
        menu::request_close(s);
    }
}

/// The bar as the painter takes it: its labels in the language shown, the focus, the menu.
fn action_bar(s: &State, chinese: bool) -> dmenu::ActionBar {
    let open = s.menu.look.open.map(|(from, focus)| {
        let list = entries_of(from);
        dmenu::BarMenu {
            from,
            header: is_profile(from).then(|| upper(t("look.switch_player.label"), chinese)),
            lines: list
                .iter()
                .map(|e| match entry_line(e) {
                    dmenu::BarLine::Entry { label, hint, look } => dmenu::BarLine::Entry { label: upper(&label, chinese), hint: upper(&hint, chinese), look },
                    divider => divider,
                })
                .collect(),
            focus: Some(focus),
            min_width: bar_menu(from).map_or(SAVE_MORE_WIDTH, |m| m.min_width),
        }
    });
    // The name of the profile playing (the list is read only when no run said one).
    let playing = crate::panels::f1::base::profiles::active()
        .map(|p| p.name)
        .or_else(|| profiles().into_iter().find(|p| p.1).map(|p| p.0))
        .unwrap_or_default();
    dmenu::ActionBar {
        // The Profile trigger is its word, then the name playing; the others their label.
        menus: BAR_MENUS
            .iter()
            .map(|m| match m.id {
                BarMenuId::Profile => dmenu::Trigger { prefix: Some(upper(t(m.label), chinese)), label: upper(&playing, chinese) },
                _ => dmenu::Trigger { prefix: None, label: upper(t(m.label), chinese) },
            })
            .collect(),
        zip: upper(t("look.zip_logs.label"), chinese),
        close: upper(t("look.close.label"), chinese),
        save: upper(t("look.save_now.label"), chinese),
        focus: s.menu.look.bar,
        open,
        save_data: BAR_MENUS.iter().position(|m| m.id == BarMenuId::SaveData),
    }
}

/// An entry's line, its words as written ("…" after a label that opens a further list).
fn entry_line(entry: &Option<Entry>) -> dmenu::BarLine {
    let (label, hint, look) = match entry {
        None => return dmenu::BarLine::Divider,
        Some(Entry::Profile { name, playing }) => (name.clone(), String::new(), dmenu::EntryLook::Radio(*playing)),
        Some(Entry::Run(item)) => {
            let label = |item| action_key(item).map(|key| t(&format!("{key}.label")).to_owned()).unwrap_or_default();
            match *item {
                Item::AddPlayer => (format!("{}\u{2026}", label(Item::AddPlayer)), String::new(), dmenu::EntryLook::UnderRadios),
                Item::Import => (format!("{}\u{2026}", label(Item::Import)), String::new(), dmenu::EntryLook::Plain),
                Item::ImportSave => (t("look.bar.import_save").to_owned(), t("look.bar.import_save_hint").to_owned(), dmenu::EntryLook::Plain),
                Item::ExportSave => (t("look.bar.export_save").to_owned(), t("look.bar.export_save_hint").to_owned(), dmenu::EntryLook::Plain),
                Item::ResetAll => (label(Item::ResetAll), String::new(), dmenu::EntryLook::Warn),
                item => (label(item), String::new(), dmenu::EntryLook::Plain),
            }
        }
    };
    dmenu::BarLine::Entry { label, hint, look }
}

/// A bar place's name, for the description while it has the focus (the chevron's is the
/// save button's).
fn spot_label(spot: BarSpot) -> String {
    t(bar_menu(spot).map_or("look.save_now.label", |m| m.label)).to_owned()
}

fn rows(tab: &Tab) -> Vec<Item> {
    tab.sections.iter().flat_map(|s| s.items.iter().copied()).collect()
}

fn t(key: &str) -> &str {
    if matches!(key, "DLSS 5" | "Neural rendering") { return key; }
    crate::panels::f1::base::core::i18n::text(key)
}

/// How many values a row has and the index of the one it has, in the order
/// the help lists them; none for a row whose value is not chosen here.
fn values_of(s: &State, item: &Item) -> Option<(usize, usize)> {
    if not_ready(s, *item).is_some() {
        return None;
    }
    match *item {
        Item::Neural(k) => {
            let r = neural::row(k);
            Some((r.values.len(), r.at))
        }
        Item::Trainer(i) if super::trainer::is_toggle(i) => Some((2, usize::from(crate::panels::f1::base::trainer::is_on(i)))),
        Item::Opt(o) if s.opts[o].env.is_none() => Some((s.opts[o].def.choices.len() + 1, menu::index(s.opts[o].wanted))),
        Item::Text => Some((TEXTS.len(), TEXTS.iter().position(|t| t.0 == text_size(s).0).unwrap_or(TEXT_DEFAULT))),
        Item::Heap => {
            let now = super::extra::asked().or(super::extra::heap().flatten());
            Some((super::extra::HEAPS.len(), super::extra::HEAPS.iter().position(|&mb| Some(mb) == now).unwrap_or(0)))
        }
        Item::Start(i) if !super::extra::fixed(i) && waiting(s, i).is_none() => {
            Some((super::extra::STARTS[i].values.len(), super::picture::current(s, i)))
        }
        Item::ShowTrainer => Some((2, usize::from(!crate::panels::f1::base::trainer::locked()))),
        Item::See => Some((menu::SEES.len(), menu::SEES.iter().position(|&v| v == menu::see(s)).unwrap_or(0))),
        Item::Console if !menu::console_fixed() => Some((2, usize::from(menu::series_s(s)))),
        Item::KeyboardDriving => Some((2, usize::from(mouse::keyboard_driving_wanted()))),
        Item::Folder(cache) if !super::tools::folder_fixed(cache) => {
            let choices = super::tools::folder_choices(cache);
            Some((choices.len(), super::tools::folder_at(cache, &choices)))
        }
        Item::Mnk if mnk_fixed().is_none() => Some((2, usize::from(mouse::live_enabled()))),
        Item::Profile => Some((mouse::Profile::ALL.len(), profile_index())),
        Item::Online(_) => None,
        Item::Map(r) => {
            let len = crate::map::choices(r).len();
            (len > 0).then(|| crate::map::choice_index(r).map(|at| (len, at))).flatten()
        }
        _ => None,
    }
}

/// The row given its value `to`, an index as [`values_of`] counts.
fn set_to(s: &mut State, item: Item, to: usize) {
    match item {
        Item::Neural(k) => {
            s.menu.note = neural::set(&s.path, k, Some(to)).err();
        }
        // Online rows have one value: Enter runs them.
        Item::Online(_) => {}
        Item::Map(r) => crate::map::set_choice(r, to),
        Item::TrainerVehicle(c) => {
            super::trainer::pick_vehicle(c, to);
            s.menu.note = Some(super::trainer::spawn_picked(c));
        }
        Item::Trainer(i) => {
            if let Some(note) = super::trainer::set(&s.path, i, to == 1) {
                s.menu.note = Some(note);
            }
        }
        Item::Opt(o) => {
            if menu::index(s.opts[o].wanted) != to {
                menu::change(s, o, menu::pick(to));
            }
        }
        Item::Text => menu::set_value(s, "text", (to != TEXT_DEFAULT).then_some(TEXTS[to].0)),
        Item::Heap => {
            let mb = super::extra::HEAPS[to];
            let now = super::extra::asked().or(super::extra::heap().flatten());
            if Some(mb) != now && !super::extra::set_heap(mb) {
                s.menu.note = Some(t("look.heap.refused").to_owned());
            }
        }
        Item::Start(i) if super::picture::is_preset(i) => {
            super::picture::apply_preset(s, i, to);
        }
        Item::Start(i) => {
            if super::extra::current(s, i) != to {
                super::extra::pick(s, i, to);
                let o = &super::extra::STARTS[i];
                super::picture::after_set(o.key, o.values[to].0);
            }
        }
        Item::See => menu::set_see(s, menu::SEES[to]),
        Item::Console => {
            if (to == 1) != menu::series_s(s) {
                menu::switch_console(s);
            }
        }
        Item::KeyboardDriving => menu::set_keyboard_driving(s, to != 0),
        Item::Folder(cache) => {
            let choices = super::tools::folder_choices(cache);
            if let Some((value, _)) = choices.get(to) {
                super::tools::set_folder(s, cache, value);
            }
        }
        Item::Mnk => set_mnk(s, to != 0),
        Item::Profile => set_profile(s, to),
        Item::PadBind(i) => set_pad_binding(s, i, to),
        Item::PadFind
        | Item::PadMap
        | Item::Restart(_)
        | Item::Export
        | Item::Import
        | Item::ResetAll
        | Item::ExportSave
        | Item::ExportControls
        | Item::ImportControls
        | Item::ImportSave
        | Item::KeybindPresets
        | Item::AutoDetect
        | Item::ZipLogs
        | Item::Benchmark
        | Item::AddPlayer
        | Item::SwitchPlayer
        | Item::Close
        | Item::SaveQuit
        | Item::SaveNow
        | Item::Homestead => {}
        Item::ShowTrainer => {
            let cur_tab_name = tabs(s).get(s.menu.look.tab).map(|t| t.name);
            let cur_row = s.menu.look.row.get(s.menu.look.tab).copied().unwrap_or(0);
            if let Some(msg) = super::trainer::set_shown(&s.path, to == 1) {
                s.menu.note = Some(msg);
            }
            keep_tab_by_name(s, cur_tab_name, cur_row);
        }
        Item::GraphicsAdvanced
        | Item::Bind(_)
        | Item::TrainerFold(_)
        | Item::TrainerTempt
        | Item::ResetControls => {}
    }
}

/// MOUSE AND KEYBOARD set (live, kept in `controls.ini`).
fn set_mnk(s: &mut State, on: bool) {
    if on == mouse::live_enabled() {
        return;
    }
    match mouse::set_live_enabled(on) {
        Ok(path) => tracing::info!("settings       menu: mouse and keyboard -> {} ({})", if on { "on" } else { "off" }, path.display()),
        Err(e) => s.menu.note = Some(crate::panels::f1::base::core::i18n::format("look.mnk.not_saved", &[&e])),
    }
}

/// The mouse on the menu, as Darner's menu takes it: a click on a tab turns to it, on Q or E
/// turns back or on, on a row picks it and steps its value (back on its `<`), on the bar opens
/// a menu or acts (twice for a restart), on an answer answers; the wheel moves the cursor.
/// True if anything changed.
pub(super) fn mouse(s: &mut State) -> bool {
    // Clicks come from their window messages, each where it landed: the button's state, read
    // once a frame, misses a quick click at the menu's frame rate (it needed a slow "focused"
    // click).
    let clicks = mouse::take_menu_clicks();
    let notches = mouse::take_menu_wheel();
    if menu::rebinding(s).is_some() { return false; }
    // The text box: only its keys take a click.
    if s.menu.look.typing.is_some() {
        let hit_of = |(at, size): mouse::MenuClick| dmenu::painted_output().and_then(|output| client_to_output(at, size, output)).and_then(dmenu::hit_at);
        return first_hit(clicks, hit_of).is_some_and(|hit| {
            click(s, hit);
            true
        });
    }
    let mut changed = false;
    if studio::active(s) && notches != 0 {
        studio::act(s,if notches>0 { UP } else { DOWN });
        return true;
    }
    let point = cursor_on_output();
    if notches != 0 {
        if let Some(pt) = point
            && dmenu::hit_at(pt) == Some(dmenu::Hit::MapCanvas)
            && crate::map::on_canvas_wheel(pt, notches)
        {
            changed = true;
        } else if s.menu.look.choosing.is_some() || s.menu.look.asking() {
            // A value list or the question: the wheel steps through it.
            let act = if notches > 0 { UP } else { DOWN };
            for _ in 0..notches.unsigned_abs().min(8) {
                act_on(s, act);
            }
            changed = true;
        } else {
            // The wheel scrolls the page, three rows a notch; the selection stays.
            let (tab, top, total, shown) = settle_top(s);
            let most = total.saturating_sub(shown) as i64;
            let to = (top as i64 - i64::from(notches) * 3).clamp(0, most) as usize;
            s.menu.look.top = Some((tab, to, true));
            changed = true;
        }
    }
    if hover(s, point) {
        changed = true;
    }
    let hit_of = |(at, size): mouse::MenuClick| dmenu::painted_output().and_then(|output| client_to_output(at, size, output)).and_then(dmenu::hit_at);
    let mut map_clicked = false;
    for &(at, size) in &clicks {
        if let Some(output) = dmenu::painted_output()
            && let Some(out_pt) = client_to_output(at, size, output)
            && dmenu::hit_at(out_pt) == Some(dmenu::Hit::MapCanvas)
        {
            static LAST_MAP_CLICK: std::sync::Mutex<Option<(std::time::Instant, (u32, u32))>> = std::sync::Mutex::new(None);
            let now = std::time::Instant::now();
            let mut prev = LAST_MAP_CLICK.lock().unwrap_or_else(|e| e.into_inner());
            let dbl = prev.is_some_and(|(t, p)| {
                now.duration_since(t) <= std::time::Duration::from_millis(480)
                    && (p.0 as i32 - out_pt.0 as i32).abs() <= 10
                    && (p.1 as i32 - out_pt.1 as i32).abs() <= 10
            });
            *prev = if dbl { None } else { Some((now, out_pt)) };
            // SAFETY: plain key-state query for Ctrl modifier.
            let ctrl = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x11) } < 0;
            if let Some(note) = crate::map::on_canvas_click(out_pt, dbl || ctrl) {
                s.menu.note = Some(note);
            } else {
                s.menu.note = None;
            }
            s.menu.look.bar = None;
            s.menu.look.choosing = None;
            map_clicked = true;
            changed = true;
            break;
        }
    }
    if !map_clicked && let Some(hit) = first_hit(clicks, hit_of) {
        click(s, hit);
        changed = true;
    }
    if s.menu.look.typing.is_none() && crate::map::on_canvas_drag(point, left_button_down()) {
        changed = true;
    }
    settle_top(s);
    changed
}

/// The one click a menu frame takes: the first of its clicks that lands on something. The
/// click places are those of the last painted menu, and a click that lands changes the menu
/// (another tab, a value list, the question), which is painted again only at the next present.
/// A second click tested against the old places would hit what was there before, such as a
/// row of the old tab, and change a setting on the new one. So the rest are dropped.
fn first_hit(clicks: Vec<mouse::MenuClick>, hit_of: impl Fn(mouse::MenuClick) -> Option<dmenu::Hit>) -> Option<dmenu::Hit> {
    clicks.into_iter().find_map(hit_of)
}

/// The place among the tab's rows of line `row` of the painted list: the lines before it that
/// are rows.
fn row_item(s: &State, row: usize) -> usize {
    let v = view(s);
    v.lines[..row.min(v.lines.len())].iter().filter(|l| !matches!(l, Line::Heading(_))).count()
}

/// The mouse moved to `point` (none: off the box): the row, bar place or open menu's entry
/// under it takes the focus (a row's value left as it is), and the tab under it is lit, as
/// Darner's menu does on hover. True if anything changed.
fn hover(s: &mut State, point: Option<(u32, u32)>) -> bool {
    if studio::active(s) {return false}
    let hit = point.and_then(dmenu::hit_at);
    let tab = match hit {
        Some(dmenu::Hit::Tab(tab)) => Some(tab),
        _ => None,
    };
    let mut changed = s.menu.look.hover_tab != tab;
    s.menu.look.hover_tab = tab;
    if point == s.menu.look.last_cursor {
        return changed;
    }
    s.menu.look.last_cursor = point;
    if s.menu.look.choosing.is_some() || s.menu.look.asking() {
        return changed;
    }
    // A restart's "press again" stands only where it was said: a new focus drops it.
    match hit {
        // (The rows are the list's: the tab's, which are under it, keep their place.)
        Some(dmenu::Hit::Row { row, .. }) if super::tools::list_open() => {
            let line = row_item(s, row);
            if super::tools::list_point(line) == Some(true) {
                s.menu.note = None;
                changed = true;
            }
        }
        Some(dmenu::Hit::Row { row, .. }) => {
            changed |= s.menu.look.shortcut.take().is_some();
            let item = row_item(s, row);
            let tab = s.menu.look.tab;
            if s.menu.look.row.len() <= tab {
                s.menu.look.row.resize(tab + 1, 0);
            }
            if s.menu.look.row[tab] != item || s.menu.look.bar.is_some() {
                s.menu.look.row[tab] = item;
                s.menu.look.bar = None;
                s.menu.note = None;
                changed = true;
            }
        }
        Some(target @ (dmenu::Hit::Optimize | dmenu::Hit::More | dmenu::Hit::Bar(BarSpot::Close | BarSpot::Save | BarSpot::SaveMore | BarSpot::Menu(_))))
            if !s.menu.look.expert && s.menu.look.bar.is_none() && !searching(s) => {
                changed |= s.menu.look.shortcut != Some(target);
                s.menu.look.shortcut = Some(target);
            }
        // The bar's places while no menu is open (one open keeps its trigger lit).
        Some(dmenu::Hit::Bar(spot)) if s.menu.look.open.is_none() && s.menu.look.bar != Some(spot) => {
            s.menu.look.bar = Some(spot);
            s.menu.note = None;
            changed = true;
        }
        Some(dmenu::Hit::Entry(line)) => {
            if let Some((from, at)) = s.menu.look.open
                && at != line
            {
                s.menu.look.open = Some((from, line));
                s.menu.note = None;
                changed = true;
            }
        }
        _ => {}
    }
    changed
}

/// Works out the list's first row for the picked row and keeps it (one rule, `dmenu::list_top`,
/// the painter's own: the list stays while the picked row is on it or the bar has the focus,
/// and the wheel's page stays until a key moves the selection). Returns the tab, the first
/// row, the rows in all and the rows shown.
pub(super) fn settle_top(s: &mut State) -> (usize, usize, usize, usize) {
    let v = view(s);
    let tab = v.tab;
    let shown = dmenu::rows_shown(v.bar.is_some());
    let total = v.lines.len();
    let at = (v.picked < total).then_some(v.picked);
    let kept = s.menu.look.top.filter(|&(t, ..)| t == tab).map(|(_, top, free)| (top, free));
    let top = dmenu::list_top(kept, at, total, shown);
    s.menu.look.top = Some((tab, top, kept.is_some_and(|(_, free)| free)));
    (tab, top, total, shown)
}

// Conservative heuristics for a preview, never an automatic change to the user's settings.
fn suggested_tier(height: u32, budget: u64) -> &'static str {
    match budget >> 30 {
        0..=4 => "low",
        5..=7 => "medium",
        12.. if height >= 1440 => "veryhigh",
        8.. if height > 1080 => "high",
        _ => "medium",
    }
}

/// What a click on `hit` does.
/// Flips Expert mode as the header's switch does (a pad's View tap).
pub(super) fn toggle_expert(s: &mut State) {
    click(s, dmenu::Hit::Expert);
}

pub(super) fn click(s: &mut State, hit: dmenu::Hit) {
    click_inner(s, hit);
    settle_footer(s);
}

fn click_inner(s: &mut State, hit: dmenu::Hit) {
    s.menu.look.shortcut = None;
    if studio::active(s){studio::click(s,hit);return}
    if matches!(hit,dmenu::Hit::More|dmenu::Hit::Optimize) && (super::tools::list_open() || searching(s)) {return}
    if super::tools::list_open() && matches!(hit, dmenu::Hit::Expert | dmenu::Hit::Search | dmenu::Hit::Preset(_) | dmenu::Hit::Optimize) {
        return;
    }
    match hit {
        dmenu::Hit::Expert => {
            let place = &mut s.menu.look;
            place.expert = !place.expert;
            let expert = place.expert;
            place.tab = 0;
            place.row.clear();
            place.top = None;
            place.search = None;
            place.hover_tab = None;
            place.bar = None;
            place.choosing = None;
            place.editing = false;
            s.menu.note = None;
            // Kept for the next start (read back in `menu::input_with_state`).
            super::menu::set_value(s, "expert_mode", expert.then_some("1"));
        }
        dmenu::Hit::Search => {
            if s.menu.look.search.is_none() {
                s.menu.look.bar = None;
                s.menu.look.choosing = None;
                search_input(s, &[0xBF]);
            }
        }
        dmenu::Hit::More => studio::launch(s,false),
        dmenu::Hit::Optimize => studio::launch(s,true),
        dmenu::Hit::Preset(index) => {
            if s.menu.look.tab == 0 && s.menu.look.search.is_none()
                && let Some(i) = super::extra::start("picture_preset")
                && index < super::extra::STARTS[i].values.len()
            {
                s.menu.look.bar = None;
                s.menu.look.choosing = None;
                s.menu.look.row.resize(s.menu.look.row.len().max(1), 0);
                s.menu.look.row[0] = 0;
                if super::picture::pending() == Some(index) {
                    super::picture::apply_preset(s, i, index);
                } else {
                    super::picture::set_pending(Some(index));
                    s.menu.note = Some(t("look.simple.confirm").to_owned());
                }
            }
        }
        dmenu::Hit::Answer(yes) => act_on(s, if yes { CONFIRM } else { BACK }),
        dmenu::Hit::Key(k) => text_key(s, k),
        dmenu::Hit::Tab(tab) => {
            super::tools::close_list();
            // The tab that is open already: up from its page.
            if s.menu.look.tab == tab && let Some(name) = tabs(s).get(tab).map(|t| t.name) {
                page_up(s, tab, name);
            }
            s.menu.look.tab = tab;
            s.menu.look.choosing = None;
            s.menu.note = None;
        }
        // A line of a list (IMPORT SAVE and its like): as Enter on it.
        dmenu::Hit::Row { row, .. } if super::tools::list_open() => {
            let line = row_item(s, row);
            if super::tools::list_point(line).is_some() {
                act_on(s, CONFIRM);
            }
        }
        dmenu::Hit::Row { row, back, tag } => {
            let item = row_item(s, row);
            let tab = s.menu.look.tab;
            if s.menu.look.row.len() <= tab {
                s.menu.look.row.resize(tab + 1, 0);
            }
            // A restart's "press again" stands only on the row that said it.
            if s.menu.look.row[tab] != item || s.menu.look.bar.is_some() {
                s.menu.note = None;
            }
            s.menu.look.row[tab] = item;
            s.menu.look.bar = None;
            s.menu.look.choosing = None;
            // A trainer option's hotkey slot: Set hotkey.
            let tabs = tabs(s);
            let list = rows(&tabs[tab.min(tabs.len() - 1)]);
            if tag && let Some(&Item::Start(i)) = list.get(item)
                && super::picture::is_preset(i)
            {
                act_on(s, CONFIRM);
                return;
            }
            if tag && let Some(&Item::Trainer(i)) = list.get(item) {
                start_capture(s, i);
                return;
            }
            // Action rows (Import Save, Export Save, Save & Quit, etc.) and Trainer cards execute directly on click.
            if matches!(
                list.get(item),
                Some(
                    Item::TrainerFold(_)
                        | Item::TrainerTempt
                        | Item::Export
                        | Item::Import
                        | Item::Restart(_)
                        | Item::ResetAll
                        | Item::ExportSave
                        | Item::ImportSave
                        | Item::ExportControls
                        | Item::ImportControls
                        | Item::KeybindPresets
                        | Item::AutoDetect
                        | Item::ZipLogs
                        | Item::AddPlayer
                        | Item::SwitchPlayer
                        | Item::Close
                        | Item::SaveQuit
                        | Item::SaveNow
                        | Item::Homestead
                        | Item::GraphicsAdvanced
                )
            ) || (!back && matches!(list.get(item), Some(Item::TrainerVehicle(_))))
                || matches!(list.get(item), Some(&Item::Map(r)) if crate::map::is_action(r))
                || matches!(list.get(item), Some(&Item::Trainer(i))
                    if !super::trainer::is_toggle(i) && !(back && crate::panels::f1::base::trainer::is_list(i)))
            {
                act_on(s, CONFIRM);
                return;
            }
            if let Some(&Item::Map(r)) = list.get(item) {
                crate::map::preview_row(r);
            }
            act_on(s, if back { LEFT } else { RIGHT });
        }
        dmenu::Hit::MapCanvas => {}
        dmenu::Hit::MapExitFullscreen => {
            crate::map::set_fullscreen(false);
        }
        dmenu::Hit::FullscreenBack => act_on(s, BACK),
        dmenu::Hit::FullscreenReset => act_on(s, RESET),
        dmenu::Hit::FullscreenResetAll => act_on(s, RESET_ALL),
        dmenu::Hit::Choice(idx) => {
            let tab = s.menu.look.tab;
            let tabs = tabs(s);
            if let Some(page) = tabs.get(tab) {
                let list = rows(page);
                let at = s.menu.look.row.get(tab).copied().unwrap_or(0).min(list.len().saturating_sub(1));
                if let Some(&item) = list.get(at) {
                    s.menu.look.choosing = None;
                    note_recent(item);
                    set_to(s, item, idx);
                }
            }
        }
        // A trigger opens its menu and closes it again; another place acts at once.
        dmenu::Hit::Bar(spot) => {
            if s.menu.look.open.is_some_and(|(from, _)| from == spot) {
                s.menu.look.open = None;
                return;
            }
            if s.menu.look.bar != Some(spot) {
                s.menu.note = None;
            }
            if !s.menu.look.expert && s.menu.look.bar.is_none() && !searching(s)
                && matches!(spot, BarSpot::Close | BarSpot::Save)
            {
                s.menu.look.choosing = None;
                run_action(s, spot_item(spot).unwrap(), false);
                return;
            }
            if !s.menu.look.expert && s.menu.look.bar.is_none() && !searching(s)
                && (spot == BarSpot::SaveMore || is_profile(spot) || spot == save_data_spot())
            {
                open_footer_menu(s, spot);
                return;
            }
            s.menu.look.open = None;
            s.menu.look.bar = Some(spot);
            s.menu.look.choosing = None;
            act_on(s, CONFIRM);
        }
        dmenu::Hit::Entry(line) => {
            if let Some((from, at)) = s.menu.look.open {
                if at != line {
                    s.menu.note = None;
                }
                s.menu.look.open = Some((from, line));
                act_on(s, CONFIRM);
            }
        }
        dmenu::Hit::OffMenu => s.menu.look.open = None,
    }
}

/// Whether the left mouse button is down with one of our windows in front.
pub(super) fn rebind_mouse_down() -> bool {
    left_button_down()
}

fn left_button_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: a plain key-state query.
    our_window().is_some() && unsafe { GetAsyncKeyState(0x01) } < 0
}

/// One of our windows in front, if one is.
fn our_window() -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain window queries.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut process = 0;
        GetWindowThreadProcessId(hwnd, &mut process);
        (process == std::process::id()).then_some(hwnd)
    }
}

/// The mouse's place in pixels of the output the menu was painted for, scaled from the
/// window's client area (as Darner's `client_to_backbuffer`); none outside it.
fn cursor_on_output() -> Option<(u32, u32)> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos};
    let hwnd = our_window()?;
    let output = dmenu::painted_output()?;
    let mut pt = POINT { x: 0, y: 0 };
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: plain cursor and window queries into locals.
    let ok = unsafe { GetCursorPos(&mut pt) != 0 && ScreenToClient(hwnd, &mut pt) != 0 && GetClientRect(hwnd, &mut rect) != 0 };
    ok.then_some(())?;
    client_to_output((pt.x, pt.y), (rect.right - rect.left, rect.bottom - rect.top), output)
}

/// `(cx, cy)` in a client area of `client` scaled to an output of `(width, height)`.
fn client_to_output((cx, cy): (i32, i32), (cw, ch): (i32, i32), (width, height): (u32, u32)) -> Option<(u32, u32)> {
    if cw <= 0 || ch <= 0 || width == 0 || height == 0 || cx < 0 || cy < 0 || cx >= cw || cy >= ch {
        return None;
    }
    let x = (cx as u64 * u64::from(width) / cw as u64) as u32;
    let y = (cy as u64 * u64::from(height) / ch as u64) as u32;
    Some((x.min(width - 1), y.min(height - 1)))
}

static ONLINE_PARENT_ROWS: std::sync::Mutex<Vec<(online::Page, usize)>> = std::sync::Mutex::new(Vec::new());

/// From a page of the Online or Trainer tab to the one it was opened from; whether `tab` (called `name`) shows such a page.
fn page_up(s: &mut State, tab: usize, name: &str) -> bool {
    let row = if name == ONLINE && let Some(up) = online::parent(online::page()) {
        online::set_page(up);
        let restored = ONLINE_PARENT_ROWS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop()
            .filter(|&(p, _)| p == up)
            .map_or(0, |(_, r)| r);
        let max = online::rows(&s.path).len().saturating_sub(1);
        restored.min(max)
    } else if name == TRAINER && let Some(k) = super::trainer::page() {
        // (On its card.)
        super::trainer::set_page(None);
        k
    } else {
        return false;
    };
    if s.menu.look.row.len() <= tab {
        s.menu.look.row.resize(tab + 1, 0);
    }
    s.menu.look.row[tab] = row;
    s.menu.look.top = None;
    true
}

/// Resets a `+key` (`Item::Start`) setting to its default choice without altering fixed/waiting entries.
fn reset_start_item(s: &mut State, i: usize) {
    if super::picture::is_preset(i) {
        super::picture::reset_preset(s);
        return;
    }
    if super::extra::fixed(i) || waiting(s, i).is_some() {
        return;
    }
    let to = if super::extra::STARTS[i].key == "vehicle_auto_center" && mouse::profile() == mouse::Profile::Darner { 2 } else { 0 };
    super::extra::pick(s, i, to);
    let o = &super::extra::STARTS[i];
    super::picture::after_set(o.key, o.values[to].0);
}

/// The new look's share of a press: `act`, the actions pressed or repeating.
pub(super) fn act_on(s: &mut State, act: u32) {
    if studio::active(s) {
        studio::act(s, act);
        return;
    }
    if act == RESET_ALL
        && !s.menu.look.fullscreen
        && s.menu.look.pad
        && s.menu.look.tab == 0
        && s.menu.look.bar.is_none()
        && !s.menu.look.asking()
        && !super::tools::list_open()
        && s.menu.look.choosing.is_none()
    {
        studio::launch(s, false);
        return;
    }
    // A key (or a click) moves the selection: the list follows it again.
    if let Some((.., free)) = s.menu.look.top.as_mut() {
        *free = false;
    }
    // Unhandled keys must leave an armed list entry's confirmation visible.
    if super::tools::list_open() {
        if act & (UP | DOWN | CONFIRM | BACK) == 0 {
            return;
        }
        s.menu.note = None;
        if act & (CONFIRM | BACK) != 0 {
            // The page or confirmation prompt must be painted before another click.
            dmenu::forget();
        }
        super::tools::list_act(s, act);
        return;
    }
    let tabs = tabs(s);
    let n = tabs.len();
    s.menu.look.row.resize(n, 0);
    s.menu.look.tab = s.menu.look.tab.min(n - 1);
    let tab = s.menu.look.tab;
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row[tab].min(list.len().saturating_sub(1));
    // A restart (on the bar) or the controls' reset pressed once: its "press again" note stands.
    let subject = if s.menu.look.bar.is_some() { bar_subject(s) } else { list.get(at).copied() };
    let armed = match subject {
        Some(Item::Restart(key)) => s.menu.note.as_deref() == Some(t(&format!("{key}.again"))),
        Some(Item::ResetControls) => s.menu.note.as_deref() == Some(t("look.reset_controls.again")),
        _ => false,
    };
    s.menu.note = super::tools::take_zip_note().map(str::to_owned);
    // Restart required to apply pending options? Restart immediately (with auto-load) or keep for later.
    if s.menu.look.ask_restart {
        if act & CONFIRM != 0 {
            s.menu.look.ask_restart = false;
            if !super::extra::restart_applying_settings() {
                s.menu.note = Some(t("look.save_restart.failed").to_owned());
            }
        } else if act & BACK != 0 {
            if let Some(sig) = restart_pending_signature(s) {
                s.menu.look.acknowledged_restart_sig = sig;
            }
            s.menu.look.ask_restart = false;
            menu::close(s);
        }
        return;
    }
    // Don't tempt me? Yes or no, nothing else.
    if s.menu.look.ask_tempt {
        if act & CONFIRM != 0 {
            s.menu.look.ask_tempt = false;
            s.menu.note = super::trainer::lock(&s.path);
            s.menu.look.tab = tab.saturating_sub(1);
        } else if act & BACK != 0 {
            s.menu.look.ask_tempt = false;
        }
        return;
    }
    // Reset the tab? Yes or no, nothing else.
    if s.menu.look.ask_reset {
        if act & CONFIRM != 0 {
            for item in &list {
                match *item {
                    Item::Opt(o) if s.opts[o].env.is_none() => menu::change(s, o, None),
                    Item::Start(i) => reset_start_item(s, i),
                    Item::Neural(k) => s.menu.note = neural::set(&s.path, k, None).err(),
                    _ => {}
                }
            }
            s.menu.look.ask_reset = false;
        } else if act & BACK != 0 {
            s.menu.look.ask_reset = false;
        }
        return;
    }
    // The header and compact footer use the same action targets as mouse clicks.
    let quick = tabs[tab].name == QUICK && !searching(s);
    if let Some(target) = s.menu.look.shortcut.take() {
        use dmenu::Hit::{Bar, Expert, Optimize};
        let footer = footer();
        if act & CONFIRM != 0 {
            click(s, target);
            // The switch and the save button keep the focus, so a second press is at hand.
            if matches!(target, Expert | Bar(BarSpot::Save)) && s.menu.look.bar.is_none() {
                s.menu.look.shortcut = Some(target);
            }
        } else if act & (PREV_PAGE | NEXT_PAGE) != 0 {
            s.menu.look.tab = if act & PREV_PAGE != 0 { (tab+n-1)%n } else { (tab+1)%n };
        } else if act & BACK != 0 {
            // Restore the row that had focus before leaving the list.
        } else if act & UP != 0 {
            // Up from the list's head goes to the Expert switch in the header, and up from
            // the switch to the bar or footer (the old wrap from the top).
            match target {
                Optimize => s.menu.look.shortcut = Some(Expert),
                Expert => enter_bar(s, true),
                _ => s.menu.look.row[tab] = list.len().saturating_sub(1),
            }
        } else if act & DOWN != 0 {
            s.menu.look.row[tab] = 0;
            if target != Optimize && quick {
                s.menu.look.shortcut = Some(Optimize);
            }
        } else {
            let next = footer.iter().position(|&x| x == target).map(|i| {
                if act & LEFT != 0 { footer[i.saturating_sub(1)] }
                else if act & RIGHT != 0 { footer[(i+1).min(footer.len() - 1)] }
                else { target }
            });
            s.menu.look.shortcut = Some(next.unwrap_or(target));
        }
        return;
    }
    if s.menu.look.bar.is_some() {
        // With the focus on the bar too, back leaves such a page before it closes the settings.
        if act & BACK != 0 && s.menu.look.open.is_none() && page_up(s, tab, tabs[tab].name) {
            s.menu.look.bar = None;
            return;
        }
        bar_act(s, act, armed, list.len(), n);
        settle_footer(s);
        return;
    }
    // Choosing from the row's list: up and down move, Enter takes, back leaves.
    if let Some(k) = s.menu.look.choosing {
        let Some((n, _)) = list.get(at).and_then(|i| values_of(s, i)) else {
            s.menu.look.choosing = None;
            return;
        };
        if act & UP != 0 {
            s.menu.look.choosing = Some((k + n - 1) % n);
        } else if act & DOWN != 0 {
            s.menu.look.choosing = Some((k + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.look.choosing = None;
            note_recent(list[at]);
            set_to(s, list[at], k);
        } else if act & BACK != 0 {
            s.menu.look.choosing = None;
        }
        return;
    }
    // Trainer cards are three a line in overlay mode; in fullscreen Menu AndCity every tab is a vertical list.
    let cards = trainer_cards_for(s, tabs[tab].name);
    // Back on an Online page or a trainer section's: to the page it was opened from.
    if act & BACK != 0 && page_up(s, tab, tabs[tab].name) {
        return;
    }
    if act & BACK != 0 && tabs[tab].name == MAP && crate::map::is_fullscreen() {
        crate::map::set_fullscreen(false);
        return;
    }
    if at >= cards || act & (PREV_PAGE | NEXT_PAGE) != 0 {
        s.menu.look.editing = false;
    }
    if at < cards {
        if let Some(to) = card_move(s.menu.look.editing, act, at, cards, list.len()) {
            if to < list.len() {
                s.menu.look.row[tab] = to;
            } else if act & UP != 0 && !searching(s) {
                // Up from the top line of cards: the Expert switch, as from a list's head.
                s.menu.look.shortcut = Some(dmenu::Hit::Expert);
                s.menu.look.top = None;
            } else {
                enter_bar(s, act & UP != 0);
            }
            return;
        }
        if s.menu.look.editing {
            if act & (CONFIRM | BACK) != 0 {
                s.menu.look.editing = false;
                return;
            }
        } else if act & CONFIRM != 0 && list.get(at).is_some_and(|i| values_of(s, i).is_some() || matches!(i, Item::Start(_))) {
            s.menu.look.editing = true;
            return;
        }
    }
    // The bar sits after the last row and before the first: down from the one and up from
    // the other go to it, where the old buttons' wrap went.
    if act & UP != 0 {
        if at == 0 && s.menu.look.fullscreen {
            s.menu.look.row[tab] = list.len().saturating_sub(1);
        } else if at == 0 && quick {
            s.menu.look.shortcut = Some(dmenu::Hit::Optimize);
            s.menu.look.top = None;
        } else if at == 0 && !searching(s) {
            // The Expert switch in the header, a pad's only way to it; the bar is one more up.
            s.menu.look.shortcut = Some(dmenu::Hit::Expert);
            s.menu.look.top = None;
        } else if at == 0 {
            enter_bar(s, true);
        } else {
            s.menu.look.row[tab] = at - 1;
            if let Some(&Item::Map(r)) = list.get(s.menu.look.row[tab]) {
                crate::map::preview_row(r);
            }
        }
    } else if act & DOWN != 0 {
        if at + 1 >= list.len() {
            if s.menu.look.fullscreen {
                s.menu.look.row[tab] = 0;
            } else {
                enter_bar(s, false);
            }
        } else {
            s.menu.look.row[tab] = at + 1;
            if let Some(&Item::Map(r)) = list.get(s.menu.look.row[tab]) {
                crate::map::preview_row(r);
            }
        }
    } else if act & PREV_PAGE != 0 {
        s.menu.look.tab = (tab + n - 1) % n;
    } else if act & NEXT_PAGE != 0 {
        s.menu.look.tab = (tab + 1) % n;
    } else if act & RESET_ALL != 0 && tabs[tab].name == TRAINER {
        match list.get(at) {
            Some(&item @ Item::Trainer(i)) => match not_ready(s, item) {
                Some(why) => s.menu.note = Some(why.to_owned()),
                None => start_capture(s, i),
            },
            _ => s.menu.note = Some(t("trainer.hotkey.pick").to_owned()),
        }
    } else if act & RESET_ALL != 0 {
        s.menu.look.ask_reset = true;
    } else if act & CONFIRM != 0
        && let Some((n, now)) = list.get(at).and_then(|i| values_of(s, i))
        && n > 2
    {
        s.menu.look.choosing = Some(now);
    } else if act & (LEFT | RIGHT | CONFIRM | RESET) != 0 {
        let back = act & LEFT != 0;
        if let Some(&item) = list.get(at) {
            if let Some(why) = not_ready(s, item) {
                s.menu.note = Some(why.to_owned());
                return;
            }
            note_recent(item);
        }
        match list.get(at) {
            Some(&Item::Folder(cache)) => {
                if super::tools::folder_fixed(cache) {
                    s.menu.note = Some(crate::panels::f1::base::core::i18n::format(
                        "look.folder.fixed",
                        &[&if cache { "DARNER_CACHE_DIR" } else { "DARNER_HOME" }],
                    ));
                } else {
                    let choices = super::tools::folder_choices(cache);
                    let (n, now) = (choices.len(), super::tools::folder_at(cache, &choices));
                    let to = if act & RESET != 0 { 0 } else if back { (now + n - 1) % n } else { (now + 1) % n };
                    super::tools::set_folder(s, cache, &choices[to].0);
                }
            }
            // The menu's actions are on the bar, not in a tab's rows; one put there would act
            // as on the bar.
            Some(&item @ (Item::Export | Item::Import | Item::Restart(_) | Item::ResetAll | Item::ExportSave | Item::ImportSave | Item::ExportControls | Item::ImportControls | Item::KeybindPresets | Item::AutoDetect | Item::ZipLogs | Item::Benchmark | Item::AddPlayer | Item::SwitchPlayer | Item::Close | Item::SaveQuit | Item::SaveNow | Item::Homestead)) => {
                if act & CONFIRM != 0 {
                    run_action(s, item, armed);
                }
            }
            Some(Item::Text) => {
                let now = TEXTS.iter().position(|t| t.0 == text_size(s).0).unwrap_or(TEXT_DEFAULT);
                let n = TEXTS.len();
                let to = if act & RESET != 0 { TEXT_DEFAULT } else if back { (now + n - 1) % n } else { (now + 1) % n };
                menu::set_value(s, "text", (to != TEXT_DEFAULT).then_some(TEXTS[to].0));
            }
            Some(&Item::Trainer(i)) => {
                if super::trainer::is_toggle(i) {
                    let on = if act & RESET != 0 { false } else { !crate::panels::f1::base::trainer::is_on(i) };
                    s.menu.note = super::trainer::set(&s.path, i, on);
                } else if act & CONFIRM != 0 && crate::panels::f1::base::trainer::is_held_group(i) {
                    // Enter steps a row of switches on, as right does (and saves it).
                    s.menu.note = Some(super::trainer::step(&s.path, i, false));
                } else if act & CONFIRM != 0 {
                    s.menu.note = Some(if super::trainer::is_all_off(i) { super::trainer::all_off(&s.path) } else { super::trainer::run(i) });
                } else if act & RESET == 0 && crate::panels::f1::base::trainer::is_list(i) {
                    // Left and right step through the picks the row lists.
                    s.menu.note = Some(super::trainer::step(&s.path, i, back));
                }
            }
            Some(&Item::TrainerFold(k)) => {
                if act & CONFIRM != 0 {
                    if k == super::trainer::BOUND && super::trainer::fold_items(k).is_empty() {
                        // Nothing to show there yet: how an option gets one.
                        s.menu.note = Some(t("trainer.hotkey.how").to_owned());
                        return;
                    }
                    super::trainer::set_page(Some(k));
                    s.menu.look.row[tab] = 0;
                    s.menu.look.top = None;
                }
            }
            // Left and right pick a vehicle, Enter spawns it.
            Some(&Item::TrainerVehicle(c)) => {
                if act & CONFIRM != 0 {
                    s.menu.note = Some(super::trainer::spawn_picked(c));
                } else {
                    let (all, at) = super::trainer::class_values(c);
                    let n = all.len().max(1);
                    let to = if act & RESET != 0 { 0 } else if back { (at + n - 1) % n } else { (at + 1) % n };
                    super::trainer::pick_vehicle(c, to);
                }
            }
            Some(Item::TrainerTempt) => {
                if act & CONFIRM != 0 {
                    s.menu.look.ask_tempt = true;
                }
            }
            Some(&Item::Online(r)) => {
                if act & RESET == 0 {
                    let step = if act & CONFIRM != 0 { 0 } else if back { -1 } else { 1 };
                    let page = online::page();
                    let prev_row = s.menu.look.row.get(tab).copied().unwrap_or(0);
                    match online::run(&s.path, r, step) {
                        online::Done::Note(n) => s.menu.note = (!n.is_empty()).then_some(n),
                        online::Done::Type(f) => open_text_box(s, f),
                        online::Done::Quiet => {}
                    }
                    let new_page = online::page();
                    if new_page != page {
                        if online::parent(new_page) == Some(page) {
                            let mut st = ONLINE_PARENT_ROWS.lock().unwrap_or_else(|e| e.into_inner());
                            st.push((page, prev_row));
                        } else if new_page == online::Page::Root {
                            ONLINE_PARENT_ROWS.lock().unwrap_or_else(|e| e.into_inner()).clear();
                        }
                        s.menu.look.row[tab] = 0;
                        s.menu.look.top = None;
                    } else {
                        let new_len = online::rows(&s.path).len();
                        if new_len > 0 && s.menu.look.row[tab] >= new_len {
                            s.menu.look.row[tab] = new_len - 1;
                            s.menu.look.top = None;
                        }
                    }
                }
            }
            Some(&Item::Map(r)) => {
                let step = if act & CONFIRM != 0 { 0 } else if back { -1 } else { 1 };
                match crate::map::run(r, step, act & RESET != 0) {
                    crate::map::Outcome::Note(n) => s.menu.note = (!n.is_empty()).then_some(n),
                    crate::map::Outcome::OpenSearch => open_map_search_box(s),
                    crate::map::Outcome::Quiet => {}
                }
                let new_len = crate::map::rows().len();
                if new_len > 0 && s.menu.look.row[tab] >= new_len {
                    s.menu.look.row[tab] = new_len - 1;
                    s.menu.look.top = None;
                }
            }
            Some(Item::GraphicsAdvanced) => {
                if act & RESET != 0 {
                    s.menu.look.graphics_advanced = false;
                } else if act & (CONFIRM | LEFT | RIGHT) != 0 {
                    s.menu.look.graphics_advanced = !s.menu.look.graphics_advanced;
                }
            }
            Some(Item::ShowTrainer) => {
                let now_shown = !crate::panels::f1::base::trainer::locked();
                let next_shown = if act & RESET != 0 { false } else { !now_shown };
                let cur_tab_name = tabs.get(tab).map(|t| t.name);
                let cur_row = s.menu.look.row.get(tab).copied().unwrap_or(0);
                if let Some(msg) = super::trainer::set_shown(&s.path, next_shown) {
                    s.menu.note = Some(msg);
                }
                keep_tab_by_name(s, cur_tab_name, cur_row);
            }
            Some(&Item::Neural(k)) => {
                let r = neural::row(k);
                let n = r.values.len();
                let to = (act & RESET == 0).then_some((r.at + if back { n - 1 } else { 1 }) % n);
                s.menu.note = neural::set(&s.path, k, to).err();
            }
            Some(Item::Heap) => {
                if act & RESET == 0 {
                    let now = super::extra::asked().or(super::extra::heap().flatten());
                    let to = match now {
                        Some(1024) if !back => 2048,
                        Some(2048) if back => 1024,
                        Some(mb @ (1024 | 2048)) => mb,
                        _ => if back { 2048 } else { 1024 },
                    };
                    if Some(to) != now && !super::extra::set_heap(to) {
                        s.menu.note = Some(t("look.heap.refused").to_owned());
                    }
                }
            }
            Some(&Item::Start(i)) if super::picture::is_preset(i) => {
                if act & RESET != 0 {
                    super::picture::reset_preset(s);
                } else if act & CONFIRM != 0 {
                    let at = super::picture::current(s, i);
                    super::picture::apply_preset(s, i, at);
                } else if s.menu.look.fullscreen {
                    let n = super::extra::STARTS[i].values.len();
                    let cur = super::picture::current(s, i);
                    let to = if back { (cur + n - 1) % n } else { (cur + 1) % n };
                    super::picture::apply_preset(s, i, to);
                } else {
                    super::picture::step_preset(s, i, back);
                }
            }
            Some(&Item::Start(i)) if super::extra::fixed(i) => {
                s.menu.note = Some(t(if super::extra::follows_controller(i) { "look.start.follows_controller" } else { "look.start.fixed" }).to_owned());
            }
            // Darner's rows this build has no feature for yet: shown, not changed.
            Some(&Item::Start(i)) if waiting(s, i).is_some() => {
                s.menu.note = waiting(s, i).map(|n| t(n).to_owned());
            }
            Some(&Item::Start(i)) => {
                if act & RESET != 0 {
                    reset_start_item(s, i);
                } else {
                    let n = super::extra::STARTS[i].values.len();
                    let now = super::extra::current(s, i);
                    let to = if back { (now + n - 1) % n } else { (now + 1) % n };
                    super::extra::pick(s, i, to);
                    let o = &super::extra::STARTS[i];
                    super::picture::after_set(o.key, o.values[to].0);
                }
            }
            Some(Item::See) => {
                let now = menu::SEES.iter().position(|&v| v == menu::see(s)).unwrap_or(2);
                let count = menu::SEES.len();
                let to = if act & RESET != 0 {
                    menu::SEE_DEFAULT
                } else {
                    menu::SEES[if back { (now + count - 1) % count } else { (now + 1) % count }]
                };
                menu::set_see(s, to);
            }
            Some(Item::Console) if menu::console_fixed() => {
                s.menu.note = Some(t("look.console.cli").to_owned());
            }
            Some(Item::Console) => {
                if act & RESET == 0 || menu::series_s(s) {
                    menu::switch_console(s);
                }
            }
            Some(Item::KeyboardDriving) => {
                let now = usize::from(mouse::keyboard_driving_wanted());
                let to = if act & RESET != 0 { 0 } else { 1 - now };
                if to != now {
                    menu::set_keyboard_driving(s, to != 0);
                }
            }
            Some(Item::Mnk) => match mnk_fixed() {
                Some(var) => s.menu.note = Some(crate::panels::f1::base::core::i18n::format("look.start.fixed_by", &[&var])),
                // Off by default: the mouse is not captured unless it is on.
                None => set_mnk(s, act & RESET == 0 && !mouse::live_enabled()),
            },
            Some(Item::Profile) => {
                let n = mouse::Profile::ALL.len();
                let now = profile_index();
                let to = if act & RESET != 0 { 0 } else if back { (now + n - 1) % n } else { (now + 1) % n };
                set_profile(s, to);
            }
            Some(Item::ResetControls) => {
                if act & CONFIRM != 0 {
                    if !armed {
                        s.menu.note = Some(t("look.reset_controls.again").to_owned());
                    } else {
                        s.menu.note = Some(match mouse::reset_defaults() {
                            Ok(_) => t("look.reset_controls.done").to_owned(),
                            Err(e) => crate::panels::f1::base::core::i18n::format("look.mnk.not_saved", &[&e]),
                        });
                    }
                }
            }
            Some(Item::PadMap) => {
                if act & CONFIRM != 0 {
                    start_mapping(s);
                } else if act & RESET != 0 {
                    s.menu.note = Some(match mouse::set_pad_buttons(None) {
                        Ok(_) => t("look.padmap.reset").to_owned(),
                        Err(e) => crate::panels::f1::base::core::i18n::format("look.padmap.not_saved", &[&e]),
                    });
                }
            }
            Some(Item::PadFind) => {
                if act & CONFIRM != 0 {
                    s.menu.look.finding = Some((true, std::time::Instant::now()));
                    bindings::finding(true);
                    s.menu.note = Some(t("look.padbind.find.listening").to_owned());
                }
            }
            Some(&Item::PadBind(i)) => {
                let n = bindings::ACTIONS.len();
                let now = pad_action_index(i);
                let to = if act & RESET != 0 { 0 } else if back { (now + n - 1) % n } else { (now + 1) % n };
                set_pad_binding(s, i, to);
            }
            Some(&Item::Bind(i)) => {
                // Enter replaces the row's first key; Right adds one more.
                let add = act & RIGHT != 0;
                if act & CONFIRM != 0 || add {
                    if mouse::live_enabled() {
                        menu::start_rebind(s, i, add);
                        let hint = if add { "look.bind.listening_add" } else { "look.bind.listening" };
                        s.menu.note = Some(t(hint).to_owned());
                    } else {
                        s.menu.note = Some(t("look.bind.needs_mnk").to_owned());
                    }
                }
            }
            Some(&Item::Opt(o)) => match s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
                Some(var) => s.menu.note = Some(crate::panels::f1::base::core::i18n::format("menu.note.fixed_by_env", &[&var])),
                None if act & RESET != 0 => menu::change(s, o, None),
                None => {
                    let count = s.opts[o].def.choices.len() + 1;
                    let now = menu::index(s.opts[o].wanted);
                    let next = s
                        .menu
                        .look
                        .fullscreen
                        .then(|| slider_step_opt(&s.opts[o], now, back))
                        .flatten()
                        .unwrap_or_else(|| if back { (now + count - 1) % count } else { (now + 1) % count });
                    menu::change(s, o, menu::pick(next));
                }
            },
            None => {}
        }
    } else if act & BACK != 0 {
        menu::request_close(s);
    }
}

/// Where the arrows take the cursor from QUICK's card `at` (of `cards`, three a line, the
/// tab's `len` rows after them): none when it is not a move (a card taken: only up and down
/// still move, and left and right change it); `len` is the action bar, past the last row
/// and before the first.
fn card_move(editing: bool, act: u32, at: usize, cards: usize, len: usize) -> Option<usize> {
    const LINE: usize = 3;
    let line_start = at / LINE * LINE;
    if !editing && act & LEFT != 0 {
        return Some(if at > line_start { at - 1 } else { at });
    }
    if !editing && act & RIGHT != 0 {
        return Some(if at + 1 < (line_start + LINE).min(cards) { at + 1 } else { at });
    }
    if editing && act & (UP | DOWN) != 0 {
        return Some(at);
    }
    if act & UP != 0 {
        return Some(if at >= LINE { at - LINE } else { len });
    }
    if act & DOWN != 0 {
        let next_line = line_start + LINE;
        return Some(if at + LINE < cards {
            at + LINE
        } else if next_line < cards {
            cards - 1
        } else {
            cards
        });
    }
    None
}

/// A row's control at the right of the list.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Control {
    /// Off or on, as a switch.
    Switch(bool),
    /// One of a list: the value, its place ("2 / 5") and both arrows.
    Choice,
}

/// A line of the list as it is laid out.
#[derive(Clone)]
enum Line {
    Heading(String),
    Row { label: String, value: String, values: Vec<String>, control: Control, dim: bool, pending: bool },
}

/// What the picture shows, read from the state under its lock, so that the
/// painting (at the present) needs nothing of it.
#[derive(Clone)]
struct View {
    shortcut: Option<dmenu::Hit>,
    phase:u8,
    preview:bool,
    graph: Vec<[f32;3]>,
    scale: u32,
    compact: bool,
    expert: bool,
    presets: Option<(usize, Vec<String>)>,
    chinese: bool,
    title: String,
    tabs: Vec<String>,
    tab: usize,
    lines: Vec<Line>,
    picked: usize,
    help_title: String,
    help_text: String,
    options: Vec<(String, bool)>,
    /// The option the cursor is on while a value is chosen from the list.
    pub(super) choosing: Option<usize>,
    notes: Vec<String>,
    foot_note: Option<String>,
    pad: bool,
    /// The pad is a PlayStation one: its buttons' names (Cross, Circle, L1...) are shown.
    playstation: bool,
    /// A QUICK card is taken (`Place::editing`).
    editing: bool,
    ask_reset: bool,
    /// The tab under the mouse (lit).
    hover_tab: Option<usize>,
    /// The list's first row (`dmenu::MenuView::top`).
    top: Option<(usize, bool)>,
    see: u8,
    /// The box as a column down the left edge (`dmenu::MenuView::dock`), or the right.
    dock: bool,
    dock_right: bool,
    fullscreen: bool,
    /// The text's own scale (letters and button prompts, not the layout).
    text: f32,
    words: Words,
    /// Per line: the tags beside its value.
    tags: Vec<Vec<(String, dmenu::Mark)>>,
    /// Per line: how its row is drawn.
    kinds: Vec<dmenu::RowKind>,
    /// QUICK's cards (`dmenu::MenuView::quick`), the search's words, and the cards beside the values.
    quick: usize,
    search: Option<String>,
    live: Option<dmenu::Live>,
    waiting: Option<dmenu::Waiting>,
    /// The action bar under the list (none while IMPORT SAVE's or AUTO-DETECT's list shows).
    bar: Option<dmenu::ActionBar>,
    /// The text box, open.
    text_box: Option<dmenu::TextBox>,
    /// Interactive Leonida Map pane state.
    map: Option<Arc<crate::map::MapCanvasData>>,
}

/// The look's own words in the language shown.
#[derive(Clone)]
struct Words {
    buttons: [(String, char); 5],
    reset_title: String,
    reset_text: String,
    yes: String,
    no: String,
}

/// The menu's layout: `middle`, `left` or `right` (the menu's file, else
/// `DARNER_MENU_LAYOUT`).
/// Whether the Frame ms / GPU % / VRAM % graphs are drawn (Menu > Graphs; anth_iv, 12-17).
fn menu_graphs(s: &State) -> bool {
    menu::value(s, "menu_graphs").or_else(|| std::env::var("DARNER_MENU_GRAPHS").ok()).is_none_or(|v| v.trim() != "0")
}

fn menu_layout(s: &State) -> String {
    menu::value(s, "menu_layout").or_else(|| std::env::var("DARNER_MENU_LAYOUT").ok()).unwrap_or_default()
}

fn upper(text: &str, chinese: bool) -> String {
    if chinese { text.to_owned() } else { text.to_uppercase() }
}

/// The sizes of the new look's text, smallest first: kept value, message key, scale (as
/// Darner's). Extra small (12-16, for long row descriptions) comes before the default, Small.
const TEXTS: [(&str, &str, f32); 5] = [
    ("xsmall", "look.text.xsmall", 0.88),
    ("small", "look.text.small", 1.0),
    ("medium", "look.text.medium", 1.12),
    ("large", "look.text.large", 1.25),
    ("xlarge", "look.text.xlarge", 1.4),
];
/// The default text size (Small): kept as no value.
const TEXT_DEFAULT: usize = 1;

fn text_size(s: &State) -> (&'static str, &'static str, f32) {
    let kept = menu::value(s, "text");
    TEXTS.iter().copied().find(|t| Some(t.0) == kept.as_deref()).unwrap_or(TEXTS[TEXT_DEFAULT])
}

/// The text size kept in the menu's file, by its name (`small` when none).
pub(super) fn text_name(s: &State) -> &'static str {
    text_size(s).0
}

/// The names of the text sizes, the default first.
pub(super) fn text_names() -> Vec<&'static str> {
    let mut names = vec![TEXTS[TEXT_DEFAULT].0];
    names.extend(TEXTS.iter().enumerate().filter(|&(i, _)| i != TEXT_DEFAULT).map(|(_, t)| t.0));
    names
}

fn heap_name(mb: Option<u32>) -> String {
    match mb {
        Some(mb) => format!("{mb} MiB"),
        None => format!("512 MiB ({})", t("look.heap.driver_default")),
    }
}

fn console_name(series_s: bool) -> &'static str {
    if series_s { "Xbox Series S" } else { "Xbox Series X" }
}

fn view(s: &State) -> View {
    let chinese = crate::panels::f1::base::core::i18n::language().starts_with("zh");
    let tabs = tabs(s);
    let tab = s.menu.look.tab.min(tabs.len() - 1);
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row.get(tab).copied().unwrap_or(0).min(list.len().saturating_sub(1));
    let console_words = [console_name(false).to_owned(), console_name(true).to_owned()];
    let mut lines = Vec::new();
    let mut picked = 0;
    let mut n = 0;
    let mut pending_any = false;
    let mut line_items: Vec<(usize, Item)> = Vec::new();
    for section in &tabs[tab].sections {
        if section.title == RESULTS {
            let words = s.menu.look.search.clone().unwrap_or_default();
            let found = crate::panels::f1::base::core::i18n::format("look.search.found", &[&section.items.len(), &words.trim()]);
            lines.push(Line::Heading(upper(&found, chinese)));
        } else {
            lines.push(Line::Heading(upper(t(section.title), chinese || !s.menu.look.expert)));
        }
        for item in &section.items {
            if n == at {
                picked = lines.len();
            }
            n += 1;
            line_items.push((lines.len(), *item));
            let line = match *item {
                Item::Folder(cache) => {
                    let choices = super::tools::folder_choices(cache);
                    let fixed = super::tools::folder_fixed(cache);
                    let pending = !fixed && super::tools::folder_pending(cache);
                    pending_any |= pending;
                    let value = if fixed { super::tools::folder_in_use(cache) } else { choices[super::tools::folder_at(cache, &choices)].1.clone() };
                    Line::Row {
                        label: t(if cache { "look.cache_folder.label" } else { "look.home_folder.label" }).to_owned(),
                        values: if fixed { vec![value.clone()] } else { choices.into_iter().map(|c| c.1).collect() },
                        value,
                        control: Control::Choice,
                        dim: fixed,
                        pending,
                    }
                }
                item @ (Item::Export | Item::Import | Item::Restart(_) | Item::ResetAll | Item::ExportSave | Item::ImportSave | Item::ExportControls | Item::ImportControls | Item::KeybindPresets | Item::AutoDetect | Item::ZipLogs | Item::Benchmark | Item::AddPlayer | Item::SwitchPlayer | Item::Close | Item::SaveQuit | Item::SaveNow | Item::Homestead) => {
                    let key = action_key(item).unwrap_or_default();
                    Line::Row {
                        label: t(&format!("{key}.label")).to_owned(),
                        value: t(&format!("{key}.value")).to_owned(),
                        values: vec![t(&format!("{key}.value")).to_owned()],
                        control: Control::Choice,
                        dim: false,
                        pending: false,
                    }
                }
                Item::KeyboardDriving => {
                    let on = mouse::keyboard_driving_wanted();
                    let pending = on != crate::panels::f1::base::vehicle::keyboard_driving();
                    pending_any |= pending;
                    Line::Row {
                        label: t("controls.keyboard_driving.label").to_owned(),
                        value: t(if on { "menu.choice.on" } else { "menu.choice.off" }).to_owned(),
                        values: vec![t("menu.choice.off").to_owned(), t("menu.choice.on").to_owned()],
                        control: Control::Switch(on),
                        dim: false,
                        pending,
                    }
                }
                Item::Mnk => {
                    let on = mouse::live_enabled();
                    let pending = mnk_fixed().is_none() && s.menu.initial_mnk.is_some_and(|orig| on != orig);
                    pending_any |= pending;
                    Line::Row {
                        label: t("look.mnk.label").to_owned(),
                        value: t(if on { "menu.choice.on" } else { "menu.choice.off" }).to_owned(),
                        values: vec![t("menu.choice.off").to_owned(), t("menu.choice.on").to_owned()],
                        control: Control::Switch(on),
                        dim: mnk_fixed().is_some(),
                        pending,
                    }
                }
                Item::Profile => {
                    let values: Vec<String> = mouse::Profile::ALL.iter().map(|&p| profile_name(p).to_owned()).collect();
                    Line::Row {
                        label: t("look.profile.label").to_owned(),
                        value: values[profile_index()].clone(),
                        values,
                        control: Control::Choice,
                        dim: !mouse::live_enabled(),
                        pending: false,
                    }
                }
                Item::ResetControls => Line::Row {
                    label: t("look.reset_controls.label").to_owned(),
                    value: t("look.reset_controls.value").to_owned(),
                    values: vec![t("look.reset_controls.value").to_owned()],
                    control: Control::Choice,
                    dim: false,
                    pending: false,
                },
                Item::Bind(i) => {
                    let value = if menu::rebinding(s) == Some(i) { t("look.bind.press").to_owned() } else { binding_shown(i) };
                    Line::Row {
                        label: t(&mouse::name_key(mouse::CONTROLS[i].key)).to_owned(),
                        values: vec![value.clone()],
                        value,
                        control: Control::Choice,
                        // Darner's: the keys play only with mouse and keyboard on.
                        dim: !mouse::live_enabled(),
                        pending: false,
                    }
                }
                Item::PadMap => {
                    let value = match s.menu.look.mapping {
                        Some(m) => crate::panels::f1::base::core::i18n::format("look.padmap.press", &[&MAP_STEPS[m.step.min(19)], &(m.step + 1)]),
                        None if crate::panels::f1::base::modules::gameinput::generic_mapped().is_some() => t("look.padmap.mapped").to_owned(),
                        None => t("look.padmap.default").to_owned(),
                    };
                    Line::Row {
                        label: t("look.padmap.label").to_owned(),
                        values: vec![value.clone()],
                        value,
                        control: Control::Choice,
                        dim: false,
                        pending: false,
                    }
                }
                Item::PadFind => {
                    let value = t(if s.menu.look.finding.is_some() { "look.padbind.find.press" } else { "look.padbind.find.value" }).to_owned();
                    Line::Row {
                        label: t("look.padbind.find.label").to_owned(),
                        values: vec![value.clone()],
                        value,
                        control: Control::Choice,
                        dim: false,
                        pending: false,
                    }
                }
                Item::PadBind(i) => Line::Row {
                    label: pad_button_name(i),
                    value: pad_action_name(bindings::binding(i)),
                    values: bindings::ACTIONS.iter().map(|&a| pad_action_name(a)).collect(),
                    control: Control::Choice,
                    dim: false,
                    pending: false,
                },
                Item::Text => Line::Row {
                    label: t("look.text.label").to_owned(),
                    value: t(text_size(s).1).to_owned(),
                    values: TEXTS.iter().map(|x| t(x.1).to_owned()).collect(),
                    control: Control::Choice,
                    dim: false,
                    pending: false,
                },
                Item::Trainer(i) => {
                    let (values, at) = super::trainer::values(i);
                    Line::Row {
                        label: super::trainer::label(i),
                        value: values[at].clone(),
                        values,
                        control: if super::trainer::is_toggle(i) { Control::Switch(at == 1) } else { Control::Choice },
                        dim: !crate::panels::f1::base::trainer::ready(),
                        pending: false,
                    }
                }
                Item::TrainerVehicle(c) => {
                    let (values, at) = super::trainer::class_values(c);
                    Line::Row {
                        label: super::trainer::class_label(c),
                        value: values.get(at).cloned().unwrap_or_default(),
                        values,
                        control: Control::Choice,
                        dim: !crate::panels::f1::base::trainer::ready(),
                        pending: false,
                    }
                }
                Item::TrainerTempt => Line::Row {
                    label: t("trainer.tempt.label").to_owned(),
                    value: t("menu.choice.off").to_owned(),
                    values: vec![t("menu.choice.off").to_owned(), t("menu.choice.on").to_owned()],
                    control: Control::Switch(false),
                    dim: false,
                    pending: false,
                },
                Item::TrainerFold(k) => {
                    let value = super::trainer::fold_value(k);
                    Line::Row {
                        label: super::trainer::fold_label(k),
                        values: vec![value.clone()],
                        value,
                        control: Control::Choice,
                        dim: false,
                        pending: false,
                    }
                }
                Item::Online(r) => {
                    let value = online::value(&s.path, r);
                    let control = online::switch(&s.path, r).map_or(Control::Choice, Control::Switch);
                    Line::Row { label: online::label(&s.path, r), value: value.clone(), values: vec![value], control, dim: false, pending: false }
                }
                Item::Map(r) => {
                    let value = crate::map::value(r);
                    let choices = crate::map::choices(r);
                    let values = if choices.is_empty() { vec![value.clone()] } else { choices };
                    let control = crate::map::switch(r).map_or(Control::Choice, Control::Switch);
                    Line::Row { label: crate::map::label(r), value, values, control, dim: false, pending: false }
                }
                Item::Neural(k) => {
                    let r = neural::row(k);
                    Line::Row {
                        label: neural::label(k), value: r.values[r.at].clone(), values: r.values,
                        control: if matches!(k, "enabled" | "mask" | "ui") { Control::Switch(r.at == 1) } else { Control::Choice }, dim: false, pending: false,
                    }
                }
                Item::GraphicsAdvanced => Line::Row {
                    label: t("look.graphics_advanced.label").to_owned(),
                    value: t(if s.menu.look.graphics_advanced { "look.graphics_advanced.hide" } else { "look.graphics_advanced.show" }).to_owned(),
                    values: vec![
                        t("look.graphics_advanced.show").to_owned(),
                        t("look.graphics_advanced.hide").to_owned(),
                    ],
                    control: Control::Switch(s.menu.look.graphics_advanced),
                    dim: false,
                    pending: false,
                },
                Item::ShowTrainer => {
                    let shown = !crate::panels::f1::base::trainer::locked();
                    Line::Row {
                        label: t("look.show_trainer.label").to_owned(),
                        value: t(if shown { "menu.choice.on" } else { "menu.choice.off" }).to_owned(),
                        values: vec![t("menu.choice.off").to_owned(), t("menu.choice.on").to_owned()],
                        control: Control::Switch(shown),
                        dim: false,
                        pending: false,
                    }
                }
                Item::Heap => {
                    let read = super::extra::heap();
                    let pending = super::extra::asked().is_some_and(|a| Some(Some(a)) != read);
                    pending_any |= pending;
                    let shown = super::extra::asked().map(Some).or(read);
                    Line::Row {
                        label: t("look.heap.label").to_owned(),
                        value: shown.map_or_else(|| t("look.heap.unknown").to_owned(), heap_name),
                        values: super::extra::HEAPS.iter().map(|&mb| heap_name(Some(mb))).collect(),
                        control: Control::Choice,
                        dim: read.is_none(),
                        pending,
                    }
                }
                Item::Start(i) => {
                    let o = &super::extra::STARTS[i];
                    let here = super::base::ready::has_here(o.key).and_then(|v| o.values.iter().position(|(value, _)| *value == v));
                    let at = here.unwrap_or_else(|| {
                        if super::picture::is_preset(i) {
                            super::picture::current(s, i)
                        } else {
                            super::extra::shown(s, i)
                        }
                    });
                    let fixed = super::extra::fixed(i);
                    let values: Vec<String> = o.values.iter().map(|v| super::picture::value_name(o.key, v.0, v.1)).collect();
                    let off_on = o.values.len() == 2 && o.values.iter().all(|v| v.1.starts_with("menu.choice.o"));
                    let preset_pending = super::picture::is_preset(i)
                        && !menu::console_fixed()
                        && menu::series_s(s) != (crate::panels::f1::base::console::current() == crate::panels::f1::base::console::Console::SeriesS);
                    let start_pending = !fixed
                        && super::extra::needs_restart(i)
                        && s.menu.running_starts.get(i).is_some_and(|&orig| orig != super::extra::current(s, i));
                    let pending = preset_pending || start_pending;
                    pending_any |= pending;
                    Line::Row {
                        label: t(&format!("look.start.{}.label", o.key)).to_owned(),
                        value: if o.key == "sensitivity" { format!("{:.2}", mouse::look_sensitivity()) } else { values[at].clone() },
                        control: if off_on { Control::Switch(o.values[at].0 == "1") } else { Control::Choice },
                        values,
                        dim: fixed || waiting(s, i).is_some(),
                        pending,
                    }
                }
                Item::See => Line::Row {
                    label: t("look.see.label").to_owned(),
                    value: format!("{} %", menu::see(s)),
                    values: menu::SEES.iter().map(|v| format!("{v} %")).collect(),
                    control: Control::Choice,
                    dim: false,
                    pending: false,
                },
                Item::Console => {
                    let chosen = menu::series_s(s);
                    let running = crate::panels::f1::base::console::current() == crate::panels::f1::base::console::Console::SeriesS;
                    let pending = !menu::console_fixed() && chosen != running;
                    pending_any |= pending;
                    Line::Row {
                        label: t("look.console.label").to_owned(),
                        value: console_words[usize::from(chosen)].clone(),
                        values: console_words.to_vec(),
                        control: Control::Choice,
                        dim: menu::console_fixed(),
                        pending,
                    }
                }
                Item::Opt(o) => {
                    let opt = &s.opts[o];
                    let label = if !s.menu.look.expert && opt.def.key=="upscaler_mode" {"Upscaling quality".into()} else {menu::setting_label(opt.def).to_owned()};
                    match &opt.env {
                        Some((text, _)) => Line::Row {
                            label,
                            value: text.clone(),
                            values: vec![text.clone()],
                            control: Control::Choice,
                            dim: true,
                            pending: false,
                        },
                        None => {
                            let values: Vec<String> = std::iter::once(opt.display_text(None))
                                .chain((0..opt.def.choices.len()).map(|i| opt.display_text(Some(i))))
                                .collect();
                            let texts: Vec<&str> = opt.def.choices.iter().map(|c| c.text).collect();
                            let control = match opt.wanted {
                                Some(i) if texts == ["off", "on"] => Control::Switch(i == 1),
                                _ => Control::Choice,
                            };
                            let pending = opt.wanted != opt.running && matches!(s.opt_when(o), When::Start(_));
                            pending_any |= pending;
                            let values: Vec<String> = values.into_iter().enumerate().map(|(j, v)| with_size(s, opt, j.checked_sub(1), v)).collect();
                            let value = if !s.menu.look.expert && opt.wanted.is_none() {
                                let name=match opt.def.key {
                                    "upscaler"=>"Automatic".to_owned(),
                                    _ if opt.def.target.layer_default()==Some("off")=>"Off (Default)".into(),
                                    _ if opt.def.target.layer_default()==Some("on")=>"On (Default)".into(),
                                    _ if opt.def.target.layer_default().is_none()=>"Game Default".into(),
                                    _=>opt.display_text(None),
                                };
                                with_size(s,opt,None,name)
                            } else {with_size(s, opt, opt.wanted, opt.display_text(opt.wanted))};
                            Line::Row { label, value, values, control, dim: unused(s, opt), pending }
                        }
                    }
                }
            };
            let line = match line {
                Line::Row { label, value, values, control, .. } if not_ready(s, *item).is_some() => Line::Row { label, value, values, control, dim: true, pending: false },
                line => line,
            };
            lines.push(line);
        }
    }
    // What the description beside the list is about: the bar's focus, else the row picked.
    let subject = if s.menu.look.bar.is_some() { bar_subject(s) } else { list.get(at).copied() };
    let (help_title, help_text, options, mut notes) = match subject.as_ref() {
        Some(Item::Export) => (
            t("look.share.export.label").to_owned(),
            crate::panels::f1::base::core::i18n::format("look.share.export.about", &[&super::share::FILE_NAME]),
            Vec::new(),
            vec![t("look.share.effect").to_owned()],
        ),
        Some(Item::Import) => (
            t("look.share.import.label").to_owned(),
            t("look.share.import.about").to_owned(),
            Vec::new(),
            vec![t("look.share.effect").to_owned()],
        ),
        Some(Item::Restart(key)) => (
            t(&format!("{key}.label")).to_owned(),
            t(&format!("{key}.about")).to_owned(),
            Vec::new(),
            Vec::new(),
        ),
        Some(&Item::Folder(cache)) => {
            let key = if cache { "look.cache_folder" } else { "look.home_folder" };
            let choices = super::tools::folder_choices(cache);
            let at = super::tools::folder_at(cache, &choices);
            let mut notes = vec![t("look.console.next").to_owned()];
            if super::tools::folder_fixed(cache) {
                notes.push(crate::panels::f1::base::core::i18n::format("look.folder.fixed", &[&if cache { "DARNER_CACHE_DIR" } else { "DARNER_HOME" }]));
            }
            notes.push(format!("	{}", crate::panels::f1::base::core::i18n::format("look.folder.in_use", &[&super::tools::folder_in_use(cache)])));
            (
                t(&format!("{key}.label")).to_owned(),
                t(&format!("{key}.about")).to_owned(),
                choices.into_iter().enumerate().map(|(j, c)| (c.1, j == at)).collect(),
                notes,
            )
        }
        Some(&item @ (Item::ResetAll | Item::ExportSave | Item::ImportSave | Item::ExportControls | Item::ImportControls | Item::KeybindPresets | Item::AutoDetect | Item::ZipLogs | Item::Benchmark | Item::AddPlayer | Item::SwitchPlayer | Item::Close | Item::SaveQuit | Item::SaveNow | Item::Homestead)) => {
            let key = tools_action(item).unwrap_or_default();
            (t(&format!("{key}.label")).to_owned(), t(&format!("{key}.about")).to_owned(), Vec::new(), Vec::new())
        }
        Some(Item::KeyboardDriving) => (
            t("controls.keyboard_driving.label").to_owned(),
            t("controls.about.keyboard_driving").to_owned(),
            vec![
                (t("menu.choice.off").to_owned(), !mouse::keyboard_driving_wanted()),
                (t("menu.choice.on").to_owned(), mouse::keyboard_driving_wanted()),
            ],
            Vec::new(),
        ),
        Some(Item::Mnk) => {
            let on = mouse::live_enabled();
            let mut notes = vec![t("look.console.next").to_owned()];
            if let Some(var) = mnk_fixed() {
                notes.push(crate::panels::f1::base::core::i18n::format("look.start.fixed_by", &[&var]));
            }
            (
                t("look.mnk.label").to_owned(),
                t("look.mnk.about").to_owned(),
                vec![(t("menu.choice.off").to_owned(), !on), (t("menu.choice.on").to_owned(), on)],
                notes,
            )
        }
        Some(Item::Profile) => (
            t("look.profile.label").to_owned(),
            t("look.profile.about").to_owned(),
            mouse::Profile::ALL.iter().map(|&p| (profile_name(p).to_owned(), p == mouse::profile())).collect(),
            vec![t("look.bind.saved").to_owned()],
        ),
        Some(Item::ResetControls) => (
            t("look.reset_controls.label").to_owned(),
            t("look.reset_controls.about").to_owned(),
            Vec::new(),
            vec![t("look.bind.saved").to_owned()],
        ),
        Some(Item::PadMap) => (
            t("look.padmap.label").to_owned(),
            t("look.padmap.about").to_owned(),
            Vec::new(),
            match crate::panels::f1::base::modules::gameinput::generic_mapped() {
                Some(now) => vec![t("look.padmap.saved").to_owned(), crate::panels::f1::base::core::i18n::format("look.padmap.now", &[&now])],
                None => vec![t("look.padmap.saved").to_owned()],
            },
        ),
        Some(Item::PadFind) => (
            t("look.padbind.find.label").to_owned(),
            t("look.padbind.find.about").to_owned(),
            Vec::new(),
            vec![t("look.padbind.saved").to_owned(), t("look.padbind.extra_note").to_owned()],
        ),
        Some(&Item::PadBind(i)) => {
            let now = bindings::binding(i);
            let mut notes = vec![t("look.padbind.saved").to_owned()];
            if let Action::Macro(m) = now {
                notes.push(match bindings::macro_text(m) {
                    None => crate::panels::f1::base::core::i18n::format("look.padbind.macro_empty", &[&(m + 1)]),
                    Some((text, true)) => crate::panels::f1::base::core::i18n::format("look.padbind.macro_is", &[&(m + 1), &text]),
                    Some((text, false)) => crate::panels::f1::base::core::i18n::format("look.padbind.macro_bad", &[&(m + 1), &text]),
                });
            }
            if matches!(now, Action::Trainer(_)) {
                notes.push(t("look.padbind.trainer_note").to_owned());
            }
            if bindings::BUTTONS[i].bit & crate::panels::f1::base::modules::gameinput::extra_pad_buttons() != 0 {
                notes.push(t("look.padbind.extra_note").to_owned());
            }
            notes.push(t("look.padbind.while_menu").to_owned());
            (
                pad_button_name(i),
                t("look.padbind.about").to_owned(),
                bindings::ACTIONS.iter().map(|&a| (pad_action_name(a), a == now)).collect(),
                notes,
            )
        }
        Some(&Item::Bind(i)) => {
            let mut notes = vec![t("look.bind.saved").to_owned()];
            if let Some(other) = mouse::shares_with(mouse::CONTROLS[i].key) {
                notes.insert(0, crate::panels::f1::base::core::i18n::format("look.bind.shared", &[&t(&mouse::name_key(other))]));
            }
            if !mouse::live_enabled() {
                notes.push(t("look.bind.needs_mnk").to_owned());
            }
            (
                t(&mouse::name_key(mouse::CONTROLS[i].key)).to_owned(),
                t("look.bind.about").to_owned(),
                vec![(binding_shown(i), true)],
                notes,
            )
        }
        Some(Item::Text) => (
            t("look.text.label").to_owned(),
            t("look.text.about").to_owned(),
            TEXTS.iter().map(|x| (t(x.1).to_owned(), x.0 == text_size(s).0)).collect(),
            Vec::new(),
        ),
        Some(&Item::Trainer(i)) => {
            let (values, at) = super::trainer::values(i);
            let options = if super::trainer::is_toggle(i) { values.into_iter().enumerate().map(|(j, v)| (v, j == at)).collect() } else { Vec::new() };
            let mut notes = super::trainer::notes();
            notes.insert(0, match s.menu.look.capture.as_ref().filter(|c| c.option == i) {
                Some(_) => crate::panels::f1::base::core::i18n::format("trainer.hotkey.prompt", &[&super::trainer::label(i)]),
                None => t("trainer.hotkey.how").to_owned(),
            });
            (super::trainer::label(i), super::trainer::about(i), options, notes)
        }
        Some(&Item::TrainerFold(k)) => (
            super::trainer::fold_label(k),
            t("trainer.fold.about").to_owned(),
            Vec::new(),
            vec![t("trainer.hotkey.how").to_owned()],
        ),
        Some(&Item::TrainerVehicle(c)) => {
            let mut notes = super::trainer::notes();
            if super::trainer::gives_weapons(c) {
                // A weapon is given by a direct call, not the script functions that note is about.
                notes.retain(|n| n != t("trainer.untested"));
            }
            let (about, how) = super::trainer::class_about(c);
            notes.insert(0, t(how).to_owned());
            (super::trainer::class_label(c), t(about).to_owned(), Vec::new(), notes)
        }
        Some(Item::TrainerTempt) => (t("trainer.tempt.label").to_owned(), t("trainer.tempt.about").to_owned(), Vec::new(), Vec::new()),
        Some(&Item::Online(r)) => {
            let (about, chat) = online::about(r);
            (online::label(&s.path, r), about, Vec::new(), chat)
        }
        Some(&Item::Map(r)) => {
            let (title, about, notes) = crate::map::about_row(r);
            (title, about, Vec::new(), notes)
        }
        Some(&Item::Neural(k)) => {
            let r = neural::row(k);
            let options = r.values.into_iter().enumerate().map(|(i,v)| (v, i == r.at)).collect();
            (neural::label(k), r.help, options, vec![crate::panels::f1::base::gpu::dlss::neural::status()])
        }
        Some(Item::GraphicsAdvanced) => (
            t("look.graphics_advanced.label").to_owned(),
            t("look.graphics_advanced.about").to_owned(),
            Vec::new(),
            Vec::new(),
        ),
        Some(Item::ShowTrainer) => (
            t("look.show_trainer.label").to_owned(),
            t("look.show_trainer.about").to_owned(),
            vec![
                (t("menu.choice.off").to_owned(), crate::panels::f1::base::trainer::locked()),
                (t("menu.choice.on").to_owned(), !crate::panels::f1::base::trainer::locked()),
            ],
            Vec::new(),
        ),
        Some(Item::Heap) => {
            let read = super::extra::heap();
            let mut notes = vec![t("look.heap.admin").to_owned()];
            if read.is_none() {
                notes.push(t("look.heap.unknown").to_owned());
            }
            if let Some(a) = super::extra::asked() {
                notes.push(format!("\t{}", crate::panels::f1::base::core::i18n::format("look.heap.asked", &[&heap_name(Some(a))])));
            }
            (
                t("look.heap.label").to_owned(),
                t("look.heap.about").to_owned(),
                super::extra::HEAPS.iter().map(|&mb| (heap_name(Some(mb)), read == Some(Some(mb)))).collect(),
                notes,
            )
        }
        Some(&Item::Start(i)) => {
            let o = &super::extra::STARTS[i];
            let at = super::extra::shown(s, i);
            let mut notes = if super::extra::is_live(o.key) {
                Vec::new()
            } else {
                vec![t("look.console.next").to_owned()]
            };
            if super::extra::follows_controller(i) {
                notes.push(t("look.start.follows_controller").to_owned());
            } else if super::extra::fixed(i) {
                notes.push(crate::panels::f1::base::core::i18n::format("look.start.fixed_by", &[&o.first.unwrap_or("")]));
            }
            if o.key == "controls" {
                // Darner's fourth value, which the row's text came before.
                notes.push(t("look.controls.dualsense_about").to_owned());
            }
            if o.key == "fg_backend" {
                // Which one runs now: automatic does not say, and a pick waits for the next start.
                let streamline = crate::panels::f1::base::gpu::slfg::live();
                let now = if streamline { "Streamline" } else { t("look.fg_backend.darner") };
                notes.push(crate::panels::f1::base::core::i18n::format("look.fg_backend.now", &[&now]));
                // (Also while Streamline still runs: it is the pick that takes the pictures away at the next start.)
                if o.values[at].0 == "darner" && crate::render::mfg::needs_streamline() {
                    notes.push(t("look.fg_backend.unlocker").to_owned());
                }
                if o.values[at].0 == "streamline" && crate::render::mfg::is_held_by_streamline() {
                    notes.push(t("look.fg_backend.two").to_owned());
                }
                notes.push(crate::render::streamline::status());
            }
            if o.key == "pc_controls"
                && let Some(file) = darner_input::truekeys::file()
            {
                notes.push(file.display().to_string());
            }
            if matches!(o.key, "mfg_unlocker" | "force_mfg_rtx40") {
                notes.push(crate::render::mfg::status().to_owned());
            }
            if o.key == "ray_reconstruction" {
                notes.push(format!("\t{}", crate::render::rr::status()));
            }
            if o.key == "rr_raw" {
                notes.push(format!("\t{}", crate::render::rr::raw_status()));
            }
            if o.key == "vsync" {
                notes.push(format!("\t{}", crate::render::refresh::vsync_status()));
            }
            if o.key == "native_mouse" && !mouse::live_enabled() {
                notes.push(t("look.native_mouse.needs_mnk").to_owned());
            }
            if o.key == "mouse_capture" && !mouse::live_enabled() {
                notes.push(t("look.mouse_capture.needs_mnk").to_owned());
            }
            if o.key == "pause_entries" && crate::panels::f1::base::achievements::pause::changed_by_another() {
                notes.insert(0, t("look.start.pause_entries.changed").to_owned());
            }
            if super::picture::is_preset(i) {
                let chosen = menu::series_s(s);
                let running = crate::panels::f1::base::console::current() == crate::panels::f1::base::console::Console::SeriesS;
                if menu::console_fixed() {
                    notes.push(t("look.console.cli").to_owned());
                } else if chosen != running {
                    notes.push(t("look.console.next").to_owned());
                }
                notes.push(format!("\t{}", crate::panels::f1::base::core::i18n::format("menu.status.this_run", &[&console_name(running)])));
            }
            if let Some(note) = waiting(s, i) {
                notes = vec![t(note).to_owned()];
            }
            (
                super::extra::words(o.key, "label").to_owned(),
                super::extra::words(o.key, "about").to_owned(),
                o.values.iter().enumerate().map(|(j, v)| (super::picture::value_name(o.key, v.0, v.1), j == at)).collect(),
                notes,
            )
        }
        Some(Item::See) => (
            t("look.see.label").to_owned(),
            t("look.see.about").to_owned(),
            menu::SEES.iter().map(|&v| (format!("{v} %"), v == menu::see(s))).collect(),
            Vec::new(),
        ),
        Some(Item::Console) => {
            let chosen = menu::series_s(s);
            let running = crate::panels::f1::base::console::current() == crate::panels::f1::base::console::Console::SeriesS;
            let mut notes = vec![t("look.console.next").to_owned()];
            if menu::console_fixed() {
                notes.push(t("look.console.cli").to_owned());
            }
            notes.push(format!("\t{}", crate::panels::f1::base::core::i18n::format("menu.status.this_run", &[&console_name(running)])));
            (
                t("look.console.label").to_owned(),
                t("look.console.about").to_owned(),
                vec![(console_words[0].clone(), !chosen), (console_words[1].clone(), chosen)],
                notes,
            )
        }
        Some(&Item::Opt(o)) => {
            let opt = &s.opts[o];
            // The default named for whose it is: the game's or the layer's.
            let layer = opt.def.target.layer_default().is_some();
            let short = crate::panels::f1::base::core::i18n::text(if layer { "menu.value.default" } else { "menu.value.title" });
            let shown = opt.display_text(None);
            let whose = t(if layer { "look.default.layer_name" } else { "look.default.title_name" });
            // "Default (Darner): DLSS ...", the value known after a colon.
            let detail = shown.strip_prefix(short).map(str::trim).and_then(|d| d.strip_prefix('(')).and_then(|d| d.strip_suffix(')'));
            let default_text = match detail {
                Some(d) if !d.is_empty() => format!("{whose}: {d}"),
                _ => whose.to_owned(),
            };
            let mut options = vec![(with_size(s, opt, None, default_text), opt.wanted.is_none())];
            options.extend((0..opt.def.choices.len()).map(|i| (with_size(s, opt, Some(i), opt.display_text(Some(i))), opt.wanted == Some(i))));
            let mut notes = Vec::new();
            if opt.def.key == "upscaler" {
                notes.push("Select DLSS and use the DLSS 5 tab for optional neural rendering.".to_owned());
            }
            if matches!(opt.def.key, "scaling_mode" | "upscaler_mode") {
                let (w, h) = output_size(s);
                notes.push(crate::panels::f1::base::core::i18n::format("look.res.output", &[&format!("{w} × {h}")]));
                if unused(s, opt) {
                    notes.push(t(if opt.def.key == "scaling_mode" { "look.res.unused_upscaler" } else { "look.res.needs_upscaler" }).to_owned());
                }
            }
            match (&opt.env, opt.def.env) {
                (Some((text, _)), Some(var)) => notes.push(crate::panels::f1::base::core::i18n::format("menu.effect.env", &[&var, text])),
                _ => {
                    let when = s.opt_when(o);
                    let soon = matches!(when, When::Now | When::Reset);
                    let running = if opt.wanted != opt.running && !soon {
                        crate::panels::f1::base::core::i18n::format("menu.status.this_run", &[&opt.display_text(opt.running)])
                    } else {
                        super::ours_status(opt.def.target)
                    };
                    // A line after a tab: plain help under the pink note, in white.
                    notes.push(format!("{}\t{running}", super::file::when_localized(when)));
                }
            }
            if opt.env.is_none() {
                // What the first value, the default, is.
                let key = if opt.def.target.layer_default().is_some() { "look.default.layer" } else { "look.default.title" };
                notes.push(format!("	{}", t(key)));
            }
            if !s.live && opt.def.target.in_block() {
                notes.push(t("menu.status.no_hooks").to_owned());
            }
            (menu::setting_label(opt.def).to_owned(), menu::setting_about(opt.def).to_owned(), options, notes)
        }
        // A bar trigger with nothing of its own: its name, and what its menu holds.
        None => match s.menu.look.bar {
            Some(spot) => {
                let held: Vec<String> = entries_of(spot)
                    .iter()
                    .filter_map(|e| match entry_line(e) {
                        dmenu::BarLine::Entry { label, .. } => Some(label),
                        dmenu::BarLine::Divider => None,
                    })
                    .collect();
                (spot_label(spot), held.join(" · "), Vec::new(), Vec::new())
            }
            None => (String::new(), String::new(), Vec::new(), Vec::new()),
        },
    };
    if let Some(why) = subject.and_then(|item| not_ready(s, item)) {
        notes = vec![why.to_owned()];
    }
    // An untested option of the title's: its effect here is not known.
    if matches!(subject, Some(Item::Opt(o)) if s.opts[o].def.page == Page::Untested) {
        notes.push(format!("\t{}", t("menu.page_about.untested")));
    }
    let foot_note = match &s.menu.note {
        Some(note) => Some(note.clone()),
        None if pending_any => Some(t("look.pending_restart").to_owned()),
        None => None,
    };
    // The tags beside the values: the tab a search result is in, untested, waiting for a
    // restart, listening for a key, and a key two controls share (that did not by default).
    let bound: Vec<String> = (0..mouse::CONTROLS.len()).map(binding_shown).collect();
    let unbound = t("look.bind.none");
    let playstation = crate::panels::f1::base::modules::gameinput::playstation_pad_present();
    let mut tags = vec![Vec::new(); lines.len()];
    for &(line, item) in &line_items {
        let mut row: Vec<(String, dmenu::Mark)> = Vec::new();
        if tabs[tab].name == SEARCH
            && let Some(home) = tabs.iter().find(|t_| {
                t_.name != QUICK && t_.name != SEARCH && t_.sections.iter().any(|sec| sec.items.contains(&item))
            })
        {
            row.push((upper(t(home.name), chinese), dmenu::Mark::Quiet));
        }
        match item {
            Item::Opt(o) if s.opts[o].def.page == Page::Untested => row.push((upper(t("look.tag.untested"), chinese), dmenu::Mark::Quiet)),
            // (Why is said below the row once it is picked.)
            Item::Opt(o) if s.opts[o].def.key == "frame_generation" && s.live && crate::render::generate::is_missing() => {
                row.push((upper(t("look.tag.no_frames"), chinese), dmenu::Mark::Warn))
            }
            Item::Bind(i) if menu::rebinding(s) == Some(i) => row.push((upper(t("look.tag.listening"), chinese), dmenu::Mark::Info)),
            Item::Trainer(i) if s.menu.look.capture.as_ref().is_some_and(|c| c.option == i) => {
                row.push((upper(t("trainer.hotkey.tag"), chinese), dmenu::Mark::Info))
            }
            // Its hotkey slot: what is bound, or SET HOTKEY (a click on it, as Triangle / Y).
            Item::Trainer(i) => match hotkey_shown(i, playstation) {
                // SET HOTKEY on the row picked only; a hotkey bound on every row.
                h if h.is_empty() => {
                    if line == picked {
                        row.push((upper(t("look.foot.set_hotkey"), chinese), dmenu::Mark::Info));
                    }
                }
                h => row.push((h, dmenu::Mark::Quiet)),
            },
            Item::TrainerVehicle(c) => {
                if let Some(stage) = super::trainer::spawn_stage_of(c) {
                    row.push((upper(t(stage), chinese), dmenu::Mark::Info));
                }
            }
            Item::PadFind if s.menu.look.finding.is_some() => row.push((upper(t("look.padbind.find.tag"), chinese), dmenu::Mark::Info)),
            Item::Bind(i) if bound[i] != unbound => {
                let clash = (0..bound.len()).find(|&j| {
                    j != i && bound[j] == bound[i] && mouse::CONTROLS[j].default_text != mouse::CONTROLS[i].default_text
                });
                if let Some(j) = clash {
                    let other = t(&mouse::name_key(mouse::CONTROLS[j].key)).to_owned();
                    row.push((upper(&crate::panels::f1::base::core::i18n::format("look.tag.same_key", &[&other]), chinese), dmenu::Mark::Bad));
                }
            }
            _ => {}
        }
        if matches!(item, Item::Start(i) if super::picture::is_preset(i)) && super::picture::pending().is_some() {
            let apply_txt = if crate::panels::f1::base::core::i18n::language().starts_with("en") {
                "Enter · Apply"
            } else {
                "Enter · Aplicar"
            };
            row.push((apply_txt.to_owned(), dmenu::Mark::Info));
        }
        if matches!(lines.get(line), Some(Line::Row { pending: true, .. })) {
            row.push((upper(t("look.tag.restart"), chinese), dmenu::Mark::Warn));
        }
        if s.menu.look.studio.initial.iter().find(|(i,_)|*i==item)
            .is_some_and(|val| !s.menu.look.studio.last.contains(val)) {
            row.push(("Changed".into(),dmenu::Mark::Info));
        }
        if let Item::Opt(o)=item {
            let impact=match s.opts[o].def.key {
                "resolution"|"upscaler_mode"|"scaling_mode"|"reflection_quality"=>Some("High"),
                "texture_detail"|"sharper_textures"|"motion_blur"|"frame_generation"=>Some("Medium"),
                "exposure"|"color_temperature"|"gamma"|"upscaler_sharpening"=>Some("Low"),
                _=>None,
            };
            if let Some(cost)=impact {row.push((format!("{cost} cost"),dmenu::Mark::Quiet));}
        }
        tags[line] = row;
    }
    // Only the overlay trainer uses a 3-column card grid.
    let quick = if s.menu.look.search.is_none() {
        trainer_cards_for(s, tabs[tab].name)
    } else {
        0
    };
    // Per line: drawn as a button (a trainer action).
    let mut kinds = vec![dmenu::RowKind::Plain; lines.len()];
    for &(line, item) in &line_items {
        if matches!(
            item,
            Item::Trainer(i) if !super::trainer::is_toggle(i)
        ) || matches!(item, Item::Map(r) if crate::map::is_action(r))
            || matches!(
                item,
                Item::Homestead
                    | Item::ImportSave
                    | Item::ExportSave
                    | Item::SaveNow
                    | Item::SaveQuit
                    | Item::ResetAll
                    | Item::AutoDetect
                    | Item::AddPlayer
                    | Item::SwitchPlayer
                    | Item::Restart(_)
                    | Item::Export
                    | Item::Import
                    | Item::ExportControls
                    | Item::ImportControls
                    | Item::KeybindPresets
                    | Item::ZipLogs
                    | Item::Close
                    | Item::ResetControls
            )
        {
            kinds[line] = dmenu::RowKind::Action;
        }
    }
    let mut view = View {
        kinds,
        shortcut: s.menu.look.shortcut,
        phase: s.menu.look.studio.phase,
        preview: !s.menu.look.fullscreen && !s.menu.look.expert && !studio::active(s) && !super::tools::list_open()
            && s.menu.look.choosing.is_none() && matches!(subject,Some(Item::Opt(o)) if matches!(s.opt_when(o),When::Now|When::Reset)),
        scale: s.menu.look.studio.scale.max(1),
        graph: if s.menu.look.expert && menu_graphs(s) {s.menu.look.studio.graph.clone()}else{vec![]},
        compact: !s.menu.look.expert && (s.menu.look.footer_menu || s.menu.look.bar.is_none() && s.menu.look.open.is_none()),
        expert: s.menu.look.expert,
        presets: match list.first() {
            Some(&Item::Start(i)) if tabs[tab].name == QUICK && super::picture::is_preset(i) => {
                let names = super::extra::STARTS[i].values.iter().map(|&(_, key)| t(key).to_owned()).collect();
                Some((super::picture::current(s, i), names))
            }
            _ => None,
        },
        tags,
        quick,
        search: s.menu.look.search.clone(),
        live: live_card(chinese),
        waiting: waiting_card(s, &tabs, chinese),
        bar: Some(action_bar(s, chinese)),
        text_box: text_box_view(s),
        map: (tabs[tab].name == MAP && !searching(s)).then(|| Arc::new(crate::map::snapshot())),
        hover_tab: s.menu.look.hover_tab,
        top: s.menu.look.top.filter(|&(t, ..)| t == tab).map(|(_, top, free)| (top, free)),
        chinese,
        title: "ANDCITY".to_owned(),
        tabs: tabs.iter().map(|page| {
            let key = match page.name {
                QUICK => "look.section.quick",
                "look.tab.picture" if s.menu.look.fullscreen || !s.menu.look.expert => "look.simple.graphics",
                "look.tab.display" if s.menu.look.fullscreen => "look.tab.display_short",
                "look.tab.display" if !s.menu.look.expert => "look.simple.interface",
                "look.tab.advanced" if !s.menu.look.expert => "look.simple.advanced",
                name => name,
            };
            t(key).to_owned()
        }).collect(),
        tab,
        lines,
        // The bar has the focus: no row is lit.
        picked: match s.menu.look.shortcut {
            Some(dmenu::Hit::Optimize) => 0,
            Some(_) => usize::MAX,
            None if s.menu.look.bar.is_some() => usize::MAX,
            None => picked,
        },
        help_title: upper(&help_title, chinese || !s.menu.look.expert),
        help_text,
        options,
        choosing: s.menu.look.choosing,
        notes,
        foot_note,
        pad: s.menu.look.pad,
        playstation: s.menu.look.pad && crate::panels::f1::base::modules::gameinput::playstation_pad_present(),
        editing: s.menu.look.editing,
        ask_reset: s.menu.look.asking(),
        see: menu::see(s),
        dock: !s.menu.look.fullscreen && matches!(menu_layout(s).as_str(), "left" | "right"),
        dock_right: menu_layout(s) == "right",
        fullscreen: s.menu.look.fullscreen,
        text: text_size(s).2,
        words: Words {
            buttons: [
                (upper(t(if tabs[tab].name == TRAINER { "look.foot.set_hotkey" } else { "look.foot.reset_all" }), chinese), 'Y'),
                (upper(t("look.foot.reset_default"), chinese), 'X'),
                (upper(t("look.foot.switch_tab"), chinese), 'T'),
                (upper(t("look.foot.select"), chinese), 'A'),
                (upper(t("look.foot.back"), chinese), 'B'),
            ],
            reset_title: upper(
                t(if s.menu.look.ask_restart {
                    "look.ask_restart.title"
                } else if s.menu.look.ask_tempt {
                    "trainer.tempt.ask_title"
                } else {
                    "look.reset.title"
                }),
                chinese,
            ),
            reset_text: t(if s.menu.look.ask_restart {
                if crate::render::frames::world_drawn() || crate::system::campaign_save_active() {
                    "look.ask_restart.text_game"
                } else {
                    "look.ask_restart.text_menu"
                }
            } else if s.menu.look.ask_tempt {
                "trainer.tempt.ask_text"
            } else {
                "look.reset.text"
            })
            .to_owned(),
            yes: upper(t(if s.menu.look.ask_restart { "look.ask_restart.yes" } else { "look.reset.yes" }), chinese),
            no: upper(t(if s.menu.look.ask_restart { "look.ask_restart.no" } else { "look.reset.no" }), chinese),
        },
    };
    // IMPORT SAVE's or AUTO-DETECT's list in place of the tab's rows (Darner's lists).
    if let Some(list) = super::tools::list_view(s) {
        view.lines = std::iter::once(Line::Heading(upper(&list.title, chinese)))
            .chain(list.rows.into_iter().map(|(label, value)| Line::Row {
                label,
                values: vec![value.clone()],
                value,
                control: Control::Choice,
                dim: false,
                pending: false,
            }))
            .collect();
        view.picked = list.picked + 1;
        view.help_title = upper(&list.about_title, chinese);
        view.help_text = list.about;
        view.options = Vec::new();
        view.notes = Vec::new();
        view.choosing = None;
        view.tags = vec![Vec::new(); view.lines.len()];
        view.kinds = vec![dmenu::RowKind::Plain; view.lines.len()];
        view.quick = 0;
        view.presets = None;
        view.bar = None;
    }
    // The trainer's credit beside every trainer row (its licence asks for visible credit),
    // and where to go for the whole trainer.
    if tabs[tab].name == TRAINER && super::tools::list_view(s).is_none() && s.menu.look.shortcut.is_none() {
        if !view.help_text.is_empty() {
            view.help_text.push_str("\n\n");
        }
        view.help_text.push_str(if chinese { TRAINER_CREDIT_ZH } else { TRAINER_CREDIT });
    }
    if let Some(target) = s.menu.look.shortcut {
        let (name, help) = match target {
            dmenu::Hit::Optimize => ("Auto Optimize", "Choose a graphics goal or test which quality setting can hold 30 FPS."),
            dmenu::Hit::More => ("More actions", "Open the settings advisor, profiles, history and other tools."),
            dmenu::Hit::Bar(BarSpot::Close) => ("Close", "Return to the game."),
            dmenu::Hit::Expert => ("Expert", "Show every setting, or only the main ones. Search always finds every setting."),
            dmenu::Hit::Bar(BarSpot::SaveMore) => ("Save options", "Save and restart the game, or save and close it."),
            dmenu::Hit::Bar(BarSpot::Menu(_)) => ("Profile", "Switch to another player profile, or add one. Each profile has its own saves and settings."),
            _ => ("Save changes", "Save current settings. Some changes require a restart."),
        };
        view.help_title = name.into();
        view.help_text = help.into();
        view.options.clear();
        view.notes.clear();
        view.preview = false;
    }
    studio::decorate(s,&mut view);
    view
}

/// The card's line under the big figure: the label, the frame generation rate when it is on
/// (as the corner panel shows it), and the card's busy share.
fn live_line(rates: Option<crate::panels::f1::base::gpu::overlay::display::Rates>, busy: Option<f64>) -> String {
    let mut line = vec![t("look.live.fps").to_owned()];
    if let Some(generated) = rates.and_then(|r| r.generated) {
        line.push(crate::panels::f1::base::core::i18n::format("look.live.generated", &[&format!("{generated:.0}")]));
    }
    if let Some(busy) = busy {
        line.push(crate::panels::f1::base::core::i18n::format("look.live.busy", &[&format!("{busy:.0}")]));
    }
    line.join(" · ")
}

/// Whether what the game needs of the card's memory leaves hardly any room. (`later`: what only stays there for later goes as soon as anything needs
/// the room. With it a card is nearly always full.)
fn memory_full(used: u64, budget: u64, later: u64) -> bool {
    budget > 0 && used.saturating_sub(later) as f64 >= 0.9 * budget as f64
}

/// What the game runs at now, for the card beside the values.
fn live_card(chinese: bool) -> Option<dmenu::Live> {
    let (rates, busy, memory) = crate::panels::f1::base::gpu::overlay::perf::live();
    if rates.is_none() && memory.is_none() {
        return None;
    }
    let line = live_line(rates, busy);
    let gb = |bytes: u64| format!("{:.1}", bytes as f64 / (1u64 << 30) as f64);
    let mut memory_line = memory.map_or_else(String::new, |(used, budget)| {
        crate::panels::f1::base::core::i18n::format("look.live.memory", &[&gb(used), &gb(budget)])
    });
    if let Some(Some(mb)) = super::extra::heap() {
        if !memory_line.is_empty() {
            memory_line.push_str(" · ");
        }
        memory_line.push_str(&crate::panels::f1::base::core::i18n::format("look.live.heap", &[&format!("{mb} MiB")]));
    }
    Some(dmenu::Live {
        title: upper(t("look.live.title"), chinese),
        figure: rates.map_or_else(|| "--".to_owned(), |r| format!("{:.0}", r.fps)),
        line,
        memory: memory.filter(|&(_, budget)| budget > 0).map(|(used, budget)| used as f32 / budget as f32),
        memory_full: memory.is_some_and(|(used, budget)| memory_full(used, budget, crate::render::figures::kept().later)),
        memory_line,
    })
}

/// The rows changed that wait for a restart, in every tab, for the card beside the values.
fn waiting_card(s: &State, tabs: &[Tab], chinese: bool) -> Option<dmenu::Waiting> {
    let mut rows: Vec<String> = Vec::new();
    let mut seen: Vec<Item> = Vec::new();
    for item in tabs.iter().flat_map(|t_| t_.sections.iter()).flat_map(|sec| sec.items.iter().copied()) {
        if seen.contains(&item) || not_ready(s, item).is_some() {
            continue;
        }
        seen.push(item);
        let pending = match item {
            Item::Opt(o) => {
                let opt = &s.opts[o];
                opt.env.is_none() && opt.wanted != opt.running && matches!(s.opt_when(o), When::Start(_))
            }
            Item::Heap => {
                let read = super::extra::heap();
                super::extra::asked().is_some_and(|a| Some(Some(a)) != read)
            }
            Item::Start(i) if super::picture::is_preset(i) => {
                !menu::console_fixed() && menu::series_s(s) != (crate::panels::f1::base::console::current() == crate::panels::f1::base::console::Console::SeriesS)
            }
            Item::Console => {
                !menu::console_fixed() && menu::series_s(s) != (crate::panels::f1::base::console::current() == crate::panels::f1::base::console::Console::SeriesS)
            }
            Item::Folder(cache) => !super::tools::folder_fixed(cache) && super::tools::folder_pending(cache),
            _ => false,
        };
        if pending {
            rows.push(label_of(s, item));
        }
    }
    if rows.is_empty() {
        return None;
    }
    Some(dmenu::Waiting {
        title: upper(t("look.waiting.title"), chinese),
        rows,
        how: t("look.waiting.how").to_owned(),
    })
}

fn opt_of<'a>(s: &'a State, key: &str) -> Option<&'a super::Opt> {
    s.opts.iter().find(|o| o.def.key == key)
}

/// The value an option has in the file (the environment's first), if any.
fn value_of(opt: &super::Opt) -> Option<f64> {
    match &opt.env {
        Some((_, v)) => Some(*v),
        None => opt.wanted.map(|i| opt.def.choices[i].value),
    }
}

/// The output size chosen (at the next start), else the console's default.
fn output_size(s: &State) -> (u32, u32) {
    match opt_of(s, "resolution").and_then(value_of) {
        Some(v) => crate::panels::f1::base::game::settings::size_of(v),
        None if crate::panels::f1::base::console::current() == crate::panels::f1::base::console::Console::SeriesS => (1920, 1080),
        None => (3840, 2160),
    }
}

/// Whether DLSS or FSR upscales (the default is the layer's DLSS or FSR).
fn upscaler_on(s: &State) -> bool {
    opt_of(s, "upscaler").and_then(value_of).is_none_or(|v| v != 0.0)
}

/// Whether the simple view has the option.
pub(super) fn simple(key: &str) -> bool {
    matches!(
        key,
        "resolution" | "frame_rate" | "frame_generation" | "frame_generator" | "reflex"
            | "frame_warp" | "frame_warp_reach"
            | "upscaler" | "upscaler_mode" | "upscaler_sharpening" | "texture_detail" | "motion_blur" | "exposure" | "color_temperature" | "gamma" | "reflection_quality" | "scaling_mode"
    )
}

/// Whether the option does nothing as the others stand.
fn unused(s: &State, opt: &super::Opt) -> bool {
    match opt.def.key {
        "scaling_mode" => upscaler_on(s),
        "upscaler_mode" => !upscaler_on(s),
        _ => false,
    }
}

/// The render size of a value of the render scale or of the upscaler's mode,
/// after its name: "2/3 · 1280 × 720".
fn with_size(s: &State, opt: &super::Opt, pick: Option<usize>, text: String) -> String {
    let (w, h) = output_size(s);
    let size = match opt.def.key {
        "scaling_mode" => {
            let i = match pick {
                Some(i) => Some(i),
                None => opt.title.map(|v| v as usize),
            };
            i.and_then(|i| opt.def.choices.get(i)).and_then(|c| {
                let (a, b) = c.text.split_once('/')?;
                let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
                Some(((w as f64 * a / b).round() as u32, (h as f64 * a / b).round() as u32))
            })
        }
        "upscaler_mode" => {
            let r = match &opt.env {
                Some((_, v)) => *v,
                None => pick.map_or(crate::render::upscaler::part_unsaid(), |i| opt.def.choices[i].value),
            };
            let side = |x: u32| (((x as f64 * r) / 16.0).round() as u32 * 16).max(16);
            Some((side(w), side(h)))
        }
        _ => None,
    };
    match size {
        Some((a, b)) => format!("{text} · {a} × {b}"),
        None => text,
    }
}

/// The size [`show`] first paints the menu at, to learn whether it can be painted.
const PROBE: (u32, u32) = (1280, 720);

/// Opens the menu in fullscreen integrated mode (from Pause Menu or Initial Menu).
pub(super) fn open_from_pause(s: &mut State) {
    menu::open_now(s);
    s.menu.look.fullscreen = true;
    s.menu.look.search = None;
    s.menu.look.bar = None;
    s.menu.look.open = None;
    s.menu.look.choosing = None;
    s.menu.look.shortcut = None;
    s.menu.look.top = None;
    s.menu.look.tab = 0;
    s.menu.look.row.clear();
    if crate::panels::take_open_import() {
        let tlist = tabs(s);
        if let Some(i) = tlist.iter().position(|t| t.name == "look.tab.saves") {
            s.menu.look.tab = i;
        }
        super::tools::open_import(s);
        settle_top(s);
        show(s);
    } else if crate::panels::take_open_on_map() {
        open_map_tab(s);
    } else {
        settle_top(s);
        show(s);
    }
}

pub(super) fn open_map_tab(s: &mut State) {
    s.menu.look.search = None;
    s.menu.look.bar = None;
    s.menu.look.choosing = None;
    if let Some(i) = tabs(s).iter().position(|t| t.name == MAP) {
        s.menu.look.tab = i;
        s.menu.look.row.resize(i + 1, 0);
        s.menu.look.row[i] = 0;
        s.menu.look.top = None;
    }
    crate::panels::f1::base::trainer::set_map_active(true);
    settle_top(s);
    show(s);
}

pub(super) fn on_map_tab(s: &State) -> bool {
    tabs(s).get(s.menu.look.tab).is_some_and(|t| t.name == MAP) && !searching(s)
}

pub(super) fn on_online_tab(s: &State) -> bool {
    tabs(s).get(s.menu.look.tab).is_some_and(|t| t.name == ONLINE) && !searching(s)
}

/// Shows the menu as it stands in the new look, from the next present on.
/// False if it cannot be (the caller shows the classic panel).
pub(super) fn show(s: &State) -> bool {
    /// The layout last tried and when: it is tried again when it changes, else once a second. Tried
    /// at every step it was a second painting, on the thread that reads the keys.
    static TRIED: std::sync::Mutex<Option<((bool, bool, u32, u32), std::time::Instant)>> = std::sync::Mutex::new(None);
    if s.opts.is_empty() {
        return false;
    }
    let v = view(s);
    // A first painting here tells whether GDI paints at all: at 1280x720, the
    // smallest picture Darner's box is laid out for (below 200 lines it is not
    // painted, so a smaller try would always fall back to the classic panel).
    // `fits`, not `paint`: the trial must not move where clicks land.
    let layout = (v.dock, v.fullscreen, v.scale, v.text.to_bits());
    let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
    if !tried.is_some_and(|(was, at)| was == layout && at.elapsed() < std::time::Duration::from_secs(1)) {
        *tried = None;
        if !dmenu::fits(&darner_view(&v), PROBE.0, PROBE.1) {
            return false;
        }
        *tried = Some((layout, std::time::Instant::now()));
    }
    drop(tried);
    crate::panels::f1::base::gpu::overlay::show_painted(Arc::new(move |w, h| paint(&v, w, h)));
    true
}

// ---------------------------------------------------------------- painting

/// The keys a foot word stands for: on the keyboard, and on a pad (the words' order:
/// reset all, reset to default, switch tab, select, back).
const KEYBOARD_KEYS: [&str; 5] = ["F", "SPACE", "Q/E", "ENTER", "ESC"];
const PAD_KEYS: [&str; 5] = ["Y", "X", "LB/RB", "A", "B"];
const PLAYSTATION_KEYS: [&str; 5] = ["TRIANGLE", "SQUARE", "L1/R1", "CROSS", "CIRCLE"];

fn parse_slider_num(s: &str) -> Option<f32> {
    let head = s.split('·').next()?.trim();
    let clean = head.trim_end_matches(['%', '°', 'x']).replace(" EV", "");
    let clean = clean.trim();
    if clean.contains('×') || clean.contains(':') {
        return None;
    }
    clean.parse::<f32>().ok()
}

/// Steps ascending numeric slider options monotonically (never wrapping endpoints) and maps
/// index 0 ("default (...)") onto the matching numeric choice so Left/Right follow the bar.
fn slider_step_opt(opt: &super::Opt, now: usize, back: bool) -> Option<usize> {
    let choices = opt.def.choices;
    if choices.len() < 4
        || !choices.windows(2).all(|w| w[0].value < w[1].value)
        || !choices.iter().all(|c| parse_slider_num(c.text).is_some())
    {
        return None;
    }
    let effective = if now == 0 {
        let def_txt = opt.def.target.layer_default()?;
        choices.iter().position(|c| c.text.eq_ignore_ascii_case(def_txt))? + 1
    } else {
        now
    };
    if now == 0 && ((back && effective == 1) || (!back && effective == choices.len())) {
        return Some(0);
    }
    Some(if back {
        effective.saturating_sub(1).max(1)
    } else {
        (effective + 1).min(choices.len())
    })
}

/// Detects ordered numeric sequences (`%`, `EV`, `nits`, multipliers, decimals) so fullscreen
/// settings can render authentic horizontal progress sliders while keeping discrete choices as selectors.
fn slider_fraction(values: &[String], value: &str, toggle: Option<bool>, kind: dmenu::RowKind) -> Option<f32> {
    if toggle.is_some() || kind == dmenu::RowKind::Action || values.len() < 4 {
        return None;
    }
    let idx = values.iter().position(|v| v == value)?;
    let parsed: Vec<Option<f32>> = values.iter().map(|v| parse_slider_num(v)).collect();
    let numeric_count = parsed.iter().filter(|p| p.is_some()).count();
    if numeric_count * 4 < values.len() * 3 {
        return None;
    }
    let mut nums: Vec<f32> = parsed.iter().filter_map(|&p| p).collect();
    if nums.len() < 4 {
        return None;
    }
    let (first_n, last_n) = (nums[0], nums[nums.len() - 1]);
    let descending = first_n > last_n;
    nums.sort_by(|a, b| a.total_cmp(b));
    let min_v = nums[0];
    let max_v = nums[nums.len() - 1];
    if (max_v - min_v).abs() < 1e-4 {
        return None;
    }
    let paren_num = |s: &str| -> Option<f32> {
        let open = s.rfind('(')?;
        let close = s[open + 1..].find(')')?;
        parse_slider_num(&s[open + 1..open + 1 + close])
    };
    let cur = match parsed[idx].or_else(|| paren_num(value)) {
        Some(v) => v,
        None => return Some(if descending { 1.0 } else { 0.5 }),
    };
    let frac = (cur - min_v) / (max_v - min_v);
    Some(frac.clamp(0.0, 1.0))
}

/// The menu as Darner draws it (`crate::panels::f1::base::gpu::overlay::dmenu`): the look's view in its terms.
fn darner_view(v: &View) -> dmenu::MenuView {
    let off_words = [t("menu.choice.off"), t("menu.value.default"), t("menu.value.title")];
    let rows = v
        .lines
        .iter()
        .enumerate()
        .map(|(n, line)| match line {
            Line::Heading(name) => dmenu::MenuRow::Heading(name.clone()),
            Line::Row { label, value, values, control, dim, pending } => {
                let toggle = match control {
                    Control::Switch(on) => Some(*on),
                    Control::Choice => None,
                };
                let tone = match toggle {
                    Some(true) => dmenu::Tone::On,
                    Some(false) => dmenu::Tone::Off,
                    None if off_words.iter().any(|w| !w.is_empty() && value.starts_with(w)) => dmenu::Tone::Off,
                    None if values.len() >= 2 => dmenu::Tone::Choice,
                    None => dmenu::Tone::Plain,
                };
                let kinds_n = v.kinds.get(n).copied().unwrap_or_default();
                let place = ((v.expert || v.fullscreen) && toggle.is_none() && values.len() >= 2)
                    .then(|| values.iter().position(|x| x == value).map(|i| (i + 1, values.len())))
                    .flatten();
                let slider = if v.fullscreen {
                    slider_fraction(values, value, toggle, kinds_n)
                } else {
                    None
                };
                let caps = v.expert && !v.fullscreen && !v.chinese;
                let label = if !caps { label.clone() } else { label.to_uppercase() };
                let value = if !caps { value.clone() } else { value.to_uppercase() };
                let tags = v.tags.get(n).cloned().unwrap_or_default();
                let kind = kinds_n;
                dmenu::MenuRow::Setting { label, value, tone, toggle, place, slider, pending: *pending, dim: *dim, tags, kind }
            }
        })
        .collect();
    let keys = if v.playstation {
        PLAYSTATION_KEYS
    } else if v.pad {
        PAD_KEYS
    } else {
        KEYBOARD_KEYS
    };
    // The keys in the boxes at either end of the tabs.
    let (prev_key, next_key) = match keys[2].split_once('/') {
        Some((a, b)) => (a.to_owned(), b.to_owned()),
        None => ("Q".to_owned(), "E".to_owned()),
    };
    // The tab keys are in the boxes at either end of the tabs: not repeated in the hint.
    let hint = v
        .words
        .buttons
        .iter()
        .zip(keys)
        .enumerate()
        .filter(|&(n, _)| n != 2)
        .rev()
        .map(|(_, ((word, _), key))| format!("{key} {word}"))
        .collect::<Vec<_>>()
        .join("   ");
    let hint=if v.pad && v.tab==0 && v.presets.is_some() {format!("{} Tools   {} Select   {} Back",keys[0],keys[3],keys[4])} else {hint};
    let notes = v.notes.clone();
    dmenu::MenuView {
        tools_key: if v.playstation { "Create" } else if v.pad { "View" } else { "T" },
        tools_label: if v.pad { "Expert mode" } else { "Tools" },
        shortcut:v.shortcut,phase:v.phase,preview:v.preview,
        scale: if v.scale<80 {100}else{v.scale},graph:v.graph.clone(),compact:v.compact,dock:v.dock && !v.fullscreen,dock_right:v.dock_right,fullscreen:v.fullscreen,
        expert: v.expert,
        expert_label: t("look.simple.expert").to_owned(),
        optimize_label: t("look.simple.optimize").to_owned(),
        presets: v.presets.clone(),
        title: v.title.clone(),
        hint,
        // The search's results are a tab of their own, not drawn in the strip.
        tabs: {
            let names = if v.search.is_some() { v.tabs[..v.tabs.len().saturating_sub(1)].to_vec() } else { v.tabs.clone() };
            // The column's tab titles in capitals, easier to read at a glance (anth_iv, 12-17).
            if v.dock { names.iter().map(|n| n.to_uppercase()).collect() } else { names }
        },
        tab: v.tab,
        hover_tab: v.hover_tab,
        top: v.top,
        rows,
        picked: v.picked,
        about_title: v.help_title.clone(),
        about: v.help_text.clone(),
        values: v.options.clone(),
        choosing: v.choosing,
        notes,
        note: v.foot_note.clone().unwrap_or_default(),
        build: crate::panels::f1::base::gpu::build_name().to_owned(),
        question: v.ask_reset.then(|| dmenu::Question {
            title: v.words.reset_title.clone(),
            text: v.words.reset_text.clone(),
            yes: v.words.yes.clone(),
            no: v.words.no.clone(),
            yes_key: keys[3].to_owned(),
            no_key: keys[4].to_owned(),
        }),
        see: v.see,
        text: v.text,
        quick: v.quick,
        search: v.search.clone(),
        search_hint: t("look.search.hint").to_owned(),
        live: v.live.clone(),
        waiting: v.waiting.clone(),
        prev_key,
        next_key,
        editing: v.editing,
        bar: v.bar.clone(),
        text_box: v.text_box.clone(),
        map: v.map.clone(),
    }
}

/// The menu's picture for an output `w` x `h`, as Darner draws it.
fn paint(v: &View, w: u32, h: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    let fresh = dmenu::painted_output().is_none();
    let picture = dmenu::paint(&darner_view(v), w, h)?;
    if fresh {
        // Drop clicks that arrived while the old picture was still on screen.
        mouse::clear_menu_clicks();
    }
    Some(picture)
}

/// Opens the text box for `field`.
fn open_text_box(s: &mut State, field: online::Field) {
    let (text, max, masked) = online::field(&s.path, field);
    s.menu.look.typing = Some(textbox::TextBox::new(textbox::Target::Online(field), text, max, masked));
    s.menu.look.choosing = None;
}

fn open_map_search_box(s: &mut State) {
    s.menu.look.typing = Some(textbox::TextBox::new(
        textbox::Target::MapSearch,
        crate::map::current_search(),
        48,
        false,
    ));
    s.menu.look.choosing = None;
}

/// The text box done or cancelled: the words go to their row's field.
fn close_text_box(s: &mut State, outcome: textbox::Outcome) {
    let Some(tb) = s.menu.look.typing.take() else { return };
    if let textbox::Outcome::Done(text) = outcome {
        match tb.field {
            textbox::Target::Online(field) => {
                let n = online::commit(&s.path, field, &text);
                s.menu.note = (!n.is_empty()).then_some(n);
            }
            textbox::Target::MapSearch => {
                crate::map::apply_search(&text);
                let tab = s.menu.look.tab;
                s.menu.look.row.resize(tab + 1, 0);
                s.menu.look.row[tab] = 0;
                s.menu.look.top = None;
            }
            textbox::Target::StartMenu => {}
        }
    }
}

/// A key of the text box clicked.
fn text_key(s: &mut State, key: usize) {
    let Some(tb) = s.menu.look.typing.as_mut() else { return };
    tb.at = key;
    match tb.press(key, online::clipboard) {
        textbox::Outcome::Typing(_) => {}
        done => close_text_box(s, done),
    }
}

/// Whether the text box is open (it takes every key and button then).
pub(super) fn text_open(s: &State) -> bool {
    s.menu.look.typing.is_some()
}

/// One poll with the text box open: the menu's direction bits held, the pad's buttons now and
/// at the last poll, the keys pressed this poll and whether Ctrl is held. Whether to paint.
pub(super) fn text_poll(s: &mut State, held: u32, pad: u32, before: u32, keys: &[u8], fresh: &[u8], ctrl: bool, now: std::time::Instant) -> bool {
    let Some(tb) = s.menu.look.typing.as_mut() else { return false };
    // A letter key held (W, A, S, D move a keyboard player's stick) does not move the cursor.
    let held = if keys.iter().any(|&vk| textbox::typing_key(vk)) { 0 } else { held };
    let before_text = (tb.text.clone(), tb.at, tb.caps);
    // Keyboard arrows move on the keys too; Enter and Esc are the keyboard's Done and cancel.
    let mut outcome = tb.keys(fresh, ctrl, textbox::typed, online::clipboard);
    if outcome == textbox::Outcome::Typing(false) || outcome == textbox::Outcome::Typing(true) {
        let typed = matches!(outcome, textbox::Outcome::Typing(true));
        outcome = match tb.pad(held & (UP | DOWN | LEFT | RIGHT), pad, before, now, online::clipboard) {
            textbox::Outcome::Typing(c) => textbox::Outcome::Typing(c || typed),
            done => done,
        };
    }
    if pad != 0 {
        s.menu.look.pad = true;
    }
    match outcome {
        textbox::Outcome::Typing(_) => s.menu.look.typing.as_ref().is_some_and(|tb| (tb.text.clone(), tb.at, tb.caps) != before_text),
        done => {
            close_text_box(s, done);
            true
        }
    }
}

/// What the open text box shows.
fn text_box_view(s: &State) -> Option<dmenu::TextBox> {
    let tb = s.menu.look.typing.as_ref()?;
    let title = match tb.field {
        textbox::Target::Online(field) => t(online::field_title(field)).to_owned(),
        textbox::Target::MapSearch => t("map.search.title").to_owned(),
        textbox::Target::StartMenu => String::new(),
    };
    Some(dmenu::TextBox {
        title,
        text: tb.shown(),
        keys: (0..textbox::KEYS).map(|k| tb.label(k)).collect(),
        at: tb.at,
        hint: t(if s.menu.look.pad { "look.text_box.pad" } else { "look.text_box.keys" }).to_owned(),
    })
}

#[cfg(test)]
mod memory_tests {
    use super::{FULLSCREEN_LAYOUT, Item, dmenu, memory_full, slider_fraction, tools_action, tools_item};

    #[test]
    fn what_stays_for_later_does_not_fill_the_card() {
        assert!(memory_full(95, 100, 0) && !memory_full(95, 100, 10) && !memory_full(80, 100, 0));
        assert!(!memory_full(5, 0, 0) && !memory_full(5, 100, 10));
    }

    #[test]
    fn homestead_action_metadata_is_registered_cleanly() {
        assert_eq!(tools_action(Item::Homestead), Some("look.homestead"));
        // Without loading homestead.dll in test harness, optional tools entry stays hidden.
        assert_eq!(tools_item("*homestead"), None);
    }

    #[test]
    fn fullscreen_layout_separates_saves_and_game_and_places_presets_alone() {
        let all_keys: Vec<&str> = FULLSCREEN_LAYOUT
            .iter()
            .flat_map(|(_, secs)| secs.iter().flat_map(|(_, keys)| keys.iter().copied()))
            .collect();
        for required in ["*import_save", "*export_save", "*add_player", "*switch_player", "+picture_preset", "*neural_enabled", "*neural_style", "*neural_passes", "frame_generation", "+ray_reconstruction", "+rr_raw", "+ray_tracing", "resolution", "+aspect_ratio", "reflex", "frame_warp", "frame_warp_reach", "+vignette", "+screen_gradient", "*graphics_advanced"] {
            assert!(all_keys.contains(&required), "missing {required} in FULLSCREEN_LAYOUT");
        }
        let tab_names: Vec<&str> = FULLSCREEN_LAYOUT.iter().map(|(name, _)| *name).collect();
        let display_pos = tab_names.iter().position(|&name| name == "look.tab.display").unwrap();
        let picture_pos = tab_names.iter().position(|&name| name == "look.tab.picture").unwrap();
        assert!(display_pos < picture_pos, "Tela (display) tab must come before Graphics (picture)");
        let picture_keys: Vec<&str> = FULLSCREEN_LAYOUT
            .iter()
            .find(|(name, _)| *name == "look.tab.picture")
            .map(|(_, secs)| secs.iter().flat_map(|(_, keys)| keys.iter().copied()).collect())
            .unwrap_or_default();
        assert!(picture_keys.contains(&"+picture_preset"), "+picture_preset must live in Graphics tab");
        assert!(picture_keys.contains(&"+vignette") && picture_keys.contains(&"+screen_gradient") && picture_keys.contains(&"*graphics_advanced"));
        assert!(!all_keys.contains(&"*console"), "unified Console/Quality preset must not duplicate *console in FULLSCREEN_LAYOUT");
        let overlay_keys: Vec<&str> = super::LAYOUT
            .iter()
            .flat_map(|(_, secs)| secs.iter().flat_map(|(_, keys)| keys.iter().copied()))
            .collect();
        assert!(overlay_keys.contains(&"+picture_preset"));
        assert!(!overlay_keys.contains(&"*console"), "unified Console/Quality preset must not duplicate *console in overlay LAYOUT");
        assert!(!all_keys.contains(&"*homestead"));
        assert_eq!(tools_item("*import_save"), Some(Item::ImportSave));
        assert_eq!(tools_item("*graphics_advanced"), Some(Item::GraphicsAdvanced));
        assert_eq!(tools_item("*show_trainer"), Some(Item::ShowTrainer));
        assert!(tab_names.contains(&"look.tab.saves"));
        assert!(tab_names.contains(&"look.tab.game"));
        assert!(!tab_names.contains(&"look.tab.game_saves"));
        for omitted in ["look.tab.map", "look.tab.shadows", "look.tab.stats", "look.tab.advanced"] {
            assert!(!tab_names.contains(&omitted));
        }
        let game_keys: Vec<&str> = FULLSCREEN_LAYOUT
            .iter()
            .find(|(name, _)| *name == "look.tab.game")
            .map(|(_, secs)| secs.iter().flat_map(|(_, keys)| keys.iter().copied()).collect())
            .unwrap_or_default();
        assert!(!game_keys.contains(&"*console"), "*console must not stay under Game tab");
    }

    #[test]
    fn fullscreen_view_surfaces_unified_console_and_ps5_presets_under_graphics() {
        let _g = crate::panels::TEST_OPEN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_lang = crate::panels::f1::base::core::i18n::language();
        crate::panels::f1::base::core::i18n::set_language(Some("en"));
        let mut s = super::super::State {
            file: super::super::file::File::parse(""),
            path: std::path::PathBuf::from("settings.ini"),
            opts: super::super::SETTINGS
                .iter()
                .map(|def| super::super::Opt { def, wanted: None, running: None, title: None, env: None, ready: true })
                .collect(),
            menu: super::super::menu::Menu::default(),
            live: true,
        };
        s.menu.look.fullscreen = true;
        s.menu.look.tab = 1;
        let v = super::view(&s);
        let rows: Vec<(&str, &[String])> = v
            .lines
            .iter()
            .filter_map(|l| match l {
                super::Line::Row { label, values, .. } => Some((label.as_str(), values.as_slice())),
                _ => None,
            })
            .collect();
        let preset_rows: Vec<_> = rows
            .iter()
            .filter(|(_, vals)| vals.iter().any(|v| v == "Xbox Series S"))
            .collect();
        assert_eq!(preset_rows.len(), 1, "only one unified Console / Quality selector should exist");
        let preset_values = preset_rows[0].1;
        assert!(preset_values.iter().any(|v| v == "PlayStation 5"));
        assert!(preset_values.iter().any(|v| v == "PlayStation 5 Pro"));
        assert!(preset_values.iter().any(|v| v == "Xbox Series S"));
        assert!(preset_values.iter().any(|v| v == "Xbox Series X"));
        let dv = super::darner_view(&v);
        assert!(dv.rows.iter().any(|r| matches!(r, dmenu::MenuRow::Setting { label, .. } if label.contains("Console"))));

        // Advanced graphics options start collapsed and expand when toggled.
        assert!(!rows.iter().any(|(label, _)| label.contains("Distant RT shadows")));
        s.menu.look.graphics_advanced = true;
        let v_adv = super::view(&s);
        let adv_labels: Vec<&str> = v_adv
            .lines
            .iter()
            .filter_map(|l| match l {
                super::Line::Row { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert!(adv_labels.iter().any(|l| l.contains("Distant RT shadows")));
        assert!(adv_labels.iter().any(|l| l.contains("Lighting quality")));
        assert!(adv_labels.iter().any(|l| l.contains("Object detail distance")));
        assert!(adv_labels.iter().any(|l| l.contains("Tessellation")));
        assert!(adv_labels.iter().any(|l| l.contains("Water simulation quality")));
        assert!(adv_labels.iter().any(|l| l.contains("Texture quality")));
        let gfx_sections: Vec<&str> = super::tabs(&s)[1].sections.iter().map(|sec| sec.title).collect();
        assert!(gfx_sections.contains(&"look.section.dlss5"), "DLSS 5 options must sit in their own section");
        s.menu.look.tab = 0;
        let disp_sections: Vec<&str> = super::tabs(&s)[0].sections.iter().map(|sec| sec.title).collect();
        assert!(disp_sections.contains(&"look.section.output") && disp_sections.contains(&"look.section.latency") && disp_sections.contains(&"look.section.image"));
        s.menu.look.tab = 1;
        let nr_row = rows.iter().find(|(_, vals)| vals.iter().any(|v| v == "15%") && vals.iter().any(|v| v == "100%"));
        let (_, nr_vals) = nr_row.expect("fullscreen graphics tab should offer 15%..100% for neural_rendering_scale");
        assert_eq!(&nr_vals[1..], ["15%", "25%", "35%", "50%", "75%", "100%"]);

        // Stepping neural_rendering_scale with LEFT decreases percentage & bar; RIGHT increases both.
        let list = super::rows(&super::tabs(&s)[1]);
        let nr_opt_idx = list
            .iter()
            .find_map(|item| match *item {
                Item::Opt(o) if s.opts[o].def.key == "neural_rendering_scale" => Some(o),
                _ => None,
            })
            .unwrap();
        let nr_opt = &s.opts[nr_opt_idx];
        let mut now = super::super::menu::index(nr_opt.wanted);
        let cur_frac = |idx: usize| {
            let txt = nr_opt.display_text(super::super::menu::pick(idx));
            let frac = slider_fraction(nr_vals, &txt, None, dmenu::RowKind::Plain).unwrap();
            (txt, frac)
        };
        assert_eq!(now, 0);
        assert_eq!(cur_frac(now).1, 1.0);
        assert_eq!(super::slider_step_opt(nr_opt, now, false), Some(0), "RIGHT at max default 100% stays at 100%");
        let expected_desc = ["75%", "50%", "35%", "25%", "15%", "15%"];
        let mut prev_frac = 1.0;
        for expect in expected_desc {
            now = super::slider_step_opt(nr_opt, now, true).unwrap();
            let (txt, frac) = cur_frac(now);
            assert_eq!(txt, expect);
            assert!(frac <= prev_frac);
            prev_frac = frac;
        }
        assert_eq!(prev_frac, 0.0);
        for expect in ["25%", "35%", "50%", "75%", "100%", "100%"] {
            now = super::slider_step_opt(nr_opt, now, false).unwrap();
            let (txt, frac) = cur_frac(now);
            assert_eq!(txt, expect);
            assert!(frac >= prev_frac);
            prev_frac = frac;
        }
        assert_eq!(prev_frac, 1.0);
        crate::panels::f1::base::core::i18n::set_language(Some(prev_lang));
    }

    #[test]
    fn slider_fraction_normalizes_ascending_and_descending_ranges() {
        let asc: Vec<String> = ["0%", "25%", "50%", "75%", "100%"].into_iter().map(str::to_owned).collect();
        assert_eq!(slider_fraction(&asc, "0%", None, dmenu::RowKind::Plain), Some(0.0));
        assert_eq!(slider_fraction(&asc, "50%", None, dmenu::RowKind::Plain), Some(0.5));
        assert_eq!(slider_fraction(&asc, "100%", None, dmenu::RowKind::Plain), Some(1.0));
        let desc: Vec<String> = ["100%", "75%", "50%", "25%", "0%"].into_iter().map(str::to_owned).collect();
        assert_eq!(slider_fraction(&desc, "100%", None, dmenu::RowKind::Plain), Some(1.0));
        assert_eq!(slider_fraction(&desc, "0%", None, dmenu::RowKind::Plain), Some(0.0));
        let nr_scale: Vec<String> = ["padrão (100%)", "15%", "25%", "35%", "50%", "75%", "100%"].into_iter().map(str::to_owned).collect();
        assert_eq!(slider_fraction(&nr_scale, "padrão (100%)", None, dmenu::RowKind::Plain), Some(1.0));
        assert_eq!(slider_fraction(&nr_scale, "15%", None, dmenu::RowKind::Plain), Some(0.0));
        assert!(slider_fraction(&nr_scale, "50%", None, dmenu::RowKind::Plain).unwrap() > slider_fraction(&nr_scale, "25%", None, dmenu::RowKind::Plain).unwrap());
        assert_eq!(slider_fraction(&nr_scale, "100%", None, dmenu::RowKind::Plain), Some(1.0));
        let res: Vec<String> = ["1920x1080", "2560x1440", "3840x2160", "3440x1440"].into_iter().map(str::to_owned).collect();
        assert_eq!(slider_fraction(&res, "2560x1440", None, dmenu::RowKind::Plain), None);
    }

    #[test]
    fn fullscreen_trainer_navigates_as_vertical_list() {
        let _guard = super::super::trainer::test_page_lock();
        let was_locked = crate::panels::f1::base::trainer::locked();
        crate::trainer::set_locked(false);
        super::super::trainer::set_page(None);
        let mut s = super::super::State {
            file: super::super::file::File::parse(""),
            path: std::path::PathBuf::from("settings.ini"),
            opts: super::super::SETTINGS
                .iter()
                .map(|def| super::super::Opt { def, wanted: None, running: None, title: None, env: None, ready: true })
                .collect(),
            menu: super::super::menu::Menu::default(),
            live: true,
        };
        s.menu.look.fullscreen = true;
        let tabs = super::tabs(&s);
        let trainer_tab = tabs.iter().position(|t| t.name == super::TRAINER).expect("trainer tab in fullscreen");
        s.menu.look.tab = trainer_tab;
        s.menu.look.row.resize(tabs.len(), 0);
        s.menu.look.row[trainer_tab] = 0;

        let v = super::view(&s);
        assert_eq!(v.quick, 0, "fullscreen trainer must not expose 3-column card grid");

        // Down moves sequentially (0 -> 1), not by card row (+3).
        super::act_on(&mut s, super::DOWN);
        assert_eq!(s.menu.look.row[trainer_tab], 1);

        // Right on a TrainerFold does not shift focus sideways.
        super::act_on(&mut s, super::RIGHT);
        assert_eq!(s.menu.look.row[trainer_tab], 1);

        // Right/Left on TrainerTempt (last row) must not open confirmation prompt.
        let list = super::rows(&tabs[trainer_tab]);
        let tempt_idx = list.len() - 1;
        assert!(matches!(list.get(tempt_idx), Some(Item::TrainerTempt)));
        s.menu.look.row[trainer_tab] = tempt_idx;
        super::act_on(&mut s, super::RIGHT);
        assert!(!s.menu.look.ask_tempt);

        // Confirm on first section opens its subpage, and Back returns cleanly to root.
        s.menu.look.row[trainer_tab] = 0;
        super::act_on(&mut s, super::CONFIRM);
        assert_eq!(super::super::trainer::page(), Some(0));
        assert_eq!(s.menu.look.row[trainer_tab], 0);
        super::act_on(&mut s, super::BACK);
        assert_eq!(super::super::trainer::page(), None);
        super::super::trainer::set_page(None);
        crate::trainer::set_locked(was_locked);
    }

    #[test]
    fn show_trainer_defaults_locked_and_toggles_from_game_tab() {
        let _guard = super::super::trainer::test_page_lock();
        let was_locked = crate::trainer::locked();
        let dir = std::env::temp_dir().join(format!("andcity-show-trainer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.ini");

        // Missing trainer.ini -> Trainer hidden by default.
        crate::trainer::rows::load(&settings);
        assert!(crate::trainer::locked());
        let mut s = super::super::State {
            file: super::super::file::File::parse(""),
            path: settings.clone(),
            opts: super::super::SETTINGS
                .iter()
                .map(|def| super::super::Opt { def, wanted: None, running: None, title: None, env: None, ready: true })
                .collect(),
            menu: super::super::menu::Menu::default(),
            live: true,
        };
        s.menu.look.fullscreen = true;
        let tabs = super::tabs(&s);
        assert!(!tabs.iter().any(|t| t.name == super::TRAINER));
        let game_idx = tabs.iter().position(|t| t.name == "look.tab.game").unwrap();
        s.menu.look.tab = game_idx;
        let game_rows = super::rows(&tabs[game_idx]);
        let show_row = game_rows.iter().position(|i| matches!(i, Item::ShowTrainer)).unwrap();
        s.menu.look.row.resize(tabs.len(), 0);
        s.menu.look.row[game_idx] = show_row;

        // Toggling ShowTrainer turns Trainer on, keeps focus on Game tab, and persists dont_tempt_me = off.
        super::act_on(&mut s, super::RIGHT);
        assert!(!crate::trainer::locked());
        let tabs_after = super::tabs(&s);
        assert!(tabs_after.iter().any(|t| t.name == super::TRAINER));
        assert_eq!(tabs_after[s.menu.look.tab].name, "look.tab.game");
        let saved_ini = std::fs::read_to_string(dir.join("trainer.ini")).unwrap();
        assert!(saved_ini.contains("dont_tempt_me = off"));

        // Reloading with that trainer.ini keeps it unlocked, and toggling back off hides & persists on.
        crate::trainer::rows::load(&settings);
        assert!(!crate::trainer::locked());
        super::act_on(&mut s, super::RIGHT);
        assert!(crate::trainer::locked());
        let saved_ini = std::fs::read_to_string(dir.join("trainer.ini")).unwrap();
        assert!(saved_ini.contains("dont_tempt_me = on"));

        let _ = std::fs::remove_dir_all(&dir);
        crate::trainer::set_locked(was_locked);
    }

    #[test]
    fn hdr_visibility_tracks_display_availability_and_dlss5_style_passes_appear_in_fullscreen() {
        struct ResetHdr;
        impl Drop for ResetHdr {
            fn drop(&mut self) {
                crate::render::hdr::set_available_for_test(None);
            }
        }
        let _reset = ResetHdr;

        let make_state = |ini: std::path::PathBuf| {
            let mut s = super::super::State {
                file: super::super::file::File::parse(""),
                path: ini,
                opts: super::super::SETTINGS
                    .iter()
                    .map(|def| super::super::Opt { def, wanted: None, running: None, title: None, env: None, ready: true })
                    .collect(),
                menu: super::super::menu::Menu::default(),
                live: true,
            };
            s.menu.look.fullscreen = true;
            s
        };

        let tmp = std::env::temp_dir().join(format!("andcity-hdr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let ini = tmp.join("settings.ini");

        crate::render::hdr::set_available_for_test(Some(false));
        let s_sdr = make_state(ini.clone());
        let display_items_sdr = super::rows(&super::tabs(&s_sdr)[0]);
        for key in ["hdr", "hdr_paper_white", "hdr_max_nits"] {
            let idx = super::super::extra::start(key).unwrap();
            assert!(!display_items_sdr.contains(&Item::Start(idx)), "{key} must stay hidden on SDR displays");
        }

        crate::render::hdr::set_available_for_test(Some(true));
        let mut s_hdr = make_state(ini);
        let hdr_idx = super::super::extra::start("hdr").unwrap();
        let white_idx = super::super::extra::start("hdr_paper_white").unwrap();
        let nits_idx = super::super::extra::start("hdr_max_nits").unwrap();
        let items_hdr_off = super::rows(&super::tabs(&s_hdr)[0]);
        assert!(items_hdr_off.contains(&Item::Start(hdr_idx)));
        assert!(!items_hdr_off.contains(&Item::Start(white_idx)));
        assert!(!items_hdr_off.contains(&Item::Start(nits_idx)));

        super::super::menu::set_value(&mut s_hdr, "hdr", Some("1"));
        let items_hdr_on = super::rows(&super::tabs(&s_hdr)[0]);
        assert!(items_hdr_on.contains(&Item::Start(white_idx)));
        assert!(items_hdr_on.contains(&Item::Start(nits_idx)));

        super::super::menu::set_value(&mut s_hdr, "hdr", Some("2"));
        let items_hdr_renodx = super::rows(&super::tabs(&s_hdr)[0]);
        assert!(items_hdr_renodx.contains(&Item::Start(white_idx)));
        assert!(items_hdr_renodx.contains(&Item::Start(nits_idx)));

        let gfx_items = super::rows(&super::tabs(&s_hdr)[1]);
        assert!(gfx_items.contains(&Item::Neural("enabled")));
        assert!(gfx_items.contains(&Item::Neural("style")));
        assert!(gfx_items.contains(&Item::Neural("passes")));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn menu_restart_confirmation_triggers_only_on_unacknowledged_restart_changes() {
        let tmp = std::env::temp_dir().join(format!("andcity-restart-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mut s = super::super::State {
            file: super::super::file::File::parse(""),
            path: tmp.join("settings.ini"),
            opts: super::super::SETTINGS
                .iter()
                .map(|def| super::super::Opt { def, wanted: None, running: None, title: None, env: None, ready: true })
                .collect(),
            menu: super::super::menu::Menu::default(),
            live: true,
        };
        s.menu.running_starts = (0..super::super::extra::STARTS.len()).map(|i| super::super::extra::current(&s, i)).collect();
        s.menu.open = true;
        s.menu.look.fullscreen = true;

        // Live-only change does not request restart confirmation.
        let vsync_idx = super::super::extra::start("vsync").unwrap();
        super::super::extra::set(&mut s, vsync_idx, 1);
        assert!(!super::prompt_restart_if_pending(&mut s));
        assert!(!s.menu.look.ask_restart);

        // Restart-required change triggers confirmation once when closing.
        let rt_idx = super::super::extra::start("ray_tracing").unwrap();
        super::super::extra::set(&mut s, rt_idx, 2);
        super::super::menu::request_close(&mut s);
        assert!(s.menu.look.ask_restart);
        assert!(s.menu.open);

        // Choosing Later dismisses the modal, closes the menu, and avoids nagging again for the same edits.
        super::act_on(&mut s, super::BACK);
        assert!(!s.menu.look.ask_restart);
        assert!(!s.menu.open);
        s.menu.open = true;
        assert!(!super::prompt_restart_if_pending(&mut s));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn vram_mode_is_live_and_visible_in_graphics() {
        let idx = super::super::extra::start("vram_mode").expect("vram_mode in STARTS");
        assert!(!super::super::extra::needs_restart(idx), "vram_mode must apply live");
        assert_eq!(super::super::extra::STARTS[idx].first, Some("DARNER_VRAM_MODE"));
        assert_eq!(super::super::extra::STARTS[idx].values[0].0, "0");
        assert_eq!(super::super::extra::STARTS[idx].values[1].0, "1");

        let has_in_pic = |layout: &[(&str, &[(&str, &[&str])])] | {
            layout
                .iter()
                .find(|(name, _)| *name == "look.tab.picture")
                .is_some_and(|(_, secs)| secs.iter().any(|(_, keys)| keys.contains(&"+vram_mode")))
        };
        assert!(has_in_pic(super::LAYOUT), "+vram_mode must be visible in overlay Graphics");
        assert!(has_in_pic(super::FULLSCREEN_LAYOUT), "+vram_mode must be visible in fullscreen Graphics");

        super::super::base::core::i18n::set_language(Some("pt-BR"));
        let tmp = std::env::temp_dir().join(format!("andcity-vram-row-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mut s = super::super::State {
            file: super::super::file::File::parse(""),
            path: tmp.join("settings.ini"),
            opts: super::super::SETTINGS
                .iter()
                .map(|def| super::super::Opt { def, wanted: None, running: None, title: None, env: None, ready: true })
                .collect(),
            menu: super::super::menu::Menu::default(),
            live: true,
        };
        s.menu.open = true;
        s.menu.look.fullscreen = true;
        s.menu.look.tab = 1;
        let dv = super::darner_view(&super::view(&mut s));
        let vram_row = dv.rows.iter().find(|r| matches!(r, super::dmenu::MenuRow::Setting { label, .. } if label.eq_ignore_ascii_case("Modo VRAM")));
        assert!(matches!(vram_row, Some(super::dmenu::MenuRow::Setting { dim: false, .. })), "Modo VRAM must be localized and active in Gráficos, got {:?}", vram_row);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn restart_confirmation_modal_separates_button_keycaps() {
        let tmp = std::env::temp_dir().join(format!("andcity-modal-badge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mut s = super::super::State {
            file: super::super::file::File::parse(""),
            path: tmp.join("settings.ini"),
            opts: super::super::SETTINGS
                .iter()
                .map(|def| super::super::Opt { def, wanted: None, running: None, title: None, env: None, ready: true })
                .collect(),
            menu: super::super::menu::Menu::default(),
            live: true,
        };
        s.menu.look.fullscreen = true;
        s.menu.look.pad = true;
        s.menu.look.ask_restart = true;
        let v = super::view(&mut s);
        let dv = super::darner_view(&v);
        let q = dv.question.as_ref().expect("question modal present");
        assert_eq!(q.yes_key, "A");
        assert_eq!(q.no_key, "B");
        assert!(!q.yes.starts_with("A "), "button key must live in yes_key badge, got {:?}", q.yes);
        assert!(!q.no.starts_with("B "), "button key must live in no_key badge, got {:?}", q.no);
        let (pw, ph, pixels) = super::dmenu::paint(&dv, 1280, 720).expect("render modal");
        assert_eq!((pw, ph), (1280, 720));
        assert_eq!(pixels.len(), 1280 * 720);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn fullscreen_display_tab_y_opens_localized_reset_confirmation() {
        let _lock = crate::panels::TEST_OPEN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _settings_guard = crate::settings::TestStateGuard::new();
        let prev_lang = crate::panels::f1::base::core::i18n::language();
        crate::panels::f1::base::core::i18n::set_language(Some("pt-BR"));
        struct LangGuard(&'static str);
        impl Drop for LangGuard {
            fn drop(&mut self) {
                crate::panels::f1::base::core::i18n::set_language(Some(self.0));
            }
        }
        let _guard = LangGuard(prev_lang);

        let tmp = std::env::temp_dir().join(format!("andcity-display-y-reset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let ini = tmp.join("settings.ini");
        crate::settings::load(ini.clone());
        let mut s = super::super::State {
            file: super::super::file::File::parse(""),
            path: ini,
            opts: super::super::SETTINGS
                .iter()
                .map(|def| super::super::Opt { def, wanted: None, running: None, title: None, env: None, ready: true })
                .collect(),
            menu: super::super::menu::Menu::default(),
            live: true,
        };
        s.menu.open = true;
        s.menu.look.fullscreen = true;
        s.menu.look.pad = true;
        s.menu.look.tab = 0;

        let tabs = super::tabs(&s);
        assert_eq!(tabs[0].name, "look.tab.display");

        // Pressing Y (`RESET_ALL`) with pad on Display tab in fullscreen must NOT launch Studio.
        super::act_on(&mut s, super::RESET_ALL);
        assert!(!super::studio::active(&s), "Y on TELA in fullscreen must not open untranslated Studio menu");
        assert!(s.menu.look.ask_reset, "Y on TELA in fullscreen must open reset-tab confirmation");

        let v = super::view(&s);
        let dv = super::darner_view(&v);
        let q = dv.question.as_ref().expect("reset confirmation modal shown");
        assert!(q.title.contains("PADRÃO"), "expected localized reset title, got {:?}", q.title);
        assert_eq!(q.yes, "SIM");
        assert_eq!(q.no, "NÃO");

        // Cancelling leaves confirmation cleanly without entering Studio.
        super::act_on(&mut s, super::BACK);
        assert!(!s.menu.look.ask_reset);
        assert!(!super::studio::active(&s));

        // Pressing Y again and confirming resets both Item::Opt and Item::Start settings on TELA.
        let fr_idx = s.opts.iter().position(|o| o.def.key == "frame_rate").unwrap();
        super::super::menu::change(&mut s, fr_idx, Some(0));
        assert_eq!(s.opts[fr_idx].wanted, Some(0));
        let aspect_idx = super::super::extra::start("aspect_ratio").unwrap();
        super::super::extra::pick(&mut s, aspect_idx, 1);
        assert_eq!(super::super::extra::current(&s, aspect_idx), 1);

        super::act_on(&mut s, super::RESET_ALL);
        assert!(s.menu.look.ask_reset);
        super::act_on(&mut s, super::CONFIRM);
        assert!(!s.menu.look.ask_reset);
        assert!(!super::studio::active(&s));
        assert_eq!(s.opts[fr_idx].wanted, None);
        assert_eq!(super::super::extra::current(&s, aspect_idx), 0);

        drop(_settings_guard);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[ignore]
    #[test]
    fn capture_readme_screenshots() {
        fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[[u8; 4]]) {
            fn crc32(data: &[u8]) -> u32 {
                let mut crc = 0xFFFF_FFFF_u32;
                for &b in data {
                    crc ^= u32::from(b);
                    for _ in 0..8 {
                        crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
                    }
                }
                !crc
            }
            fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
                out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
                out.extend_from_slice(tag);
                out.extend_from_slice(payload);
                let mut to_crc = Vec::with_capacity(4 + payload.len());
                to_crc.extend_from_slice(tag);
                to_crc.extend_from_slice(payload);
                out.extend_from_slice(&crc32(&to_crc).to_be_bytes());
            }
            let row_len = 1 + (w as usize) * 4;
            let mut raw = Vec::with_capacity(row_len * (h as usize));
            for y in 0..(h as usize) {
                raw.push(0);
                let row = &rgba[y * (w as usize)..(y + 1) * (w as usize)];
                for px in row {
                    raw.extend_from_slice(px);
                }
            }
            let mut s1 = 1u32;
            let mut s2 = 0u32;
            for &b in &raw {
                s1 = (s1 + u32::from(b)) % 65521;
                s2 = (s2 + s1) % 65521;
            }
            let adler = (s2 << 16) | s1;
            let mut zlib = Vec::with_capacity(raw.len() + 64);
            zlib.extend_from_slice(&[0x78, 0x01]);
            for (idx, block) in raw.chunks(65535).enumerate() {
                let last = (idx + 1) * 65535 >= raw.len();
                zlib.push(u8::from(last));
                let len = block.len() as u16;
                zlib.extend_from_slice(&len.to_le_bytes());
                zlib.extend_from_slice(&(!len).to_le_bytes());
                zlib.extend_from_slice(block);
            }
            zlib.extend_from_slice(&adler.to_be_bytes());

            let mut png = Vec::new();
            png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
            let mut ihdr = Vec::with_capacity(13);
            ihdr.extend_from_slice(&w.to_be_bytes());
            ihdr.extend_from_slice(&h.to_be_bytes());
            ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
            chunk(&mut png, b"IHDR", &ihdr);
            chunk(&mut png, b"IDAT", &zlib);
            chunk(&mut png, b"IEND", &[]);
            std::fs::write(path, png).unwrap();
        }

        let Some(out_dir) = std::env::var_os("ANDCITY_CAPTURE_DOCS_DIR").filter(|v| !v.is_empty()).map(std::path::PathBuf::from) else {
            return;
        };
        let _g = crate::panels::TEST_OPEN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _pg = super::super::trainer::test_page_lock();
        let prev_lang = crate::panels::f1::base::core::i18n::language();
        let was_locked = crate::trainer::locked();
        std::fs::create_dir_all(&out_dir).unwrap();
        crate::panels::f1::base::core::i18n::set_language(Some("pt-BR"));
        let tmp = std::env::temp_dir().join(format!("andcity-docs-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let data = tmp.join("data");
        let game = tmp.join("game");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&game).unwrap();
        crate::player::begins(&data, &game);
        crate::trainer::rows::load(&data.join("settings.ini"));

        // 1. First-use onboarding / profile creation screen.
        crate::panels::start_menu::set_docs_capture_mode(true, true);
        let p_create = crate::panels::start_menu::paint([1280, 720]).expect("create profile pane");
        let rgba_create: Vec<[u8; 4]> = p_create
            .texels
            .iter()
            .map(|&px| [((px >> 16) & 0xFF) as u8, ((px >> 8) & 0xFF) as u8, (px & 0xFF) as u8, ((px >> 24) & 0xFF) as u8])
            .collect();
        write_png(&out_dir.join("menu-inicial-primeiro-uso.png"), p_create.size[0], p_create.size[1], &rgba_create);

        // 2. Main initial screen with demo profiles + Continuar.
        let p1 = crate::player::create_profile_with_avatar("Jason", "jason", None).unwrap();
        let p2 = crate::player::create_profile_with_avatar("Lucia", "lucia", None).unwrap();
        for dir in [
            data.join("saves-pending").join("saves"),
            data.join("profiles").join(&p1.id).join("saves-pending").join("saves"),
            data.join("profiles").join(&p2.id).join("saves-pending").join("saves"),
        ] {
            let _ = std::fs::create_dir_all(dir);
        }
        crate::panels::start_menu::set_docs_capture_mode(true, false);
        let p_main = crate::panels::start_menu::paint([1280, 720]).expect("main menu pane");
        let rgba_main: Vec<[u8; 4]> = p_main
            .texels
            .iter()
            .map(|&px| [((px >> 16) & 0xFF) as u8, ((px >> 8) & 0xFF) as u8, (px & 0xFF) as u8, ((px >> 24) & 0xFF) as u8])
            .collect();
        write_png(&out_dir.join("menu-inicial-principal.png"), p_main.size[0], p_main.size[1], &rgba_main);

        // 3 & 4. Fullscreen Menu AndCity tabs (Tela and Gráficos) + Modal A/B preview.
        let mut s = super::super::State {
            file: super::super::file::File::parse(""),
            path: tmp.join("settings.ini"),
            opts: super::super::SETTINGS
                .iter()
                .map(|def| super::super::Opt { def, wanted: None, running: None, title: None, env: None, ready: true })
                .collect(),
            menu: super::super::menu::Menu::default(),
            live: true,
        };
        s.menu.open = true;
        s.menu.look.fullscreen = true;
        s.menu.look.pad = true;

        s.menu.look.tab = 0; // TELA
        let dv_display = super::darner_view(&super::view(&mut s));
        let (dw, dh, dpix) = super::dmenu::paint(&dv_display, 1280, 720).unwrap();
        write_png(&out_dir.join("opcoes-tela.png"), dw, dh, &dpix);

        s.menu.look.tab = 1; // GRÁFICOS
        let dv_gfx = super::darner_view(&super::view(&mut s));
        let (gw, gh, gpix) = super::dmenu::paint(&dv_gfx, 1280, 720).unwrap();
        write_png(&out_dir.join("opcoes-graficos.png"), gw, gh, &gpix);

        s.menu.look.ask_restart = true; // Confirm modal [A]/[B]
        let dv_modal = super::darner_view(&super::view(&mut s));
        let (mw, mh, mpix) = super::dmenu::paint(&dv_modal, 1280, 720).unwrap();
        write_png(&out_dir.join("modal-reiniciar-preview.png"), mw, mh, &mpix);

        let _ = std::fs::remove_dir_all(&tmp);
        crate::trainer::set_locked(was_locked);
        crate::panels::f1::base::core::i18n::set_language(Some(prev_lang));
    }
}
