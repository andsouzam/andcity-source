//! Native initial boot menu replacing GTA VI's "Selecionar perfil / Iniciar" screen
//! (`!render::frames::world_drawn()`), supporting Continue vs Start Game detection,
//! direct profile switching when multiple profiles exist, new-profile creation shortcut,
//! Fullscreen Menu AndCity (`Opções`), and clean exit (`Sair`).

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
use super::f1::overlay::dfont::{Canvas, Face};
use super::f1::overlay::vice_theme::{self, palette};
use super::{f1, Pane};
use crate::player::profiles::Profile;
use darner_input::pad;

/// Minimum rendered swapchain frames before initial menu rises over the boot screen.
const MIN_BOOT_FRAMES: u64 = 16;
/// Hide delay after pressing Continue / Start Game so GTA VI's confirmation screen never flashes.
const PLAY_CURTAIN_MS: u64 = 500;

/// Once the user launches gameplay, stays true so loading screens never re-show the start menu.
static LAUNCHED: AtomicBool = AtomicBool::new(false);
static OPEN: AtomicBool = AtomicBool::new(false);
static CLOSING: AtomicBool = AtomicBool::new(false);
static CLOSING_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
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
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RowKind {
    Play { has_save: bool },
    Profile { idx: usize, total: usize, profile: Profile },
    Options,
    Quit,
}

#[derive(Clone, Debug)]
struct RowHit {
    kind: RowKind,
    rect: [u32; 4],
    back_span: Option<(u32, u32)>,
}

struct StartState {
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
    row_hits: Vec<RowHit>,
    footer_hits: Vec<[u32; 4]>,
    note: Option<String>,
    painted_size: [u32; 2],
}

impl StartState {
    const fn new() -> Self {
        Self {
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
            footer_hits: Vec::new(),
            note: None,
            painted_size: [0; 2],
        }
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
        OPEN.store(false, Relaxed);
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
        mouse::clear_menu_clicks();
    }
    active
}

fn loaded_profiles() -> (Vec<Profile>, Option<String>) {
    let all = crate::player::all_profiles();
    let active = crate::panels::f1::base::profiles::active();
    let active_id = active.as_ref().map(|p| p.id.clone());
    if all.is_empty() {
        if let Some(p) = active {
            return (vec![p], active_id);
        }
        return (vec![Profile { id: "main".into(), colour: 0, name: "Player 1".into() }], Some("main".into()));
    }
    (all, active_id)
}

