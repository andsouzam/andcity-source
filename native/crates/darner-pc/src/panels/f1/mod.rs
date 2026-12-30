//! The menu of F1 and F10: Darner's own (`crates/darner-hle/src/settings`), page by page and row by row, on this program's settings.
//!
//! `look` and the files beside it are Darner's sources; what they ask of the program around them is in [`base`]. This file has what Darner has in
//! `settings.rs`: the options and where a change of one goes ([`choose`]). They are this program's (`crate::settings`), which keeps them in
//! `settings.ini`; the menu's own choices are in `menu_style.ini` beside it, where Darner has them.
//!
//! Everything here happens on the panels' thread, which gives it keys and pads ([`input_with_state`]) and paints what comes of it
//! ([`overlay::painted`]). A row that nothing here answers yet is dim and says so ([`not_ready`]).
#![allow(clippy::all, reason = "Darner's sources as they are, so that what is changed there can be brought over")]
mod advanced;
pub(crate) mod base;
mod bench_run;
mod extra;
mod file;
mod keybinds;
mod lighting;
mod look;
mod menu;
mod neural;
mod online;
pub(crate) mod overlay;
mod picture;
mod share;
pub(in crate::panels) mod textbox;
mod tools;
mod trainer;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) use base::core::i18n;
use base::game::settings::{SETTINGS, Setting, Target, When, size_of};
use crate::settings;

pub use extra::{by_menu, set_by_menu};
pub(crate) use extra::set_by_rows;
pub(crate) use bench_run::goes_on as benchmark_goes_on;
pub(crate) use menu::{BACK, CONFIRM, DOWN, LEFT, NEXT_PAGE, PREV_PAGE, RESET, RESET_ALL, RIGHT, TOGGLE, UP, from_pad, input_with_state, takes_text, typed};
pub(in crate::panels) fn clipboard_text() -> Option<String> { online::clipboard() }
pub(in crate::panels) use textbox as f1_textbox;

/// An option's value: one of its choices, or none, which is what it is by itself.
type Pick = Option<usize>;

/// Reasons why changing frame generation settings waits for the next start.
pub(super) const REASON_STREAMLINE: &str = "Streamline and the MFG Unlocker are loaded once at start";
pub(super) const REASON_GENERATOR_SWITCH: &str = "the active frame generator cannot switch while Streamline owns the window";
pub(super) const REASON_ADA_UNLOCKER: &str = "more than 2x on RTX 40 needs MFG Unlocker active from start (without Streamline)";

/// Runtime capability state needed to tell whether frame generation changes can apply live or need a restart.
#[derive(Clone, Copy, Debug)]
pub(super) struct FgRuntime {
    pub(super) arch: crate::render::mfg::Arch,
    pub(super) streamline_live: bool,
    pub(super) unlocker_loaded: bool,
    pub(super) ada_ready: bool,
    pub(super) streamline_most: u32,
    pub(super) dlss_offered_max: Option<u32>,
}

impl FgRuntime {
    pub(super) fn current() -> Self {
        Self {
            arch: crate::render::mfg::arch(),
            streamline_live: crate::render::streamline::live(),
            unlocker_loaded: crate::mods::unlocker_loaded(),
            ada_ready: crate::render::mfg::ada_ready(),
            streamline_most: crate::render::streamline::most_offered(),
            dlss_offered_max: crate::render::generate::dlss_offered_max(),
        }
    }
}

/// Evaluates whether a changed `frame_generation` / `frame_generator` choice can take effect live
/// given the currently running startup path (`rt`) and sibling choices.
pub(super) fn fg_when_with(fg_text: Option<&str>, gen_text: Option<&str>, rt: FgRuntime) -> When {
    use crate::render::mfg::Arch;

    let asked = darner_core::mfg_ui::parse_frame_gen_count(fg_text);
    if asked == 0 {
        return When::Now;
    }
    let dlss_wanted = darner_core::mfg_ui::is_dlss_or_default_generator(gen_text);
    if rt.streamline_live && !dlss_wanted {
        return When::Start(REASON_GENERATOR_SWITCH);
    }
    if dlss_wanted {
        match rt.arch {
            Arch::AmpereTuring => {
                if !rt.streamline_live || (asked >= 2 && (!rt.unlocker_loaded || rt.streamline_most < 2)) {
                    return When::Start(REASON_STREAMLINE);
                }
            }
            Arch::Ada => {
                let ada_live_3x = (!rt.streamline_live && rt.ada_ready)
                    || (rt.streamline_live && rt.unlocker_loaded && rt.streamline_most >= 2);
                if asked >= 2 && !ada_live_3x {
                    return When::Start(REASON_ADA_UNLOCKER);
                }
            }
            Arch::Blackwell => {
                if !rt.streamline_live
                    && rt.dlss_offered_max.is_some_and(|cap| cap < asked.min(5))
                {
                    return When::Start(REASON_STREAMLINE);
                }
            }
            Arch::Other => {}
        }
    }
    When::Now
}

