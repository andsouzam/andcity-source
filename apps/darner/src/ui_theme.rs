//! Shared AndCity GDI theme, palette, and drawing helpers for native launcher windows
//! (`preload_ui` and `dialog`), matching the F1/F10 settings palette.

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};

/// sRGB colour `(r, g, b)` matching `overlay/dfont.rs` `theme`.
pub(crate) type Rgb = (u8, u8, u8);

/// Colours of launcher windows. Dark matches F10/F1; Light flips ground/text for Windows light mode.
#[derive(Clone, Copy)]
pub(crate) struct Theme {
    pub(crate) bg: Rgb,
    pub(crate) border: Rgb,
    pub(crate) row_hi: Rgb,
    pub(crate) pink: Rgb,
    pub(crate) cyan: Rgb,
    pub(crate) mint: Rgb,
    pub(crate) amber: Rgb,
    pub(crate) text: Rgb,
    pub(crate) label: Rgb,
    pub(crate) muted: Rgb,
    pub(crate) on_accent: Rgb,
    pub(crate) lift: Rgb,
}

pub(crate) const DARK: Theme = Theme {
    bg: (17, 13, 28),
    border: (58, 43, 82),
    row_hi: (35, 26, 56),
    pink: (255, 79, 163),
    cyan: (92, 235, 255),
    mint: (92, 255, 184),
    amber: (255, 184, 92),
    text: (232, 226, 244),
    label: (198, 190, 218),
    muted: (146, 136, 172),
    on_accent: (17, 13, 28),
    lift: (232, 226, 244),
};

pub(crate) const LIGHT: Theme = Theme {
    bg: (250, 247, 253),
    border: (190, 178, 214),
    row_hi: (232, 225, 245),
    pink: (255, 79, 163),
    cyan: (92, 235, 255),
    mint: (0, 112, 70),
    amber: (146, 80, 0),
    text: (28, 21, 46),
    label: (62, 52, 90),
    muted: (96, 85, 126),
    on_accent: (17, 13, 28),
    lift: (255, 255, 255),
};

#[cfg(windows)]
static DARK_NOW: AtomicBool = AtomicBool::new(true);

#[cfg(windows)]
pub(crate) const DT_LEFT: u32 = 0x0;
#[cfg(windows)]
#[allow(dead_code)]
pub(crate) const DT_RIGHT: u32 = 0x2;
#[cfg(windows)]
pub(crate) const DT_CENTER: u32 = 0x1;
#[cfg(windows)]
pub(crate) const DT_VCENTER: u32 = 0x4;
#[cfg(windows)]
pub(crate) const DT_WORDBREAK: u32 = 0x10;
#[cfg(windows)]
pub(crate) const DT_SINGLELINE: u32 = 0x20;
#[cfg(windows)]
pub(crate) const DT_CALCRECT: u32 = 0x400;
#[cfg(windows)]
pub(crate) const DT_NOPREFIX: u32 = 0x800;
#[cfg(windows)]
pub(crate) const DT_PATH_ELLIPSIS: u32 = 0x4000;
#[cfg(windows)]
pub(crate) const DT_END_ELLIPSIS: u32 = 0x8000;

#[cfg(windows)]
pub(crate) fn theme() -> &'static Theme {
    if DARK_NOW.load(Ordering::Relaxed) { &DARK } else { &LIGHT }
}

/// Syncs palette and title bar to Windows light/dark preference.
///
/// # Safety
/// `hwnd` must be a valid window handle.
#[cfg(windows)]
pub(crate) unsafe fn follow_system(hwnd: windows_sys::Win32::Foundation::HWND) {
    let dark = darner_hle::modules::theme::system_is_dark();
    DARK_NOW.store(dark, Ordering::Relaxed);
    unsafe { darner_hle::modules::theme::set_title_dark(hwnd, dark) };
}

pub(crate) fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

#[cfg(windows)]
pub(crate) fn col((r, g, b): Rgb) -> u32 {
    u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16
}

