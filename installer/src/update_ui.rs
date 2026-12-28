use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetStockObject, HBRUSH, HFONT, InvalidateRect, NULL_BRUSH, PAINTSTRUCT, SRCCOPY,
    SelectObject, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_OWNERDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GWLP_USERDATA, HICON,
    IDC_ARROW, IsDialogMessageW, KillTimer, LoadCursorW, MSG, MoveWindow, PostMessageW,
    PostQuitMessage, RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WM_APP, WM_CLOSE, WM_COMMAND,
    WM_CREATE, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND, WM_KEYDOWN,
    WM_NCDESTROY, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VSCROLL,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn SetFocus(hWnd: HWND) -> HWND;
}

use crate::win;

const SS_LEFT: u32 = 0x0000;
const SS_RIGHT: u32 = 0x0002;
const SS_PATHELLIPSIS: u32 = 0x8000;

const ES_LEFT: u32 = 0x0000;
const ES_MULTILINE: u32 = 0x0004;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_READONLY: u32 = 0x0800;

const WM_CTLCOLOREDIT: u32 = 0x0133;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;

const CLASS_NAME: &str = "GtaviUpdateProgressWnd";
const TITLE: &str = "Grand Theft Auto VI • Atualização";

const WM_APP_PROGRESS: u32 = WM_APP + 10;
const WM_APP_CLOSE: u32 = WM_APP + 11;
const WM_APP_NOTICE: u32 = WM_APP + 12;
const TIMER_ANIM: usize = 1;

const IDC_EDT_NOTES: isize = 200;
const IDC_BTN_SECONDARY: isize = 201;
const IDC_BTN_PRIMARY: isize = 202;
const BN_CLICKED: u16 = 0;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;

const CLIENT_W: i32 = 540;
const CLIENT_H_PROMPT: i32 = 372;
const CLIENT_H_PROGRESS: i32 = 230;
const CLIENT_H_NOTICE: i32 = 262;

/// Visual semantic tone used when presenting completion or status inside the AndCity update modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeTone {
    Success,
    Info,
    Warn,
    Error,
}