/// Effective value string of option `key` from `State` (respecting any active env override).
fn opt_effective_text(s: &State, key: &str) -> Option<String> {
    let opt = s.opts.iter().find(|o| o.def.key == key)?;
    opt.env
        .as_ref()
        .map(|(text, _)| text.clone())
        .or_else(|| opt.wanted.map(|i| opt.def.choices[i].text.to_owned()))
}

impl State {
    /// When changes to `s.opts[idx]` take effect, accounting for startup-locked frame generation paths.
    pub(super) fn opt_when(&self, idx: usize) -> When {
        self.opt_when_with(idx, FgRuntime::current())
    }

    pub(super) fn opt_when_with(&self, idx: usize, rt: FgRuntime) -> When {
        let opt = &self.opts[idx];
        if self.live && matches!(opt.def.key, "frame_generation" | "frame_generator") {
            let fg = opt_effective_text(self, "frame_generation");
            let generator = opt_effective_text(self, "frame_generator");
            return fg_when_with(fg.as_deref(), generator.as_deref(), rt);
        }
        opt.when(self.live)
    }
}

struct Opt {
    def: &'static Setting,
    /// What the player chose.
    wanted: Pick,
    /// What counts in this run.
    running: Pick,
    /// What the game itself has, if that is known.
    title: Option<f64>,
    /// An environment variable says it: its text and the number.
    env: Option<(String, f64)>,
    /// This program does something with it.
    ready: bool,
}

impl Opt {
    fn when(&self, _live: bool) -> When {
        self.def.when
    }

    fn text(&self, pick: Pick) -> String {
        match (pick, self.def.target.layer_default(), self.title) {
            (Some(i), ..) => self.def.choices[i].text.to_owned(),
            (None, Some(usual), _) => format!("default ({usual})"),
            (None, None, Some(v)) => format!("title ({})", self.number(v)),
            (None, None, None) => "title".to_owned(),
        }
    }

    /// The same in the menu's language.
    fn display_text(&self, pick: Pick) -> String {
        let with = |word: &str, value: String| format!("{} ({value})", i18n::text(word));
        match (pick, self.def.target.layer_default(), self.title) {
            (Some(i), ..) => display_choice(self.def.target, self.def.choices[i].text),
            (None, Some(_), _) if self.def.target == Target::Upscaler => with("menu.value.default", i18n::text("menu.default.dlss_or_fsr").to_owned()),
            (None, Some(usual), _) => with("menu.value.default", display_choice(self.def.target, usual)),
            (None, None, Some(v)) => with("menu.value.title", self.number(v)),
            (None, None, None) => i18n::text("menu.value.title").to_owned(),
        }
    }

