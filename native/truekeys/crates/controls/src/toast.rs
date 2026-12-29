//! The trigger pressure note: a message in the game's own help text box (its UI feed), shown once
//! each time the player gets into the game world. (The feed's progress toasts, channel 12, take a
//! plain text too, but nothing was drawn for it in game.)

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU8, Ordering};

/// The UI feed manager (a pointer; set while the game's UI is up).
const FEED: usize = 0x078A_EF28;
/// The feed's table of conditions (`uiFeedConditions`), which FEED_ALLOWED reads.
const FEED_CONDITIONS: usize = 0x1448;
/// `(feed, channel, kind) -> bool`: may this be shown now? The same check every post goes through
/// (one that fails it is dropped).
const FEED_ALLOWED: usize = 0x0225_C3B0;
/// `(feed, seconds, text)`: shows the text in the help text box for that long. Copies the text.
const POST_HELP: usize = 0x0225_CAA0;
/// What POST_HELP posts to / as.
const HELP_CHANNEL: u32 = 4;
const HELP_KIND: u32 = 0xEDE1_1BCF;
/// How long the note stays.
const SHOW_SECONDS: f32 = 7.0;
/// The same in ms: a second note waits this long so it doesn't replace the first.
pub const SHOW_MS: u64 = 7_000;

/// The functions' first bytes in the supported build: nothing is called unless both match.
const PROLOGUES: [(usize, [u8; 10]); 2] = [
    (FEED_ALLOWED, [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC]),
    (POST_HELP, [0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xA8, 0x00]),
];

/// How long the player must have had control before the note (the load's fade-in is over).
const SETTLE_MS: u64 = 3000;
/// How often to ask again while the game doesn't take toasts.
const RETRY_MS: u64 = 500;

/// When the note is due: once per load into the world.
pub struct Notice {
    /// Not shown yet since the world was last gone.
    owed: bool,
    playing_since: Option<u64>,
    next_try: u64,
}

impl Default for Notice {
    fn default() -> Self {
        Notice { owed: true, playing_since: None, next_try: 0 }
    }
}

impl Notice {
    /// One tick: `world`: there is a player character (none while the game loads); `playing`: the
    /// player has control (no menu, no cutscene). Returns whether to try to show the note now.
    pub fn due(&mut self, world: bool, playing: bool, now: u64) -> bool {
        if !world {
            *self = Notice::default();
            return false;
        }
        if !playing {
            self.playing_since = None;
            return false;
        }
        let since = *self.playing_since.get_or_insert(now);
        if !self.owed || now.saturating_sub(since) < SETTLE_MS || now < self.next_try {
            return false;
        }
        self.next_try = now + RETRY_MS;
        true
    }

    /// The note was shown (or can't be): nothing more until the next load.
    pub fn done(&mut self) {
        self.owed = false;
    }
}

/// Display language for [`text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Lang {
    En = 0,
    PtBr = 1,
    Es = 2,
    Fr = 3,
    De = 4,
    It = 5,
    Cs = 6,
    Pl = 7,
    Ru = 8,
    Tr = 9,
    ZhCn = 10,
    ZhTw = 11,
}

