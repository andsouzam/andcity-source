//! Native initial boot menu replacing GTA VI's "Selecionar perfil / Iniciar" screen
//! (`!render::frames::world_drawn()`), supporting first-run & empty-state mandatory
//! profile onboarding (name + avatar selection), direct profile switching, avatar
//! customization, password & protection management, Fullscreen Menu AndCity (`Opções`),
//! and GTA VI-style quit confirmation (`Sair`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
};

use super::f1::base::core::i18n;
use super::f1::base::modules::gameinput::mouse;
use super::f1::f1_textbox::{self, Outcome, Target, TextBox};
use super::f1::overlay::dfont::{Canvas, Face};
use super::f1::overlay::dmenu;
use super::f1::overlay::vice_theme::{self, palette};
use super::{f1, Pane};
use crate::player::profiles::{NAME_CHARS, PRESET_AVATARS, Profile, ProfileError, ProfileMeta};
use darner_input::pad;

/// Minimum rendered swapchain frames before initial menu rises over the boot screen.
const MIN_BOOT_FRAMES: u64 = 16;
/// Hide delay after pressing Continue / Start Game so GTA VI's confirmation screen never flashes.
const PLAY_CURTAIN_MS: u64 = 500;
const MAX_PASSWORD_CHARS: usize = 32;

/// Once the user launches gameplay, stays true so loading screens never re-show the start menu.
static LAUNCHED: AtomicBool = AtomicBool::new(false);
static OPEN: AtomicBool = AtomicBool::new(false);
static TYPING_OPEN: AtomicBool = AtomicBool::new(false);
static CLOSING: AtomicBool = AtomicBool::new(false);
static CLOSING_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static AVATAR_PICKING: AtomicBool = AtomicBool::new(false);
static AVATAR_PICK_RESULT: Mutex<Option<(String, Result<bool, String>)>> = Mutex::new(None);
static CREATE_PICK_RESULT: Mutex<Option<Result<Option<(Vec<u8>, Vec<u8>)>, String>>> = Mutex::new(None);
static CREATE_SAVE_PICK_RESULT: Mutex<Option<Result<Option<crate::player::saves_import::SaveSource>, String>>> = Mutex::new(None);
static START_CLOCK: OnceLock<Instant> = OnceLock::new();
static STATE: Mutex<StartState> = Mutex::new(StartState::new());

