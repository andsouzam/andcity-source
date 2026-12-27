//! Native initial boot menu replacing GTA VI's "Selecionar perfil / Iniciar" screen
//! (`!render::frames::world_drawn()`), offering Iniciar Game, Opções (Fullscreen Menu AndCity),
//! and Sair with keyboard, controller, and mouse support.

use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId};

use super::f1::base::core::i18n;
use super::f1::base::gpu::build_name;
use super::f1::base::modules::gameinput::mouse;
use super::f1::overlay::dfont::{Canvas, Face};
use super::f1::overlay::vice_theme::{self, palette};
use super::{f1, Pane};
use darner_input::pad;

/// Minimum rendered swapchain frames before initial menu rises over the boot screen.
const MIN_BOOT_FRAMES: u64 = 16;

/// Once the user picks "Iniciar Game", stays true for the rest of the process so loading screens never re-show it.
static LAUNCHED: AtomicBool = AtomicBool::new(false);
/// True while our start menu owns input and paints `Pane`.
static OPEN: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<StartState> = Mutex::new(StartState::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartChoice {
    Play = 0,
    Options = 1,
    Quit = 2,
}

impl StartChoice {
    const ALL: [Self; 3] = [Self::Play, Self::Options, Self::Quit];

    fn from_index(i: usize) -> Self {
        Self::ALL[i % Self::ALL.len()]
    }

    fn next(self) -> Self {
        Self::from_index((self as usize + 1) % Self::ALL.len())
    }

    fn prev(self) -> Self {
        Self::from_index((self as usize + Self::ALL.len() - 1) % Self::ALL.len())
    }
}

struct StartState {
    selected: usize,
    swallow_release: bool,
    pad_mode: bool,
    last_buttons: u32,
    last_keys: Vec<u8>,
    last_stick_dir: i8,
    stick_repeat_at: Option<Instant>,
    last_cursor: Option<(u32, u32)>,
    hits: [[u32; 4]; 3],
    footer_confirm_hit: [u32; 4],
    painted_size: [u32; 2],
}

impl StartState {
    const fn new() -> Self {
        Self {
            selected: 0,
            swallow_release: true,
            pad_mode: false,
            last_buttons: 0,
            last_keys: Vec::new(),
            last_stick_dir: 0,
            stick_repeat_at: None,
            last_cursor: None,
            hits: [[0; 4]; 3],
            footer_confirm_hit: [0; 4],
            painted_size: [0; 2],
        }
    }
}

/// Whether the native initial start menu should own screen + input right now.
pub(crate) fn should_show() -> bool {
    if cfg!(test) || LAUNCHED.load(Relaxed) {
        return false;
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

/// Whether the initial start menu currently owns input/rendering (either directly or logically beneath F1 Options).
pub(crate) fn is_open() -> bool {
    OPEN.load(Relaxed)
}

/// Synchronizes `OPEN` with current frame state (`f1_open` pauses direct rendering while Options is up).
pub(crate) fn sync_visibility(f1_or_child_open: bool) -> bool {
    let active = !f1_or_child_open && should_show();
    let was = OPEN.swap(active, Release);
    if active && !was {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.swallow_release = true;
        st.last_cursor = None;
        mouse::clear_menu_clicks();
    }
    active
}

/// Key/pad/mouse poll while `is_open()` is true. Returns `true` if a redraw is needed.
pub(crate) fn poll(keys: &[u8], pad_state: &pad::PadState, picture: [u32; 2], now: Instant) -> bool {
    if picture[0] == 0 || picture[1] == 0 {
        return false;
    }
    let mut trigger: Option<StartChoice> = None;
    let mut redraw = false;

    {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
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
        } else if fresh_pad != 0 || pad_state.left_y.abs() >= 0.5 {
            st.pad_mode = true;
        }

        if st.swallow_release {
            let nav_down = (buttons & (pad::A | pad::B | pad::UP | pad::DOWN | pad::MENU)) != 0
                || keys.iter().any(|&k| matches!(k, 0x0D | 0x1B | 0x20 | 0x26 | 0x28 | b'W' | b'S'));
            if !nav_down {
                st.swallow_release = false;
            }
            mouse::clear_menu_clicks();
            return redraw;
        }

        let stick_dir: i8 = if pad_state.left_y >= 0.55 {
            -1 // Up
        } else if pad_state.left_y <= -0.55 {
            1 // Down
        } else {
            0
        };
        let mut stick_step: i8 = 0;
        if stick_dir == 0 {
            st.last_stick_dir = 0;
            st.stick_repeat_at = None;
        } else if stick_dir != st.last_stick_dir {
            st.last_stick_dir = stick_dir;
            st.stick_repeat_at = Some(now + Duration::from_millis(280));
            stick_step = stick_dir;
        } else if st.stick_repeat_at.is_some_and(|at| now >= at) {
            st.stick_repeat_at = Some(now + Duration::from_millis(120));
            stick_step = stick_dir;
        }

        let up = fresh_keys.iter().any(|&vk| matches!(vk, 0x26 | b'W'))
            || (fresh_pad & pad::UP != 0)
            || stick_step < 0;
        let down = fresh_keys.iter().any(|&vk| matches!(vk, 0x28 | b'S'))
            || (fresh_pad & pad::DOWN != 0)
            || stick_step > 0;
        let confirm = fresh_keys.iter().any(|&vk| matches!(vk, 0x0D | 0x20))
            || (fresh_pad & (pad::A | pad::MENU) != 0);
        let back = fresh_keys.contains(&0x1B) || (fresh_pad & pad::B != 0);

        let cur = StartChoice::from_index(st.selected);
        if up && !down {
            st.selected = cur.prev() as usize;
            redraw = true;
        } else if down && !up {
            st.selected = cur.next() as usize;
            redraw = true;
        } else if back {
            if st.selected != StartChoice::Quit as usize {
                st.selected = StartChoice::Quit as usize;
                redraw = true;
            }
        } else if confirm {
            trigger = Some(cur);
        }

        // Mouse hover & clicks on menu items.
        if let Some(pt) = cursor_on_output(picture) {
            if st.last_cursor != Some(pt) {
                st.last_cursor = Some(pt);
                if let Some(idx) = st.hits.iter().position(|r| in_rect(pt, *r))
                    && st.selected != idx
                {
                    st.selected = idx;
                    redraw = true;
                }
            }
        }
        let clicks = mouse::take_menu_clicks();
        if trigger.is_none() {
            for (at, size) in clicks {
                if let Some(pt) = client_to_output(at, size, picture) {
                    if let Some(idx) = st.hits.iter().position(|r| in_rect(pt, *r)) {
                        st.selected = idx;
                        trigger = Some(StartChoice::from_index(idx));
                        break;
                    }
                    if in_rect(pt, st.footer_confirm_hit) {
                        trigger = Some(StartChoice::from_index(st.selected));
                        break;
                    }
                }
            }
        }
    }

    if let Some(choice) = trigger {
        execute(choice);
        redraw = true;
    }
    redraw
}

fn execute(choice: StartChoice) {
    match choice {
        StartChoice::Play => {
            LAUNCHED.store(true, Release);
            OPEN.store(false, Release);
            darner_input::trigger_start_confirm();
            tracing::info!("start_menu: Iniciar Game selected -> dismissing boot screen");
        }
        StartChoice::Options => {
            OPEN.store(false, Release);
            super::open_menu();
            tracing::info!("start_menu: Opções selected -> opening Fullscreen Menu AndCity");
        }
        StartChoice::Quit => {
            tracing::info!("start_menu: Sair selected -> exiting cleanly");
            crate::system::ending::end("player chose Quit on initial menu");
        }
    }
}

/// Paints the fullscreen native GTA VI-styled Initial Menu into a `Pane`.
pub(crate) fn paint(picture: [u32; 2]) -> Option<Pane> {
    let [w, h] = picture;
    if w == 0 || h == 0 {
        return None;
    }
    let mut c = Canvas::new(w, h)?;
    vice_theme::draw_dusk_backdrop(&mut c);

    let (selected, pad_mode) = {
        let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        (st.selected, st.pad_mode)
    };
    let pt = !i18n::language().starts_with("en");
    let playstation = f1::base::modules::gameinput::playstation_pad_present();
    let k = (h as f32 / 1080.0).clamp(0.45, 2.5);
    let wf = w as f32;
    let hf = h as f32;

    let left = (wf * 0.048).round();
    let list_w = (wf * 0.42).clamp(360.0 * k, 740.0 * k);
    let right_col_x = left + list_w + wf * 0.075;
    let right_edge = wf - left;

    // Header title + crisp badge subtitle.
    let title = if pt { "MENU PRINCIPAL" } else { "MAIN MENU" };
    let title_face = Face::ui((34.0 * k).round().max(16.0) as u32, true);
    c.text_mid(left as i32, (hf * 0.095) as i32, title, title_face, palette::TEXT_WHITE, false);

    let build_txt = format!("ANDCITY  •  {}", build_name());
    let sub_face = Face::ui((14.5 * k).round().max(10.0) as u32, true);
    c.text_mid(left as i32, (hf * 0.145) as i32, &build_txt, sub_face, palette::TEXT_MUTED, false);

    let labels = if pt {
        ["Iniciar Game", "Opções", "Sair"]
    } else {
        ["Start Game", "Options", "Quit"]
    };
    let (help_titles, help_bodies) = if pt {
        (
            ["INICIAR GAME", "OPÇÕES", "SAIR"],
            [
                "Carrega o jogo diretamente e entra em Leonida sem passar pelo menu padrão.",
                "Abre o Menu AndCity em tela cheia para configurar qualidade (Series S / X / PS5 / PS5 Pro), upscaling, geração de quadros, saves e controles.",
                "Encerra o GTA VI e salva todas as configurações pendentes com segurança.",
            ],
        )
    } else {
        (
            ["START GAME", "OPTIONS", "QUIT"],
            [
                "Loads straight into Leonida, bypassing the default boot profile prompt.",
                "Opens Fullscreen Menu AndCity to configure presets (Series S / X / PS5 / PS5 Pro), upscaling, frame generation, saves, and controls.",
                "Saves pending configuration and exits GTA VI cleanly.",
            ],
        )
    };

    let row_h = (60.0 * k).round();
    let row_gap = 6.0 * k;
    let mut y = (hf * 0.30).round();
    let row_face_sel = Face::ui((23.0 * k).round().max(13.0) as u32, true);
    let row_face_idle = Face::ui((22.0 * k).round().max(12.0) as u32, false);
    let mut new_hits = [[0u32; 4]; 3];

    for (idx, label) in labels.iter().enumerate() {
        let y0 = y;
        let y1 = y0 + row_h;
        let mid_y = ((y0 + y1) * 0.5).round() as i32;
        let is_sel = idx == selected;

        if is_sel {
            vice_theme::draw_selection_bar(&mut c, left, y0, left + list_w, y1);
            c.text_mid((left + 20.0 * k) as i32, mid_y, label, row_face_sel, palette::TEXT_BLACK, false);
        } else {
            c.text_mid((left + 20.0 * k) as i32, mid_y, label, row_face_idle, palette::TEXT_WHITE, false);
        }
        vice_theme::draw_row_divider(&mut c, left, y1 + row_gap * 0.5, left + list_w, (1.5 * k).max(1.0), 0.16);
        new_hits[idx] = [
            left.max(0.0) as u32,
            y0.max(0.0) as u32,
            (left + list_w).min(wf) as u32,
            y1.min(hf) as u32,
        ];
        y = y1 + row_gap;
    }

    // Counter bottom-left (`1 / 3`) like Configurações.
    let counter = format!("{} / {}", selected + 1, labels.len());
    let cnt_face = Face::ui((16.0 * k).round().max(11.0) as u32, false);
    c.text_mid(left as i32, (hf * 0.84) as i32, &counter, cnt_face, palette::TEXT_MUTED, false);

    // Right description pane matching native Configurações right column.
    if right_col_x + 140.0 * k < right_edge {
        let mut ry = (hf * 0.30).round();
        let h_face = Face::ui((23.0 * k).round().max(13.0) as u32, true);
        let b_face = Face::ui((18.0 * k).round().max(11.0) as u32, false);
        let room = (right_edge - right_col_x).max(120.0) as i32;
        c.text_mid(right_col_x as i32, (ry + 16.0 * k) as i32, help_titles[selected], h_face, palette::TEXT_WHITE, false);
        ry += 40.0 * k;
        vice_theme::draw_row_divider(&mut c, right_col_x, ry, right_edge, (1.5 * k).max(1.0), 0.22);
        ry += 22.0 * k;
        for line in wrap_lines(&mut c, help_bodies[selected], b_face, room) {
            let lh = c.text_size(&line, b_face).1.max((20.0 * k) as i32);
            c.text_mid(right_col_x as i32, ry as i32 + lh / 2, &line, b_face, palette::TEXT_WHITE, false);
            ry += lh as f32 + 5.0 * k;
        }
    }

    let select_label = if pt { "SELECIONAR" } else { "SELECT" };
    let select_key = if pad_mode {
        if playstation { "\u{2715}" } else { "A" }
    } else {
        "ENTER"
    };
    let footer_rects = vice_theme::draw_footer_prompts(&mut c, right_edge, hf * 0.93, k, &[(select_label, select_key)]);

    {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.hits = new_hits;
        st.footer_confirm_hit = footer_rects.first().copied().unwrap_or([0; 4]);
        st.painted_size = picture;
    }

    Some(Pane { at: [0, 0], size: [w, h], texels: vice_theme::canvas_to_texels(&mut c) })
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
    fn start_choice_wraps_cleanly() {
        assert_eq!(StartChoice::Play.next(), StartChoice::Options);
        assert_eq!(StartChoice::Quit.next(), StartChoice::Play);
        assert_eq!(StartChoice::Play.prev(), StartChoice::Quit);
    }
}