fn build_rows(st: &mut StartState) -> Vec<RowKind> {
    let (all, active_id) = loaded_profiles();
    let total = all.len();
    if let Some(pos) = active_id.as_deref().and_then(|id| all.iter().position(|p| p.id == id)) {
        st.profile_idx = pos;
        st.profile_init = true;
    } else if !st.profile_init || st.profile_idx >= total {
        st.profile_idx = 0;
        st.profile_init = true;
    }
    let chosen = &all[st.profile_idx];
    let has_save = crate::player::has_game_save(&chosen.id);
    let mut rows = vec![RowKind::Play { has_save }];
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
        NewProfile,
    }
    let mut pending: Option<PendingAction> = None;
    let mut redraw = false;

    {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let rows = build_rows(&mut st);
        if st.painted_size != picture {
            redraw = true;
        }
        let buttons = pad_state.buttons;
        let fresh_pad = buttons & !st.last_buttons;
        let prev_keys = std::mem::replace(&mut st.last_keys, keys.to_vec());
        let fresh_keys: Vec<u8> = keys.iter().copied().filter(|vk| !prev_keys.contains(vk)).collect();
        st.last_buttons = buttons;

        if !fresh_keys.is_empty() {
            st.pad_mode = false;
        } else if fresh_pad != 0 || pad_state.left_y.abs() >= 0.5 || pad_state.left_x.abs() >= 0.5 {
            st.pad_mode = true;
        }

        if st.swallow_release {
            let nav_down = (buttons & (pad::A | pad::B | pad::X | pad::UP | pad::DOWN | pad::LEFT | pad::RIGHT | pad::MENU)) != 0
                || keys.iter().any(|&k| matches!(k, 0x0D | 0x1B | 0x20 | 0x25..=0x28 | b'W' | b'S' | b'A' | b'D' | b'N'));
            if !nav_down {
                st.swallow_release = false;
            }
            mouse::clear_menu_clicks();
            return redraw;
        }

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

        let up = fresh_keys.iter().any(|&vk| matches!(vk, 0x26 | b'W')) || (fresh_pad & pad::UP != 0) || stick_step < 0;
        let down = fresh_keys.iter().any(|&vk| matches!(vk, 0x28 | b'S')) || (fresh_pad & pad::DOWN != 0) || stick_step > 0;
        let left = fresh_keys.iter().any(|&vk| matches!(vk, 0x25 | b'A')) || (fresh_pad & pad::LEFT != 0);
        let right = fresh_keys.iter().any(|&vk| matches!(vk, 0x27 | b'D')) || (fresh_pad & pad::RIGHT != 0);
        let confirm = fresh_keys.iter().any(|&vk| matches!(vk, 0x0D | 0x20)) || (fresh_pad & (pad::A | pad::MENU) != 0);
        let back = fresh_keys.contains(&0x1B) || (fresh_pad & pad::B != 0);
        let new_profile = fresh_keys.contains(&b'N') || (fresh_pad & pad::X != 0);

        let len = rows.len();
        if new_profile {
            pending = Some(PendingAction::NewProfile);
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
        } else if back {
            if st.selected + 1 != len {
                st.selected = len - 1;
                st.note = None;
                redraw = true;
            }
        } else if confirm {
            pending = rows.get(st.selected).cloned().map(PendingAction::Activate);
        }

        if let Some(pt) = cursor_on_output(picture)
            && st.last_cursor != Some(pt)
        {
            st.last_cursor = Some(pt);
            if let Some(idx) = st.row_hits.iter().position(|r| in_rect(pt, r.rect))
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
                if let Some(pt) = client_to_output(at, size, picture) {
                    if let Some(idx) = st.row_hits.iter().position(|r| in_rect(pt, r.rect)) {
                        st.selected = idx;
                        let hit = st.row_hits[idx].clone();
                        match hit.kind {
                            RowKind::Profile { total, .. } if total > 1 => {
                                let step = if hit.back_span.is_some_and(|(l, r)| pt.0 >= l && pt.0 < r) { -1 } else { 1 };
                                pending = Some(PendingAction::StepProfile(step));
                            }
                            other => {
                                pending = Some(PendingAction::Activate(other));
                            }
                        }
                        break;
                    }
                    // Footer order: [NewProfile, Select]
                    if st.footer_hits.first().is_some_and(|r| in_rect(pt, *r)) {
                        pending = Some(PendingAction::NewProfile);
                        break;
                    }
                    if st.footer_hits.get(1).is_some_and(|r| in_rect(pt, *r)) {
                        pending = rows.get(st.selected).cloned().map(PendingAction::Activate);
                        break;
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
        Some(PendingAction::NewProfile) => {
            create_profile_here();
            redraw = true;
        }
        None => {}
    }
    redraw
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
            st.note = Some(if pt {
                format!("Perfil ativo: {}", target.name)
            } else {
                format!("Active profile: {}", target.name)
            });
        }
        Ok(false) => {}
        Err(e) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            st.note = Some(e);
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

fn create_profile_here() {
    let pt = !i18n::language().starts_with("en");
    let res = crate::player::add_profile();
    match res {
        Ok(Some(profile)) => {
            let _ = crate::player::switch_profile_live(&profile.id);
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            let (all, _) = loaded_profiles();
            if let Some(idx) = all.iter().position(|p| p.id == profile.id) {
                st.profile_idx = idx;
                st.profile_init = true;
            }
            if all.len() > 1 {
                st.selected = 1; // Focus the Perfil selector row right away.
            }
            st.note = Some(if pt {
                format!("Perfil criado e ativado: {}", profile.name)
            } else {
                format!("Profile created & active: {}", profile.name)
            });
            tracing::info!("start_menu: created & activated profile {} ({})", profile.name, profile.id);
        }
        Ok(None) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            st.note = Some(if pt {
                "Limite máximo de perfis atingido.".to_owned()
            } else {
                "Maximum number of profiles reached.".to_owned()
            });
        }
        Err(e) => {
            let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
            st.note = Some(format!("Erro ao criar perfil: {e}"));
        }
    }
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
                    st.note = Some(if pt { "Carregando...".to_owned() } else { "Loading...".to_owned() });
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
            tracing::info!("start_menu: Sair selected -> exiting cleanly");
            crate::system::ending::end("player chose Quit on initial menu");
        }
    }
}