    /// A number as its choice's text if one has it.
    fn number(&self, v: f64) -> String {
        if let Some(c) = self.def.choices.iter().find(|c| (c.value - v).abs() < 1e-4) {
            return c.text.to_owned();
        }
        if let Target::OutputSize { .. } = self.def.target {
            let (w, h) = size_of(v);
            return format!("{w}x{h}");
        }
        format!("{v:.3}").trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// Why a change that makes the renderer's pictures anew waits for the next start.
const RESET_CAN_FREEZE: &str = "a change during play can freeze the PC with this driver";

struct State {
    path: PathBuf,
    file: file::File,
    opts: Vec<Opt>,
    menu: menu::Menu,
    /// Options in the game's own settings can be changed while it runs.
    live: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// The menu is open.
static MENU_OPEN: AtomicBool = AtomicBool::new(false);
/// The program's start says which console it is, and not the menu.
static CONSOLE_FROM_COMMAND_LINE: AtomicBool = AtomicBool::new(false);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn menu_open() -> bool {
    MENU_OPEN.load(Ordering::Relaxed)
}

fn set_menu_open(open: bool) {
    MENU_OPEN.store(open, Ordering::Relaxed);
}

/// Whether a card with so many bytes of its own is too small for what the larger console shows: one of 8 GB or less. (As in Darner's
/// `darner_gpu::smallcard`. 0: nobody knows.)
fn small_card(memory: u64) -> bool {
    const MOST: u64 = (8 * 1024 + 512) << 20;
    (1..=MOST).contains(&memory)
}

/// The console a start without a word from outside is: the player's choice, else the smaller one on a small card; nothing: the larger one.
fn console_of(kept: Option<String>, memory: u64) -> Option<String> {
    kept.or_else(|| small_card(memory).then(|| "series-s".to_owned()))
}

/// The menu for the settings in `path` (`settings.ini`), once those are read.
pub(crate) fn load(path: PathBuf) {
    i18n::initialize(menu_value(&path, "language").as_deref());
    neural::load(&path);
    crate::trainer::rows::pad_hotkeys(look::has_pad_hotkey);
    base::begin::rows(&path);
    // The console it is counts from the start on.
    let outside = std::env::var_os("DARNER_CONSOLE").is_some_and(|which| !which.is_empty()) && !by_menu("DARNER_CONSOLE");
    CONSOLE_FROM_COMMAND_LINE.store(outside, Ordering::Relaxed);
    if !outside {
        let kept = menu_value(&path, "console");
        let memory = if kept.is_none() { crate::render::card_memory_to_be() } else { 0 };
        if kept.is_none() && small_card(memory) {
            tracing::info!("console: Series S: the card has {} MiB, 8 GB or less (F1 > Picture > Console chooses another)", memory >> 20);
        }
        if let Some(console) = console_of(kept, memory) {
            // SAFETY: Windows has a lock of its own for these.
            unsafe { std::env::set_var("DARNER_CONSOLE", console) };
            set_by_menu("DARNER_CONSOLE");
        }
    }
    let text = read_text(&path).unwrap_or_default();
    let opts = SETTINGS.iter().map(|def| Opt { def, wanted: None, running: None, title: None, env: None, ready: false }).collect();
    let mut s = State { file: file::File::parse(&text), path, opts, menu: menu::Menu::default(), live: true };
    renew(&mut s);
    for o in &mut s.opts {
        o.running = o.wanted;
    }
    s.menu.running_starts = (0..extra::STARTS.len()).map(|i| extra::current(&s, i)).collect();
    s.menu.initial_mnk = Some(base::modules::gameinput::mouse::live_enabled());
    s.menu.initial_keyboard_driving = Some(base::modules::gameinput::mouse::keyboard_driving_wanted());
    s.menu.initial_console = Some(menu::series_s(&s));
    s.menu.initial_folders = Some([tools::folder_picked(false), tools::folder_picked(true)]);
    if extra::start("vram_mode").is_some_and(|i| extra::current(&s, i) == 1) {
        darner_core::vram_mode::suspend_for_game();
    } else {
        darner_core::vram_mode::restore_if_owner_dead();
    }
    if crate::panels::auto_load_active() && !crate::player::all_profiles().is_empty() {
        crate::system::skip_films(1);
        darner_input::answer_start_screen(true);
        crate::panels::show_restart_curtain(Some(crate::panels::SETTINGS_RESTART_GAME_MARKER));
        crate::panels::start_menu::mark_launched();
    }
    *state() = Some(s);
}

/// Restores normal `skip_intro` and `skip_start` behavior after a restart-with-autoload enters Leonida.
pub(crate) fn restore_auto_load_overrides() {
    let guard = state();
    let Some(s) = guard.as_ref() else { return };
    let skip_intro = extra::start("skip_intro").map_or(0, |i| extra::shown(s, i) as u8);
    let skip_start = extra::start("skip_start").is_some_and(|i| extra::shown(s, i) == 1);
    crate::system::skip_films(skip_intro);
    darner_input::answer_start_screen(skip_start);
}

/// The options as they are in `crate::settings` now. (Other keys change some of them too.)
fn renew(s: &mut State) {
    let all = settings::shown();
    let language = menu::value(s, "language");
    for o in &mut s.opts {
        if o.def.target == Target::Language {
            // (The menu's own, in the menu's file.)
            o.ready = true;
            o.wanted = language.as_deref().and_then(|tag| parse(o.def, tag)).flatten();
            o.running = o.wanted;
            continue;
        }
        let Some(is) = all.iter().find(|is| is.def.key == o.def.key) else {
            o.ready = false;
            continue;
        };
        o.ready = true;
        o.wanted = is.pick;
        if !matches!(o.def.when, When::Start(_)) && !matches!(o.def.key, "frame_generation" | "frame_generator") {
            o.running = is.pick;
        }
        o.title = o.def.choices.iter().find(|c| c.text == is.usual).map(|c| c.value).or_else(|| is.usual.parse().ok());
        o.env = is.fixed.as_ref().map(|(value, _)| (value.clone(), parse(o.def, value).flatten().map_or(0.0, |i| o.def.choices[i].value)));
    }
}

/// The player chose for an option, for good or (`keep` is not set) until the menu takes it back.
fn choose(s: &mut State, o: usize, to: Pick, keep: bool) {
    let opt = &mut s.opts[o];
    if opt.wanted == to || !opt.ready {
        return;
    }
    let key = opt.def.key;
    if opt.def.target == Target::Language {
        let tag = to.map(|i| opt.def.choices[i].text);
        i18n::set_language(tag);
        if keep {
            menu::set_value(s, key, tag);
        }
        return renew(s);
    }
    let went = if keep { settings::choose(key, to) } else { settings::try_out(key, to.map_or("default", |i| opt.def.choices[i].text)) };
    if let Err(why) = went {
        tracing::warn!("menu: {key}: {why}");
        s.menu.note = Some(why);
    }
    renew(s);
}

/// The choice of `s` that a text means: by its text or its number; `Some(None)` for `default`.
fn parse(s: &Setting, value: &str) -> Option<Pick> {
    if value.eq_ignore_ascii_case("default") {
        return Some(None);
    }
    let by_number = || value.parse::<f64>().ok().and_then(|n| s.choices.iter().position(|c| (c.value - n).abs() < 1e-4));
    s.choices.iter().position(|c| c.text.eq_ignore_ascii_case(value)).or_else(by_number).map(Some)
}

fn display_choice(target: Target, text: &str) -> String {
    if target == Target::Language {
        return i18n::language_name(text).unwrap_or(text).to_owned();
    }
    let key = match text {
        "off" | "on" | "unlimited" | "low" | "medium" | "high" | "ultra" | "native" | "quality" | "balanced" | "performance" | "boost" | "full" | "auto"
        | "ultra quality" | "ultra performance" | "1 level down" | "2 levels down" | "as on foot" => format!("menu.choice.{}", text.replace(' ', "_")),
        _ => return text.to_owned(),
    };
    i18n::lookup(&key).unwrap_or(text).to_owned()
}

/// What stands beside an option of Darner's own: what it does now, where this program can say so.
fn ours_status(target: Target) -> String {
    match target {
        Target::UnderScreen => crate::render::frames::screen_status(),
        Target::Upscaler => crate::render::upscaler::status(),
        Target::FrameGeneration | Target::FrameGenerator => crate::render::generate::status(),
        _ => String::new(),
    }
}

fn menu_path(settings: &Path) -> PathBuf {
    settings.with_file_name("menu_style.ini")
}

/// A file's text, in whatever way an editor wrote it.
fn read_text(path: &Path) -> std::io::Result<String> {
    let text = base::modules::gameinput::mouse::decode_controls(&std::fs::read(path)?);
    Ok(text.strip_prefix('\u{feff}').map_or(text.clone(), str::to_owned))
}

/// The menu's own file as key and value.
fn menu_values(settings: &Path) -> std::collections::BTreeMap<String, String> {
    let text = read_text(&menu_path(settings)).unwrap_or_default();
    let pairs = text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()));
    pairs.filter(|(k, v)| !k.is_empty() && !v.is_empty()).collect()
}

fn menu_value(settings: &Path, key: &str) -> Option<String> {
    menu_values(settings).remove(key)
}

/// Keys of the settings file that are no option of the menu.
const LAYER_KEYS: &[&str] = &["pipeline_cache_dir", "keep_graphics_pipelines"];

/// Writes a file's text, through a new one put in its place.
/// The settings' file as it is now, before the menu puts lines of its own into it: `crate::settings` writes it too. `false`: it could not be read, and
/// must not be written over.
fn file_again(s: &mut State) -> bool {
    match read_text(&s.path) {
        Ok(text) => s.file = file::File::parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            tracing::warn!("menu: {} cannot be read, so nothing is written into it: {e}", s.path.display());
            s.menu.note = Some(i18n::format("look.padbind.not_saved", &[&e]));
            return false;
        }
    }
    true
}

fn save(path: &Path, text: &str) -> std::io::Result<()> {
    let new = path.with_extension("ini.new");
    std::fs::write(&new, text)?;
    std::fs::rename(&new, path)
}

#[cfg(test)]
mod tests;
