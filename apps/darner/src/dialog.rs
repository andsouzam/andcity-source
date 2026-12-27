//! Styled AndCity Win32 prompt & message dialogs (`ask_yes_no`, `show_message`),
//! matching the F1 menu and preload UI visual language when launched without a console window.

use crate::ui_theme::{DARK, LIGHT};

#[derive(Clone, Debug, PartialEq, Eq)]
struct DialogLayout {
    width: i32,
    height: i32,
    body_rect: [i32; 4],
    button_rects: Vec<[i32; 4]>,
}

impl DialogLayout {
    const WIDTH: i32 = 560;
    const MARGIN: i32 = 26;
    const HEADER_TOP: i32 = 18;
    const DIVIDER_Y: i32 = 54;
    const BODY_TOP: i32 = 68;
    const BTN_H: i32 = 36;
    const BTN_GAP: i32 = 12;
    const BTN_PAD: i32 = 24;

    fn compute(body_h_u: i32, button_label_widths: &[i32]) -> Self {
        let clamped_body = body_h_u.clamp(48, 300);
        let btn_top = Self::BODY_TOP + clamped_body + 22;
        let btn_bottom = btn_top + Self::BTN_H;
        let height = btn_bottom + 24;
        let right = Self::WIDTH - Self::MARGIN;

        // Lay out buttons right-aligned from right to left, keeping minimum comfortable pill width.
        let mut rects_rev = Vec::with_capacity(button_label_widths.len());
        let mut cursor_right = right;
        for &lw in button_label_widths.iter().rev() {
            let pill_w = (lw + 2 * Self::BTN_PAD).max(96);
            let left = (cursor_right - pill_w).max(Self::MARGIN);
            rects_rev.push([left, btn_top, cursor_right, btn_bottom]);
            cursor_right = left - Self::BTN_GAP;
        }
        rects_rev.reverse();

        let _ = (DARK, LIGHT); // keep cross-platform layout module aware of shared theme types
        Self {
            width: Self::WIDTH,
            height,
            body_rect: [Self::MARGIN, Self::BODY_TOP, right, Self::BODY_TOP + clamped_body],
            button_rects: rects_rev,
        }
    }
}