#[cfg(windows)]
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub(crate) fn face() -> Vec<u16> {
    const FACE: &str = "Bahnschrift";
    const FACE_CJK: &str = "Microsoft YaHei UI";
    wide(if darner_core::i18n::language().starts_with("zh") { FACE_CJK } else { FACE })
}

#[cfg(windows)]
pub(crate) fn dpi() -> i32 {
    (unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem() } as i32).max(96)
}

#[cfg(windows)]
pub(crate) fn scaled(v: i32) -> i32 {
    v * dpi() / 96
}

#[cfg(windows)]
pub(crate) fn rect(at: [i32; 4]) -> windows_sys::Win32::Foundation::RECT {
    windows_sys::Win32::Foundation::RECT {
        left: scaled(at[0]),
        top: scaled(at[1]),
        right: scaled(at[2]),
        bottom: scaled(at[3]),
    }
}

#[cfg(windows)]
pub(crate) fn label_width(what: &str, size: i32, bold: bool, spacing: i32) -> i32 {
    use windows_sys::Win32::Foundation::SIZE;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateFontW, DeleteObject, GetDC, GetTextExtentPoint32W, ReleaseDC, SelectObject, SetTextCharacterExtra,
    };
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let font = CreateFontW(-scaled(size), 0, 0, 0, if bold { 700 } else { 400 }, 0, 0, 0, 1, 0, 0, 5, 0, face().as_ptr());
        let old = SelectObject(dc, font);
        SetTextCharacterExtra(dc, scaled(spacing));
        let w = wide(what);
        let mut extent = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32 - 1, &mut extent);
        SelectObject(dc, old);
        DeleteObject(font);
        ReleaseDC(std::ptr::null_mut(), dc);
        extent.cx * 96 / dpi()
    }
}

#[cfg(windows)]
pub(crate) fn measure_wrapped(what: &str, width_u: i32, size: i32) -> i32 {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{CreateFontW, DeleteObject, DrawTextW, GetDC, ReleaseDC, SelectObject};
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let font = CreateFontW(-scaled(size), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face().as_ptr());
        let old = SelectObject(dc, font);
        let mut r = RECT { left: 0, top: 0, right: scaled(width_u.max(80)), bottom: 0 };
        let w = wide(what);
        DrawTextW(dc, w.as_ptr(), -1, &mut r, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT);
        SelectObject(dc, old);
        DeleteObject(font);
        ReleaseDC(std::ptr::null_mut(), dc);
        (r.bottom * 96 / dpi()).max(size + 6)
    }
}

/// # Safety
/// `dc` must be a valid GDI device context and `r` a valid rectangle.
#[cfg(windows)]
pub(crate) unsafe fn fill(dc: windows_sys::Win32::Graphics::Gdi::HDC, r: &windows_sys::Win32::Foundation::RECT, colour: Rgb) {
    use windows_sys::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect};
    unsafe {
        let brush = CreateSolidBrush(col(colour));
        FillRect(dc, r, brush);
        DeleteObject(brush);
    }
}

/// # Safety
/// `dc` must be a valid GDI device context and `r` a valid rectangle.
#[cfg(windows)]
pub(crate) unsafe fn gradient(dc: windows_sys::Win32::Graphics::Gdi::HDC, r: &windows_sys::Win32::Foundation::RECT, a: Rgb, b: Rgb) {
    let w = (r.right - r.left).max(1);
    for x in 0..w {
        let t = if w > 1 { x as f32 / (w - 1) as f32 } else { 0.0 };
        unsafe { fill(dc, &windows_sys::Win32::Foundation::RECT { left: r.left + x, right: r.left + x + 1, ..*r }, mix(a, b, t)) };
    }
}

/// # Safety
/// `dc` must be a valid GDI device context and `r` a valid rectangle.
#[cfg(windows)]
pub(crate) unsafe fn rounded(dc: windows_sys::Win32::Graphics::Gdi::HDC, r: &windows_sys::Win32::Foundation::RECT, radius: i32, draw: impl FnOnce()) {
    use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SelectClipRgn};
    unsafe {
        let region = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, radius * 2, radius * 2);
        SelectClipRgn(dc, region);
        draw();
        SelectClipRgn(dc, std::ptr::null_mut());
        DeleteObject(region);
    }
}