fn clock_ms() -> u64 {
    START_CLOCK.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn finish_closing_if_due() {
    if CLOSING.load(Acquire) && (crate::render::frames::world_drawn() || clock_ms() >= CLOSING_UNTIL_MS.load(Relaxed)) {
        CLOSING.store(false, Release);
        LAUNCHED.store(true, Release);
        OPEN.store(false, Release);
        TYPING_OPEN.store(false, Release);
    }
}

/// Prevents the interactive start menu from rising during an automatic reload into Leonida.
pub(crate) fn mark_launched() {
    CLOSING.store(false, Release);
    LAUNCHED.store(true, Release);
    OPEN.store(false, Release);
    TYPING_OPEN.store(false, Release);
}

#[cfg(test)]
pub(crate) struct TestLaunchGuard {
    launched: bool,
    closing: bool,
    open: bool,
    typing: bool,
}

#[cfg(test)]
impl TestLaunchGuard {
    pub(crate) fn new() -> Self {
        Self {
            launched: LAUNCHED.load(Acquire),
            closing: CLOSING.load(Acquire),
            open: OPEN.load(Acquire),
            typing: TYPING_OPEN.load(Acquire),
        }
    }
}

#[cfg(test)]
impl Drop for TestLaunchGuard {
    fn drop(&mut self) {
        LAUNCHED.store(self.launched, Release);
        CLOSING.store(self.closing, Release);
        OPEN.store(self.open, Release);
        TYPING_OPEN.store(self.typing, Release);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RowKind {
    Play { has_save: bool },
    Profile { idx: usize, total: usize, profile: Profile },
    Options,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditorRow {
    SwitchProfile,
    Rename,
    AvatarPreset,
    AvatarCustom,
    Password,
    Protect,
    Delete,
    Back,
}

const EDITOR_ROWS: [EditorRow; 8] = [
    EditorRow::SwitchProfile,
    EditorRow::Rename,
    EditorRow::AvatarPreset,
    EditorRow::AvatarCustom,
    EditorRow::Password,
    EditorRow::Protect,
    EditorRow::Delete,
    EditorRow::Back,
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum CreateImportChoice {
    None,
    Detected(usize),
    BrowsePrompt,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CreateRow {
    Name,
    AvatarPreset,
    AvatarCustom,
    ImportSave,
    Submit,
    CancelOrQuit,
}

const CREATE_ROWS: [CreateRow; 6] = [
    CreateRow::Name,
    CreateRow::AvatarPreset,
    CreateRow::AvatarCustom,
    CreateRow::ImportSave,
    CreateRow::Submit,
    CreateRow::CancelOrQuit,
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct CreateDraft {
    required: bool,
    selected: usize,
    name: String,
    avatar_key: String,
    custom_512: Option<Vec<u8>>,
    custom_256: Option<Vec<u8>>,
    detected_sources: Vec<crate::player::saves_import::SaveSource>,
    custom_save: Option<crate::player::saves_import::SaveSource>,
    import_choice: CreateImportChoice,
}

impl CreateDraft {
    fn new(required: bool) -> Self {
        let detected_sources = crate::player::saves_import::discover_save_sources(crate::panels::f1::base::save_share::data().as_deref());
        Self::with_sources(required, detected_sources)
    }

    fn with_sources(required: bool, detected_sources: Vec<crate::player::saves_import::SaveSource>) -> Self {
        Self {
            required,
            selected: 0,
            name: String::new(),
            avatar_key: PRESET_AVATARS[0].0.to_owned(),
            custom_512: None,
            custom_256: None,
            detected_sources,
            custom_save: None,
            import_choice: CreateImportChoice::None,
        }
    }

    fn selected_save_source(&self) -> Option<&crate::player::saves_import::SaveSource> {
        match self.import_choice {
            CreateImportChoice::Detected(i) => self.detected_sources.get(i),
            CreateImportChoice::Custom => self.custom_save.as_ref(),
            CreateImportChoice::None | CreateImportChoice::BrowsePrompt => None,
        }
    }

    fn step_import(&mut self, delta: isize) {
        let n_det = self.detected_sources.len();
        let has_custom = usize::from(self.custom_save.is_some());
        let total = 1 + n_det + 1 + has_custom;
        let cur = match self.import_choice {
            CreateImportChoice::None => 0,
            CreateImportChoice::Detected(i) if i < n_det => 1 + i,
            CreateImportChoice::Detected(_) | CreateImportChoice::BrowsePrompt => 1 + n_det,
            CreateImportChoice::Custom if has_custom == 1 => 2 + n_det,
            CreateImportChoice::Custom => 0,
        };
        let next = ((cur as isize + delta).rem_euclid(total as isize)) as usize;
        self.import_choice = if next == 0 {
            CreateImportChoice::None
        } else if next <= n_det {
            CreateImportChoice::Detected(next - 1)
        } else if next == 1 + n_det {
            CreateImportChoice::BrowsePrompt
        } else {
            CreateImportChoice::Custom
        };
    }

    fn import_display_value(&self, pt: bool) -> String {
        match self.import_choice {
            CreateImportChoice::None => {
                if self.detected_sources.is_empty() && self.custom_save.is_none() {
                    if pt { "Não importar (save novo)".into() } else { "Fresh save (none)".into() }
                } else if pt {
                    "Não importar (novo)".into()
                } else {
                    "None (fresh save)".into()
                }
            }
            CreateImportChoice::Detected(i) => {
                if let Some(src) = self.detected_sources.get(i) {
                    if pt {
                        format!("{} ({} arq.)", src.source_label, src.file_count)
                    } else {
                        format!("{} ({} files)", src.source_label, src.file_count)
                    }
                } else if pt {
                    "Não importar".into()
                } else {
                    "None".into()
                }
            }
            CreateImportChoice::BrowsePrompt => {
                if pt { "Escolher pasta no PC...".into() } else { "Browse PC folder...".into() }
            }
            CreateImportChoice::Custom => {
                if let Some(src) = &self.custom_save {
                    if pt {
                        format!("{} ({} arq.) ✓", src.source_label, src.file_count)
                    } else {
                        format!("{} ({} files) ✓", src.source_label, src.file_count)
                    }
                } else if pt {
                    "Escolher pasta no PC...".into()
                } else {
                    "Browse PC folder...".into()
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptKind {
    CreateName,
    Rename,
    NewPassword,
    VerifyForNewPassword,
    VerifyForUnprotect,
    VerifyForDelete,
}

#[derive(Clone, Debug, PartialEq)]
struct TextPrompt {
    kind: PromptKind,
    profile_id: String,
    profile_name: String,
    verified_current: Option<String>,
    tb: TextBox,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DeleteConfirm {
    id: String,
    name: String,
    password: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Mode {
    Main,
    CreateProfile(CreateDraft),
    ConfirmQuit,
    ProfileEditor { profile_id: String, selected: usize },
}

#[derive(Clone, Debug)]
struct RowHit<T> {
    kind: T,
    rect: [u32; 4],
    back_span: Option<(u32, u32)>,
}

#[derive(Clone, Debug)]
struct StatusNote {
    text: String,
    error: bool,
}

struct StartState {
    mode: Mode,
    selected: usize,
    profile_idx: usize,
    profile_init: bool,
    swallow_release: bool,
    pad_mode: bool,
    last_buttons: u32,
    last_keys: Vec<u8>,
    last_stick_dir: i8,
    stick_repeat_at: Option<Instant>,
    last_cursor: Option<(u32, u32)>,
    row_hits: Vec<RowHit<RowKind>>,
    editor_hits: Vec<RowHit<EditorRow>>,
    create_hits: Vec<RowHit<CreateRow>>,
    create_avatar_hits: Vec<(usize, [u32; 4])>,
    profile_card_hit: Option<[u32; 4]>,
    footer_hits: Vec<[u32; 4]>,
    key_hits: Vec<(usize, [u32; 4])>,
    typing: Option<TextPrompt>,
    delete_confirm: Option<DeleteConfirm>,
    note: Option<StatusNote>,
    painted_size: [u32; 2],
}

impl StartState {
    const fn new() -> Self {
        Self {
            mode: Mode::Main,
            selected: 0,
            profile_idx: 0,
            profile_init: false,
            swallow_release: true,
            pad_mode: false,
            last_buttons: 0,
            last_keys: Vec::new(),
            last_stick_dir: 0,
            stick_repeat_at: None,
            last_cursor: None,
            row_hits: Vec::new(),
            editor_hits: Vec::new(),
            create_hits: Vec::new(),
            create_avatar_hits: Vec::new(),
            profile_card_hit: None,
            footer_hits: Vec::new(),
            key_hits: Vec::new(),
            typing: None,
            delete_confirm: None,
            note: None,
            painted_size: [0; 2],
        }
    }

    fn set_note(&mut self, text: impl Into<String>, error: bool) {
        self.note = Some(StatusNote { text: text.into(), error });
    }
}

/// Whether the native initial start menu should own screen + input right now.
pub(crate) fn should_show() -> bool {
    finish_closing_if_due();
    if cfg!(test) || LAUNCHED.load(Relaxed) {
        return false;
    }
    if CLOSING.load(Acquire) {
        return true;
    }
    if crate::render::frames::world_drawn() {
        LAUNCHED.store(true, Relaxed);
        OPEN.store(false, Release);
        TYPING_OPEN.store(false, Release);
        return false;
    }
    if darner_input::answering_start_screen() {
        return false;
    }
    if crate::system::intro_playing() {
        return false;
    }
    crate::render::frames::now() >= MIN_BOOT_FRAMES
}

/// Whether the initial start menu currently owns input and paints `Pane`.
pub(crate) fn is_open() -> bool {
    OPEN.load(Relaxed)
}

/// Whether the start menu text box currently needs keyboard character events.
pub(crate) fn takes_text() -> bool {
    OPEN.load(Relaxed) && TYPING_OPEN.load(Relaxed)
}

/// Receives IME text when an interactive prompt box is open on the initial start menu.
pub(crate) fn typed(text: &str) -> bool {
    if !is_open() {
        return false;
    }
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(prompt) = st.typing.as_mut() else { return false };
    text.chars().fold(false, |any, c| prompt.tb.push(c) | any)
}

/// Whether the user has launched past the initial screen (`Continuar` / `Iniciar Game`).
pub(crate) fn has_launched() -> bool {
    LAUNCHED.load(Acquire) || CLOSING.load(Acquire)
}

/// Synchronizes `OPEN` with child screens (F1/map/awards pause `start_menu`).
pub(crate) fn sync_visibility(f1_or_child_open: bool) -> bool {
    finish_closing_if_due();
    let active = CLOSING.load(Acquire) || (!f1_or_child_open && should_show());
    let was = OPEN.swap(active, Release);
    if active && !was {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.swallow_release = true;
        st.last_cursor = None;
        if loaded_profiles().0.is_empty() && !matches!(st.mode, Mode::CreateProfile(_) | Mode::ConfirmQuit) {
            st.mode = Mode::CreateProfile(CreateDraft::new(true));
        }
        TYPING_OPEN.store(st.typing.is_some(), Release);
        mouse::clear_menu_clicks();
    } else if !active && was {
        TYPING_OPEN.store(false, Release);
    }
    active
}

fn loaded_profiles() -> (Vec<Profile>, Option<String>) {
    let all = crate::player::all_profiles();
    let active_id = crate::panels::f1::base::profiles::active().map(|p| p.id);
    (all, active_id)
}

fn ensure_onboarding_when_empty(st: &mut StartState, pt: bool) -> bool {
    if loaded_profiles().0.is_empty() {
        match &st.mode {
            Mode::CreateProfile(d) if d.required => false,
            Mode::ConfirmQuit => false,
            _ => {
                st.mode = Mode::CreateProfile(CreateDraft::new(true));
                st.delete_confirm = None;
                if st.note.is_none() {
                    st.set_note(
                        if pt {
                            "Nenhum perfil encontrado. Informe seu nome e escolha um avatar para começar."
                        } else {
                            "No profile found. Enter your name and choose an avatar to start."
                        },
                        false,
                    );
                }
                true
            }
        }
    } else {
        false
    }
}

fn build_rows_from(all: &[Profile], active_id: Option<&str>, has_save: impl Fn(&str) -> bool, st: &mut StartState) -> Vec<RowKind> {
    if all.is_empty() {
        return Vec::new();
    }
    let total = all.len();
    if let Some(pos) = active_id.and_then(|id| all.iter().position(|p| p.id == id)) {
        st.profile_idx = pos;
        st.profile_init = true;
    } else if !st.profile_init || st.profile_idx >= total {
        st.profile_idx = 0;
        st.profile_init = true;
    }
    let chosen = &all[st.profile_idx];
    let mut rows = vec![RowKind::Play { has_save: has_save(&chosen.id) }];
    if total > 1 {
        rows.push(RowKind::Profile {
            idx: st.profile_idx,
            total,
            profile: chosen.clone(),
        });
    }
    rows.push(RowKind::Options);
    rows.push(RowKind::Quit);
    if st.selected >= rows.len() {
        st.selected = rows.len() - 1;
    }
    rows
}

fn build_rows(st: &mut StartState) -> Vec<RowKind> {
    let (all, active_id) = loaded_profiles();
    build_rows_from(&all, active_id.as_deref(), crate::player::has_game_save, st)
}

fn editor_profile(profile_id: &str) -> Option<(Vec<Profile>, usize, Profile, ProfileMeta, String)> {
    let (all, active_id) = loaded_profiles();
    if all.is_empty() {
        return None;
    }
    let idx = all
        .iter()
        .position(|p| p.id == profile_id)
        .or_else(|| active_id.as_deref().and_then(|id| all.iter().position(|p| p.id == id)))
        .unwrap_or(0);
    let profile = all[idx].clone();
    let meta = crate::player::profile_meta(&profile.id);
    let avatar_key = crate::player::resolved_profile_avatar(&profile.id);
    Some((all, idx, profile, meta, avatar_key))
}

fn avatar_display_name(key: &str, pt: bool) -> &'static str {
    if key == "custom" {
        return if pt { "Foto personalizada" } else { "Custom photo" };
    }
    PRESET_AVATARS
        .iter()
        .find(|&&(k, _)| k == key)
        .map(|&(_, label)| label)
        .unwrap_or("Jason Duval")
}

fn tb_pad_inputs(pad_state: &pad::PadState) -> (u32, u32) {
    let mut held = 0u32;
    if (pad_state.buttons & pad::UP != 0) || pad_state.left_y >= 0.55 {
        held |= f1_textbox::UP;
    }
    if (pad_state.buttons & pad::DOWN != 0) || pad_state.left_y <= -0.55 {
        held |= f1_textbox::DOWN;
    }
    if (pad_state.buttons & pad::LEFT != 0) || pad_state.left_x <= -0.55 {
        held |= f1_textbox::LEFT;
    }
    if (pad_state.buttons & pad::RIGHT != 0) || pad_state.left_x >= 0.55 {
        held |= f1_textbox::RIGHT;
    }
    let mut buttons = 0u32;
    if pad_state.buttons & pad::MENU != 0 {
        buttons |= f1_textbox::PAD_MENU;
    }
    if pad_state.buttons & pad::A != 0 {
        buttons |= f1_textbox::PAD_A;
    }
    if pad_state.buttons & pad::B != 0 {
        buttons |= f1_textbox::PAD_B;
    }
    if pad_state.buttons & pad::X != 0 {
        buttons |= f1_textbox::PAD_X;
    }
    if pad_state.buttons & pad::Y != 0 {
        buttons |= f1_textbox::PAD_Y;
    }
    if pad_state.buttons & pad::LEFT_SHOULDER != 0 {
        buttons |= f1_textbox::PAD_LB;
    }
    if pad_state.buttons & pad::RIGHT_SHOULDER != 0 {
        buttons |= f1_textbox::PAD_RB;
    }
    (held, buttons)
}

fn is_typing_key(vk: u8) -> bool {
    matches!(vk, 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2)
}

fn error_message(err: &ProfileError, pt: bool) -> String {
    match err {
        ProfileError::NotFound => if pt { "Perfil não encontrado.".into() } else { "Profile not found.".into() },
        ProfileError::CannotDeleteMain => if pt { "Perfil principal bloqueado.".into() } else { "Main profile locked.".into() },
        ProfileError::Protected => if pt { "Perfil protegido. Desative 'Proteger perfil' antes de excluir.".into() } else { "Protected profile. Disable 'Protect profile' before deleting.".into() },
        ProfileError::WrongPassword => if pt { "Senha incorreta.".into() } else { "Incorrect password.".into() },
        ProfileError::InvalidPassword => if pt { "A senha não pode ficar em branco.".into() } else { "Password cannot be blank.".into() },
        ProfileError::Io => if pt { "Erro de leitura/escrita no perfil.".into() } else { "Profile file I/O error.".into() },
    }
}

/// Key/pad/mouse poll while `is_open()` is true. Returns `true` if a redraw is needed.
pub(crate) fn poll(keys: &[u8], pad_state: &pad::PadState, picture: [u32; 2], now: Instant) -> bool {
    finish_closing_if_due();
    if CLOSING.load(Acquire) {
        mouse::clear_menu_clicks();
        return !OPEN.load(Relaxed);
    }
    if picture[0] == 0 || picture[1] == 0 {
        return false;
    }

    enum PendingAction {
        Activate(RowKind),
        StepProfile(isize),
        OpenNewCreator,
        OpenEditor(String),
        EditorActivate(String, EditorRow),
        EditorStep(String, EditorRow, isize),
        SwitchEditorProfile(String, isize),
        CreateActivate(CreateRow),
        CreateStepAvatar(isize),
        CreateStepImport(isize),
        CreateSelectPreset(usize),
        QuitConfirmYes,
        QuitConfirmNo,
        DeleteConfirmYes,
        DeleteConfirmNo,
    }

    let pt = !i18n::language().starts_with("en");
    let mut pending: Option<PendingAction> = None;
    let mut redraw = false;

    if let Some((pid, res)) = AVATAR_PICK_RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        match res {
            Ok(true) => st.set_note(if pt { "Foto personalizada aplicada com sucesso!" } else { "Custom photo updated!" }, false),
            Ok(false) => st.set_note(if pt { "Seleção de foto cancelada." } else { "Photo selection cancelled." }, false),
            Err(e) => st.set_note(if pt { format!("Falha ao importar foto ({pid}): {e}") } else { format!("Failed to import photo ({pid}): {e}") }, true),
        }
        st.swallow_release = true;
        mouse::clear_menu_clicks();
        redraw = true;
    }

    if let Some(res) = CREATE_SAVE_PICK_RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        match res {
            Ok(Some(src)) => {
                let msg = if pt {
                    format!("Save selecionado: {} ({} arq.) — será importado ao concluir.", src.source_label, src.file_count)
                } else {
                    format!("Save selected: {} ({} files) — will import on creation.", src.source_label, src.file_count)
                };
                if let Mode::CreateProfile(ref mut draft) = st.mode {
                    draft.custom_save = Some(src);
                    draft.import_choice = CreateImportChoice::Custom;
                }
                st.set_note(msg, false);
            }
            Ok(None) => st.set_note(if pt { "Seleção de pasta cancelada." } else { "Folder selection cancelled." }, false),
            Err(e) => st.set_note(e, true),
        }
        st.swallow_release = true;
        mouse::clear_menu_clicks();
        redraw = true;
    }

    if let Some(res) = CREATE_PICK_RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        match res {
            Ok(Some((b512, b256))) => {
                if let Mode::CreateProfile(ref mut draft) = st.mode {
                    draft.avatar_key = "custom".to_owned();
                    draft.custom_512 = Some(b512);
                    draft.custom_256 = Some(b256);
                }
                st.set_note(if pt { "Foto personalizada pronta!" } else { "Custom photo ready!" }, false);
            }
            Ok(None) => st.set_note(if pt { "Seleção de foto cancelada." } else { "Photo selection cancelled." }, false),
            Err(e) => st.set_note(if pt { format!("Erro ao carregar imagem: {e}") } else { format!("Image error: {e}") }, true),
        }
        st.swallow_release = true;
        mouse::clear_menu_clicks();
        redraw = true;
    }

    if let Some(res) = CREATE_SAVE_PICK_RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        match res {
            Ok(Some(src)) => {
                let msg = if pt {
                    format!("Save selecionado: {} ({} arq.) — será importado ao concluir.", src.source_label, src.file_count)
                } else {
                    format!("Save selected: {} ({} files) — will import on creation.", src.source_label, src.file_count)
                };
                if let Mode::CreateProfile(ref mut draft) = st.mode {
                    draft.custom_save = Some(src);
                    draft.import_choice = CreateImportChoice::Custom;
                }
                st.set_note(msg, false);
            }
            Ok(None) => st.set_note(if pt { "Seleção de pasta cancelada." } else { "Folder selection cancelled." }, false),
            Err(e) => st.set_note(e, true),
        }
        st.swallow_release = true;
        mouse::clear_menu_clicks();
        redraw = true;
    }

    {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if ensure_onboarding_when_empty(&mut st, pt) {
            redraw = true;
        }
        if st.painted_size != picture {
            redraw = true;
        }
        let buttons = pad_state.buttons;
        let fresh_pad = buttons & !st.last_buttons;
        let (tb_held, tb_buttons) = tb_pad_inputs(pad_state);
        let prev_tb_buttons = {
            let fake = pad::PadState { buttons: st.last_buttons, ..Default::default() };
            tb_pad_inputs(&fake).1
        };
        let prev_keys = std::mem::replace(&mut st.last_keys, keys.to_vec());
        let fresh_keys: Vec<u8> = keys.iter().copied().filter(|vk| !prev_keys.contains(vk)).collect();
        st.last_buttons = buttons;

        if !fresh_keys.is_empty() {
            st.pad_mode = false;
        } else if fresh_pad != 0 || pad_state.left_y.abs() >= 0.5 || pad_state.left_x.abs() >= 0.5 {
            st.pad_mode = true;
        }

        if AVATAR_PICKING.load(Acquire) {
            mouse::clear_menu_clicks();
            TYPING_OPEN.store(st.typing.is_some(), Release);
            return redraw;
        }

        if st.swallow_release {
            let nav_down = (buttons & (pad::A | pad::B | pad::X | pad::Y | pad::UP | pad::DOWN | pad::LEFT | pad::RIGHT | pad::MENU)) != 0
                || keys.iter().any(|&k| matches!(k, 0x0D | 0x1B | 0x11 | 0x20 | 0x25..=0x28 | b'W' | b'S' | b'A' | b'D' | b'N' | b'E'));
            if !nav_down {
                st.swallow_release = false;
            }
            mouse::clear_menu_clicks();
            TYPING_OPEN.store(st.typing.is_some(), Release);
            return redraw;
        }

        if let Some(prompt) = st.typing.as_mut() {
            let held = if keys.iter().any(|&vk| is_typing_key(vk)) { 0 } else { tb_held };
            let ctrl = keys.iter().any(|&vk| matches!(vk, 0x11 | 0xA2 | 0xA3));
            let before_state = (prompt.tb.text.clone(), prompt.tb.at, prompt.tb.caps);
            let mut outcome = prompt.tb.keys(&fresh_keys, ctrl, f1_textbox::typed, f1::clipboard_text);
            if matches!(outcome, Outcome::Typing(_)) {
                let had_char = matches!(outcome, Outcome::Typing(true));
                outcome = match prompt.tb.pad(held, tb_buttons, prev_tb_buttons, now, f1::clipboard_text) {
                    Outcome::Typing(c) => Outcome::Typing(c || had_char),
                    done => done,
                };
            }
            let clicks = mouse::take_menu_clicks();
            if matches!(outcome, Outcome::Typing(_)) {
                for (at, size) in clicks {
                    if let Some(pt_px) = client_to_output(at, size, picture)
                        && let Some(&(key_idx, _)) = st.key_hits.iter().find(|(_, r)| in_rect(pt_px, *r))
                    {
                        let p = st.typing.as_mut().unwrap();
                        p.tb.at = key_idx;
                        outcome = p.tb.press(key_idx, f1::clipboard_text);
                        break;
                    }
                }
            }
            match outcome {
                Outcome::Typing(changed) => {
                    if changed
                        || st.typing.as_ref().is_some_and(|p| (p.tb.text.clone(), p.tb.at, p.tb.caps) != before_state)
                    {
                        redraw = true;
                    }
                }
                Outcome::Cancel => {
                    st.typing = None;
                    st.swallow_release = true;
                    redraw = true;
                }
                Outcome::Done(submitted) => {
                    let finished = st.typing.take().unwrap();
                    complete_prompt(&mut st, finished, submitted, pt);
                    st.swallow_release = true;
                    redraw = true;
                }
            }
            TYPING_OPEN.store(st.typing.is_some(), Release);
            return redraw;
        }
        TYPING_OPEN.store(false, Release);

        let stick_y: i8 = if pad_state.left_y >= 0.55 {
            -1
        } else if pad_state.left_y <= -0.55 {
            1
        } else {
            0
        };
        let mut stick_step: i8 = 0;
        if stick_y == 0 {
            st.last_stick_dir = 0;
            st.stick_repeat_at = None;
        } else if stick_y != st.last_stick_dir {
            st.last_stick_dir = stick_y;
            st.stick_repeat_at = Some(now + Duration::from_millis(280));
            stick_step = stick_y;
        } else if st.stick_repeat_at.is_some_and(|at| now >= at) {
            st.stick_repeat_at = Some(now + Duration::from_millis(120));
            stick_step = stick_y;
        }

        let alt_held = keys.iter().any(|&vk| matches!(vk, 0x12 | 0xA4 | 0xA5));
        let up = fresh_keys.iter().any(|&vk| matches!(vk, 0x26 | b'W')) || (fresh_pad & pad::UP != 0) || stick_step < 0;
        let down = fresh_keys.iter().any(|&vk| matches!(vk, 0x28 | b'S')) || (fresh_pad & pad::DOWN != 0) || stick_step > 0;
        let left = fresh_keys.iter().any(|&vk| matches!(vk, 0x25 | b'A')) || (fresh_pad & pad::LEFT != 0);
        let right = fresh_keys.iter().any(|&vk| matches!(vk, 0x27 | b'D')) || (fresh_pad & pad::RIGHT != 0);
        let confirm = fresh_keys.iter().any(|&vk| (vk == 0x20) || (vk == 0x0D && !alt_held)) || (fresh_pad & (pad::A | pad::MENU) != 0);
        let back = fresh_keys.iter().any(|&vk| matches!(vk, 0x1B | 0x11 | 0xA2 | 0xA3)) || (fresh_pad & pad::B != 0);
        let esc_only = fresh_keys.contains(&0x1B) || (fresh_pad & pad::B != 0);
        let new_profile = fresh_keys.contains(&b'N') || (fresh_pad & pad::X != 0);
        let edit_profile = fresh_keys.contains(&b'E') || (fresh_pad & pad::Y != 0);

        if st.delete_confirm.is_some() {
            if confirm {
                pending = Some(PendingAction::DeleteConfirmYes);
            } else if back {
                pending = Some(PendingAction::DeleteConfirmNo);
            } else {
                for (at, size) in mouse::take_menu_clicks() {
                    if let Some(pt_px) = client_to_output(at, size, picture) {
                        if st.footer_hits.first().is_some_and(|r| in_rect(pt_px, *r)) {
                            pending = Some(PendingAction::DeleteConfirmNo);
                            break;
                        }
                        if st.footer_hits.get(1).is_some_and(|r| in_rect(pt_px, *r)) {
                            pending = Some(PendingAction::DeleteConfirmYes);
                            break;
                        }
                    }
                }
            }
        } else {
            let mode = st.mode.clone();
            match mode {
                Mode::ConfirmQuit => {
                    if confirm {
                        pending = Some(PendingAction::QuitConfirmYes);
                    } else if back {
                        pending = Some(PendingAction::QuitConfirmNo);
                    } else {
                        for (at, size) in mouse::take_menu_clicks() {
                            if let Some(pt_px) = client_to_output(at, size, picture) {
                                if st.footer_hits.first().is_some_and(|r| in_rect(pt_px, *r)) {
                                    pending = Some(PendingAction::QuitConfirmNo);
                                    break;
                                }
                                if st.footer_hits.get(1).is_some_and(|r| in_rect(pt_px, *r)) {
                                    pending = Some(PendingAction::QuitConfirmYes);
                                    break;
                                }
                            }
                        }
                    }
                }
                Mode::CreateProfile(draft) => {
                    let len = CREATE_ROWS.len();
                    let cur_row = CREATE_ROWS[draft.selected.min(len - 1)];
                    if up && !down {
                        if let Mode::CreateProfile(ref mut d) = st.mode {
                            d.selected = (draft.selected + len - 1) % len;
                        }
                        st.note = None;
                        redraw = true;
                    } else if down && !up {
                        if let Mode::CreateProfile(ref mut d) = st.mode {
                            d.selected = (draft.selected + 1) % len;
                        }
                        st.note = None;
                        redraw = true;
                    } else if (left || right) && cur_row == CreateRow::AvatarPreset {
                        pending = Some(PendingAction::CreateStepAvatar(if left { -1 } else { 1 }));
                    } else if (left || right) && cur_row == CreateRow::ImportSave {
                        pending = Some(PendingAction::CreateStepImport(if left { -1 } else { 1 }));
                    } else if esc_only {
                        pending = Some(PendingAction::CreateActivate(CreateRow::CancelOrQuit));
                    } else if confirm {
                        pending = Some(PendingAction::CreateActivate(cur_row));
                    }

                    if let Some(pt_px) = cursor_on_output(picture)
                        && st.last_cursor != Some(pt_px)
                    {
                        st.last_cursor = Some(pt_px);
                        if let Some(idx) = st.create_hits.iter().position(|r| in_rect(pt_px, r.rect))
                            && let Mode::CreateProfile(ref mut d) = st.mode
                            && d.selected != idx
                        {
                            d.selected = idx;
                            redraw = true;
                        }
                    }

                    let clicks = mouse::take_menu_clicks();
                    if pending.is_none() {
                        for (at, size) in clicks {
                            if let Some(pt_px) = client_to_output(at, size, picture) {
                                if let Some(&(avatar_idx, _)) = st.create_avatar_hits.iter().find(|(_, r)| in_rect(pt_px, *r)) {
                                    pending = Some(PendingAction::CreateSelectPreset(avatar_idx));
                                    break;
                                }
                                if let Some(idx) = st.create_hits.iter().position(|r| in_rect(pt_px, r.rect)) {
                                    if let Mode::CreateProfile(ref mut d) = st.mode {
                                        d.selected = idx;
                                    }
                                    let hit = st.create_hits[idx].clone();
                                    if hit.kind == CreateRow::AvatarPreset {
                                        let step = if hit.back_span.is_some_and(|(l, r)| pt_px.0 >= l && pt_px.0 < r) { -1 } else { 1 };
                                        pending = Some(PendingAction::CreateStepAvatar(step));
                                    } else if hit.kind == CreateRow::ImportSave {
                                        if hit.back_span.is_some_and(|(l, r)| pt_px.0 >= l && pt_px.0 < r) {
                                            pending = Some(PendingAction::CreateStepImport(-1));
                                        } else if matches!(draft.import_choice, CreateImportChoice::BrowsePrompt) {
                                            pending = Some(PendingAction::CreateActivate(CreateRow::ImportSave));
                                        } else {
                                            pending = Some(PendingAction::CreateStepImport(1));
                                        }
                                    } else {
                                        pending = Some(PendingAction::CreateActivate(hit.kind));
                                    }
                                    break;
                                }
                                // Footer: [CancelOrQuit, Submit]
                                if st.footer_hits.first().is_some_and(|r| in_rect(pt_px, *r)) {
                                    pending = Some(PendingAction::CreateActivate(CreateRow::CancelOrQuit));
                                    break;
                                }
                                if st.footer_hits.get(1).is_some_and(|r| in_rect(pt_px, *r)) {
                                    pending = Some(PendingAction::CreateActivate(CreateRow::Submit));
                                    break;
                                }
                            }
                        }
                    }
                }
                Mode::ProfileEditor { profile_id, selected } => {
                    let len = EDITOR_ROWS.len();
                    let cur_row = EDITOR_ROWS[selected.min(len - 1)];
                    if up && !down {
                        if let Mode::ProfileEditor { selected: sel, .. } = &mut st.mode {
                            *sel = (selected + len - 1) % len;
                        }
                        st.note = None;
                        redraw = true;
                    } else if down && !up {
                        if let Mode::ProfileEditor { selected: sel, .. } = &mut st.mode {
                            *sel = (selected + 1) % len;
                        }
                        st.note = None;
                        redraw = true;
                    } else if left || right {
                        let delta = if left { -1 } else { 1 };
                        match cur_row {
                            EditorRow::SwitchProfile => pending = Some(PendingAction::SwitchEditorProfile(profile_id.clone(), delta)),
                            EditorRow::AvatarPreset | EditorRow::Protect => pending = Some(PendingAction::EditorStep(profile_id.clone(), cur_row, delta)),
                            _ => {}
                        }
                    } else if esc_only {
                        st.mode = Mode::Main;
                        st.note = None;
                        st.swallow_release = true;
                        redraw = true;
                    } else if confirm {
                        pending = Some(PendingAction::EditorActivate(profile_id.clone(), cur_row));
                    }

                    if let Some(pt_px) = cursor_on_output(picture)
                        && st.last_cursor != Some(pt_px)
                    {
                        st.last_cursor = Some(pt_px);
                        if let Some(idx) = st.editor_hits.iter().position(|r| in_rect(pt_px, r.rect))
                            && let Mode::ProfileEditor { selected: sel, .. } = &mut st.mode
                            && *sel != idx
                        {
                            *sel = idx;
                            st.note = None;
                            redraw = true;
                        }
                    }

                    let clicks = mouse::take_menu_clicks();
                    if pending.is_none() && matches!(st.mode, Mode::ProfileEditor { .. }) {
                        for (at, size) in clicks {
                            if let Some(pt_px) = client_to_output(at, size, picture) {
                                if let Some(idx) = st.editor_hits.iter().position(|r| in_rect(pt_px, r.rect)) {
                                    if let Mode::ProfileEditor { selected: sel, .. } = &mut st.mode {
                                        *sel = idx;
                                    }
                                    let hit = st.editor_hits[idx].clone();
                                    match hit.kind {
                                        EditorRow::SwitchProfile => {
                                            let step = if hit.back_span.is_some_and(|(l, r)| pt_px.0 >= l && pt_px.0 < r) { -1 } else { 1 };
                                            pending = Some(PendingAction::SwitchEditorProfile(profile_id.clone(), step));
                                        }
                                        EditorRow::AvatarPreset => {
                                            let step = if hit.back_span.is_some_and(|(l, r)| pt_px.0 >= l && pt_px.0 < r) { -1 } else { 1 };
                                            pending = Some(PendingAction::EditorStep(profile_id.clone(), EditorRow::AvatarPreset, step));
                                        }
                                        other => {
                                            pending = Some(PendingAction::EditorActivate(profile_id.clone(), other));
                                        }
                                    }
                                    break;
                                }
                                if st.footer_hits.first().is_some_and(|r| in_rect(pt_px, *r)) {
                                    st.mode = Mode::Main;
                                    st.note = None;
                                    st.swallow_release = true;
                                    redraw = true;
                                    break;
                                }
                                if st.footer_hits.get(1).is_some_and(|r| in_rect(pt_px, *r)) {
                                    pending = Some(PendingAction::EditorActivate(profile_id.clone(), EDITOR_ROWS[selected.min(len - 1)]));
                                    break;
                                }
                            }
                        }
                    }
                }
                Mode::Main => {
                    let rows = build_rows(&mut st);
                    let (all, _) = loaded_profiles();
                    if all.is_empty() {
                        st.mode = Mode::CreateProfile(CreateDraft::new(true));
                        redraw = true;
                    } else {
                        let chosen_id = all[st.profile_idx.min(all.len() - 1)].id.clone();
                        let len = rows.len();

                        if new_profile {
                            pending = Some(PendingAction::OpenNewCreator);
                        } else if edit_profile {
                            pending = Some(PendingAction::OpenEditor(chosen_id.clone()));
                        } else if up && !down {
                            st.selected = (st.selected + len - 1) % len;
                            st.note = None;
                            redraw = true;
                        } else if down && !up {
                            st.selected = (st.selected + 1) % len;
                            st.note = None;
                            redraw = true;
                        } else if (left || right) && matches!(rows.get(st.selected), Some(RowKind::Profile { total, .. }) if *total > 1) {
                            pending = Some(PendingAction::StepProfile(if left { -1 } else { 1 }));
                        } else if esc_only {
                            if st.selected + 1 != len {
                                st.selected = len - 1;
                                st.note = None;
                                redraw = true;
                            }
                        } else if confirm {
                            pending = rows.get(st.selected).cloned().map(PendingAction::Activate);
                        }

                        if let Some(pt_px) = cursor_on_output(picture)
                            && st.last_cursor != Some(pt_px)
                        {
                            st.last_cursor = Some(pt_px);
                            if let Some(idx) = st.row_hits.iter().position(|r| in_rect(pt_px, r.rect))
                                && st.selected != idx
                            {
                                st.selected = idx;
                                st.note = None;
                                redraw = true;
                            }
                        }

                        let clicks = mouse::take_menu_clicks();
                        if pending.is_none() {
                            for (at, size) in clicks {
                                if let Some(pt_px) = client_to_output(at, size, picture) {
                                    if st.profile_card_hit.is_some_and(|r| in_rect(pt_px, r)) {
                                        pending = Some(PendingAction::OpenEditor(chosen_id.clone()));
                                        break;
                                    }
                                    if let Some(idx) = st.row_hits.iter().position(|r| in_rect(pt_px, r.rect)) {
                                        st.selected = idx;
                                        let hit = st.row_hits[idx].clone();
                                        match hit.kind {
                                            RowKind::Profile { total, .. } if total > 1 => {
                                                let step = if hit.back_span.is_some_and(|(l, r)| pt_px.0 >= l && pt_px.0 < r) { -1 } else { 1 };
                                                pending = Some(PendingAction::StepProfile(step));
                                            }
                                            other => {
                                                pending = Some(PendingAction::Activate(other));
                                            }
                                        }
                                        break;
                                    }
                                    if st.footer_hits.first().is_some_and(|r| in_rect(pt_px, *r)) {
                                        pending = rows.get(st.selected).cloned().map(PendingAction::Activate);
                                        break;
                                    }
                                    if st.footer_hits.get(1).is_some_and(|r| in_rect(pt_px, *r)) {
                                        pending = Some(PendingAction::OpenEditor(chosen_id.clone()));
                                        break;
                                    }
                                    if st.footer_hits.get(2).is_some_and(|r| in_rect(pt_px, *r)) {
                                        pending = Some(PendingAction::OpenNewCreator);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    match pending {
        Some(PendingAction::Activate(kind)) => {
            execute(kind);
            redraw = true;
        }
        Some(PendingAction::StepProfile(delta)) => {
            step_and_activate_profile(delta);
            redraw = true;
        }
        Some(PendingAction::OpenNewCreator) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            let (all, _) = loaded_profiles();
            if all.len() >= crate::player::profiles::MOST {
                st.set_note(if pt { "Limite máximo de perfis atingido." } else { "Maximum number of profiles reached." }, true);
            } else {
                let mut draft = CreateDraft::new(false);
                let next_preset = PRESET_AVATARS[all.len() % PRESET_AVATARS.len()].0;
                draft.avatar_key = next_preset.to_owned();
                st.mode = Mode::CreateProfile(draft);
                st.note = None;
                st.swallow_release = true;
            }
            redraw = true;
        }
        Some(PendingAction::OpenEditor(profile_id)) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            st.mode = Mode::ProfileEditor { profile_id, selected: 0 };
            st.note = None;
            st.swallow_release = true;
            redraw = true;
        }
        Some(PendingAction::SwitchEditorProfile(profile_id, delta)) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((all, idx, _, _, _)) = editor_profile(&profile_id)
                && all.len() > 1
            {
                let next = ((idx as isize + delta).rem_euclid(all.len() as isize)) as usize;
                st.mode = Mode::ProfileEditor { profile_id: all[next].id.clone(), selected: 0 };
                st.note = None;
                redraw = true;
            }
        }
        Some(PendingAction::EditorStep(profile_id, row, delta)) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            handle_editor_step(&mut st, &profile_id, row, delta, pt);
            redraw = true;
        }
        Some(PendingAction::EditorActivate(profile_id, row)) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            handle_editor_activate(&mut st, &profile_id, row, pt);
            redraw = true;
        }
        Some(PendingAction::CreateStepAvatar(delta)) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            if let Mode::CreateProfile(ref mut draft) = st.mode {
                let cur = PRESET_AVATARS.iter().position(|&(k, _)| k == draft.avatar_key).unwrap_or(0);
                let next = ((cur as isize + delta).rem_euclid(PRESET_AVATARS.len() as isize)) as usize;
                draft.avatar_key = PRESET_AVATARS[next].0.to_owned();
                draft.custom_512 = None;
                draft.custom_256 = None;
            }
            redraw = true;
        }
        Some(PendingAction::CreateStepImport(delta)) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            if let Mode::CreateProfile(ref mut draft) = st.mode {
                draft.step_import(delta);
            }
            st.note = None;
            redraw = true;
        }
        Some(PendingAction::CreateSelectPreset(idx)) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            if let Mode::CreateProfile(ref mut draft) = st.mode
                && let Some(&(key, label)) = PRESET_AVATARS.get(idx)
            {
                draft.avatar_key = key.to_owned();
                draft.custom_512 = None;
                draft.custom_256 = None;
                st.set_note(if pt { format!("Avatar selecionado: {label}") } else { format!("Avatar selected: {label}") }, false);
            }
            redraw = true;
        }
        Some(PendingAction::CreateActivate(row)) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            handle_create_activate(&mut st, row, pt);
            redraw = true;
        }
        Some(PendingAction::QuitConfirmYes) => {
            tracing::info!("start_menu: Sair confirmed -> exiting cleanly");
            crate::system::ending::end("player chose Quit on initial menu");
        }
        Some(PendingAction::QuitConfirmNo) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            if loaded_profiles().0.is_empty() {
                st.mode = Mode::CreateProfile(CreateDraft::new(true));
            } else {
                st.mode = Mode::Main;
            }
            st.swallow_release = true;
            redraw = true;
        }
        Some(PendingAction::DeleteConfirmYes) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(dp) = st.delete_confirm.take() {
                match crate::player::delete_profile_checked(&dp.id, dp.password.as_deref()) {
                    Ok(()) => {
                        let (all, active_id) = loaded_profiles();
                        st.profile_init = false;
                        if all.is_empty() {
                            st.mode = Mode::CreateProfile(CreateDraft::new(true));
                            st.set_note(
                                if pt {
                                    format!("Perfil '{}' excluído. Crie um novo perfil para continuar.", dp.name)
                                } else {
                                    format!("Profile '{}' deleted. Create a new profile to continue.", dp.name)
                                },
                                false,
                            );
                        } else {
                            let next_id = active_id
                                .filter(|id| all.iter().any(|p| &p.id == id))
                                .unwrap_or_else(|| all[0].id.clone());
                            st.mode = Mode::ProfileEditor { profile_id: next_id, selected: 0 };
                            st.set_note(
                                if pt { format!("Perfil '{}' excluído.", dp.name) } else { format!("Profile '{}' deleted.", dp.name) },
                                false,
                            );
                        }
                    }
                    Err(e) => st.set_note(error_message(&e, pt), true),
                }
            }
            st.swallow_release = true;
            redraw = true;
        }
        Some(PendingAction::DeleteConfirmNo) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            st.delete_confirm = None;
            st.swallow_release = true;
            redraw = true;
        }
        None => {}
    }

    let is_typing = STATE.lock().unwrap_or_else(|e| e.into_inner()).typing.is_some();
    TYPING_OPEN.store(is_typing, Release);
    redraw
}

fn handle_create_activate(st: &mut StartState, row: CreateRow, pt: bool) {
    let Mode::CreateProfile(draft) = st.mode.clone() else { return };
    match row {
        CreateRow::Name => {
            open_prompt_for(st, PromptKind::CreateName, "", &draft.name, draft.name.clone(), NAME_CHARS, false, None);
        }
        CreateRow::AvatarPreset => {
            if let Mode::CreateProfile(ref mut d) = st.mode {
                let cur = PRESET_AVATARS.iter().position(|&(k, _)| k == d.avatar_key).unwrap_or(0);
                let next = (cur + 1) % PRESET_AVATARS.len();
                d.avatar_key = PRESET_AVATARS[next].0.to_owned();
                d.custom_512 = None;
                d.custom_256 = None;
            }
        }
        CreateRow::AvatarCustom => {
            if AVATAR_PICKING.swap(true, AcqRel) {
                return;
            }
            st.set_note(
                if pt { "Selecione uma imagem no seletor do Windows..." } else { "Select an image in the Windows file picker..." },
                false,
            );
            std::thread::Builder::new()
                .name("ac-create-avatar".into())
                .spawn(move || {
                    let res = crate::player::pick_custom_avatar_preview();
                    AVATAR_PICKING.store(false, Release);
                    *CREATE_PICK_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
                })
                .ok();
        }
        CreateRow::ImportSave => {
            let spawn_picker = matches!(draft.import_choice, CreateImportChoice::BrowsePrompt | CreateImportChoice::Custom)
                || draft.detected_sources.is_empty();
            if spawn_picker {
                if AVATAR_PICKING.swap(true, AcqRel) {
                    return;
                }
                st.set_note(
                    if pt {
                        "Selecione a pasta do Clancy, Tequila, VODKA ou larp-more-better no Windows..."
                    } else {
                        "Select a Clancy, Tequila, VODKA, or larp-more-better folder in Windows..."
                    },
                    false,
                );
                std::thread::Builder::new()
                    .name("ac-create-save".into())
                    .spawn(move || {
                        let res = crate::player::saves_import::pick_and_resolve_save_source();
                        AVATAR_PICKING.store(false, Release);
                        *CREATE_SAVE_PICK_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
                    })
                    .ok();
            } else if let Mode::CreateProfile(ref mut d) = st.mode {
                d.step_import(1);
            }
        }
        CreateRow::Submit => {
            let trimmed = draft.name.trim();
            if trimmed.is_empty() {
                if let Mode::CreateProfile(ref mut d) = st.mode {
                    d.selected = 0;
                }
                st.set_note(
                    if pt { "Digite um nome para o perfil antes de concluir." } else { "Please enter a profile name before creating." },
                    true,
                );
                open_prompt_for(st, PromptKind::CreateName, "", "", String::new(), NAME_CHARS, false, None);
                return;
            }
            let import_src = draft.selected_save_source().cloned();
            match crate::player::create_profile_with_avatar(trimmed, &draft.avatar_key, draft.custom_512.as_deref()) {
                Ok(profile) => {
                    let (all, _) = loaded_profiles();
                    if let Some(pos) = all.iter().position(|p| p.id == profile.id) {
                        st.profile_idx = pos;
                        st.profile_init = true;
                    }
                    let mut note = if pt { format!("Perfil '{}' criado e ativado!", profile.name) } else { format!("Profile '{}' created & active!", profile.name) };
                    let mut is_err = false;
                    if let Some(src) = import_src {
                        match crate::player::import_save_into_active_profile(&src) {
                            Ok(sum) => {
                                note = if pt {
                                    format!("Perfil '{}' criado com save de {} ({} arq., {} conq.)!", profile.name, sum.source_label, sum.files_copied, sum.synced_achievements)
                                } else {
                                    format!("Profile '{}' created with {} save ({} files, {} achievements)!", profile.name, sum.source_label, sum.files_copied, sum.synced_achievements)
                                };
                            }
                            Err(e) => {
                                note = if pt { format!("Perfil '{}' criado, mas falhou ao importar save: {e}", profile.name) } else { format!("Profile '{}' created, but save import failed: {e}", profile.name) };
                                is_err = true;
                            }
                        }
                    }
                    st.mode = Mode::Main;
                    st.selected = 0;
                    st.swallow_release = true;
                    st.set_note(note, is_err);
                }
                Err(e) => st.set_note(if pt { format!("Erro ao criar perfil: {e}") } else { format!("Failed to create profile: {e}") }, true),
            }
        }
        CreateRow::CancelOrQuit => {
            if draft.required {
                st.mode = Mode::ConfirmQuit;
            } else {
                st.mode = Mode::Main;
            }
            st.note = None;
            st.swallow_release = true;
        }
    }
}

fn open_prompt_for(
    st: &mut StartState,
    kind: PromptKind,
    profile_id: &str,
    profile_name: &str,
    initial: String,
    max: usize,
    masked: bool,
    verified_current: Option<String>,
) {
    st.typing = Some(TextPrompt {
        kind,
        profile_id: profile_id.to_owned(),
        profile_name: profile_name.to_owned(),
        verified_current,
        tb: TextBox::new(Target::StartMenu, initial, max, masked),
    });
    st.swallow_release = true;
    TYPING_OPEN.store(true, Release);
}

fn open_prompt(st: &mut StartState, kind: PromptKind, profile: &Profile, initial: String, max: usize, masked: bool, verified_current: Option<String>) {
    open_prompt_for(st, kind, &profile.id, &profile.name, initial, max, masked, verified_current);
}

fn complete_prompt(st: &mut StartState, prompt: TextPrompt, value: String, pt: bool) {
    if prompt.kind == PromptKind::CreateName {
        let cleaned = crate::player::profiles::clean_name(&value);
        match cleaned {
            Some(valid) => {
                if let Mode::CreateProfile(ref mut draft) = st.mode {
                    draft.name = valid.clone();
                    if draft.selected == 0 {
                        draft.selected = CREATE_ROWS.iter().position(|&r| r == CreateRow::Submit).unwrap_or(4);
                    }
                }
                st.set_note(
                    if pt { format!("Nome: '{valid}'. Escolha seu avatar ou conclua.") } else { format!("Name: '{valid}'. Pick your avatar or confirm.") },
                    false,
                );
            }
            None => {
                st.set_note(if pt { "O nome não pode ficar em branco." } else { "Name cannot be blank." }, true);
            }
        }
        return;
    }

    let Some((_, _, profile, _, _)) = editor_profile(&prompt.profile_id) else {
        st.mode = Mode::CreateProfile(CreateDraft::new(true));
        return;
    };
    match prompt.kind {
        PromptKind::CreateName => {}
        PromptKind::Rename => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                st.set_note(if pt { "Nome inválido. Nenhuma alteração aplicada." } else { "Invalid name. Unchanged." }, true);
                return;
            }
            match crate::player::rename_profile(&prompt.profile_id, trimmed) {
                Ok(true) => st.set_note(if pt { format!("Nome alterado para '{}'.", trimmed) } else { format!("Renamed to '{}'.", trimmed) }, false),
                Ok(false) => {}
                Err(e) => st.set_note(if pt { format!("Erro ao renomear: {e}") } else { format!("Rename error: {e}") }, true),
            }
        }
        PromptKind::VerifyForNewPassword => {
            if crate::player::verify_profile_password(&prompt.profile_id, &value) {
                open_prompt(st, PromptKind::NewPassword, &profile, String::new(), MAX_PASSWORD_CHARS, true, Some(value));
                st.set_note(
                    if pt { "Senha verificada. Digite a nova senha ou deixe vazio para remover." } else { "Verified. Enter new password or leave blank to remove." },
                    false,
                );
            } else {
                st.set_note(if pt { "Senha atual incorreta." } else { "Incorrect current password." }, true);
            }
        }
        PromptKind::NewPassword => {
            let trimmed = value.trim();
            if prompt.verified_current.is_none() && trimmed.is_empty() {
                st.set_note(if pt { "Nenhuma senha definida." } else { "No password set." }, false);
                return;
            }
            match crate::player::set_profile_password(&prompt.profile_id, prompt.verified_current.as_deref(), trimmed) {
                Ok(()) => {
                    if trimmed.is_empty() {
                        st.set_note(if pt { "Senha removida do perfil." } else { "Password removed from profile." }, false);
                    } else {
                        st.set_note(if pt { "Senha do perfil salva com segurança." } else { "Profile password saved." }, false);
                    }
                }
                Err(e) => st.set_note(error_message(&e, pt), true),
            }
        }
        PromptKind::VerifyForUnprotect => {
            match crate::player::set_profile_protected(&prompt.profile_id, false, Some(&value)) {
                Ok(()) => st.set_note(if pt { "Proteção desativada." } else { "Protection disabled." }, false),
                Err(ProfileError::WrongPassword) => {
                    st.set_note(if pt { "Senha incorreta. Proteção mantida." } else { "Wrong password. Profile remains protected." }, true);
                }
                Err(e) => st.set_note(error_message(&e, pt), true),
            }
        }
        PromptKind::VerifyForDelete => {
            if crate::player::verify_profile_password(&prompt.profile_id, &value) {
                st.delete_confirm = Some(DeleteConfirm {
                    id: prompt.profile_id,
                    name: prompt.profile_name,
                    password: Some(value),
                });
                st.note = None;
            } else {
                st.set_note(if pt { "Senha incorreta. Exclusão cancelada." } else { "Incorrect password. Deletion cancelled." }, true);
            }
        }
    }
}

fn handle_editor_step(st: &mut StartState, profile_id: &str, row: EditorRow, delta: isize, pt: bool) {
    let Some((_, _, profile, meta, avatar_key)) = editor_profile(profile_id) else {
        st.mode = Mode::CreateProfile(CreateDraft::new(true));
        return;
    };
    match row {
        EditorRow::AvatarPreset => {
            let cur_pos = PRESET_AVATARS.iter().position(|&(k, _)| k == avatar_key).unwrap_or(0);
            let next = ((cur_pos as isize + delta).rem_euclid(PRESET_AVATARS.len() as isize)) as usize;
            let (new_key, label) = PRESET_AVATARS[next];
            match crate::player::set_profile_avatar(&profile.id, new_key) {
                Ok(()) => st.set_note(if pt { format!("Foto definida: {label}") } else { format!("Avatar set: {label}") }, false),
                Err(e) => st.set_note(format!("Avatar error: {e}"), true),
            }
        }
        EditorRow::Protect => toggle_protection(st, &profile, &meta, pt),
        _ => {}
    }
}

fn handle_editor_activate(st: &mut StartState, profile_id: &str, row: EditorRow, pt: bool) {
    let Some((all, idx, profile, meta, _)) = editor_profile(profile_id) else {
        st.mode = Mode::CreateProfile(CreateDraft::new(true));
        return;
    };
    match row {
        EditorRow::SwitchProfile => {
            if all.len() > 1 {
                let next = (idx + 1) % all.len();
                st.mode = Mode::ProfileEditor { profile_id: all[next].id.clone(), selected: 0 };
                st.note = None;
            }
        }
        EditorRow::Rename => {
            open_prompt(st, PromptKind::Rename, &profile, profile.name.clone(), NAME_CHARS, false, None);
        }
        EditorRow::AvatarPreset => handle_editor_step(st, &profile.id, EditorRow::AvatarPreset, 1, pt),
        EditorRow::AvatarCustom => {
            if AVATAR_PICKING.swap(true, AcqRel) {
                return;
            }
            let pid = profile.id.clone();
            st.set_note(
                if pt { "Selecione uma imagem no seletor do Windows..." } else { "Select an image in the Windows file picker..." },
                false,
            );
            std::thread::Builder::new()
                .name("ac-avatar-pick".into())
                .spawn(move || {
                    let res = crate::player::choose_custom_profile_avatar(&pid);
                    AVATAR_PICKING.store(false, Release);
                    *AVATAR_PICK_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some((pid, res));
                })
                .ok();
        }
        EditorRow::Password => {
            if meta.has_password() {
                open_prompt(st, PromptKind::VerifyForNewPassword, &profile, String::new(), MAX_PASSWORD_CHARS, true, None);
            } else {
                open_prompt(st, PromptKind::NewPassword, &profile, String::new(), MAX_PASSWORD_CHARS, true, None);
            }
        }
        EditorRow::Protect => toggle_protection(st, &profile, &meta, pt),
        EditorRow::Delete => {
            if meta.protected {
                st.set_note(error_message(&ProfileError::Protected, pt), true);
            } else if meta.has_password() {
                open_prompt(st, PromptKind::VerifyForDelete, &profile, String::new(), MAX_PASSWORD_CHARS, true, None);
            } else {
                st.delete_confirm = Some(DeleteConfirm { id: profile.id, name: profile.name, password: None });
                st.swallow_release = true;
            }
        }
        EditorRow::Back => {
            st.mode = Mode::Main;
            st.note = None;
            st.swallow_release = true;
        }
    }
}

fn toggle_protection(st: &mut StartState, profile: &Profile, meta: &ProfileMeta, pt: bool) {
    if !meta.protected {
        match crate::player::set_profile_protected(&profile.id, true, None) {
            Ok(()) => st.set_note(if pt { "Perfil protegido contra exclusão." } else { "Profile protected against deletion." }, false),
            Err(e) => st.set_note(error_message(&e, pt), true),
        }
    } else if meta.has_password() {
        open_prompt(st, PromptKind::VerifyForUnprotect, profile, String::new(), MAX_PASSWORD_CHARS, true, None);
    } else {
        match crate::player::set_profile_protected(&profile.id, false, None) {
            Ok(()) => st.set_note(if pt { "Proteção removida." } else { "Protection removed." }, false),
            Err(e) => st.set_note(error_message(&e, pt), true),
        }
    }
}

fn switch_to_profile(target: &Profile) {
    let pt = !i18n::language().starts_with("en");
    match crate::player::switch_profile_live(&target.id) {
        Ok(true) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            let (all, _) = loaded_profiles();
            if let Some(idx) = all.iter().position(|p| p.id == target.id) {
                st.profile_idx = idx;
                st.profile_init = true;
            }
            st.set_note(
                if pt { format!("Perfil ativo: {}", target.name) } else { format!("Active profile: {}", target.name) },
                false,
            );
        }
        Ok(false) => {}
        Err(e) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            st.set_note(e, true);
        }
    }
}

fn step_and_activate_profile(delta: isize) {
    let (all, active_id) = loaded_profiles();
    let total = all.len();
    if total <= 1 {
        return;
    }
    let cur = active_id
        .as_deref()
        .and_then(|id| all.iter().position(|p| p.id == id))
        .unwrap_or_else(|| STATE.lock().unwrap_or_else(|e| e.into_inner()).profile_idx.min(total - 1));
    let next = ((cur as isize + delta).rem_euclid(total as isize)) as usize;
    switch_to_profile(&all[next]);
}

fn execute(kind: RowKind) {
    match kind {
        RowKind::Profile { .. } => step_and_activate_profile(1),
        RowKind::Play { .. } => {
            if !CLOSING.load(Acquire) {
                let pt = !i18n::language().starts_with("en");
                CLOSING_UNTIL_MS.store(clock_ms().saturating_add(PLAY_CURTAIN_MS), Release);
                CLOSING.store(true, Release);
                {
                    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
                    st.set_note(if pt { "Carregando..." } else { "Loading..." }, false);
                }
                darner_input::trigger_start_confirm();
                tracing::info!("start_menu: Launching game -> keeping opaque screen for {}ms", PLAY_CURTAIN_MS);
            }
        }
        RowKind::Options => {
            OPEN.store(false, Release);
            super::open_menu();
            tracing::info!("start_menu: Opções selected -> opening Fullscreen Menu AndCity");
        }
        RowKind::Quit => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            st.mode = Mode::ConfirmQuit;
            st.swallow_release = true;
            st.note = None;
        }
    }
}

/// Paints the native Initial Screen, Profile Creator, Quit Confirmation, or Profile Editor.
pub(crate) fn paint(picture: [u32; 2]) -> Option<Pane> {
    let [w, h] = picture;
    if w == 0 || h == 0 {
        return None;
    }
    let mut c = Canvas::new(w, h)?;
    vice_theme::draw_dusk_backdrop(&mut c);

    let pt = !i18n::language().starts_with("en");
    let playstation = f1::base::modules::gameinput::playstation_pad_present();
    let k = (h as f32 / 1080.0).clamp(0.45, 2.5);
    let wf = w as f32;
    let hf = h as f32;

    let (mode, selected, pad_mode, note, typing, delete_confirm) = {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let _ = ensure_onboarding_when_empty(&mut st, pt);
        if matches!(st.mode, Mode::Main) {
            let _ = build_rows(&mut st);
        }
        (
            st.mode.clone(),
            st.selected,
            st.pad_mode,
            st.note.clone(),
            st.typing.clone(),
            st.delete_confirm.clone(),
        )
    };

    match mode {
        Mode::ConfirmQuit => {
            let rects = paint_confirm_screen(
                &mut c,
                wf,
                hf,
                k,
                pad_mode,
                playstation,
                if pt { "SAIR DO JOGO?" } else { "QUIT GAME?" },
                if pt { "Todo progresso não salvo será perdido." } else { "Any unsaved progress will be lost." },
                if pt { "SIM" } else { "YES" },
                if pt { "NÃO" } else { "NO" },
                None,
            );
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            st.footer_hits = rects;
            st.row_hits.clear();
            st.editor_hits.clear();
            st.create_hits.clear();
            st.create_avatar_hits.clear();
            st.profile_card_hit = None;
            st.key_hits.clear();
            st.painted_size = picture;
        }
        Mode::CreateProfile(ref draft) => {
            paint_create_profile(&mut c, wf, hf, k, draft, pad_mode, playstation, pt, note.as_ref(), picture);
        }
        Mode::ProfileEditor { ref profile_id, selected: esel } => {
            if let Some(ref dc) = delete_confirm {
                let title = if pt { "EXCLUIR PERFIL?" } else { "DELETE PROFILE?" };
                let body = if pt {
                    format!("Excluir '{}'? Todo progresso salvo neste perfil será apagado permanentemente.", dc.name)
                } else {
                    format!("Delete '{}'? All saved progress in this profile will be permanently lost.", dc.name)
                };
                let avatar = crate::player::avatar_pixels_256(&dc.id);
                let rects = paint_confirm_screen(
                    &mut c,
                    wf,
                    hf,
                    k,
                    pad_mode,
                    playstation,
                    title,
                    &body,
                    if pt { "SIM" } else { "YES" },
                    if pt { "NÃO" } else { "NO" },
                    avatar.as_deref(),
                );
                let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
                st.footer_hits = rects;
                st.editor_hits.clear();
                st.create_hits.clear();
                st.create_avatar_hits.clear();
                st.key_hits.clear();
                st.painted_size = picture;
            } else {
                paint_profile_editor(&mut c, wf, hf, k, profile_id, esel, pad_mode, playstation, pt, note.as_ref(), picture);
            }
        }
        Mode::Main => {
            paint_main_screen(&mut c, wf, hf, k, selected, pad_mode, playstation, pt, note.as_ref(), picture);
        }
    }

    if let Some(ref prompt) = typing {
        c.shade((0.0, 0.0, wf, hf), (14, 6, 18), (14, 6, 18), 0.68, 0.68);
        let keys: Vec<String> = (0..f1_textbox::KEYS).map(|idx| prompt.tb.label_for(idx, pt)).collect();
        let hint = prompt_hint(prompt, pad_mode, pt);
        let title = prompt_title(prompt, pt);
        let kh = dmenu::draw_text_box_card(
            &mut c,
            title,
            &prompt.tb.shown(),
            &keys,
            prompt.tb.at,
            &hint,
            wf / k,
            hf / k,
            k,
        );
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.key_hits = kh;
    } else {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.key_hits.clear();
    }

    Some(Pane { at: [0, 0], size: [w, h], texels: vice_theme::canvas_to_texels(&mut c) })
}

fn prompt_title(prompt: &TextPrompt, pt: bool) -> &'static str {
    match (prompt.kind, pt) {
        (PromptKind::CreateName, true) | (PromptKind::Rename, true) => "NOME DO PERFIL",
        (PromptKind::CreateName, false) | (PromptKind::Rename, false) => "PROFILE NAME",
        (PromptKind::VerifyForNewPassword, true) => "DIGITE A SENHA ATUAL",
        (PromptKind::VerifyForNewPassword, false) => "ENTER CURRENT PASSWORD",
        (PromptKind::NewPassword, true) => if prompt.verified_current.is_some() { "NOVA SENHA (VAZIO REMOVE)" } else { "DEFINIR SENHA DO PERFIL" },
        (PromptKind::NewPassword, false) => if prompt.verified_current.is_some() { "NEW PASSWORD (BLANK REMOVES)" } else { "SET PROFILE PASSWORD" },
        (PromptKind::VerifyForUnprotect, true) => "SENHA PARA DESPROTEGER",
        (PromptKind::VerifyForUnprotect, false) => "PASSWORD TO UNPROTECT",
        (PromptKind::VerifyForDelete, true) => "SENHA PARA EXCLUIR PERFIL",
        (PromptKind::VerifyForDelete, false) => "PASSWORD TO DELETE PROFILE",
    }
}