impl NoticeTone {
    fn accent_rgb(self) -> win::ui::Rgb {
        match self {
            Self::Success => win::ui::RGB_MINT,
            Self::Info => win::ui::RGB_CYAN,
            Self::Warn => win::ui::RGB_AMBER,
            Self::Error => win::ui::RGB_DANGER,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialogMode {
    Prompt,
    Progress,
    Notice,
}

#[derive(Debug, Clone)]
pub(crate) struct PromptInfo {
    pub current: String,
    pub new_ver: String,
    pub size_text: String,
    pub notes: String,
}

#[derive(Debug, Clone)]
pub(crate) struct NoticeInfo {
    pub subtitle: String,
    pub heading: String,
    pub body: String,
    pub button_label: String,
    pub tone: NoticeTone,
}

/// Snapshot rendered inside the interactive update progress dialog.
#[derive(Debug, Clone)]
pub(crate) struct ProgressSnapshot {
    pub permille: u32,
    pub can_cancel: bool,
    pub phase: String,
    pub stats: String,
    pub detail: String,
}

impl Default for ProgressSnapshot {
    fn default() -> Self {
        Self {
            permille: 0,
            can_cancel: true,
            phase: "Preparando atualização...".to_owned(),
            stats: "0%".to_owned(),
            detail: "Conectando ao GitHub...".to_owned(),
        }
    }
}

struct WindowState {
    dpi: u32,
    mode: DialogMode,
    subtitle: String,
    progress_subtitle: String,
    prompt: Option<PromptInfo>,
    notice: Option<NoticeInfo>,
    shared: Arc<Mutex<ProgressSnapshot>>,
    pending_notice: Arc<Mutex<Option<NoticeInfo>>>,
    cancelled: Arc<AtomicBool>,
    can_cancel: Arc<AtomicBool>,
    decision_tx: Mutex<Option<mpsc::Sender<bool>>>,
    notice_tx: Mutex<Option<mpsc::Sender<()>>>,
    sweep_tick: u32,
    hicon: HICON,
    font_small: HFONT,
    font_regular: HFONT,
    font_bold: HFONT,
    font_title: HFONT,
    font_subtitle: HFONT,
    bg_brush: HBRUSH,
    input_brush: HBRUSH,
    edt_notes: HWND,
    lbl_phase: HWND,
    lbl_stats: HWND,
    lbl_detail: HWND,
    btn_secondary: HWND,
    btn_primary: HWND,
}

struct CreateParams {
    mode: DialogMode,
    subtitle: String,
    progress_subtitle: String,
    prompt: Option<PromptInfo>,
    notice: Option<NoticeInfo>,
    shared: Arc<Mutex<ProgressSnapshot>>,
    pending_notice: Arc<Mutex<Option<NoticeInfo>>>,
    cancelled: Arc<AtomicBool>,
    can_cancel: Arc<AtomicBool>,
    decision_tx: Option<mpsc::Sender<bool>>,
    notice_tx: Option<mpsc::Sender<()>>,
}

/// Handle to the active Win32 AndCity update modal running on its own message-loop thread.
/// Supports transitioning seamlessly inside one window from Prompt -> Progress -> Notice/Completion.
pub(crate) struct ProgressDialog {
    hwnd_raw: isize,
    shared: Arc<Mutex<ProgressSnapshot>>,
    pending_notice: Arc<Mutex<Option<NoticeInfo>>>,
    cancelled: Arc<AtomicBool>,
    can_cancel: Arc<AtomicBool>,
    decision_rx: Option<mpsc::Receiver<bool>>,
    notice_rx: Option<mpsc::Receiver<()>>,
    thread: Option<JoinHandle<()>>,
    last_post: Mutex<(u32, Instant, String)>,
}

/// Normalizes Unix/Mac line endings to CRLF for Win32 multiline READONLY EDIT controls and
/// provides a clean Portuguese fallback when release notes are empty.
pub(crate) fn format_release_notes(notes: &str) -> String {
    let trimmed = notes.trim();
    if trimmed.is_empty() {
        return "Correções gerais de estabilidade, desempenho e compatibilidade do AndCity."
            .to_owned();
    }
    let normalized = trimmed.replace("\r\n", "\n").replace('\r', "\n");
    normalized.replace('\n', "\r\n")
}

/// Shows the themed AndCity post-update completion modal and blocks until the user clicks "Iniciar GTA VI".
pub fn show_updated_modal(new_tag: &str) {
    show_notice_modal(
        &format!("AndCity • Atualizado para {new_tag}"),
        "Atualização concluída com sucesso!",
        &format!(
            "O Grand Theft Auto VI foi atualizado para a versão {new_tag}.\n\nSeus saves, perfis, avatares e configurações em home\\ foram preservados."
        ),
        "Iniciar GTA VI",
        NoticeTone::Success,
    );
}

/// Shows a themed status or informational notice inside the AndCity update modal window.
pub fn show_notice_modal(
    subtitle: &str,
    heading: &str,
    body: &str,
    button_label: &str,
    tone: NoticeTone,
) {
    let info = NoticeInfo {
        subtitle: subtitle.to_owned(),
        heading: heading.to_owned(),
        body: body.to_owned(),
        button_label: button_label.to_owned(),
        tone,
    };
    let shared = Arc::new(Mutex::new(ProgressSnapshot::default()));
    let pending_notice = Arc::new(Mutex::new(None));
    let cancelled = Arc::new(AtomicBool::new(false));
    let can_cancel = Arc::new(AtomicBool::new(false));
    let (hwnd_tx, hwnd_rx) = mpsc::channel::<isize>();
    let (done_tx, done_rx) = mpsc::channel::<()>();

    let thread = std::thread::Builder::new()
        .name("gtavi-update-notice".to_owned())
        .spawn(move || {
            run_ui_thread(
                DialogMode::Notice,
                info.subtitle.clone(),
                info.subtitle.clone(),
                None,
                Some(info),
                shared,
                pending_notice,
                cancelled,
                can_cancel,
                None,
                Some(done_tx),
                hwnd_tx,
            );
        });

    if let Ok(t) = thread {
        let _ = hwnd_rx.recv_timeout(Duration::from_secs(3));
        let _ = done_rx.recv();
        let _ = t.join();
    }
}

impl ProgressDialog {
    pub(crate) fn spawn_prompt(
        current_ver: &str,
        new_ver: &str,
        size_text: &str,
        notes: &str,
    ) -> Option<Self> {
        let prompt = PromptInfo {
            current: current_ver.to_owned(),
            new_ver: new_ver.to_owned(),
            size_text: size_text.to_owned(),
            notes: format_release_notes(notes),
        };
        Self::spawn_internal(
            DialogMode::Prompt,
            format!("AndCity • Nova atualização ({new_ver})"),
            format!("AndCity • Atualizando {current_ver} -> {new_ver}"),
            Some(prompt),
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn spawn(current_ver: &str, new_ver: &str) -> Option<Self> {
        let sub = format!("AndCity • Atualizando {current_ver} -> {new_ver}");
        Self::spawn_internal(DialogMode::Progress, sub.clone(), sub, None)
    }

    fn spawn_internal(
        mode: DialogMode,
        subtitle: String,
        progress_subtitle: String,
        prompt: Option<PromptInfo>,
    ) -> Option<Self> {
        let shared = Arc::new(Mutex::new(ProgressSnapshot::default()));
        let pending_notice = Arc::new(Mutex::new(None));
        let cancelled = Arc::new(AtomicBool::new(false));
        let can_cancel = Arc::new(AtomicBool::new(true));

        let shared_w = Arc::clone(&shared);
        let pending_w = Arc::clone(&pending_notice);
        let cancelled_w = Arc::clone(&cancelled);
        let can_cancel_w = Arc::clone(&can_cancel);
        let (tx, rx) = mpsc::channel::<isize>();
        let (decision_tx, decision_rx) = mpsc::channel::<bool>();
        let (notice_tx, notice_rx) = mpsc::channel::<()>();

        let thread = std::thread::Builder::new()
            .name("gtavi-update-ui".to_owned())
            .spawn(move || {
                run_ui_thread(
                    mode,
                    subtitle,
                    progress_subtitle,
                    prompt,
                    None,
                    shared_w,
                    pending_w,
                    cancelled_w,
                    can_cancel_w,
                    Some(decision_tx),
                    Some(notice_tx),
                    tx,
                );
            })
            .ok()?;

        let hwnd_raw = rx.recv_timeout(Duration::from_secs(3)).ok().filter(|&h| h != 0)?;
        Some(Self {
            hwnd_raw,
            shared,
            pending_notice,
            cancelled,
            can_cancel,
            decision_rx: Some(decision_rx),
            notice_rx: Some(notice_rx),
            thread: Some(thread),
            last_post: Mutex::new((u32::MAX, Instant::now() - Duration::from_secs(1), String::new())),
        })
    }

    /// Blocks until the user clicks "Atualizar agora" (returns `true` and keeps the window open in
    /// Progress mode) or declines / closes the modal (returns `false` and closes the window).
    pub(crate) fn wait_for_decision(&mut self) -> bool {
        let Some(rx) = self.decision_rx.take() else {
            return false;
        };
        let accepted = rx.recv().unwrap_or(false);
        if !accepted {
            self.hwnd_raw = 0;
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
        accepted
    }

    pub(crate) fn cancel_flag(&self) -> &Arc<AtomicBool> {
        &self.cancelled
    }

    pub(crate) fn set_progress(
        &self,
        permille: u32,
        can_cancel: bool,
        phase: impl Into<String>,
        stats: impl Into<String>,
        detail: impl Into<String>,
        force: bool,
    ) {
        let phase = phase.into();
        let stats = stats.into();
        let detail = detail.into();
        let clamped = permille.min(1000);
        self.can_cancel.store(can_cancel, Ordering::SeqCst);

        let now = Instant::now();
        let should_post = {
            let mut last = self.last_post.lock().unwrap();
            let elapsed = now.duration_since(last.1) >= Duration::from_millis(75);
            let changed_phase = last.2 != phase;
            let changed_pct = last.0 != clamped;
            if force || changed_phase || (changed_pct && elapsed) || (elapsed && clamped == last.0) {
                last.0 = clamped;
                last.1 = now;
                last.2 = phase.clone();
                true
            } else {
                false
            }
        };

        {
            let mut guard = self.shared.lock().unwrap();
            guard.permille = clamped;
            guard.can_cancel = can_cancel;
            guard.phase = phase;
            guard.stats = stats;
            guard.detail = detail;
        }

        if should_post && self.hwnd_raw != 0 {
            unsafe {
                PostMessageW(self.hwnd_raw as HWND, WM_APP_PROGRESS, 0, 0);
            }
        }
    }

    /// Transitions the already-open modal window seamlessly into Notice mode and waits for dismissal.
    pub(crate) fn finish_with_notice_and_wait(
        mut self,
        subtitle: &str,
        heading: &str,
        body: &str,
        button_label: &str,
        tone: NoticeTone,
    ) {
        if self.hwnd_raw == 0 {
            show_notice_modal(subtitle, heading, body, button_label, tone);
            return;
        }
        {
            let mut guard = self.pending_notice.lock().unwrap();
            *guard = Some(NoticeInfo {
                subtitle: subtitle.to_owned(),
                heading: heading.to_owned(),
                body: body.to_owned(),
                button_label: button_label.to_owned(),
                tone,
            });
        }
        unsafe {
            PostMessageW(self.hwnd_raw as HWND, WM_APP_NOTICE, 0, 0);
        }
        if let Some(rx) = self.notice_rx.take() {
            let _ = rx.recv();
        }
        self.hwnd_raw = 0;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    pub(crate) fn close(mut self) {
        if self.hwnd_raw != 0 {
            unsafe {
                PostMessageW(self.hwnd_raw as HWND, WM_APP_CLOSE, 0, 0);
            }
            self.hwnd_raw = 0;
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for ProgressDialog {
    fn drop(&mut self) {
        if self.hwnd_raw != 0 {
            unsafe {
                PostMessageW(self.hwnd_raw as HWND, WM_APP_CLOSE, 0, 0);
            }
            self.hwnd_raw = 0;
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn state_from_hwnd<'a>(hwnd: HWND) -> Option<&'a mut WindowState> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState };
    (!ptr.is_null()).then(|| unsafe { &mut *ptr })
}

fn client_height_for_mode(mode: DialogMode) -> i32 {
    match mode {
        DialogMode::Prompt => CLIENT_H_PROMPT,
        DialogMode::Progress => CLIENT_H_PROGRESS,
        DialogMode::Notice => CLIENT_H_NOTICE,
    }
}

fn resize_window_to_client(hwnd: HWND, client_h_96: i32, dpi: u32, preserve_center: bool) {
    unsafe {
        let want_cw = win::ui::scale(CLIENT_W, dpi);
        let want_ch = win::ui::scale(client_h_96, dpi);
        let mut wr: RECT = std::mem::zeroed();
        let mut cr: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut wr);
        GetClientRect(hwnd, &mut cr);
        let frame_w = ((wr.right - wr.left) - (cr.right - cr.left)).max(0);
        let frame_h = ((wr.bottom - wr.top) - (cr.bottom - cr.top)).max(0);
        let new_w = want_cw + frame_w;
        let new_h = want_ch + frame_h;
        let scr_w = GetSystemMetrics(SM_CXSCREEN).max(new_w + 40);
        let scr_h = GetSystemMetrics(SM_CYSCREEN).max(new_h + 40);
        let (nx, ny) = if preserve_center {
            let cx = (wr.left + wr.right) / 2;
            let cy = (wr.top + wr.bottom) / 2;
            (
                (cx - new_w / 2).clamp(16, (scr_w - new_w - 16).max(16)),
                (cy - new_h / 2).clamp(16, (scr_h - new_h - 16).max(16)),
            )
        } else {
            (((scr_w - new_w) / 2).max(20), ((scr_h - new_h) / 2).max(20))
        };
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            nx,
            ny,
            new_w,
            new_h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn layout_for_mode(hwnd: HWND, st: &mut WindowState, preserve_center: bool) {
    let dpi = st.dpi;
    resize_window_to_client(hwnd, client_height_for_mode(st.mode), dpi, preserve_center);

    let show = |h: HWND, visible: bool| unsafe {
        ShowWindow(h, if visible { SW_SHOW } else { SW_HIDE });
    };

    match st.mode {
        DialogMode::Prompt => {
            show(st.edt_notes, true);
            show(st.lbl_phase, false);
            show(st.lbl_detail, false);
            show(st.lbl_stats, false);
            show(st.btn_secondary, true);
            show(st.btn_primary, true);
            win::ui::set_enabled(st.btn_secondary, true);
            win::ui::set_enabled(st.btn_primary, true);
            win::ui::set_text(st.btn_secondary, "Agora não");
            win::ui::set_text(st.btn_primary, "Atualizar agora");
            unsafe {
                MoveWindow(
                    st.btn_secondary,
                    win::ui::scale(236, dpi),
                    win::ui::scale(324, dpi),
                    win::ui::scale(124, dpi),
                    win::ui::scale(32, dpi),
                    1,
                );
                MoveWindow(
                    st.btn_primary,
                    win::ui::scale(370, dpi),
                    win::ui::scale(324, dpi),
                    win::ui::scale(150, dpi),
                    win::ui::scale(32, dpi),
                    1,
                );
                SetFocus(st.btn_primary);
            }
        }
        DialogMode::Progress => {
            show(st.edt_notes, false);
            show(st.lbl_phase, true);
            show(st.lbl_detail, true);
            show(st.lbl_stats, true);
            show(st.btn_secondary, true);
            show(st.btn_primary, false);
            unsafe {
                MoveWindow(
                    st.btn_secondary,
                    win::ui::scale(406, dpi),
                    win::ui::scale(184, dpi),
                    win::ui::scale(114, dpi),
                    win::ui::scale(30, dpi),
                    1,
                );
            }
            sync_progress_controls(hwnd, st);
        }
        DialogMode::Notice => {
            show(st.edt_notes, false);
            show(st.lbl_phase, false);
            show(st.lbl_detail, false);
            show(st.lbl_stats, false);
            show(st.btn_secondary, false);
            show(st.btn_primary, true);
            win::ui::set_enabled(st.btn_primary, true);
            let label = st
                .notice
                .as_ref()
                .map(|n| n.button_label.as_str())
                .unwrap_or("OK");
            win::ui::set_text(st.btn_primary, label);
            unsafe {
                MoveWindow(
                    st.btn_primary,
                    win::ui::scale(360, dpi),
                    win::ui::scale(214, dpi),
                    win::ui::scale(160, dpi),
                    win::ui::scale(32, dpi),
                    1,
                );
                SetFocus(st.btn_primary);
            }
        }
    }

    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
}

fn init_window_controls(hwnd: HWND, params: Box<CreateParams>) {
    win::ui::enable_dark_titlebar(hwnd);
    let dpi = win::ui::window_dpi(hwnd);
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let hicon = win::ui::load_app_icon_sized(hinstance, win::ui::scale(42, dpi));
    let font_small = win::ui::create_font(win::ui::scale(13, dpi), 400, "Bahnschrift");
    let font_regular = win::ui::create_font(win::ui::scale(14, dpi), 400, "Bahnschrift");
    let font_bold = win::ui::create_font(win::ui::scale(15, dpi), 700, "Bahnschrift");
    let font_title = win::ui::create_font(win::ui::scale(22, dpi), 700, "Bahnschrift");
    let font_subtitle = win::ui::create_font(win::ui::scale(13, dpi), 400, "Bahnschrift");
    let bg_brush = unsafe { CreateSolidBrush(win::ui::COLOR_BG) };
    let input_brush = unsafe { CreateSolidBrush(win::ui::COLOR_INPUT) };

    let snap = params.shared.lock().unwrap().clone();
    let notes_text = params
        .prompt
        .as_ref()
        .map(|p| p.notes.as_str())
        .unwrap_or("");

    let edt_notes = win::ui::create_child(
        hwnd,
        "EDIT",
        notes_text,
        WS_CHILD | WS_TABSTOP | WS_VSCROLL | ES_LEFT | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY,
        0,
        28,
        202,
        484,
        104,
        IDC_EDT_NOTES,
        dpi,
        font_small,
    );

    let lbl_phase = win::ui::create_child(
        hwnd,
        "STATIC",
        &snap.phase,
        WS_CHILD | SS_LEFT,
        0,
        20,
        88,
        500,
        22,
        0,
        dpi,
        font_bold,
    );

    let lbl_detail = win::ui::create_child(
        hwnd,
        "STATIC",
        &snap.detail,
        WS_CHILD | SS_LEFT | SS_PATHELLIPSIS,
        0,
        20,
        148,
        320,
        20,
        0,
        dpi,
        font_regular,
    );

    let lbl_stats = win::ui::create_child(
        hwnd,
        "STATIC",
        &snap.stats,
        WS_CHILD | SS_RIGHT,
        0,
        344,
        148,
        176,
        20,
        0,
        dpi,
        font_bold,
    );

    let btn_secondary = win::ui::create_child(
        hwnd,
        "BUTTON",
        "Cancelar",
        WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        406,
        184,
        114,
        30,
        IDC_BTN_SECONDARY,
        dpi,
        font_bold,
    );

    let btn_primary = win::ui::create_child(
        hwnd,
        "BUTTON",
        "Atualizar agora",
        WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        370,
        324,
        150,
        32,
        IDC_BTN_PRIMARY,
        dpi,
        font_bold,
    );

    let mut st = Box::new(WindowState {
        dpi,
        mode: params.mode,
        subtitle: params.subtitle,
        progress_subtitle: params.progress_subtitle,
        prompt: params.prompt,
        notice: params.notice,
        shared: params.shared,
        pending_notice: params.pending_notice,
        cancelled: params.cancelled,
        can_cancel: params.can_cancel,
        decision_tx: Mutex::new(params.decision_tx),
        notice_tx: Mutex::new(params.notice_tx),
        sweep_tick: 0,
        hicon,
        font_small,
        font_regular,
        font_bold,
        font_title,
        font_subtitle,
        bg_brush,
        input_brush,
        edt_notes,
        lbl_phase,
        lbl_stats,
        lbl_detail,
        btn_secondary,
        btn_primary,
    });

    layout_for_mode(hwnd, &mut st, false);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(st) as isize);
        SetTimer(hwnd, TIMER_ANIM, 75, None);
    }
}

fn progress_bar_rect(dpi: u32) -> RECT {
    RECT {
        left: win::ui::scale(20, dpi),
        top: win::ui::scale(116, dpi),
        right: win::ui::scale(520, dpi),
        bottom: win::ui::scale(140, dpi),
    }
}

fn sync_progress_controls(hwnd: HWND, st: &WindowState) {
    let snap = st.shared.lock().unwrap().clone();
    win::ui::set_text(st.lbl_phase, &snap.phase);
    win::ui::set_text(st.lbl_detail, &snap.detail);
    win::ui::set_text(st.lbl_stats, &snap.stats);

    let cancel_pressed = st.cancelled.load(Ordering::Relaxed);
    let allow_cancel = snap.can_cancel && !cancel_pressed;
    win::ui::set_enabled(st.btn_secondary, allow_cancel);
    if !snap.can_cancel {
        win::ui::set_text(st.btn_secondary, "Aplicando...");
    } else if cancel_pressed {
        win::ui::set_text(st.btn_secondary, "Cancelando...");
    } else {
        win::ui::set_text(st.btn_secondary, "Cancelar");
    }
    let pb = progress_bar_rect(st.dpi);
    unsafe {
        InvalidateRect(hwnd, &pb, 0);
    }
}

fn complete_decision(st: &WindowState, accepted: bool) {
    if let Some(tx) = st.decision_tx.lock().unwrap().take() {
        let _ = tx.send(accepted);
    }
}

fn complete_notice(st: &WindowState) {
    if let Some(tx) = st.notice_tx.lock().unwrap().take() {
        let _ = tx.send(());
    }
}

fn handle_accept_update(hwnd: HWND, st: &mut WindowState) {
    st.mode = DialogMode::Progress;
    st.subtitle = st.progress_subtitle.clone();
    layout_for_mode(hwnd, st, true);
    complete_decision(st, true);
}

fn handle_decline_or_close(hwnd: HWND, st: &WindowState) {
    match st.mode {
        DialogMode::Prompt => {
            complete_decision(st, false);
            unsafe {
                let _ = KillTimer(hwnd, TIMER_ANIM);
                DestroyWindow(hwnd);
            }
        }
        DialogMode::Progress => {
            request_cancel(st);
        }
        DialogMode::Notice => {
            complete_notice(st);
            unsafe {
                let _ = KillTimer(hwnd, TIMER_ANIM);
                DestroyWindow(hwnd);
            }
        }
    }
}

fn request_cancel(st: &WindowState) {
    if !st.can_cancel.load(Ordering::SeqCst) {
        return;
    }
    st.cancelled.store(true, Ordering::SeqCst);
    win::ui::set_enabled(st.btn_secondary, false);
    win::ui::set_text(st.btn_secondary, "Cancelando...");
    win::ui::set_text(st.lbl_phase, "Cancelando atualização...");
    win::ui::set_text(st.lbl_detail, "Encerrando transferência em andamento...");
}

unsafe fn draw_card_accent_bar(hdc: windows_sys::Win32::Graphics::Gdi::HDC, card: &RECT, rgb: win::ui::Rgb, dpi: u32) {
    let w = win::ui::scale(4, dpi).max(2);
    let pad = win::ui::scale(6, dpi);
    let bar = RECT {
        left: card.left + win::ui::scale(3, dpi),
        top: card.top + pad,
        right: card.left + win::ui::scale(3, dpi) + w,
        bottom: card.bottom - pad,
    };
    unsafe {
        let b = CreateSolidBrush(win::ui::rgb_to_colorref(rgb));
        FillRect(hdc, &bar, b);
        DeleteObject(b);
    }
}

unsafe fn draw_text_line(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    font: HFONT,
    color: u32,
    text: &str,
    rc: RECT,
    flags: u32,
) {
    let wt = win::to_wide(text);
    let mut r = rc;
    unsafe {
        let old = SelectObject(hdc, font);
        SetTextColor(hdc, color);
        DrawTextW(hdc, wt.as_ptr(), -1, &mut r, flags);
        SelectObject(hdc, old);
    }
}

fn paint_window(hwnd: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, rc.right.max(1), rc.bottom.max(1));
        let old = SelectObject(mem, bmp);

        if let Some(st) = state_from_hwnd(hwnd) {
            let dpi = st.dpi;
            FillRect(mem, &rc, st.bg_brush);
            let banner_h = win::ui::scale(72, dpi);
            let stripe_h = win::ui::scale(3, dpi);
            win::ui::draw_header_banner(
                mem,
                rc.right,
                banner_h,
                stripe_h,
                st.hicon,
                "GRAND THEFT AUTO VI",
                &st.subtitle,
                st.font_title,
                st.font_subtitle,
                dpi,
            );
            SetBkMode(mem, TRANSPARENT as i32);

            match st.mode {
                DialogMode::Prompt => {
                    let summary_rc = RECT {
                        left: win::ui::scale(20, dpi),
                        top: win::ui::scale(88, dpi),
                        right: win::ui::scale(520, dpi),
                        bottom: win::ui::scale(164, dpi),
                    };
                    win::ui::draw_rounded_card(
                        mem,
                        &summary_rc,
                        win::ui::scale(8, dpi),
                        win::ui::RGB_CARD,
                        win::ui::RGB_BORDER_HI,
                    );
                    draw_card_accent_bar(mem, &summary_rc, win::ui::RGB_PINK, dpi);

                    draw_text_line(
                        mem,
                        st.font_bold,
                        win::ui::COLOR_TEXT,
                        "Nova atualização do AndCity pronta para instalar",
                        RECT {
                            left: win::ui::scale(34, dpi),
                            top: win::ui::scale(95, dpi),
                            right: win::ui::scale(506, dpi),
                            bottom: win::ui::scale(116, dpi),
                        },
                        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );

                    if let Some(ref p) = st.prompt {
                        let ver_line = format!(
                            "Versão atual: {}   •   Nova: {}   •   Tamanho: {}",
                            p.current, p.new_ver, p.size_text
                        );
                        draw_text_line(
                            mem,
                            st.font_regular,
                            win::ui::rgb_to_colorref(win::ui::RGB_CYAN),
                            &ver_line,
                            RECT {
                                left: win::ui::scale(34, dpi),
                                top: win::ui::scale(118, dpi),
                                right: win::ui::scale(506, dpi),
                                bottom: win::ui::scale(137, dpi),
                            },
                            DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                        );
                    }

                    draw_text_line(
                        mem,
                        st.font_small,
                        win::ui::COLOR_MINT,
                        "Seus saves, perfis e configurações em home\\ serão preservados.",
                        RECT {
                            left: win::ui::scale(34, dpi),
                            top: win::ui::scale(139, dpi),
                            right: win::ui::scale(506, dpi),
                            bottom: win::ui::scale(158, dpi),
                        },
                        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );

                    draw_text_line(
                        mem,
                        st.font_bold,
                        win::ui::COLOR_LABEL,
                        "Novidades desta atualização:",
                        RECT {
                            left: win::ui::scale(20, dpi),
                            top: win::ui::scale(172, dpi),
                            right: win::ui::scale(520, dpi),
                            bottom: win::ui::scale(192, dpi),
                        },
                        DT_LEFT | DT_SINGLELINE | DT_NOPREFIX,
                    );

                    let notes_rc = RECT {
                        left: win::ui::scale(20, dpi),
                        top: win::ui::scale(195, dpi),
                        right: win::ui::scale(520, dpi),
                        bottom: win::ui::scale(312, dpi),
                    };
                    win::ui::draw_rounded_card(
                        mem,
                        &notes_rc,
                        win::ui::scale(8, dpi),
                        win::ui::RGB_INPUT,
                        win::ui::RGB_BORDER,
                    );
                }
                DialogMode::Progress => {
                    let snap = st.shared.lock().unwrap().clone();
                    let pct_str = format!("{}%", snap.permille / 10);
                    let pb = progress_bar_rect(dpi);
                    win::ui::draw_gradient_progress(
                        mem,
                        &pb,
                        snap.permille,
                        Some(st.sweep_tick),
                        st.font_bold,
                        &pct_str,
                        dpi,
                    );
                }
                DialogMode::Notice => {
                    if let Some(ref n) = st.notice {
                        let card_rc = RECT {
                            left: win::ui::scale(20, dpi),
                            top: win::ui::scale(90, dpi),
                            right: win::ui::scale(520, dpi),
                            bottom: win::ui::scale(202, dpi),
                        };
                        let accent = n.tone.accent_rgb();
                        win::ui::draw_rounded_card(
                            mem,
                            &card_rc,
                            win::ui::scale(8, dpi),
                            win::ui::RGB_CARD,
                            accent,
                        );
                        draw_card_accent_bar(mem, &card_rc, accent, dpi);

                        draw_text_line(
                            mem,
                            st.font_bold,
                            win::ui::rgb_to_colorref(accent),
                            &n.heading,
                            RECT {
                                left: win::ui::scale(36, dpi),
                                top: win::ui::scale(100, dpi),
                                right: win::ui::scale(506, dpi),
                                bottom: win::ui::scale(124, dpi),
                            },
                            DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                        );

                        draw_text_line(
                            mem,
                            st.font_regular,
                            win::ui::COLOR_TEXT,
                            &n.body,
                            RECT {
                                left: win::ui::scale(36, dpi),
                                top: win::ui::scale(128, dpi),
                                right: win::ui::scale(504, dpi),
                                bottom: win::ui::scale(196, dpi),
                            },
                            DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
                        );
                    }
                }
            }
        }

        BitBlt(dc, 0, 0, rc.right, rc.bottom, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
        EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = unsafe {
                &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW)
            };
            if !cs.lpCreateParams.is_null() {
                let params = unsafe { Box::from_raw(cs.lpCreateParams as *mut CreateParams) };
                init_window_controls(hwnd, params);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_window(hwnd);
            0
        }
        WM_TIMER => {
            if let Some(st) = state_from_hwnd(hwnd)
                && st.mode == DialogMode::Progress
            {
                st.sweep_tick = st.sweep_tick.wrapping_add(1);
                let pb = progress_bar_rect(st.dpi);
                unsafe {
                    InvalidateRect(hwnd, &pb, 0);
                }
            }
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let hdc = wparam as windows_sys::Win32::Graphics::Gdi::HDC;
            let ctrl = lparam as HWND;
            if let Some(st) = state_from_hwnd(hwnd) {
                unsafe {
                    if ctrl == st.edt_notes {
                        SetBkColor(hdc, win::ui::COLOR_INPUT);
                        SetTextColor(hdc, win::ui::COLOR_TEXT);
                        return st.input_brush as isize;
                    }
                    SetBkColor(hdc, win::ui::COLOR_BG);
                    if ctrl == st.lbl_detail {
                        SetTextColor(hdc, win::ui::COLOR_MUTED);
                    } else if ctrl == st.lbl_stats {
                        SetTextColor(hdc, win::ui::COLOR_AMBER);
                    } else {
                        SetTextColor(hdc, win::ui::COLOR_TEXT);
                    }
                }
                return st.bg_brush as isize;
            }
            unsafe { GetStockObject(NULL_BRUSH as i32) as isize }
        }
        WM_DRAWITEM => {
            let dis = unsafe { &*(lparam as *const DRAWITEMSTRUCT) };
            if let Some(st) = state_from_hwnd(hwnd) {
                if dis.CtlID == IDC_BTN_PRIMARY as u32 {
                    let label = match st.mode {
                        DialogMode::Prompt => "Atualizar agora",
                        DialogMode::Notice => st
                            .notice
                            .as_ref()
                            .map(|n| n.button_label.as_str())
                            .unwrap_or("OK"),
                        DialogMode::Progress => "Atualizando...",
                    };
                    unsafe {
                        win::ui::draw_owner_button(dis, label, true, st.font_bold, st.dpi);
                    }
                    return 1;
                }
                if dis.CtlID == IDC_BTN_SECONDARY as u32 {
                    let label = match st.mode {
                        DialogMode::Prompt => "Agora não",
                        DialogMode::Progress => {
                            if !st.can_cancel.load(Ordering::Relaxed) {
                                "Aplicando..."
                            } else if st.cancelled.load(Ordering::Relaxed) {
                                "Cancelando..."
                            } else {
                                "Cancelar"
                            }
                        }
                        DialogMode::Notice => "Fechar",
                    };
                    unsafe {
                        win::ui::draw_owner_button(dis, label, false, st.font_bold, st.dpi);
                    }
                    return 1;
                }
            }
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as isize;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            if code == BN_CLICKED
                && let Some(st) = state_from_hwnd(hwnd)
            {
                match id {
                    IDC_BTN_PRIMARY => match st.mode {
                        DialogMode::Prompt => handle_accept_update(hwnd, st),
                        DialogMode::Notice => handle_decline_or_close(hwnd, st),
                        DialogMode::Progress => {}
                    },
                    IDC_BTN_SECONDARY => handle_decline_or_close(hwnd, st),
                    _ => {}
                }
            }
            0
        }
        WM_APP_PROGRESS => {
            if let Some(st) = state_from_hwnd(hwnd)
                && st.mode == DialogMode::Progress
            {
                sync_progress_controls(hwnd, st);
            }
            0
        }
        WM_APP_NOTICE => {
            if let Some(st) = state_from_hwnd(hwnd) {
                let next = st.pending_notice.lock().unwrap().take();
                if let Some(info) = next {
                    st.subtitle = info.subtitle.clone();
                    st.notice = Some(info);
                    st.mode = DialogMode::Notice;
                    layout_for_mode(hwnd, st, true);
                }
            }
            0
        }
        WM_APP_CLOSE => {
            unsafe {
                let _ = KillTimer(hwnd, TIMER_ANIM);
                DestroyWindow(hwnd);
            }
            0
        }
        WM_CLOSE => {
            if let Some(st) = state_from_hwnd(hwnd) {
                handle_decline_or_close(hwnd, st);
            }
            0
        }
        WM_DESTROY => {
            if let Some(st) = state_from_hwnd(hwnd) {
                complete_decision(st, false);
                complete_notice(st);
            }
            unsafe {
                let _ = KillTimer(hwnd, TIMER_ANIM);
                PostQuitMessage(0);
            }
            0
        }
        WM_NCDESTROY => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState };
            if !ptr.is_null() {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let st = Box::from_raw(ptr);
                    DeleteObject(st.font_small);
                    DeleteObject(st.font_regular);
                    DeleteObject(st.font_bold);
                    DeleteObject(st.font_title);
                    DeleteObject(st.font_subtitle);
                    DeleteObject(st.bg_brush);
                    DeleteObject(st.input_brush);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[allow(clippy::too_many_arguments)]
fn run_ui_thread(
    mode: DialogMode,
    subtitle: String,
    progress_subtitle: String,
    prompt: Option<PromptInfo>,
    notice: Option<NoticeInfo>,
    shared: Arc<Mutex<ProgressSnapshot>>,
    pending_notice: Arc<Mutex<Option<NoticeInfo>>>,
    cancelled: Arc<AtomicBool>,
    can_cancel: Arc<AtomicBool>,
    decision_tx: Option<mpsc::Sender<bool>>,
    notice_tx: Option<mpsc::Sender<()>>,
    tx: mpsc::Sender<isize>,
) {
    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let cls = win::to_wide(CLASS_NAME);
        let title = win::to_wide(TITLE);
        let hicon = win::ui::load_app_icon(hinstance);

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: hicon,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: CreateSolidBrush(win::ui::COLOR_BG),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: hicon,
        };
        let _ = RegisterClassExW(&wc);

        let scr_w = GetSystemMetrics(SM_CXSCREEN);
        let scr_h = GetSystemMetrics(SM_CYSCREEN);
        let init_w = 556;
        let init_h = client_height_for_mode(mode) + 39;
        let x = ((scr_w - init_w) / 2).max(40);
        let y = ((scr_h - init_h) / 2).max(40);

        let params = Box::into_raw(Box::new(CreateParams {
            mode,
            subtitle,
            progress_subtitle,
            prompt,
            notice,
            shared,
            pending_notice,
            cancelled,
            can_cancel,
            decision_tx,
            notice_tx,
        }));

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
            x,
            y,
            init_w,
            init_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            params.cast(),
        );
        if hwnd.is_null() {
            let boxed = Box::from_raw(params);
            if let Some(dtx) = boxed.decision_tx {
                let _ = dtx.send(false);
            }
            if let Some(ntx) = boxed.notice_tx {
                let _ = ntx.send(());
            }
            let _ = tx.send(0);
            return;
        }

        if let Some(st) = state_from_hwnd(hwnd) {
            resize_window_to_client(hwnd, client_height_for_mode(st.mode), st.dpi, false);
        }

        ShowWindow(hwnd, SW_SHOW);
        let _ = tx.send(hwnd as isize);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_KEYDOWN {
                if msg.wParam == VK_ESCAPE {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    continue;
                }
                if msg.wParam == VK_RETURN
                    && let Some(st) = state_from_hwnd(hwnd)
                {
                    match st.mode {
                        DialogMode::Prompt if msg.hwnd != st.btn_secondary => {
                            PostMessageW(hwnd, WM_COMMAND, IDC_BTN_PRIMARY as usize, 0);
                            continue;
                        }
                        DialogMode::Notice => {
                            PostMessageW(hwnd, WM_COMMAND, IDC_BTN_PRIMARY as usize, 0);
                            continue;
                        }
                        _ => {}
                    }
                }
            }
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_release_notes_normalizes_line_endings_and_handles_empty() {
        assert_eq!(
            format_release_notes(""),
            "Correções gerais de estabilidade, desempenho e compatibilidade do AndCity."
        );
        assert_eq!(
            format_release_notes("  - Item 1\n- Item 2\r\n- Item 3\r  "),
            "- Item 1\r\n- Item 2\r\n- Item 3"
        );
    }

    #[test]
    fn mode_heights_and_tones_are_distinct() {
        assert!(client_height_for_mode(DialogMode::Prompt) > client_height_for_mode(DialogMode::Notice));
        assert!(client_height_for_mode(DialogMode::Notice) > client_height_for_mode(DialogMode::Progress));
        assert_ne!(NoticeTone::Success.accent_rgb(), NoticeTone::Error.accent_rgb());
        assert_ne!(NoticeTone::Info.accent_rgb(), NoticeTone::Warn.accent_rgb());
    }
}
