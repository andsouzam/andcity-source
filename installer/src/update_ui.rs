use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
    DeleteObject, EndPaint, FillRect, GetStockObject, HBRUSH, HFONT, InvalidateRect, NULL_BRUSH,
    PAINTSTRUCT, SRCCOPY, SelectObject, SetBkColor, SetTextColor,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_OWNERDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GWLP_USERDATA, HICON, IDC_ARROW, LoadCursorW,
    MSG, PostMessageW, PostQuitMessage, RegisterClassExW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW,
    SetTimer, KillTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WM_APP,
    WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND,
    WM_NCDESTROY, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::win;

const SS_LEFT: u32 = 0x0000;
const SS_RIGHT: u32 = 0x0002;
const SS_PATHELLIPSIS: u32 = 0x8000;

const CLASS_NAME: &str = "GtaviUpdateProgressWnd";
const TITLE: &str = "Grand Theft Auto VI • Atualizacao";

const WM_APP_PROGRESS: u32 = WM_APP + 10;
const WM_APP_CLOSE: u32 = WM_APP + 11;
const TIMER_ANIM: usize = 1;

const IDC_BTN_CANCEL: isize = 201;
const BN_CLICKED: u16 = 0;
const SWP_NOZORDER: u32 = 0x0004;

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
            phase: "Preparando atualizacao...".to_owned(),
            stats: "0%".to_owned(),
            detail: "Conectando ao GitHub...".to_owned(),
        }
    }
}

struct WindowState {
    dpi: u32,
    subtitle: String,
    shared: Arc<Mutex<ProgressSnapshot>>,
    cancelled: Arc<AtomicBool>,
    can_cancel: Arc<AtomicBool>,
    sweep_tick: u32,
    hicon: HICON,
    font_regular: HFONT,
    font_bold: HFONT,
    font_title: HFONT,
    font_subtitle: HFONT,
    bg_brush: HBRUSH,
    lbl_phase: HWND,
    lbl_stats: HWND,
    lbl_detail: HWND,
    btn_cancel: HWND,
}

struct CreateParams {
    subtitle: String,
    shared: Arc<Mutex<ProgressSnapshot>>,
    cancelled: Arc<AtomicBool>,
    can_cancel: Arc<AtomicBool>,
}

/// Handle to the active Win32 update progress window running on its own message-loop thread.
pub(crate) struct ProgressDialog {
    hwnd_raw: isize,
    shared: Arc<Mutex<ProgressSnapshot>>,
    cancelled: Arc<AtomicBool>,
    can_cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    last_post: Mutex<(u32, Instant, String)>,
}