fn prompt_hint(prompt: &TextPrompt, pad_mode: bool, pt: bool) -> String {
    if prompt.kind == PromptKind::NewPassword && prompt.verified_current.is_some() {
        return if pt {
            "Digite uma nova senha ou confirme em branco para remover a senha."
        } else {
            "Type a new password or confirm blank to remove the password."
        }
        .to_owned();
    }
    if pad_mode {
        if pt { "D-Pad move • A digita • X apaga • Menu/RB confirma • B cancela" } else { "D-Pad move • A type • X erase • Menu/RB done • B cancel" }.to_owned()
    } else {
        (if pt { "Digite no teclado • Enter confirma • Esc cancela" } else { "Type on keyboard • Enter confirms • Esc cancels" }).to_owned()
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_confirm_screen(
    c: &mut Canvas,
    wf: f32,
    hf: f32,
    k: f32,
    pad_mode: bool,
    playstation: bool,
    title: &str,
    body: &str,
    yes_label: &str,
    no_label: &str,
    portrait_256: Option<&[u8]>,
) -> Vec<[u32; 4]> {
    let x0 = (wf * 0.25).round();
    let mut ty = (hf * 0.44).round();
    if let Some(bgra) = portrait_256 {
        let side = (86.0 * k).round();
        vice_theme::draw_rounded_portrait(c, x0, ty - side - 18.0 * k, side, 12.0 * k, 256, 256, bgra, Some(palette::ACCENT_PINK), 2.0 * k);
    }
    let title_face = Face::ui((44.0 * k).round().max(20.0) as u32, true);
    let body_face = Face::ui((19.0 * k).round().max(12.0) as u32, false);
    c.text_mid(x0 as i32, ty as i32, title, title_face, palette::TEXT_WHITE, false);
    ty += 34.0 * k;
    vice_theme::draw_row_divider(c, x0, ty, (x0 + wf * 0.36).min(wf * 0.88), (1.4 * k).max(1.0), 0.34);
    ty += 22.0 * k;
    for line in wrap_lines(c, body, body_face, (wf * 0.48) as i32) {
        let lh = c.text_size(&line, body_face).1.max((22.0 * k) as i32);
        c.text_mid(x0 as i32, ty as i32 + lh / 2, &line, body_face, palette::TEXT_MUTED, false);
        ty += lh as f32 + 4.0 * k;
    }

    let right_edge = wf - (wf * 0.048).round();
    let foot_y = hf * 0.935;
    let k_yes = if pad_mode { if playstation { "✕" } else { "A" } } else { if yes_label == "SIM" { "ESPAÇO" } else { "SPACE" } };
    let k_no = if pad_mode { if playstation { "○" } else { "B" } } else { "ESC" };
    vice_theme::draw_footer_prompts(c, right_edge, foot_y, k, &[(no_label, k_no), (yes_label, k_yes)])
}

#[allow(clippy::too_many_arguments)]
fn paint_create_profile(
    c: &mut Canvas,
    wf: f32,
    hf: f32,
    k: f32,
    draft: &CreateDraft,
    pad_mode: bool,
    playstation: bool,
    pt: bool,
    note: Option<&StatusNote>,
    picture: [u32; 2],
) {
    let left = (wf * 0.048).round();
    let list_w = (wf * 0.43).clamp(390.0 * k, 780.0 * k);
    let right_col_x = left + list_w + wf * 0.068;
    let right_edge = wf - left;

    // Top-left official full-color GTA VI logo + header caption.
    if let Some((lw, lh, bgra)) = vice_theme::logo_color() {
        let target_h = (112.0 * k).clamp(58.0, hf * 0.145);
        let target_w = target_h * (*lw as f32 / (*lh).max(1) as f32);
        vice_theme::draw_bitmap(c, left, (hf * 0.048).round(), target_w, target_h, *lw, *lh, bgra, 1.0);
    }
    if let Some((vw, vh, vbgra)) = vice_theme::logo_vi_white() {
        let th = (56.0 * k).round();
        let tw = th * (*vw as f32 / (*vh).max(1) as f32);
        vice_theme::draw_bitmap(c, right_edge - tw, (hf * 0.055).round(), tw, th, *vw, *vh, vbgra, 0.70);
    }

    let head_face = Face::ui((30.0 * k).round().max(16.0) as u32, true);
    let sub_head_face = Face::ui((16.5 * k).round().max(11.0) as u32, false);
    let title = if draft.required {
        if pt { "CRIAR SEU PERFIL" } else { "CREATE YOUR PROFILE" }
    } else if pt {
        "NOVO PERFIL"
    } else {
        "NEW PROFILE"
    };
    let subtitle = if draft.required {
        if pt { "Nenhum perfil encontrado — escolha um nome e um avatar para iniciar em Leonida." } else { "No profile found — pick your name and avatar to begin in Leonida." }
    } else if pt {
        "Personalize o nome e a imagem de avatar do novo perfil."
    } else {
        "Customize the new profile's name and avatar."
    };
    c.text_mid(left as i32, (hf * 0.215) as i32, title, head_face, palette::TEXT_WHITE, false);
    c.text_mid(left as i32, (hf * 0.252) as i32, subtitle, sub_head_face, palette::TEXT_MUTED, false);

    let row_h = (56.0 * k).round();
    let row_gap = 6.0 * k;
    let mut y = (hf * 0.305).round();
    let row_face_sel = Face::ui((20.5 * k).round().max(12.0) as u32, true);
    let row_face_idle = Face::ui((19.5 * k).round().max(11.0) as u32, false);
    let val_face = Face::ui((18.0 * k).round().max(11.0) as u32, false);
    let val_face_bold = Face::ui((18.0 * k).round().max(11.0) as u32, true);
    let mut hits = Vec::with_capacity(CREATE_ROWS.len());

    for (r_idx, &row) in CREATE_ROWS.iter().enumerate() {
        let y0 = y;
        let y1 = y0 + row_h;
        let mid_y = ((y0 + y1) * 0.5).round() as i32;
        let is_sel = r_idx == draft.selected.min(CREATE_ROWS.len() - 1);

        if is_sel {
            vice_theme::draw_selection_bar(c, left, y0, left + list_w, y1);
        } else if row == CreateRow::Submit {
            c.shade((left, y0, left + list_w, y1), palette::ACCENT_PINK, (120, 44, 96), 0.32, 0.14);
        }
        vice_theme::draw_row_divider(c, left, y1 + row_gap * 0.5, left + list_w, (1.3 * k).max(1.0), if is_sel { 0.0 } else { 0.18 });

        let label_ink = if is_sel { palette::TEXT_BLACK } else { palette::TEXT_WHITE };
        let sub_ink = if is_sel { (78, 52, 74) } else { palette::TEXT_MUTED };
        let lface = if is_sel { row_face_sel } else { row_face_idle };
        let vface = if is_sel { val_face_bold } else { val_face };
        let right_pad = left + list_w - 16.0 * k;
        let mut back_span = None;

        match row {
            CreateRow::Name => {
                c.text_mid((left + 18.0 * k) as i32, mid_y, if pt { "Nome do perfil" } else { "Profile name" }, lface, label_ink, false);
                let val = if draft.name.trim().is_empty() {
                    if pt { "Clique para digitar..." } else { "Click to enter name..." }
                } else {
                    draft.name.as_str()
                };
                let vcol = if draft.name.trim().is_empty() && !is_sel { palette::STATUS_AMBER } else { label_ink };
                c.text_mid(right_pad as i32, mid_y, val, vface, vcol, true);
            }
            CreateRow::AvatarPreset => {
                c.text_mid((left + 18.0 * k) as i32, mid_y, if pt { "Avatar (personagem)" } else { "Character avatar" }, lface, label_ink, false);
                let arrow_l = right_pad - 22.0 * k;
                let aw = c.text_mid(right_pad as i32, mid_y, ">", vface, label_ink, true) as f32;
                c.text_mid(arrow_l as i32, mid_y, "<", vface, label_ink, true);
                back_span = Some(((arrow_l - aw - 12.0 * k).max(0.0) as u32, (arrow_l + 4.0 * k) as u32));
                let av_label = avatar_display_name(&draft.avatar_key, pt);
                c.text_mid((arrow_l - aw - 14.0 * k) as i32, mid_y, av_label, vface, label_ink, true);
            }
            CreateRow::AvatarCustom => {
                c.text_mid((left + 18.0 * k) as i32, mid_y, if pt { "Escolher foto do PC" } else { "Custom photo from PC" }, lface, label_ink, false);
                let val = if draft.custom_256.is_some() {
                    if pt { "Foto selecionada ✓" } else { "Custom selected ✓" }
                } else if pt {
                    "Procurar imagem..."
                } else {
                    "Browse image..."
                };
                c.text_mid(right_pad as i32, mid_y, val, vface, sub_ink, true);
            }
            CreateRow::ImportSave => {
                c.text_mid((left + 18.0 * k) as i32, mid_y, if pt { "Importar save" } else { "Import save" }, lface, label_ink, false);
                let arrow_l = right_pad - 22.0 * k;
                let aw = c.text_mid(right_pad as i32, mid_y, ">", vface, label_ink, true) as f32;
                c.text_mid(arrow_l as i32, mid_y, "<", vface, label_ink, true);
                back_span = Some(((arrow_l - aw - 12.0 * k).max(0.0) as u32, (arrow_l + 4.0 * k).max(0.0) as u32));
                let imp_val = draft.import_display_value(pt);
                let vcol = if draft.selected_save_source().is_some() && !is_sel { (120, 232, 178) } else { label_ink };
                c.text_mid((arrow_l - aw - 14.0 * k) as i32, mid_y, &imp_val, vface, vcol, true);
            }
            CreateRow::Submit => {
                let txt = if pt { "Concluir e criar perfil" } else { "Create profile" };
                c.text_mid((left + 18.0 * k) as i32, mid_y, txt, Face::ui((20.5 * k).round().max(12.0) as u32, true), label_ink, false);
                c.text_mid(right_pad as i32, mid_y, "✓", vface, label_ink, true);
            }
            CreateRow::CancelOrQuit => {
                let txt = if draft.required {
                    if pt { "Sair do jogo" } else { "Quit game" }
                } else if pt {
                    "Cancelar"
                } else {
                    "Cancel"
                };
                c.text_mid((left + 18.0 * k) as i32, mid_y, txt, lface, label_ink, false);
            }
        }

        hits.push(RowHit {
            kind: row,
            rect: [left.max(0.0) as u32, y0.max(0.0) as u32, (left + list_w).min(wf) as u32, y1.min(hf) as u32],
            back_span,
        });
        y = y1 + row_gap;
    }

    // Right column: Large preview + interactive 4x2 clickable GTA VI portrait grid!
    let mut avatar_hits = Vec::with_capacity(PRESET_AVATARS.len());
    if right_col_x + 220.0 * k < right_edge {
        let mut ry = (hf * 0.215).round();
        let pside = (128.0 * k).round();
        let preview = if draft.avatar_key == "custom" {
            draft.custom_256.clone()
        } else {
            crate::player::preset_avatar_pixels_256(&draft.avatar_key)
        };
        if let Some(bgra) = preview {
            vice_theme::draw_rounded_portrait(c, right_col_x, ry, pside, 16.0 * k, 256, 256, &bgra, Some(palette::ACCENT_PINK), 2.5 * k);
        }
        let info_x = (right_col_x + pside + 20.0 * k) as i32;
        let preview_name = if draft.name.trim().is_empty() {
            if pt { "Novo Jogador" } else { "New Player" }
        } else {
            draft.name.trim()
        };
        c.text_mid(info_x, (ry + 36.0 * k) as i32, preview_name, Face::ui((24.0 * k).round().max(13.0) as u32, true), palette::TEXT_WHITE, false);
        let av_sub = format!("Avatar: {}", avatar_display_name(&draft.avatar_key, pt));
        c.text_mid(info_x, (ry + 72.0 * k) as i32, &av_sub, Face::ui((17.0 * k).round().max(11.0) as u32, false), palette::TEXT_MUTED, false);
        if let Some(src) = draft.selected_save_source() {
            let save_sub = if pt {
                format!("Save: {} ({} arq.)", src.source_label, src.file_count)
            } else {
                format!("Save: {} ({} files)", src.source_label, src.file_count)
            };
            c.text_mid(info_x, (ry + 98.0 * k) as i32, &save_sub, Face::ui((15.5 * k).round().max(10.0) as u32, false), (120, 232, 178), false);
        }

        ry += pside + 26.0 * k;
        let pick_title = if pt { "PERSONAGENS OFICIAIS (CLIQUE OU USE < >)" } else { "OFFICIAL CHARACTERS (CLICK OR USE < >)" };
        c.text_mid(right_col_x as i32, ry as i32, pick_title, Face::ui((14.5 * k).round().max(10.0) as u32, true), palette::TEXT_MUTED, false);
        ry += 20.0 * k;
        vice_theme::draw_row_divider(c, right_col_x, ry, right_edge, (1.2 * k).max(1.0), 0.20);
        ry += 16.0 * k;

        let cols = 4usize;
        let gap_x = 14.0 * k;
        let gap_y = 32.0 * k;
        let avail_w = (right_edge - right_col_x).max(200.0 * k);
        let tile = ((avail_w - gap_x * (cols as f32 - 1.0)) / cols as f32).clamp(62.0 * k, 118.0 * k);
        let cap_face = Face::ui((12.5 * k).round().max(9.0) as u32, false);

        for (i, &(key, label)) in PRESET_AVATARS.iter().enumerate() {
            let col = i % cols;
            let row = i / cols;
            let tx = right_col_x + col as f32 * (tile + gap_x);
            let ty = ry + row as f32 * (tile + gap_y);
            let active = draft.avatar_key == key;
            if let Some(bgra) = crate::player::preset_avatar_pixels_256(key) {
                let rim = if active { Some(palette::ACCENT_PINK) } else { Some((92, 46, 86)) };
                let rim_w = if active { 2.8 * k } else { 1.2 * k };
                vice_theme::draw_rounded_portrait(c, tx, ty, tile, 10.0 * k, 256, 256, &bgra, rim, rim_w);
            }
            let short = label.split_whitespace().next().unwrap_or(label);
            let sw = c.text_size(short, cap_face).0 as f32;
            c.text_mid(
                (tx + (tile - sw) * 0.5).round() as i32,
                (ty + tile + 14.0 * k).round() as i32,
                short,
                cap_face,
                if active { palette::TEXT_WHITE } else { palette::TEXT_MUTED },
                false,
            );
            avatar_hits.push((i, [tx.max(0.0) as u32, ty.max(0.0) as u32, (tx + tile).min(wf) as u32, (ty + tile + 24.0 * k).min(hf) as u32]));
        }
    }

    let foot_y = hf * 0.935;
    if let Some(st_note) = note {
        let nf = Face::ui((16.0 * k).round().max(11.0) as u32, false);
        let col = if st_note.error { (255, 130, 140) } else { palette::STATUS_AMBER };
        c.text_mid(left as i32, foot_y as i32, &st_note.text, nf, col, false);
    }

    let (l_cancel, k_cancel) = (
        if draft.required { if pt { "SAIR" } else { "QUIT" } } else if pt { "CANCELAR" } else { "CANCEL" },
        if pad_mode { if playstation { "○" } else { "B" } } else { "ESC" },
    );
    let (l_ok, k_ok) = (
        if pt { "CRIAR PERFIL" } else { "CREATE PROFILE" },
        if pad_mode { if playstation { "✕" } else { "A" } } else { "ENTER" },
    );
    let rects = vice_theme::draw_footer_prompts(c, right_edge, foot_y, k, &[(l_cancel, k_cancel), (l_ok, k_ok)]);

    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.create_hits = hits;
    st.create_avatar_hits = avatar_hits;
    st.row_hits.clear();
    st.editor_hits.clear();
    st.profile_card_hit = None;
    st.footer_hits = rects;
    st.painted_size = picture;
}

#[allow(clippy::too_many_arguments)]
fn paint_main_screen(
    c: &mut Canvas,
    wf: f32,
    hf: f32,
    k: f32,
    selected: usize,
    pad_mode: bool,
    playstation: bool,
    pt: bool,
    note: Option<&StatusNote>,
    picture: [u32; 2],
) {
    let (rows, chosen, all_empty) = {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let rows = build_rows(&mut st);
        let (all, _) = loaded_profiles();
        if all.is_empty() {
            return;
        }
        let chosen = all[st.profile_idx.min(all.len() - 1)].clone();
        (rows, chosen, all.is_empty())
    };
    let left = (wf * 0.048).round();
    let list_w = (wf * 0.43).clamp(390.0 * k, 780.0 * k);
    let right_col_x = left + list_w + wf * 0.072;
    let right_edge = wf - left;

    if let Some((lw, lh, bgra)) = vice_theme::logo_color() {
        let target_h = (132.0 * k).clamp(64.0, hf * 0.165);
        let target_w = target_h * (*lw as f32 / (*lh).max(1) as f32);
        vice_theme::draw_bitmap(c, left, (hf * 0.055).round(), target_w, target_h, *lw, *lh, bgra, 1.0);
    }

    let card_h = (64.0 * k).round();
    let card_y0 = (hf * 0.068).round();
    let av_side = (50.0 * k).round();
    let name_face = Face::ui((18.0 * k).round().max(11.0) as u32, true);
    let tag_face = Face::ui((13.5 * k).round().max(10.0) as u32, false);
    let active_meta = crate::player::profile_meta(&chosen.id);
    let sub_tag = active_status_line(&active_meta, pad_mode, playstation, pt);
    let nw = c.text_size(&chosen.name, name_face).0 as f32;
    let tw = c.text_size(&sub_tag, tag_face).0 as f32;
    let card_w = (nw.max(tw) + av_side + 40.0 * k).clamp(210.0 * k, wf * 0.34);
    let card_x0 = (right_edge - card_w).round();
    c.round_rect(
        (card_x0, card_y0, right_edge, card_y0 + card_h),
        10.0 * k,
        (36, 16, 42),
        (58, 24, 62),
        0.72,
        Some((1.2 * k).max(1.0)),
    );
    let av_x = card_x0 + 8.0 * k;
    let av_y = card_y0 + (card_h - av_side) * 0.5;
    if let Some(bgra) = crate::player::avatar_pixels_256(&chosen.id) {
        let rim = if active_meta.protected { palette::STATUS_AMBER } else { palette::ACCENT_PINK };
        vice_theme::draw_rounded_portrait(c, av_x, av_y, av_side, 8.0 * k, 256, 256, &bgra, Some(rim), 1.6 * k);
    }
    let tx = (av_x + av_side + 12.0 * k) as i32;
    c.text_mid(tx, (card_y0 + card_h * 0.36) as i32, &chosen.name, name_face, palette::TEXT_WHITE, false);
    c.text_mid(tx, (card_y0 + card_h * 0.70) as i32, &sub_tag, tag_face, palette::TEXT_MUTED, false);
    let profile_card_hit = Some([
        card_x0.max(0.0) as u32,
        card_y0.max(0.0) as u32,
        right_edge.min(wf) as u32,
        (card_y0 + card_h).min(hf) as u32,
    ]);

    let row_h = (58.0 * k).round();
    let row_gap = 6.0 * k;
    let mut y = (hf * 0.275).round();
    let row_face_sel = Face::ui((22.0 * k).round().max(13.0) as u32, true);
    let row_face_idle = Face::ui((21.0 * k).round().max(12.0) as u32, false);
    let val_face = Face::ui((18.5 * k).round().max(11.0) as u32, false);
    let val_face_bold = Face::ui((18.5 * k).round().max(11.0) as u32, true);
    let cnt_face = Face::ui((15.5 * k).round().max(10.0) as u32, false);
    let mut row_hits = Vec::with_capacity(rows.len());

    for (idx, kind) in rows.iter().enumerate() {
        let y0 = y;
        let y1 = y0 + row_h;
        let mid_y = ((y0 + y1) * 0.5).round() as i32;
        let is_sel = idx == selected;

        if is_sel {
            vice_theme::draw_selection_bar(c, left, y0, left + list_w, y1);
        }
        vice_theme::draw_row_divider(c, left, y1 + row_gap * 0.5, left + list_w, (1.4 * k).max(1.0), if is_sel { 0.0 } else { 0.18 });

        let label_ink = if is_sel { palette::TEXT_BLACK } else { palette::TEXT_WHITE };
        let sub_ink = if is_sel { (78, 52, 74) } else { palette::TEXT_MUTED };
        let lface = if is_sel { row_face_sel } else { row_face_idle };
        let vface = if is_sel { val_face_bold } else { val_face };
        let mut back_span = None;

        match kind {
            RowKind::Play { has_save } => {
                let label = if *has_save {
                    if pt { "Continuar".to_owned() } else { "Continue".to_owned() }
                } else if pt {
                    "Iniciar Game".to_owned()
                } else {
                    "Start Game".to_owned()
                };
                c.text_mid((left + 20.0 * k) as i32, mid_y, &label, lface, label_ink, false);
            }
            RowKind::Profile { idx: pidx, total, profile } => {
                let label = if pt { "Perfil" } else { "Profile" };
                c.text_mid((left + 20.0 * k) as i32, mid_y, label, lface, label_ink, false);
                let right_pad = left + list_w - 16.0 * k;
                let arrow_l = right_pad - 24.0 * k;
                let aw = c.text_mid(right_pad as i32, mid_y, ">", vface, label_ink, true) as f32;
                c.text_mid(arrow_l as i32, mid_y, "<", vface, label_ink, true);
                back_span = Some(((arrow_l - aw - 12.0 * k).max(0.0) as u32, (arrow_l + 4.0 * k) as u32));
                let cnt = format!("{}  /  {}", pidx + 1, total);
                let cw = c.text_mid((arrow_l - aw - 14.0 * k) as i32, mid_y, &cnt, cnt_face, sub_ink, true) as f32;
                let name_right = arrow_l - aw - 14.0 * k - cw - 14.0 * k;
                let nw = c.text_mid(name_right as i32, mid_y, &profile.name, vface, label_ink, true) as f32;
                if let Some(bgra) = crate::player::avatar_pixels_256(&profile.id) {
                    let pside = (34.0 * k).round();
                    let px = name_right - nw - pside - 10.0 * k;
                    if px > left + 120.0 * k {
                        vice_theme::draw_rounded_portrait(c, px, mid_y as f32 - pside * 0.5, pside, 6.0 * k, 256, 256, &bgra, None, 0.0);
                    }
                }
            }
            RowKind::Options => {
                c.text_mid((left + 20.0 * k) as i32, mid_y, if pt { "Opções" } else { "Options" }, lface, label_ink, false);
            }
            RowKind::Quit => {
                c.text_mid((left + 20.0 * k) as i32, mid_y, if pt { "Sair" } else { "Quit" }, lface, label_ink, false);
            }
        }

        row_hits.push(RowHit {
            kind: kind.clone(),
            rect: [left.max(0.0) as u32, y0.max(0.0) as u32, (left + list_w).min(wf) as u32, y1.min(hf) as u32],
            back_span,
        });
        y = y1 + row_gap;
    }

    let cnt_str = format!("{}  /  {}", selected + 1, rows.len());
    c.text_mid(left as i32, (hf * 0.84) as i32, &cnt_str, cnt_face, palette::TEXT_MUTED, false);

    if right_col_x + 140.0 * k < right_edge
        && let Some(cur) = rows.get(selected)
    {
        let (htitle, hbody) = help_for(cur, pt);
        let mut ry = (hf * 0.275).round();
        let h_face = Face::ui((22.5 * k).round().max(13.0) as u32, true);
        let b_face = Face::ui((18.0 * k).round().max(11.0) as u32, false);
        let room = (right_edge - right_col_x).max(120.0) as i32;
        c.text_mid(right_col_x as i32, (ry + 16.0 * k) as i32, &htitle, h_face, palette::TEXT_WHITE, false);
        ry += 40.0 * k;
        vice_theme::draw_row_divider(c, right_col_x, ry, right_edge, (1.4 * k).max(1.0), 0.22);
        ry += 22.0 * k;
        for line in wrap_lines(c, &hbody, b_face, room) {
            let lh = c.text_size(&line, b_face).1.max((20.0 * k) as i32);
            c.text_mid(right_col_x as i32, ry as i32 + lh / 2, &line, b_face, palette::TEXT_WHITE, false);
            ry += lh as f32 + 5.0 * k;
        }
    }

    let foot_y = hf * 0.935;
    if let Some(st_note) = note {
        let nf = Face::ui((16.0 * k).round().max(11.0) as u32, false);
        let col = if st_note.error { (255, 130, 140) } else { palette::STATUS_AMBER };
        c.text_mid(left as i32, foot_y as i32, &st_note.text, nf, col, false);
    }

    let (l_new, k_new) = (
        if pt { "NOVO PERFIL" } else { "NEW PROFILE" },
        if pad_mode { if playstation { "□" } else { "X" } } else { "N" },
    );
    let (l_edit, k_edit) = (
        if pt { "EDITAR PERFIL" } else { "EDIT PROFILE" },
        if pad_mode { if playstation { "△" } else { "Y" } } else { "E" },
    );
    let (l_sel, k_sel) = (
        if pt { "SELECIONAR" } else { "SELECT" },
        if pad_mode { if playstation { "✕" } else { "A" } } else { "ENTER" },
    );
    let rects = if !all_empty {
        vice_theme::draw_footer_prompts(c, right_edge, foot_y, k, &[(l_sel, k_sel), (l_edit, k_edit), (l_new, k_new)])
    } else {
        vice_theme::draw_footer_prompts(c, right_edge, foot_y, k, &[(l_sel, k_sel)])
    };

    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.row_hits = row_hits;
    st.editor_hits.clear();
    st.create_hits.clear();
    st.create_avatar_hits.clear();
    st.profile_card_hit = profile_card_hit;
    st.footer_hits = rects;
    st.painted_size = picture;
}

fn active_status_line(meta: &ProfileMeta, pad_mode: bool, playstation: bool, pt: bool) -> String {
    let mut parts = Vec::new();
    if meta.protected {
        parts.push(if pt { "Protegido" } else { "Protected" });
    }
    if meta.has_password() {
        parts.push(if pt { "Com senha" } else { "Password" });
    }
    let key = if pad_mode { if playstation { "△" } else { "Y" } } else { "E" };
    if parts.is_empty() {
        if pt { format!("Editar [{key}]") } else { format!("Edit [{key}]") }
    } else {
        format!("{} • {}", parts.join(" • "), key)
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_profile_editor(
    c: &mut Canvas,
    wf: f32,
    hf: f32,
    k: f32,
    profile_id: &str,
    selected: usize,
    pad_mode: bool,
    playstation: bool,
    pt: bool,
    note: Option<&StatusNote>,
    picture: [u32; 2],
) {
    let Some((all, idx, profile, meta, avatar_key)) = editor_profile(profile_id) else {
        return;
    };
    let left = (wf * 0.048).round();
    let list_w = (wf * 0.44).clamp(400.0 * k, 800.0 * k);
    let right_col_x = left + list_w + wf * 0.068;
    let right_edge = wf - left;

    let head_face = Face::ui((36.0 * k).round().max(18.0) as u32, true);
    let head_title = if pt { "EDITOR DE PERFIL" } else { "PROFILE EDITOR" };
    c.text_mid(left as i32, (hf * 0.088) as i32, head_title, head_face, palette::TEXT_WHITE, false);
    if let Some((vw, vh, vbgra)) = vice_theme::logo_vi_white() {
        let th = (60.0 * k).round();
        let tw = th * (*vw as f32 / (*vh).max(1) as f32);
        vice_theme::draw_bitmap(c, right_edge - tw, (hf * 0.058).round(), tw, th, *vw, *vh, vbgra, 0.72);
    }

    let row_h = (52.0 * k).round();
    let row_gap = 5.0 * k;
    let mut y = (hf * 0.195).round();
    let row_face_sel = Face::ui((20.0 * k).round().max(12.0) as u32, true);
    let row_face_idle = Face::ui((19.0 * k).round().max(11.0) as u32, false);
    let val_face = Face::ui((17.5 * k).round().max(11.0) as u32, false);
    let val_face_bold = Face::ui((17.5 * k).round().max(11.0) as u32, true);
    let cnt_face = Face::ui((15.0 * k).round().max(10.0) as u32, false);
    let mut hits = Vec::with_capacity(EDITOR_ROWS.len());

    for (r_idx, &row) in EDITOR_ROWS.iter().enumerate() {
        let y0 = y;
        let y1 = y0 + row_h;
        let mid_y = ((y0 + y1) * 0.5).round() as i32;
        let is_sel = r_idx == selected.min(EDITOR_ROWS.len() - 1);

        if is_sel {
            vice_theme::draw_selection_bar(c, left, y0, left + list_w, y1);
        }
        vice_theme::draw_row_divider(c, left, y1 + row_gap * 0.5, left + list_w, (1.3 * k).max(1.0), if is_sel { 0.0 } else { 0.18 });

        let label_ink = if is_sel { palette::TEXT_BLACK } else { palette::TEXT_WHITE };
        let sub_ink = if is_sel { (78, 52, 74) } else { palette::TEXT_MUTED };
        let danger_ink = if row == EditorRow::Delete {
            if is_sel { (165, 24, 52) } else { (255, 132, 146) }
        } else {
            label_ink
        };
        let lface = if is_sel { row_face_sel } else { row_face_idle };
        let vface = if is_sel { val_face_bold } else { val_face };
        let right_pad = left + list_w - 16.0 * k;
        let mut back_span = None;

        let title = editor_row_label(row, pt);
        c.text_mid((left + 18.0 * k) as i32, mid_y, title, lface, danger_ink, false);

        match row {
            EditorRow::SwitchProfile => {
                let arrow_l = right_pad - 22.0 * k;
                let aw = c.text_mid(right_pad as i32, mid_y, ">", vface, label_ink, true) as f32;
                c.text_mid(arrow_l as i32, mid_y, "<", vface, label_ink, true);
                back_span = Some(((arrow_l - aw - 12.0 * k).max(0.0) as u32, (arrow_l + 4.0 * k) as u32));
                let cnt = format!("{}  /  {}", idx + 1, all.len());
                let cw = c.text_mid((arrow_l - aw - 14.0 * k) as i32, mid_y, &cnt, cnt_face, sub_ink, true) as f32;
                c.text_mid((arrow_l - aw - 14.0 * k - cw - 12.0 * k) as i32, mid_y, &profile.name, vface, label_ink, true);
            }
            EditorRow::Rename => {
                let vw = c.text_mid(right_pad as i32, mid_y, &profile.name, vface, label_ink, true) as f32;
                c.text_mid((right_pad - vw - 10.0 * k) as i32, mid_y, "›", vface, sub_ink, true);
            }
            EditorRow::AvatarPreset => {
                let arrow_l = right_pad - 22.0 * k;
                let aw = c.text_mid(right_pad as i32, mid_y, ">", vface, label_ink, true) as f32;
                c.text_mid(arrow_l as i32, mid_y, "<", vface, label_ink, true);
                back_span = Some(((arrow_l - aw - 12.0 * k).max(0.0) as u32, (arrow_l + 4.0 * k) as u32));
                let label = avatar_display_name(&avatar_key, pt);
                c.text_mid((arrow_l - aw - 14.0 * k) as i32, mid_y, label, vface, label_ink, true);
            }
            EditorRow::AvatarCustom => {
                let val = if pt { "Procurar arquivo..." } else { "Browse image..." };
                c.text_mid(right_pad as i32, mid_y, val, vface, sub_ink, true);
            }
            EditorRow::Password => {
                let val = if meta.has_password() {
                    if pt { "Definida (••••)" } else { "Set (••••)" }
                } else if pt {
                    "Nenhuma"
                } else {
                    "None"
                };
                c.text_mid(right_pad as i32, mid_y, val, vface, label_ink, true);
            }
            EditorRow::Protect => {
                let pill_w = 50.0 * k;
                let pill_h = 24.0 * k;
                let pill_x = right_pad - pill_w;
                vice_theme::draw_toggle_pill(c, pill_x, mid_y as f32, pill_w, pill_h, meta.protected);
                let txt = if meta.protected { if pt { "Sim" } else { "Yes" } } else if pt { "Não" } else { "No" };
                c.text_mid((pill_x - 10.0 * k) as i32, mid_y, txt, vface, label_ink, true);
            }
            EditorRow::Delete => {
                let val = if meta.protected {
                    if pt { "Bloqueado (Protegido)" } else { "Locked (Protected)" }
                } else if pt {
                    "Excluir"
                } else {
                    "Delete"
                };
                c.text_mid(right_pad as i32, mid_y, val, vface, danger_ink, true);
            }
            EditorRow::Back => {}
        }

        hits.push(RowHit {
            kind: row,
            rect: [left.max(0.0) as u32, y0.max(0.0) as u32, (left + list_w).min(wf) as u32, y1.min(hf) as u32],
            back_span,
        });
        y = y1 + row_gap;
    }

    let cnt_str = format!("{}  /  {}", selected.min(EDITOR_ROWS.len() - 1) + 1, EDITOR_ROWS.len());
    c.text_mid(left as i32, (hf * 0.855) as i32, &cnt_str, cnt_face, palette::TEXT_MUTED, false);

    if right_col_x + 180.0 * k < right_edge {
        let mut ry = (hf * 0.195).round();
        let pside = (156.0 * k).round();
        if let Some(bgra) = crate::player::avatar_pixels_256(&profile.id) {
            let rim = if meta.protected { palette::STATUS_AMBER } else { palette::ACCENT_PINK };
            vice_theme::draw_rounded_portrait(c, right_col_x, ry, pside, 16.0 * k, 256, 256, &bgra, Some(rim), 2.5 * k);
        }
        let info_x = (right_col_x + pside + 22.0 * k) as i32;
        let pname_face = Face::ui((24.0 * k).round().max(14.0) as u32, true);
        let pmeta_face = Face::ui((16.5 * k).round().max(11.0) as u32, false);
        c.text_mid(info_x, (ry + 24.0 * k) as i32, &profile.name, pname_face, palette::TEXT_WHITE, false);
        let av_line = format!("Avatar: {}", avatar_display_name(&avatar_key, pt));
        c.text_mid(info_x, (ry + 56.0 * k) as i32, &av_line, pmeta_face, palette::TEXT_MUTED, false);
        let prot_line = if meta.protected {
            if pt { "Proteção: ATIVA (não excluível)" } else { "Protection: ON (locked)" }
        } else if pt {
            "Proteção: DESATIVADA"
        } else {
            "Protection: OFF"
        };
        c.text_mid(info_x, (ry + 86.0 * k) as i32, prot_line, pmeta_face, if meta.protected { palette::STATUS_AMBER } else { palette::TEXT_MUTED }, false);
        let pw_line = if meta.has_password() {
            if pt { "Senha: ATIVA" } else { "Password: SET" }
        } else if pt {
            "Senha: SEM SENHA"
        } else {
            "Password: NONE"
        };
        c.text_mid(info_x, (ry + 114.0 * k) as i32, pw_line, pmeta_face, palette::TEXT_MUTED, false);
        let save_line = if crate::player::has_game_save(&profile.id) {
            if pt { "Status: Save encontrado" } else { "Status: Save found" }
        } else if pt {
            "Status: Sem save ainda"
        } else {
            "Status: No save yet"
        };
        c.text_mid(info_x, (ry + 142.0 * k) as i32, save_line, pmeta_face, palette::TEXT_MUTED, false);

        ry += pside + 28.0 * k;
        let (htitle, hbody) = editor_help(EDITOR_ROWS[selected.min(EDITOR_ROWS.len() - 1)], &profile, &meta, pt);
        let h_face = Face::ui((21.5 * k).round().max(13.0) as u32, true);
        let b_face = Face::ui((17.5 * k).round().max(11.0) as u32, false);
        let room = (right_edge - right_col_x).max(120.0) as i32;
        c.text_mid(right_col_x as i32, (ry + 16.0 * k) as i32, htitle, h_face, palette::TEXT_WHITE, false);
        ry += 38.0 * k;
        vice_theme::draw_row_divider(c, right_col_x, ry, right_edge, (1.4 * k).max(1.0), 0.22);
        ry += 20.0 * k;
        for line in wrap_lines(c, &hbody, b_face, room) {
            let lh = c.text_size(&line, b_face).1.max((20.0 * k) as i32);
            c.text_mid(right_col_x as i32, ry as i32 + lh / 2, &line, b_face, palette::TEXT_WHITE, false);
            ry += lh as f32 + 5.0 * k;
        }
    }

    let foot_y = hf * 0.935;
    if let Some(st_note) = note {
        let nf = Face::ui((16.0 * k).round().max(11.0) as u32, false);
        let col = if st_note.error { (255, 130, 140) } else { palette::STATUS_AMBER };
        c.text_mid(left as i32, foot_y as i32, &st_note.text, nf, col, false);
    }

    let (l_back, k_back) = (if pt { "VOLTAR" } else { "BACK" }, if pad_mode { if playstation { "○" } else { "B" } } else { "ESC" });
    let (l_sel, k_sel) = (if pt { "SELECIONAR" } else { "SELECT" }, if pad_mode { if playstation { "✕" } else { "A" } } else { "ENTER" });
    let rects = vice_theme::draw_footer_prompts(c, right_edge, foot_y, k, &[(l_back, k_back), (l_sel, k_sel)]);

    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.editor_hits = hits;
    st.row_hits.clear();
    st.create_hits.clear();
    st.create_avatar_hits.clear();
    st.profile_card_hit = None;
    st.footer_hits = rects;
    st.painted_size = picture;
}

fn editor_row_label(row: EditorRow, pt: bool) -> &'static str {
    match (row, pt) {
        (EditorRow::SwitchProfile, true) => "Selecionar perfil",
        (EditorRow::SwitchProfile, false) => "Select profile",
        (EditorRow::Rename, true) => "Alterar nome",
        (EditorRow::Rename, false) => "Rename profile",
        (EditorRow::AvatarPreset, true) => "Foto do personagem",
        (EditorRow::AvatarPreset, false) => "Character avatar",
        (EditorRow::AvatarCustom, true) => "Escolher foto do PC",
        (EditorRow::AvatarCustom, false) => "Custom image from PC",
        (EditorRow::Password, true) => "Senha do perfil",
        (EditorRow::Password, false) => "Profile password",
        (EditorRow::Protect, true) => "Proteger perfil",
        (EditorRow::Protect, false) => "Protect profile",
        (EditorRow::Delete, true) => "Excluir perfil",
        (EditorRow::Delete, false) => "Delete profile",
        (EditorRow::Back, true) => "Voltar ao menu inicial",
        (EditorRow::Back, false) => "Back to start menu",
    }
}

fn editor_help(row: EditorRow, profile: &Profile, meta: &ProfileMeta, pt: bool) -> (&'static str, String) {
    match row {
        EditorRow::SwitchProfile => (
            if pt { "SELECIONAR PERFIL" } else { "SELECT PROFILE" },
            if pt {
                format!("Alterna qual perfil está aberto no editor atual ({}).", profile.name)
            } else {
                format!("Switches which profile is currently selected in this editor ({}).", profile.name)
            },
        ),
        EditorRow::Rename => (
            if pt { "ALTERAR NOME" } else { "RENAME PROFILE" },
            if pt {
                format!("Renomeia o perfil '{}' sem alterar seus saves nem seu ID de dados.", profile.name)
            } else {
                format!("Renames profile '{}' without moving its saves or data ID.", profile.name)
            },
        ),
        EditorRow::AvatarPreset => (
            if pt { "FOTO DO PERSONAGEM" } else { "CHARACTER AVATAR" },
            if pt {
                "Use Esquerda / Direita para escolher entre os personagens oficiais de GTA VI (Jason Duval, Lucia Caminos, Boobie Ike, Brian Heder, Cal Hampton, Dre'Quan Priest, Raul Bautista e Real Dimez)."
                    .to_owned()
            } else {
                "Use Left / Right to pick from official GTA VI character portraits (Jason Duval, Lucia Caminos, Boobie Ike, Brian Heder, Cal Hampton, Dre'Quan Priest, Raul Bautista, and Real Dimez)."
                    .to_owned()
            },
        ),
        EditorRow::AvatarCustom => (
            if pt { "ESCOLHER FOTO DO PC" } else { "CHOOSE CUSTOM PHOTO" },
            if pt {
                "Abre o seletor do Windows para usar qualquer imagem PNG, JPG, BMP ou WEBP como foto deste perfil.".to_owned()
            } else {
                "Opens the Windows file picker to use any PNG, JPG, BMP, or WEBP image from your PC as this profile portrait.".to_owned()
            },
        ),
        EditorRow::Password => (
            if pt { "SENHA DO PERFIL" } else { "PROFILE PASSWORD" },
            if meta.has_password() {
                if pt {
                    "Este perfil possui uma senha. Ao selecionar, informe a senha atual para alterá-la ou deixe a nova senha vazia para removê-la.".to_owned()
                } else {
                    "This profile already has a password. Confirm the current password first to change or clear it.".to_owned()
                }
            } else if pt {
                "Adiciona uma senha ao perfil. A senha será exigida para excluir o perfil ou desativar a proteção contra exclusão.".to_owned()
            } else {
                "Sets a password on this profile. Required when deleting the profile or disabling deletion protection.".to_owned()
            },
        ),
        EditorRow::Protect => (
            if pt { "PROTEGER PERFIL" } else { "PROTECT PROFILE" },
            if pt {
                "Marca este perfil como não excluível. Para remover a proteção enquanto uma senha estiver ativa, será necessário informar a senha do perfil.".to_owned()
            } else {
                "Locks this profile against deletion. Removing protection when a password is set requires verifying the profile password.".to_owned()
            },
        ),
        EditorRow::Delete => (
            if pt { "EXCLUIR PERFIL" } else { "DELETE PROFILE" },
            if meta.protected {
                if pt { "Este perfil está protegido. Desative 'Proteger perfil' acima antes de poder excluí-lo.".to_owned() } else { "This profile is protected. Disable 'Protect profile' above before deleting it.".to_owned() }
            } else if pt {
                "Apaga permanentemente este perfil e todos os seus saves. Se houver senha configurada, ela será solicitada antes da confirmação. Se todos os perfis forem apagados, será solicitada a criação de um novo.".to_owned()
            } else {
                "Permanently deletes this profile and all its saves. If password-protected, it is verified before confirmation.".to_owned()
            },
        ),
        EditorRow::Back => (
            if pt { "VOLTAR" } else { "BACK" },
            if pt { "Retorna à tela inicial principal mantendo todas as alterações salvas.".to_owned() } else { "Returns to the initial screen with all profile changes saved.".to_owned() },
        ),
    }
}

/// Paints a fullscreen Vice-dusk transition curtain while restarting mid-game for a profile switch.
pub(crate) fn paint_restart_curtain(picture: [u32; 2], profile_name: Option<&str>) -> Option<Pane> {
    let [w, h] = picture;
    if w == 0 || h == 0 {
        return None;
    }
    let mut c = Canvas::new(w, h)?;
    vice_theme::draw_dusk_backdrop(&mut c);

    let pt = !i18n::language().starts_with("en");
    let k = (h as f32 / 1080.0).clamp(0.45, 2.5);
    let wf = w as f32;
    let hf = h as f32;

    if let Some((lw, lh, bgra)) = vice_theme::logo_color() {
        let th = (110.0 * k).round();
        let tw = th * (*lw as f32 / (*lh).max(1) as f32);
        vice_theme::draw_bitmap(&mut c, (wf - tw) * 0.5, hf * 0.20, tw, th, *lw, *lh, bgra, 0.96);
    }

    let title_face = Face::ui((34.0 * k).round().max(18.0) as u32, true);
    let sub_face = Face::ui((20.0 * k).round().max(12.0) as u32, false);
    let (title, subtitle) = match profile_name.filter(|n| !n.trim().is_empty()) {
        Some(super::SETTINGS_RESTART_GAME_MARKER) => (
            if pt { "REINICIANDO O JOGO..." } else { "RESTARTING GAME..." },
            if pt {
                "Aplicando as configurações e recarregando o último save automaticamente.".to_owned()
            } else {
                "Applying settings and automatically reloading your latest save.".to_owned()
            },
        ),
        Some(super::SETTINGS_RESTART_MENU_MARKER) => (
            if pt { "REINICIANDO..." } else { "RESTARTING..." },
            if pt {
                "Aplicando as configurações e recarregando a sessão com segurança.".to_owned()
            } else {
                "Applying settings and reloading the session cleanly.".to_owned()
            },
        ),
        Some(name) => (
            if pt { "CARREGANDO PERFIL..." } else { "LOADING PROFILE..." },
            if pt {
                format!("Ativando {name} e recarregando a sessão com segurança.")
            } else {
                format!("Activating {name} and reloading session cleanly.")
            },
        ),
        None => (
            if pt { "CARREGANDO PERFIL..." } else { "LOADING PROFILE..." },
            if pt {
                "Reiniciando a sessão para carregar o novo perfil com segurança.".to_owned()
            } else {
                "Reloading session cleanly for the selected profile.".to_owned()
            },
        ),
    };

    let tw = c.text_size(title, title_face).0 as f32;
    let sw = c.text_size(&subtitle, sub_face).0 as f32;
    let cx = wf * 0.5;
    let cy = hf * 0.48;
    c.text_mid((cx - tw * 0.5).round() as i32, cy.round() as i32, title, title_face, palette::TEXT_WHITE, false);
    let bar_w = (tw.max(sw) * 0.55).clamp(180.0 * k, wf * 0.45);
    c.shade(
        (cx - bar_w * 0.5, cy + 28.0 * k, cx + bar_w * 0.5, cy + 32.0 * k),
        palette::ACCENT_PINK,
        palette::STATUS_AMBER,
        0.95,
        0.95,
    );
    c.text_mid((cx - sw * 0.5).round() as i32, (cy + 58.0 * k).round() as i32, &subtitle, sub_face, palette::TEXT_MUTED, false);

    Some(Pane { at: [0, 0], size: [w, h], texels: vice_theme::canvas_to_texels(&mut c) })
}

fn help_for(kind: &RowKind, pt: bool) -> (String, String) {
    match kind {
        RowKind::Play { has_save } => {
            if *has_save {
                if pt {
                    ("CONTINUAR".to_owned(), "Carrega o save existente deste perfil diretamente em Leonida.".to_owned())
                } else {
                    ("CONTINUE".to_owned(), "Loads the existing campaign save of the active profile straight into Leonida.".to_owned())
                }
            } else if pt {
                ("INICIAR GAME".to_owned(), "Inicia um novo jogo diretamente em Leonida sem passar pela tela padrão.".to_owned())
            } else {
                ("START GAME".to_owned(), "Starts a new game straight into Leonida without the default boot screen.".to_owned())
            }
        }
        RowKind::Profile { profile, .. } => {
            if pt {
                (
                    "PERFIL".to_owned(),
                    format!("Perfil ativo: {}. Use Esquerda / Direita para alternar ou pressione E / Y para editar nome, foto, senha e proteção.", profile.name),
                )
            } else {
                (
                    "PROFILE".to_owned(),
                    format!("Active profile: {}. Use Left / Right to switch or press E / Y to edit name, avatar, password, and protection.", profile.name),
                )
            }
        }
        RowKind::Options => {
            if pt {
                ("OPÇÕES".to_owned(), "Abre o Menu AndCity em tela cheia para configurar qualidade gráfica (Series S / Series X / PS5 / PS5 Pro), upscaling, geração de quadros, saves e controles.".to_owned())
            } else {
                ("OPTIONS".to_owned(), "Opens Fullscreen Menu AndCity to configure presets (Series S / Series X / PS5 / PS5 Pro), upscaling, frame generation, saves, and controls.".to_owned())
            }
        }
        RowKind::Quit => {
            if pt {
                ("SAIR".to_owned(), "Abre a confirmação de saída antes de encerrar o GTA VI com segurança.".to_owned())
            } else {
                ("QUIT".to_owned(), "Prompts for confirmation before saving and exiting GTA VI cleanly.".to_owned())
            }
        }
    }
}

fn wrap_lines(c: &mut Canvas, text: &str, face: Face, room: i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let cand = if current.is_empty() { word.to_owned() } else { format!("{current} {word}") };
        if c.text_size(&cand, face).0 <= room || current.is_empty() {
            current = cand;
        } else {
            lines.push(std::mem::replace(&mut current, word.to_owned()));
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn in_rect(pt: (u32, u32), r: [u32; 4]) -> bool {
    r[2] > r[0] && r[3] > r[1] && pt.0 >= r[0] && pt.0 < r[2] && pt.1 >= r[1] && pt.1 < r[3]
}

fn cursor_on_output(output: [u32; 2]) -> Option<(u32, u32)> {
    // SAFETY: plain foreground window & cursor position query for our own process.
    let hwnd = unsafe {
        let h = GetForegroundWindow();
        if h.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid != std::process::id() {
            return None;
        }
        let _ = GetAsyncKeyState(0);
        h
    };
    let mut pt = POINT { x: 0, y: 0 };
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: valid locals on our window handle.
    let ok = unsafe { GetCursorPos(&mut pt) != 0 && ScreenToClient(hwnd, &mut pt) != 0 && GetClientRect(hwnd, &mut rect) != 0 };
    if !ok {
        return None;
    }
    client_to_output((pt.x, pt.y), (rect.right - rect.left, rect.bottom - rect.top), output)
}

fn client_to_output((cx, cy): (i32, i32), (cw, ch): (i32, i32), [width, height]: [u32; 2]) -> Option<(u32, u32)> {
    if cw <= 0 || ch <= 0 || width == 0 || height == 0 || cx < 0 || cy < 0 || cx >= cw || cy >= ch {
        return None;
    }
    let x = ((cx as u64 * u64::from(width)) / cw as u64) as u32;
    let y = ((cy as u64 * u64::from(height)) / ch as u64) as u32;
    Some((x.min(width - 1), y.min(height - 1)))
}

#[cfg(test)]
pub(crate) fn set_docs_capture_mode(pad: bool, create_mode: bool) {
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.pad_mode = pad;
    st.typing = None;
    st.delete_confirm = None;
    st.note = None;
    st.selected = 0;
    if create_mode {
        st.mode = Mode::CreateProfile(CreateDraft::with_sources(true, Vec::new()));
    } else {
        st.mode = Mode::Main;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_menu_rows_adapt_to_save_and_multiple_profiles() {
        assert_eq!(PLAY_CURTAIN_MS, 500);
        let mut st = StartState::new();
        assert!(build_rows_from(&[], None, |_| false, &mut st).is_empty());

        let p1 = Profile { id: "main".into(), colour: 0, name: "Jason".into() };
        let single = build_rows_from(std::slice::from_ref(&p1), Some("main"), |_| false, &mut st);
        assert_eq!(single.len(), 3);
        assert!(matches!(single[0], RowKind::Play { has_save: false }));
        assert_eq!(single[1], RowKind::Options);
        assert_eq!(single[2], RowKind::Quit);

        let p2 = Profile { id: "p2".into(), colour: 1, name: "Lucia".into() };
        let multi = build_rows_from(&[p1, p2], Some("p2"), |id| id == "p2", &mut st);
        assert_eq!(multi.len(), 4);
        assert!(matches!(multi[0], RowKind::Play { has_save: true }));
        assert!(matches!(multi[1], RowKind::Profile { idx: 1, total: 2, .. }));
    }

    #[test]
    fn empty_profiles_forces_required_profile_creator() {
        let mut st = StartState::new();
        assert!(ensure_onboarding_when_empty(&mut st, true));
        assert!(matches!(st.mode, Mode::CreateProfile(ref d) if d.required));
    }

    #[test]
    fn quit_opens_confirmation_screen_instead_of_immediate_exit() {
        {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            st.mode = Mode::Main;
        }
        execute(RowKind::Quit);
        let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(st.mode, Mode::ConfirmQuit);
    }

    #[test]
    fn password_and_protection_prompts_validate_and_guard_state() {
        let mut st = StartState::new();
        let profile = Profile { id: "p1".into(), colour: 0, name: "Jason".into() };
        open_prompt(&mut st, PromptKind::VerifyForUnprotect, &profile, String::new(), MAX_PASSWORD_CHARS, true, None);
        assert!(st.typing.as_ref().is_some_and(|p| p.tb.masked));
        assert!(st.typing.as_ref().is_some_and(|p| p.tb.shown().is_empty()));
        assert!(st.typing.as_mut().unwrap().tb.push('a'));
        assert!(st.typing.as_mut().unwrap().tb.push('b'));
        assert_eq!(st.typing.as_ref().unwrap().tb.shown(), "••");
    }

    #[test]
    fn create_draft_save_import_cycles_detected_and_custom_sources() {
        let src1 = crate::player::saves_import::SaveSource {
            source_label: "Clancy".into(),
            data_root: std::path::PathBuf::from("C:\\clancy"),
            saves_dir: std::path::PathBuf::from("C:\\clancy\\saves"),
            file_count: 4,
            modified_secs: 200,
        };
        let src2 = crate::player::saves_import::SaveSource {
            source_label: "Tequila".into(),
            data_root: std::path::PathBuf::from("C:\\tequila"),
            saves_dir: std::path::PathBuf::from("C:\\tequila\\saves"),
            file_count: 2,
            modified_secs: 100,
        };
        let mut draft = CreateDraft::with_sources(true, vec![src1.clone(), src2.clone()]);
        assert_eq!(draft.import_choice, CreateImportChoice::None);
        assert!(draft.selected_save_source().is_none());

        draft.step_import(1);
        assert_eq!(draft.import_choice, CreateImportChoice::Detected(0));
        assert_eq!(draft.selected_save_source().map(|s| s.source_label.as_str()), Some("Clancy"));

        draft.step_import(1);
        assert_eq!(draft.import_choice, CreateImportChoice::Detected(1));
        assert_eq!(draft.selected_save_source().map(|s| s.source_label.as_str()), Some("Tequila"));

        draft.step_import(1);
        assert_eq!(draft.import_choice, CreateImportChoice::BrowsePrompt);
        assert!(draft.selected_save_source().is_none());

        draft.step_import(1);
        assert_eq!(draft.import_choice, CreateImportChoice::None);

        draft.custom_save = Some(src1);
        draft.import_choice = CreateImportChoice::Custom;
        assert_eq!(draft.selected_save_source().map(|s| s.file_count), Some(4));
        draft.step_import(-1);
        assert_eq!(draft.import_choice, CreateImportChoice::BrowsePrompt);
        draft.step_import(1);
        assert_eq!(draft.import_choice, CreateImportChoice::Custom);
    }

    #[test]
    fn editor_rows_cover_all_required_profile_actions() {
        assert_eq!(
            EDITOR_ROWS,
            [
                EditorRow::SwitchProfile,
                EditorRow::Rename,
                EditorRow::AvatarPreset,
                EditorRow::AvatarCustom,
                EditorRow::Password,
                EditorRow::Protect,
                EditorRow::Delete,
                EditorRow::Back,
            ]
        );
    }
}