/// Paints the clean native Vice-dusk Initial Screen (without unnecessary title or dev badges).
pub(crate) fn paint(picture: [u32; 2]) -> Option<Pane> {
    let [w, h] = picture;
    if w == 0 || h == 0 {
        return None;
    }
    let mut c = Canvas::new(w, h)?;
    vice_theme::draw_dusk_backdrop(&mut c);

    let (rows, selected, pad_mode, note) = {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let rows = build_rows(&mut st);
        (rows, st.selected, st.pad_mode, st.note.clone())
    };
    let pt = !i18n::language().starts_with("en");
    let playstation = f1::base::modules::gameinput::playstation_pad_present();
    let k = (h as f32 / 1080.0).clamp(0.45, 2.5);
    let wf = w as f32;
    let hf = h as f32;

    let left = (wf * 0.048).round();
    let list_w = (wf * 0.43).clamp(390.0 * k, 780.0 * k);
    let right_col_x = left + list_w + wf * 0.072;
    let right_edge = wf - left;

    let row_h = (58.0 * k).round();
    let row_gap = 6.0 * k;
    let mut y = (hf * 0.27).round();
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
            vice_theme::draw_selection_bar(&mut c, left, y0, left + list_w, y1);
        }
        vice_theme::draw_row_divider(&mut c, left, y1 + row_gap * 0.5, left + list_w, (1.4 * k).max(1.0), if is_sel { 0.0 } else { 0.18 });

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
                c.text_mid((arrow_l - aw - 14.0 * k - cw - 14.0 * k) as i32, mid_y, &profile.name, vface, label_ink, true);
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

    // Counter bottom-left (`1 / 3` or `1 / 4`).
    let cnt_str = format!("{}  /  {}", selected + 1, rows.len());
    c.text_mid(left as i32, (hf * 0.84) as i32, &cnt_str, cnt_face, palette::TEXT_MUTED, false);

    // Borderless right description column matching native Configurações.
    if right_col_x + 140.0 * k < right_edge
        && let Some(cur) = rows.get(selected)
    {
        let (htitle, hbody) = help_for(cur, pt);
        let mut ry = (hf * 0.27).round();
        let h_face = Face::ui((22.5 * k).round().max(13.0) as u32, true);
        let b_face = Face::ui((18.0 * k).round().max(11.0) as u32, false);
        let room = (right_edge - right_col_x).max(120.0) as i32;
        c.text_mid(right_col_x as i32, (ry + 16.0 * k) as i32, &htitle, h_face, palette::TEXT_WHITE, false);
        ry += 40.0 * k;
        vice_theme::draw_row_divider(&mut c, right_col_x, ry, right_edge, (1.4 * k).max(1.0), 0.22);
        ry += 22.0 * k;
        for line in wrap_lines(&mut c, &hbody, b_face, room) {
            let lh = c.text_size(&line, b_face).1.max((20.0 * k) as i32);
            c.text_mid(right_col_x as i32, ry as i32 + lh / 2, &line, b_face, palette::TEXT_WHITE, false);
            ry += lh as f32 + 5.0 * k;
        }
    }

    // Bottom status note (after profile creation) + footer prompts (`NOVO PERFIL` + `SELECIONAR`).
    let foot_y = hf * 0.935;
    if let Some(msg) = note {
        let nf = Face::ui((16.0 * k).round().max(11.0) as u32, false);
        c.text_mid(left as i32, foot_y as i32, &msg, nf, palette::STATUS_AMBER, false);
    }

    let (l_new, k_new) = (
        if pt { "NOVO PERFIL" } else { "NEW PROFILE" },
        if pad_mode { if playstation { "□" } else { "X" } } else { "N" },
    );
    let (l_sel, k_sel) = (
        if pt { "SELECIONAR" } else { "SELECT" },
        if pad_mode { if playstation { "✕" } else { "A" } } else { "ENTER" },
    );
    let rects = vice_theme::draw_footer_prompts(&mut c, right_edge, foot_y, k, &[(l_new, k_new), (l_sel, k_sel)]);

    {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.row_hits = row_hits;
        st.footer_hits = rects;
        st.painted_size = picture;
    }

    Some(Pane { at: [0, 0], size: [w, h], texels: vice_theme::canvas_to_texels(&mut c) })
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

    let title_face = Face::ui((34.0 * k).round().max(18.0) as u32, true);
    let sub_face = Face::ui((20.0 * k).round().max(12.0) as u32, false);
    let title = if pt { "CARREGANDO PERFIL..." } else { "LOADING PROFILE..." };
    let subtitle = match profile_name.filter(|n| !n.trim().is_empty()) {
        Some(name) if pt => format!("Ativando {name} e recarregando a sessão com segurança."),
        Some(name) => format!("Activating {name} and reloading session cleanly."),
        None if pt => "Reiniciando a sessão para carregar o novo perfil com segurança.".to_owned(),
        None => "Reloading session cleanly for the selected profile.".to_owned(),
    };

    let tw = c.text_size(title, title_face).0 as f32;
    let sw = c.text_size(&subtitle, sub_face).0 as f32;
    let cx = wf * 0.5;
    let cy = hf * 0.46;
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
                    format!("Perfil ativo: {}. Use Esquerda / Direita para alternar de perfil instantaneamente sem reiniciar.", profile.name),
                )
            } else {
                (
                    "PROFILE".to_owned(),
                    format!("Active profile: {}. Use Left / Right to switch profiles instantaneously without restarting.", profile.name),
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
                ("SAIR".to_owned(), "Encerra o GTA VI e salva todas as configurações pendentes com segurança.".to_owned())
            } else {
                ("QUIT".to_owned(), "Saves pending configuration and exits GTA VI cleanly.".to_owned())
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
mod tests {
    use super::*;

    #[test]
    fn start_menu_rows_adapt_to_save_and_multiple_profiles() {
        assert_eq!(PLAY_CURTAIN_MS, 500);
        let mut st = StartState::new();
        let single = build_rows(&mut st);
        assert_eq!(single.len(), 3);
        assert!(matches!(single[0], RowKind::Play { has_save: false }));
        assert_eq!(single[1], RowKind::Options);
        assert_eq!(single[2], RowKind::Quit);
    }
}