impl Lang {
    const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::PtBr,
            2 => Self::Es,
            3 => Self::Fr,
            4 => Self::De,
            5 => Self::It,
            6 => Self::Cs,
            7 => Self::Pl,
            8 => Self::Ru,
            9 => Self::Tr,
            10 => Self::ZhCn,
            11 => Self::ZhTw,
            _ => Self::En,
        }
    }

    pub fn from_tag(tag: &str) -> Self {
        let base = tag.trim().split(['.', '@']).next().unwrap_or_default().to_ascii_lowercase();
        let norm = base.replace('_', "-");
        if norm == "pt" || norm.starts_with("pt-") {
            Self::PtBr
        } else if norm == "zh" || norm.starts_with("zh-cn") || norm.starts_with("zh-hans") {
            Self::ZhCn
        } else if norm.starts_with("zh-tw") || norm.starts_with("zh-hant") || norm.starts_with("zh-hk") {
            Self::ZhTw
        } else if norm == "es" || norm.starts_with("es-") {
            Self::Es
        } else if norm == "fr" || norm.starts_with("fr-") {
            Self::Fr
        } else if norm == "de" || norm.starts_with("de-") {
            Self::De
        } else if norm == "it" || norm.starts_with("it-") {
            Self::It
        } else if norm == "cs" || norm.starts_with("cs-") {
            Self::Cs
        } else if norm == "pl" || norm.starts_with("pl-") {
            Self::Pl
        } else if norm == "ru" || norm.starts_with("ru-") {
            Self::Ru
        } else if norm == "tr" || norm.starts_with("tr-") {
            Self::Tr
        } else {
            Self::En
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(Lang::En as u8);

/// Sets the display language used for [`text`] from an IETF / Darner locale tag.
pub fn set_language(tag: &str) {
    LANG.store(Lang::from_tag(tag) as u8, Ordering::Relaxed);
}

/// Returns the active display language for [`text`].
pub fn current_language() -> Lang {
    Lang::from_u8(LANG.load(Ordering::Relaxed))
}

/// Returns true only during keyboard/mouse gameplay outside menus so controller players
/// are not shown mouse+keyboard trigger-pressure tips.
pub fn playing_with_keys(state: &str, pad_mode: bool) -> bool {
    !pad_mode && state != "menu"
}

/// Localized text of the note for the pressure key `key` (as the bindings file names it).
pub fn text_for(lang: Lang, key: &str) -> String {
    let k = crate::meter::key_label(key);
    match lang {
        Lang::En => alloc::format!("Trigger pressure: tap {k}, then move the mouse up or down to set it."),
        Lang::PtBr => alloc::format!("Pressão do gatilho: dê um toque em {k} e mova o mouse para cima ou para baixo para ajustar."),
        Lang::Es => alloc::format!("Presión del gatillo: toca {k} y mueve el ratón arriba o abajo para ajustarla."),
        Lang::Fr => alloc::format!("Pression de la gâchette : appuyez sur {k}, puis déplacez la souris vers le haut ou le bas pour la régler."),
        Lang::De => alloc::format!("Trigger-Druck: Tippe {k} an und bewege die Maus hoch oder runter, um ihn einzustellen."),
        Lang::It => alloc::format!("Pressione del grilletto: premi {k}, poi muovi il mouse in alto o in basso per regolarla."),
        Lang::Cs => alloc::format!("Stisk spouště: klepni na {k} a posuň myš nahoru nebo dolů pro nastavení."),
        Lang::Pl => alloc::format!("Nacisk spustu: naciśnij {k}, a następnie przesuń mysz w górę lub w dół, aby ustawić."),
        Lang::Ru => alloc::format!("Сила нажатия курка: нажмите {k}, затем двигайте мышь вверх или вниз для настройки."),
        Lang::Tr => alloc::format!("Tetik basıncı: {k} tuşuna dokunun, ardından ayarlamak için fareyi yukarı veya aşağı hareket ettirin."),
        Lang::ZhCn => alloc::format!("扳机力度：轻按 {k}，然后上下移动鼠标进行调节。"),
        Lang::ZhTw => alloc::format!("扳機力度：輕按 {k}，然後上下移動滑鼠來調整。"),
    }
}

/// The note's text in the active language, for the pressure key `key` (as the bindings file names it).
pub fn text(key: &str) -> String {
    text_for(current_language(), key)
}

/// Shows `text` in the help text box. Ok(false): the game doesn't take messages right now.
///
/// # Safety
/// `base`: the supported image, mapped; call from the per-frame step.
pub unsafe fn post(base: usize, text: &str) -> Result<bool, String> {
    for (rva, bytes) in &PROLOGUES {
        if core::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) != bytes {
            return Err(alloc::format!("game function {:#x} is not as expected", rva + 0x1_4000_0000));
        }
    }
    let feed = ((base + FEED) as *const usize).read();
    if feed < 0x10000 || ((feed + FEED_CONDITIONS) as *const usize).read() < 0x10000 {
        return Ok(false);
    }
    let allowed: unsafe extern "system" fn(usize, u32, u32) -> u8 = core::mem::transmute(base + FEED_ALLOWED);
    if allowed(feed, HELP_CHANNEL, HELP_KIND) == 0 {
        return Ok(false);
    }
    let mut c: Vec<u8> = text.bytes().filter(|&b| b != 0).collect();
    c.push(0);
    let show: unsafe extern "system" fn(usize, f32, *const u8) = core::mem::transmute(base + POST_HELP);
    show(feed, SHOW_SECONDS, c.as_ptr());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_per_load() {
        let mut n = Notice::default();
        // Loading, then in the world but without control (a cutscene), then playing.
        assert!(!n.due(false, false, 0));
        assert!(!n.due(true, false, 10_000));
        assert!(!n.due(true, true, 11_000));
        assert!(!n.due(true, true, 13_900));
        assert!(n.due(true, true, 14_000));
        // The game refused it: asked again a little later, not every frame.
        assert!(!n.due(true, true, 14_016));
        assert!(n.due(true, true, 14_500));
        n.done();
        // Shown: not again, also not after a pause menu.
        assert!(!n.due(true, true, 20_000));
        assert!(!n.due(true, false, 21_000));
        assert!(!n.due(true, true, 22_000));
        assert!(!n.due(true, true, 60_000));
        // Another load: once more.
        assert!(!n.due(false, false, 70_000));
        assert!(!n.due(true, true, 80_000));
        assert!(n.due(true, true, 83_000));
    }

    #[test]
    fn a_menu_restarts_the_wait() {
        let mut n = Notice::default();
        assert!(!n.due(true, true, 0));
        assert!(!n.due(true, false, 2_000));
        assert!(!n.due(true, true, 3_500));
        assert!(n.due(true, true, 6_500));
    }

    #[test]
    fn the_text_names_the_key() {
        assert_eq!(text_for(Lang::En, "LAlt"), "Trigger pressure: tap ALT, then move the mouse up or down to set it.");
        assert!(text_for(Lang::En, "Mouse4").contains("tap MOUSE4,"));
        let pt = text_for(Lang::PtBr, "LAlt");
        assert!(pt.contains("ALT") && pt.contains("gatilho") && pt.contains("mouse"), "{pt}");
        assert_eq!(Lang::from_tag("pt_BR.UTF-8"), Lang::PtBr);
        assert_eq!(Lang::from_tag("zh_Hant"), Lang::ZhTw);
        assert_eq!(Lang::from_tag("unknown"), Lang::En);
        assert_ne!(text_for(Lang::Es, "LAlt"), text_for(Lang::En, "LAlt"));
        assert_ne!(text_for(Lang::Fr, "LAlt"), text_for(Lang::En, "LAlt"));
    }

    #[test]
    fn suppressed_on_controller_and_shows_after_switching_to_keys() {
        let mut n = Notice::default();
        // Controller active in free roam keeps the MNK tip suppressed indefinitely.
        for t in [0, 3_000, 10_000, 30_000] {
            assert!(!n.due(true, playing_with_keys("foot", true), t));
        }
        // Switching to keyboard/mouse waits SETTLE_MS before showing.
        assert!(!n.due(true, playing_with_keys("foot", false), 31_000));
        assert!(!n.due(true, playing_with_keys("foot", false), 33_900));
        assert!(n.due(true, playing_with_keys("foot", false), 34_000));
    }
}