/// Returns `true` when running interactively on a Windows desktop without an attached console or
/// redirected pipe (e.g. launched via `GTAVI.exe` or Explorer double-click).
#[cfg(windows)]
pub(crate) fn can_show_window() -> bool {
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    use windows_sys::Win32::System::Console::{GetConsoleWindow, GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    // SAFETY: read-only handle/window queries.
    unsafe {
        if !GetConsoleWindow().is_null() {
            return false;
        }
        let out_pipe = GetFileType(GetStdHandle(STD_OUTPUT_HANDLE)) == FILE_TYPE_PIPE;
        let in_pipe = GetFileType(GetStdHandle(STD_INPUT_HANDLE)) == FILE_TYPE_PIPE;
        !out_pipe && !in_pipe
    }
}

#[cfg(not(windows))]
pub(crate) fn can_show_window() -> bool {
    false
}

/// Shows an AndCity-styled Yes/No dialog box. Returns `Some(true)` on Yes, `Some(false)` on No,
/// and `None` if dismissed via `Esc` or the title bar close button.
pub(crate) fn ask_yes_no(heading: &str, body: &str, yes_label: &str, no_label: &str) -> Option<bool> {
    #[cfg(windows)]
    {
        win::run_modal(heading, body, &[yes_label, no_label], false).map(|idx| idx == 0)
    }
    #[cfg(not(windows))]
    {
        let _ = (heading, body, yes_label, no_label);
        None
    }
}

/// Shows an AndCity-styled modal information or error dialog with a single confirmation pill.
pub(crate) fn show_message(heading: &str, body: &str, ok_label: &str, is_error: bool) {
    #[cfg(windows)]
    {
        let _ = win::run_modal(heading, body, &[ok_label], is_error);
    }
    #[cfg(not(windows))]
    {
        let _ = (heading, body, ok_label, is_error);
    }
}

#[cfg(windows)]
mod win {
    use std::cell::RefCell;
    use std::sync::Once;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC, DeleteObject, EndPaint,
        FrameRect, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRect, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, GetSystemMetrics, IDC_ARROW, LoadCursorW, LoadIconW, MSG, PostQuitMessage, RegisterClassExW, SM_CXSCREEN,
        SM_CYSCREEN, SW_SHOW, SetForegroundWindow, ShowWindow, TranslateMessage, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND,
        WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETTINGCHANGE, WNDCLASSEXW, WS_CAPTION, WS_SYSMENU,
    };

    use super::DialogLayout;
    use crate::ui_theme::{
        DT_LEFT, DT_RIGHT, DT_VCENTER, DT_WORDBREAK, col, follow_system, gradient, label_width, measure_wrapped, pill, rect, scaled,
        text, theme, wide,
    };

    struct DialogState {
        heading: String,
        body: String,
        buttons: Vec<String>,
        layout: DialogLayout,
        is_error: bool,
        focused: usize,
        hover: Option<usize>,
        choice: Option<usize>,
    }

    thread_local! {
        static ACTIVE: RefCell<Option<DialogState>> = const { RefCell::new(None) };
    }

    fn hit_button(x: i32, y: i32, layout: &DialogLayout) -> Option<usize> {
        layout.button_rects.iter().position(|&at| {
            let r = rect(at);
            x >= r.left && x < r.right && y >= r.top && y < r.bottom
        })
    }

    /// # Safety
    /// `dc` must be valid for `client`'s dimensions.
    unsafe fn paint_state(dc: windows_sys::Win32::Graphics::Gdi::HDC, client: &RECT, st: &DialogState) {
        let t = theme();
        unsafe {
            gradient(dc, client, t.bg, t.row_hi);
            let frame = CreateSolidBrush(col(t.border));
            FrameRect(dc, client, frame);
            DeleteObject(frame);
            let (bar_a, bar_b) = if st.is_error { (t.amber, t.pink) } else { (t.pink, t.cyan) };
            gradient(dc, &RECT { left: 0, top: 0, right: client.right, bottom: scaled(4) }, bar_a, bar_b);
            SetBkMode(dc, 1);

            let right = st.layout.width - DialogLayout::MARGIN;
            crate::ui_theme::draw_app_icon(dc, scaled(DialogLayout::MARGIN), scaled(DialogLayout::HEADER_TOP), scaled(24));
            text(
                dc,
                &st.heading.to_uppercase(),
                [DialogLayout::MARGIN + 32, DialogLayout::HEADER_TOP, right, 48],
                19,
                true,
                if st.is_error { t.amber } else { t.text },
                DT_LEFT | DT_VCENTER,
                2,
            );
            text(
                dc,
                crate::header::build_name(),
                [DialogLayout::MARGIN, 28, right, 48],
                12,
                false,
                t.muted,
                DT_RIGHT,
                0,
            );
            gradient(
                dc,
                &rect([DialogLayout::MARGIN, DialogLayout::DIVIDER_Y, right, DialogLayout::DIVIDER_Y + 1]),
                bar_a,
                bar_b,
            );

            text(dc, &st.body, st.layout.body_rect, 14, false, t.text, DT_LEFT | DT_WORDBREAK, 0);

            for (i, (label, &at)) in st.buttons.iter().zip(st.layout.button_rects.iter()).enumerate() {
                pill(dc, at, label, i == st.focused, st.hover == Some(i), t.text, 14);
            }
        }
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let point = || ((lparam & 0xFFFF) as i16 as i32, ((lparam >> 16) & 0xFFFF) as i16 as i32);
        unsafe {
            match message {
                WM_ERASEBKGND => return 1,
                WM_PAINT => {
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut client);
                    let mem = CreateCompatibleDC(dc);
                    let bitmap = CreateCompatibleBitmap(dc, client.right, client.bottom);
                    let old = SelectObject(mem, bitmap);
                    ACTIVE.with(|cell| {
                        if let Some(ref st) = *cell.borrow() {
                            paint_state(mem, &client, st);
                        }
                    });
                    BitBlt(dc, 0, 0, client.right, client.bottom, mem, 0, 0, SRCCOPY);
                    SelectObject(mem, old);
                    DeleteObject(bitmap);
                    DeleteDC(mem);
                    EndPaint(hwnd, &ps);
                    return 0;
                }
                WM_MOUSEMOVE => {
                    let (x, y) = point();
                    let changed = ACTIVE.with(|cell| {
                        let mut b = cell.borrow_mut();
                        let Some(ref mut st) = *b else { return false };
                        let next = hit_button(x, y, &st.layout);
                        let diff = st.hover != next;
                        st.hover = next;
                        diff
                    });
                    if changed {
                        windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    return 0;
                }
                WM_LBUTTONUP => {
                    let (x, y) = point();
                    let picked = ACTIVE.with(|cell| {
                        let mut b = cell.borrow_mut();
                        let Some(ref mut st) = *b else { return None };
                        if let Some(idx) = hit_button(x, y, &st.layout) {
                            st.choice = Some(idx);
                            return Some(idx);
                        }
                        None
                    });
                    if picked.is_some() {
                        DestroyWindow(hwnd);
                    }
                    return 0;
                }
                WM_KEYDOWN => {
                    const VK_TAB: usize = 0x09;
                    const VK_RETURN: usize = 0x0D;
                    const VK_ESCAPE: usize = 0x1B;
                    const VK_SPACE: usize = 0x20;
                    const VK_LEFT: usize = 0x25;
                    const VK_RIGHT: usize = 0x27;
                    enum Action {
                        None,
                        Repaint,
                        Close,
                    }
                    let action = ACTIVE.with(|cell| {
                        let mut b = cell.borrow_mut();
                        let Some(ref mut st) = *b else { return Action::None };
                        let n = st.buttons.len();
                        match wparam {
                            VK_RETURN | VK_SPACE if n > 0 => {
                                st.choice = Some(st.focused.min(n - 1));
                                Action::Close
                            }
                            VK_ESCAPE => {
                                st.choice = None;
                                Action::Close
                            }
                            VK_LEFT | VK_RIGHT | VK_TAB if n > 1 => {
                                if wparam == VK_LEFT {
                                    st.focused = (st.focused + n - 1) % n;
                                } else {
                                    st.focused = (st.focused + 1) % n;
                                }
                                Action::Repaint
                            }
                            _ => Action::None,
                        }
                    });
                    match action {
                        Action::Repaint => {
                            windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd, std::ptr::null(), 0);
                            return 0;
                        }
                        Action::Close => {
                            DestroyWindow(hwnd);
                            return 0;
                        }
                        Action::None => {}
                    }
                }
                WM_CHAR => {
                    let ch = (wparam as u32).try_into().ok().and_then(char::from_u32).map(|c| c.to_ascii_lowercase());
                    let close = ACTIVE.with(|cell| {
                        let mut b = cell.borrow_mut();
                        let Some(ref mut st) = *b else { return false };
                        if st.buttons.len() >= 2 {
                            match ch {
                                Some('y' | 's') => {
                                    st.choice = Some(0);
                                    return true;
                                }
                                Some('n') => {
                                    st.choice = Some(1);
                                    return true;
                                }
                                _ => {}
                            }
                        }
                        false
                    });
                    if close {
                        DestroyWindow(hwnd);
                        return 0;
                    }
                }
                WM_SETTINGCHANGE if darner_hle::modules::theme::is_setting_change(lparam) => {
                    follow_system(hwnd);
                    windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd, std::ptr::null(), 0);
                    return 0;
                }
                WM_CLOSE => {
                    DestroyWindow(hwnd);
                    return 0;
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    return 0;
                }
                _ => {}
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
    }

    pub(super) fn run_modal(heading: &str, body: &str, buttons: &[&str], is_error: bool) -> Option<usize> {
        let body_w_u = DialogLayout::WIDTH - 2 * DialogLayout::MARGIN;
        let body_h_u = measure_wrapped(body, body_w_u, 14);
        let widths: Vec<i32> = buttons
            .iter()
            .map(|b| label_width(&b.to_uppercase(), 14, true, 1))
            .collect();
        let layout = DialogLayout::compute(body_h_u, &widths);

        static REGISTER: Once = Once::new();
        let class = wide("AndCityDialog");
        let title_w = wide(heading);

        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            REGISTER.call_once(|| {
                let wc = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: instance,
                    hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                    hIcon: LoadIconW(instance, std::ptr::without_provenance(1)),
                    lpszClassName: class.as_ptr(),
                    ..std::mem::zeroed()
                };
                RegisterClassExW(&wc);
            });

            ACTIVE.with(|cell| {
                *cell.borrow_mut() = Some(DialogState {
                    heading: heading.to_owned(),
                    body: body.to_owned(),
                    buttons: buttons.iter().map(|s| (*s).to_owned()).collect(),
                    layout: layout.clone(),
                    is_error,
                    focused: 0,
                    hover: None,
                    choice: None,
                });
            });

            let style = WS_CAPTION | WS_SYSMENU;
            let mut r = RECT {
                left: 0,
                top: 0,
                right: scaled(layout.width),
                bottom: scaled(layout.height),
            };
            AdjustWindowRect(&mut r, style, 0);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - w) / 2, (GetSystemMetrics(SM_CYSCREEN) - h) / 2);

            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                title_w.as_ptr(),
                style,
                x.max(0),
                y.max(0),
                w,
                h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if !hwnd.is_null() {
                follow_system(hwnd);
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            ACTIVE.with(|cell| cell.borrow_mut().take().and_then(|st| st.choice))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DialogLayout;

    #[test]
    fn dialog_layout_fits_single_and_two_button_rows_within_bounds() {
        let one = DialogLayout::compute(30, &[40]);
        assert_eq!(one.button_rects.len(), 1);
        assert!(one.height > one.body_rect[3]);
        assert!(one.button_rects[0][2] <= one.width - DialogLayout::MARGIN);
        assert!(one.button_rects[0][0] >= DialogLayout::MARGIN);

        let two = DialogLayout::compute(90, &[48, 52]);
        assert_eq!(two.button_rects.len(), 2);
        // Primary button sits left of secondary with gap between them.
        assert!(two.button_rects[0][2] < two.button_rects[1][0]);
        assert_eq!(two.button_rects[1][2], two.width - DialogLayout::MARGIN);
        assert!(two.button_rects[1][3] < two.height);

        // Tall body clamps cleanly without overflow.
        let tall = DialogLayout::compute(10_000, &[40]);
        assert_eq!(tall.body_rect[3] - tall.body_rect[1], 300);
    }
}