/// # Safety
/// `dc` must be a valid GDI device context and `r` a valid rectangle.
#[cfg(windows)]
pub(crate) unsafe fn outline(
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    r: &windows_sys::Win32::Foundation::RECT,
    radius: i32,
    colour: Rgb,
    width: i32,
    ground: Option<Rgb>,
) {
    use windows_sys::Win32::Graphics::Gdi::{CreatePen, CreateSolidBrush, DeleteObject, GetStockObject, RoundRect, SelectObject};
    unsafe {
        const NULL_BRUSH: i32 = 5;
        let pen = CreatePen(0, width.max(1), col(colour));
        let brush = ground.map(|g| CreateSolidBrush(col(g)));
        let old_pen = SelectObject(dc, pen);
        let old_brush = SelectObject(dc, brush.unwrap_or_else(|| GetStockObject(NULL_BRUSH)));
        RoundRect(dc, r.left, r.top, r.right, r.bottom, radius * 2, radius * 2);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(pen);
        if let Some(brush) = brush {
            DeleteObject(brush);
        }
    }
}

/// # Safety
/// `dc` must be a valid GDI device context.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn text(
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    what: &str,
    at: [i32; 4],
    size: i32,
    bold: bool,
    colour: Rgb,
    format: u32,
    spacing: i32,
) {
    use windows_sys::Win32::Graphics::Gdi::{CreateFontW, DeleteObject, DrawTextW, SelectObject, SetTextCharacterExtra, SetTextColor};
    unsafe {
        let f = face();
        let font = CreateFontW(-scaled(size), 0, 0, 0, if bold { 700 } else { 400 }, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr());
        let old = SelectObject(dc, font);
        SetTextColor(dc, col(colour));
        SetTextCharacterExtra(dc, scaled(spacing));
        let mut r = rect(at);
        let w = wide(what);
        let single_or_wrap = if format & DT_WORDBREAK != 0 { format } else { format | DT_SINGLELINE };
        DrawTextW(dc, w.as_ptr(), -1, &mut r, single_or_wrap | DT_NOPREFIX);
        SetTextCharacterExtra(dc, 0);
        SelectObject(dc, old);
        DeleteObject(font);
    }
}

/// # Safety
/// `dc` must be a valid GDI device context.
#[cfg(windows)]
pub(crate) unsafe fn pill(
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    at: [i32; 4],
    label: &str,
    on: bool,
    hot: bool,
    ink: Rgb,
    size: i32,
) {
    unsafe {
        let r = rect(at);
        let radius = (r.bottom - r.top) / 2;
        let upper = label.to_uppercase();
        if on {
            let lift = if hot { 0.22 } else { 0.0 };
            let (a, b) = (mix(theme().pink, theme().lift, lift), mix(theme().cyan, theme().lift, lift));
            rounded(dc, &r, radius, || gradient(dc, &r, a, b));
            text(dc, &upper, at, size, true, theme().on_accent, DT_CENTER | DT_VCENTER, 1);
        } else {
            outline(dc, &r, radius, if hot { theme().text } else { ink }, scaled(2), hot.then_some(theme().row_hi));
            text(dc, &upper, at, size, true, if hot { theme().text } else { ink }, DT_CENTER | DT_VCENTER, 1);
        }
    }
}

/// Draws the executable's embedded GTA VI application icon at `(x, y)` sized `size x size`.
///
/// # Safety
/// `dc` must be a valid GDI device context.
#[cfg(windows)]
pub(crate) unsafe fn draw_app_icon(dc: windows_sys::Win32::Graphics::Gdi::HDC, x: i32, y: i32, size: i32) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DrawIconEx, IMAGE_ICON, LR_SHARED, LoadImageW};
    // SAFETY: reads read-only icon resource ID 1 from current executable module and draws cleanly into `dc`.
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let icon = LoadImageW(inst, 1usize as *const u16, IMAGE_ICON, size, size, LR_SHARED);
        if !icon.is_null() {
            DrawIconEx(dc, x, y, icon, size, size, 0, std::ptr::null_mut(), DI_NORMAL);
        }
    }
}