impl ProgressDialog {
    pub(crate) fn spawn(current_ver: &str, new_ver: &str) -> Option<Self> {
        let subtitle = format!("AndCity • Atualizando {current_ver} -> {new_ver}");
        let shared = Arc::new(Mutex::new(ProgressSnapshot::default()));
        let cancelled = Arc::new(AtomicBool::new(false));
        let can_cancel = Arc::new(AtomicBool::new(true));

        let shared_w = Arc::clone(&shared);
        let cancelled_w = Arc::clone(&cancelled);
        let can_cancel_w = Arc::clone(&can_cancel);
        let (tx, rx) = mpsc::channel::<isize>();

        let thread = std::thread::Builder::new()
            .name("gtavi-update-ui".to_owned())
            .spawn(move || {
                run_ui_thread(subtitle, shared_w, cancelled_w, can_cancel_w, tx);
            })
            .ok()?;

        let hwnd_raw = rx.recv_timeout(Duration::from_secs(3)).ok().filter(|&h| h != 0)?;
        Some(Self {
            hwnd_raw,
            shared,
            cancelled,
            can_cancel,
            thread: Some(thread),
            last_post: Mutex::new((u32::MAX, Instant::now() - Duration::from_secs(1), String::new())),
        })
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

fn init_window_controls(hwnd: HWND, params: Box<CreateParams>) {
    win::ui::enable_dark_titlebar(hwnd);
    let dpi = win::ui::window_dpi(hwnd);
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let hicon = win::ui::load_app_icon_sized(hinstance, win::ui::scale(42, dpi));
    let font_regular = win::ui::create_font(win::ui::scale(14, dpi), 400, "Bahnschrift");
    let font_bold = win::ui::create_font(win::ui::scale(15, dpi), 700, "Bahnschrift");
    let font_title = win::ui::create_font(win::ui::scale(22, dpi), 700, "Bahnschrift");
    let font_subtitle = win::ui::create_font(win::ui::scale(13, dpi), 400, "Bahnschrift");
    let bg_brush = unsafe { CreateSolidBrush(win::ui::COLOR_BG) };

    let snap = params.shared.lock().unwrap().clone();

    let lbl_phase = win::ui::create_child(
        hwnd,
        "STATIC",
        &snap.phase,
        WS_CHILD | WS_VISIBLE | SS_LEFT,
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
        WS_CHILD | WS_VISIBLE | SS_LEFT | SS_PATHELLIPSIS,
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
        WS_CHILD | WS_VISIBLE | SS_RIGHT,
        0,
        344,
        148,
        176,
        20,
        0,
        dpi,
        font_bold,
    );

    let btn_cancel = win::ui::create_child(
        hwnd,
        "BUTTON",
        "Cancelar",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        406,
        184,
        114,
        30,
        IDC_BTN_CANCEL,
        dpi,
        font_bold,
    );

    let st = Box::new(WindowState {
        dpi,
        subtitle: params.subtitle,
        shared: params.shared,
        cancelled: params.cancelled,
        can_cancel: params.can_cancel,
        sweep_tick: 0,
        hicon,
        font_regular,
        font_bold,
        font_title,
        font_subtitle,
        bg_brush,
        lbl_phase,
        lbl_stats,
        lbl_detail,
        btn_cancel,
    });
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

fn sync_controls_from_state(hwnd: HWND, st: &WindowState) {
    let snap = st.shared.lock().unwrap().clone();
    win::ui::set_text(st.lbl_phase, &snap.phase);
    win::ui::set_text(st.lbl_detail, &snap.detail);
    win::ui::set_text(st.lbl_stats, &snap.stats);

    let cancel_pressed = st.cancelled.load(Ordering::Relaxed);
    let allow_cancel = snap.can_cancel && !cancel_pressed;
    win::ui::set_enabled(st.btn_cancel, allow_cancel);
    if !snap.can_cancel {
        win::ui::set_text(st.btn_cancel, "Aplicando...");
    } else if cancel_pressed {
        win::ui::set_text(st.btn_cancel, "Cancelando...");
    }
    let pb = progress_bar_rect(st.dpi);
    unsafe {
        InvalidateRect(hwnd, &pb, 0);
    }
}

fn request_cancel(st: &WindowState) {
    if !st.can_cancel.load(Ordering::SeqCst) {
        return;
    }
    st.cancelled.store(true, Ordering::SeqCst);
    win::ui::set_enabled(st.btn_cancel, false);
    win::ui::set_text(st.btn_cancel, "Cancelando...");
    win::ui::set_text(st.lbl_phase, "Cancelando atualizacao...");
    win::ui::set_text(st.lbl_detail, "Encerrando transferencia em andamento...");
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
            FillRect(mem, &rc, st.bg_brush);
            let banner_h = win::ui::scale(72, st.dpi);
            let stripe_h = win::ui::scale(3, st.dpi);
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
                st.dpi,
            );
            let snap = st.shared.lock().unwrap().clone();
            let pct_str = format!("{}%", snap.permille / 10);
            let pb = progress_bar_rect(st.dpi);
            win::ui::draw_gradient_progress(
                mem,
                &pb,
                snap.permille,
                Some(st.sweep_tick),
                st.font_bold,
                &pct_str,
                st.dpi,
            );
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
            let cs = unsafe { &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW) };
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
            if let Some(st) = state_from_hwnd(hwnd) {
                st.sweep_tick = st.sweep_tick.wrapping_add(1);
                let pb = progress_bar_rect(st.dpi);
                unsafe {
                    InvalidateRect(hwnd, &pb, 0);
                }
            }
            0
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as windows_sys::Win32::Graphics::Gdi::HDC;
            let ctrl = lparam as HWND;
            if let Some(st) = state_from_hwnd(hwnd) {
                unsafe {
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
            if dis.CtlID == IDC_BTN_CANCEL as u32
                && let Some(st) = state_from_hwnd(hwnd)
            {
                let label = if !st.can_cancel.load(Ordering::Relaxed) {
                    "Aplicando..."
                } else if st.cancelled.load(Ordering::Relaxed) {
                    "Cancelando..."
                } else {
                    "Cancelar"
                };
                unsafe {
                    win::ui::draw_owner_button(dis, label, false, st.font_bold, st.dpi);
                }
                return 1;
            }
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as isize;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            if id == IDC_BTN_CANCEL && code == BN_CLICKED && let Some(st) = state_from_hwnd(hwnd) {
                request_cancel(st);
            }
            0
        }
        WM_APP_PROGRESS => {
            if let Some(st) = state_from_hwnd(hwnd) {
                sync_controls_from_state(hwnd, st);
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
                request_cancel(st);
            }
            0
        }
        WM_DESTROY => {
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
                    DeleteObject(st.font_regular);
                    DeleteObject(st.font_bold);
                    DeleteObject(st.font_title);
                    DeleteObject(st.font_subtitle);
                    DeleteObject(st.bg_brush);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn run_ui_thread(
    subtitle: String,
    shared: Arc<Mutex<ProgressSnapshot>>,
    cancelled: Arc<AtomicBool>,
    can_cancel: Arc<AtomicBool>,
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
        let mut win_w = 556;
        let mut win_h = 268;
        let x = ((scr_w - win_w) / 2).max(40);
        let y = ((scr_h - win_h) / 2).max(40);

        let params = Box::into_raw(Box::new(CreateParams {
            subtitle,
            shared,
            cancelled,
            can_cancel,
        }));

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
            x,
            y,
            win_w,
            win_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            params.cast(),
        );
        if hwnd.is_null() {
            drop(Box::from_raw(params));
            let _ = tx.send(0);
            return;
        }

        let dpi = win::ui::window_dpi(hwnd);
        if dpi != 96 {
            win_w = win::ui::scale(win_w, dpi);
            win_h = win::ui::scale(win_h, dpi);
            let nx = ((scr_w - win_w) / 2).max(20);
            let ny = ((scr_h - win_h) / 2).max(20);
            SetWindowPos(hwnd, std::ptr::null_mut(), nx, ny, win_w, win_h, SWP_NOZORDER);
        }

        ShowWindow(hwnd, SW_SHOW);
        let _ = tx.send(hwnd as isize);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if windows_sys::Win32::UI::WindowsAndMessaging::IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
