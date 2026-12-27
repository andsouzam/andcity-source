use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IPersistFile,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog,
    IFileOpenDialog, IShellItem, IShellLinkW, KNOWN_FOLDER_FLAG, SHCreateItemFromParsingName,
    SHGetKnownFolderPath, SIGDN_FILESYSPATH, ShellLink,
};
use windows::core::{HSTRING, Interface, PCWSTR};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_YESNO, MessageBoxW, SW_SHOWNORMAL,
};

#[link(name = "urlmon")]
unsafe extern "system" {
    fn URLDownloadToFileW(
        p_caller: *mut std::ffi::c_void,
        sz_url: *const u16,
        sz_file_name: *const u16,
        dw_reserved: u32,
        lpfn_cb: *mut std::ffi::c_void,
    ) -> i32;
}

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn path_to_wide(p: &Path) -> Vec<u16> {
    p.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn msg_info(hwnd: isize, title: &str, text: &str) {
    let t = to_wide(title);
    let m = to_wide(text);
    unsafe {
        MessageBoxW(
            hwnd as windows_sys::Win32::Foundation::HWND,
            m.as_ptr(),
            t.as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

pub fn msg_warn(hwnd: isize, title: &str, text: &str) {
    let t = to_wide(title);
    let m = to_wide(text);
    unsafe {
        MessageBoxW(
            hwnd as windows_sys::Win32::Foundation::HWND,
            m.as_ptr(),
            t.as_ptr(),
            MB_OK | MB_ICONWARNING,
        );
    }
}

pub fn msg_error(hwnd: isize, title: &str, text: &str) {
    let t = to_wide(title);
    let m = to_wide(text);
    unsafe {
        MessageBoxW(
            hwnd as windows_sys::Win32::Foundation::HWND,
            m.as_ptr(),
            t.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn msg_yes_no(hwnd: isize, title: &str, text: &str, icon_warn: bool) -> bool {
    let t = to_wide(title);
    let m = to_wide(text);
    let icon = if icon_warn {
        MB_ICONWARNING
    } else {
        MB_ICONINFORMATION
    };
    let ret = unsafe {
        MessageBoxW(
            hwnd as windows_sys::Win32::Foundation::HWND,
            m.as_ptr(),
            t.as_ptr(),
            MB_YESNO | icon,
        )
    };
    ret == windows_sys::Win32::UI::WindowsAndMessaging::IDYES
}

pub fn system32_dir() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(root).join("System32")
}

/// Modern Windows folder picker (`IFileOpenDialog` with `FOS_PICKFOLDERS`).
pub fn pick_folder_dialog(
    hwnd: isize,
    title: &str,
    initial_dir: Option<&Path>,
) -> Option<PathBuf> {
    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let need_uninit = hr_init.is_ok();
        let res = (|| -> windows::core::Result<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
            let opts = dialog.GetOptions()?;
            dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            let title_h = HSTRING::from(title);
            dialog.SetTitle(PCWSTR(title_h.as_ptr()))?;

            if let Some(init) = initial_dir.filter(|p| p.exists()) {
                let init_h = HSTRING::from(init.as_os_str());
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                    PCWSTR(init_h.as_ptr()),
                    None,
                ) {
                    let _ = dialog.SetFolder(&item);
                }
            }

            dialog.Show(Some(HWND(hwnd as *mut std::ffi::c_void)))?;
            let item = dialog.GetResult()?;
            let raw = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path_str = raw.to_string().unwrap_or_default();
            CoTaskMemFree(Some(raw.0.cast()));
            if path_str.is_empty() {
                Err(windows::core::Error::empty())
            } else {
                Ok(PathBuf::from(path_str))
            }
        })();
        if need_uninit {
            CoUninitialize();
        }
        res.ok()
    }
}

/// Resolves Desktop and Start Menu Programs folders using `SHGetKnownFolderPath`.
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.0.cast()));
        (!s.is_empty()).then(|| PathBuf::from(s))
    }
}

pub fn desktop_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop)
}

pub fn start_menu_programs_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Programs)
}

/// Creates a `.lnk` shortcut via `IShellLinkW` + `IPersistFile`.
pub fn create_shortcut(
    lnk_path: &Path,
    target_exe: &Path,
    args: &str,
    working_dir: &Path,
    icon_path: &Path,
    description: &str,
) -> Result<(), String> {
    if let Some(parent) = lnk_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("criar pasta de atalho: {e}"))?;
    }
    unsafe {
        let hr_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let need_uninit = hr_init.is_ok();
        let res = (|| -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
            let target_h = HSTRING::from(target_exe.as_os_str());
            let args_h = HSTRING::from(args);
            let work_h = HSTRING::from(working_dir.as_os_str());
            let icon_h = HSTRING::from(icon_path.as_os_str());
            let desc_h = HSTRING::from(description);

            link.SetPath(PCWSTR(target_h.as_ptr()))?;
            if !args.is_empty() {
                link.SetArguments(PCWSTR(args_h.as_ptr()))?;
            }
            link.SetWorkingDirectory(PCWSTR(work_h.as_ptr()))?;
            link.SetIconLocation(PCWSTR(icon_h.as_ptr()), 0)?;
            link.SetDescription(PCWSTR(desc_h.as_ptr()))?;

            let persist: IPersistFile = link.cast()?;
            let lnk_h = HSTRING::from(lnk_path.as_os_str());
            persist.Save(PCWSTR(lnk_h.as_ptr()), true)?;
            Ok(())
        })();
        if need_uninit {
            CoUninitialize();
        }
        res.map_err(|e| format!("criar atalho {}: {e}", lnk_path.display()))
    }
}

/// Opens a folder, file, or URL via `ShellExecuteW`.
pub fn shell_open(hwnd: isize, target: &str) {
    let op = to_wide("open");
    let tgt = to_wide(target);
    unsafe {
        ShellExecuteW(
            hwnd as windows_sys::Win32::Foundation::HWND,
            op.as_ptr(),
            tgt.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL as i32,
        );
    }
}

/// Notifies Windows Explorer to drop cached icons and reload updated EXE/LNK icons immediately.
pub fn refresh_shell_icons(install_dir: &Path) {
    use windows_sys::Win32::UI::Shell::{
        SHCNE_ASSOCCHANGED, SHCNE_UPDATEDIR, SHCNE_UPDATEITEM, SHCNF_FLUSHNOWAIT, SHCNF_IDLIST,
        SHCNF_PATHW, SHChangeNotify,
    };
    let notify_path = |event: i32, p: &Path| {
        if !p.exists() {
            return;
        }
        let w = path_to_wide(p);
        unsafe {
            SHChangeNotify(
                event,
                SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
                w.as_ptr().cast(),
                std::ptr::null(),
            );
        }
    };
    notify_path(SHCNE_UPDATEDIR as i32, install_dir);
    for file in [
        install_dir.join(crate::LAUNCHER_EXE_NAME),
        install_dir.join(crate::DARNER_EXE_NAME),
        install_dir.join("native").join("darner-native.exe"),
    ] {
        notify_path(SHCNE_UPDATEITEM as i32, &file);
    }
    if let Some(desktop) = desktop_dir() {
        notify_path(SHCNE_UPDATEITEM as i32, &desktop.join("GTA VI.lnk"));
        notify_path(SHCNE_UPDATEDIR as i32, &desktop);
    }
    if let Some(programs) = start_menu_programs_dir() {
        let dir = programs.join("GTA VI");
        notify_path(SHCNE_UPDATEDIR as i32, &dir);
    }
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST | SHCNF_FLUSHNOWAIT,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = Command::new("ie4uinit.exe")
        .arg("-show")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Downloads and silently installs Microsoft Visual C++ 2015-2022 Redistributable (x64).
pub fn install_vc_redist_x64(hwnd: isize, interactive: bool) -> Result<(), String> {
    let temp_exe = std::env::temp_dir().join("vc_redist.x64.exe");
    let url_w = to_wide(crate::VC_REDIST_URL);
    let dest_w = path_to_wide(&temp_exe);
    let hr = unsafe {
        URLDownloadToFileW(
            std::ptr::null_mut(),
            url_w.as_ptr(),
            dest_w.as_ptr(),
            0,
            std::ptr::null_mut(),
        )
    };
    if hr < 0 || !temp_exe.is_file() {
        if interactive {
            shell_open(hwnd, crate::VC_REDIST_URL);
        }
        return Err(format!(
            "Nao foi possivel baixar o VC++ Redistributable x64 (HRESULT 0x{hr:08X}).\nBaixe manualmente em: {}",
            crate::VC_REDIST_URL
        ));
    }

    let status = Command::new(&temp_exe)
        .args(["/install", "/passive", "/norestart"])
        .status()
        .map_err(|e| format!("falha ao iniciar vc_redist.x64.exe: {e}"))?;
    let _ = std::fs::remove_file(&temp_exe);
    // 0 = success, 3010 = success (reboot requested), 1638 = newer version already installed
    let code = status.code().unwrap_or(-1);
    if matches!(code, 0 | 3010 | 1638) {
        Ok(())
    } else {
        Err(format!("Instalador do VC++ x64 retornou codigo {code}"))
    }
}

fn latest_log_snippet(install_dir: &Path, since: std::time::SystemTime) -> Option<(PathBuf, String)> {
    let mut candidates = Vec::new();
    for log_dir in [
        install_dir.join("home").join("logs"),
        install_dir.join("logs"),
        install_dir.join("native").join("logs"),
        install_dir
            .join("home")
            .join("data")
            .join(crate::TITLE_DATA_ID),
    ] {
        if let Ok(rd) = std::fs::read_dir(&log_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("log"))
                    && let Ok(meta) = ent.metadata()
                    && let Ok(mtime) = meta.modified()
                    && mtime >= since
                {
                    candidates.push((mtime, p));
                }
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let (_, path) = candidates.into_iter().next()?;
    let raw = std::fs::read(&path).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let tail: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Some((path, tail.join("\n")))
}

/// Checks whether the current CPU supports the x86-64-v3 baseline (AVX2, FMA, BMI1, BMI2).
pub fn cpu_supports_v3() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("bmi1")
            && std::arch::is_x86_feature_detected!("bmi2")
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    {
        true
    }
}

/// Repairs missing DLSS/DLSS-G model files in `install_dir\dlss\` using adjacent
/// bundled Streamline or previously fetched `home\nvidia-sdk` copies so `darner`
/// never prompts to re-download NVIDIA SDKs from GitHub on startup.
pub fn sync_dlss_models(install_dir: &Path) {
    let dlss_dir = install_dir.join("dlss");
    if !dlss_dir.is_dir() {
        return;
    }
    let sources = [
        install_dir.join("streamline"),
        install_dir
            .join("home")
            .join("nvidia-sdk")
            .join("Streamline")
            .join("bin")
            .join("x64"),
    ];
    for dll in ["nvngx_dlss.dll", "nvngx_dlssg.dll", "nvngx_dlssd.dll"] {
        let dst = dlss_dir.join(dll);
        if dst.is_file() {
            continue;
        }
        for src_dir in &sources {
            let src = src_dir.join(dll);
            if src.is_file() {
                let _ = std::fs::copy(&src, &dst);
                break;
            }
        }
    }
}

fn restore_vram_mode_desktop_if_dead() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> isize;
        fn GetExitCodeProcess(hProcess: isize, lpExitCode: *mut u32) -> i32;
        fn CloseHandle(hObject: isize) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;

    let Some(local) = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|v| !v.is_empty())
                .map(|p| PathBuf::from(p).join("AppData").join("Local"))
        })
    else {
        return;
    };
    let lock = local.join("darner").join("vram-mode-shell.lock");
    let Ok(raw) = std::fs::read_to_string(&lock) else {
        return;
    };
    if let Some(pid) = raw
        .lines()
        .next()
        .and_then(|l| l.trim().parse::<u32>().ok())
        .filter(|&p| p != 0)
    {
        // SAFETY: querying whether the suspended-shell owner process is still active.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h != 0 && h != -1 {
            let mut code = 0u32;
            let alive = unsafe { GetExitCodeProcess(h, &mut code) } != 0 && code == STILL_ACTIVE;
            unsafe { CloseHandle(h) };
            if alive {
                return;
            }
        }
    }
    let _ = std::fs::remove_file(&lock);
    let _ = Command::new("explorer.exe")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Ensures runtime folders exist, passes all native environment variables & explicit
/// first-init / launch command directly to `darner.exe`, and surfaces any startup failure cleanly.
pub fn launch_darner(
    install_dir: &Path,
    game_dir: Option<&Path>,
    enable_logs: bool,
) -> Result<(), String> {
    if !cpu_supports_v3() {
        return Err(
            "Este processador nao suporta instrucoes AVX2 / x86-64-v3 (necessario AMD Ryzen ou Intel Core 4ª geracao ou mais novo)."
                .to_owned(),
        );
    }
    sync_dlss_models(install_dir);
    let darner_exe = install_dir.join(crate::DARNER_EXE_NAME);
    if !darner_exe.is_file() {
        return Err(format!(
            "Arquivo nao encontrado:\n{}\n\nExtraia novamente usando o instalador.",
            darner_exe.display()
        ));
    }

    let home_dir = install_dir.join("home");
    let _ = std::fs::create_dir_all(&home_dir);
    if enable_logs {
        let _ = std::fs::create_dir_all(install_dir.join("logs"));
    }
    let _ = std::fs::create_dir_all(install_dir.join("mods"));

    // Check `install_dir` and `dlss` / `streamline` paths for launch overrides.
    let mut env_overrides: BTreeMap<&str, String> = BTreeMap::new();
    env_overrides.insert("DARNER_HOME", home_dir.to_string_lossy().into_owned());
    env_overrides.insert("DARNER_ENGINE", "native".to_owned());
    if enable_logs {
        env_overrides.insert("ANDCITY_LOGS", "1".to_owned());
        env_overrides.insert("DARNER_PLAY_LOG", "1".to_owned());
    } else {
        env_overrides.insert("DARNER_PLAY_LOG", "0".to_owned());
    }
    if let Some(gd) = game_dir {
        env_overrides.insert("DARNER_GAME_DIR", gd.to_string_lossy().into_owned());
    }
    let dlss_dir = install_dir.join("dlss");
    if dlss_dir.is_dir() && std::env::var_os("DARNER_DLSS_PATH").is_none() {
        env_overrides.insert("DARNER_DLSS_PATH", dlss_dir.to_string_lossy().into_owned());
    }
    let sl_dir = install_dir.join("streamline");
    if sl_dir.is_dir() && std::env::var_os("DARNER_STREAMLINE_DIR").is_none() {
        env_overrides.insert(
            "DARNER_STREAMLINE_DIR",
            sl_dir.to_string_lossy().into_owned(),
        );
    }

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let launch_started = std::time::SystemTime::now();
    let mut cmd = Command::new(&darner_exe);
    cmd.current_dir(install_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    for (k, v) in env_overrides {
        cmd.env(k, v);
    }

    // Invoke `run <game_scarlett_master.exe> --execute` explicitly when known so first-time
    // native compilation (`render.pack`, `pc-program`, `native-prepare`) & launch always run uniformly.
    let resolved_exe = game_dir
        .map(|gd| gd.join(crate::GAME_EXE_NAME))
        .filter(|p| p.is_file())
        .or_else(|| {
            let local = install_dir.join(crate::GAME_EXE_NAME);
            local.is_file().then_some(local)
        });
    if let Some(game_exe) = resolved_exe {
        cmd.arg("run").arg(game_exe).arg("--execute");
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Erro ao iniciar {}: {e}", darner_exe.display()))?;

    // Wait for darner's startup & first-time native handoff (~10s after game window begins, longer on 1st pack build).
    let wait_res = child.wait();
    restore_vram_mode_desktop_if_dead();
    let status = wait_res
        .map_err(|e| format!("Erro ao aguardar inicializacao do jogo: {e}"))?;
    if !status.success() {
        let code = status
            .code()
            .map(|c| c.to_string())
            .unwrap_or_else(|| "desconhecido".to_owned());
        if enable_logs
            && let Some((log_path, tail)) = latest_log_snippet(install_dir, launch_started)
        {
            return Err(format!(
                "O jogo encerrou durante a inicializacao (codigo {code}).\n\nUltimas linhas do log ({}):\n{tail}",
                log_path.display()
            ));
        }
        return Err(format!(
            "O jogo encerrou durante a inicializacao (codigo {code}).\n\nPara gravar logs de diagnostico na proxima vez, execute GTAVI.exe --logs."
        ));
    }
    Ok(())
}

/// Shared Win32 GDI/control helpers aligned with AndCity's Vice dusk visual style.
pub mod ui {
    use windows_sys::Win32::Foundation::{HWND, HINSTANCE, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreatePen, CreateSolidBrush,
        DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
        DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, FF_SWISS, FillRect, GetStockObject,
        HFONT, InvalidateRect, OUT_DEFAULT_PRECIS, RoundRect, SelectObject, SetBkMode,
        SetTextColor, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DI_NORMAL, DrawIconEx, GWL_STYLE, GetWindowLongPtrW, HICON, HMENU,
        IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadIconW, LoadImageW,
        SendMessageW, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, WM_SETFONT, WS_DISABLED,
    };

    pub type Rgb = (u8, u8, u8);

    // Core AndCity dark Vice City dusk palette (`apps/darner/src/ui_theme.rs` & `vice_theme.rs`).
    pub const RGB_BG: Rgb = (17, 13, 28);
    pub const RGB_BANNER_L: Rgb = (42, 18, 52);
    pub const RGB_BANNER_R: Rgb = (82, 30, 76);
    pub const RGB_CARD: Rgb = (32, 22, 50);
    pub const RGB_INPUT: Rgb = (24, 17, 38);
    pub const RGB_BORDER: Rgb = (64, 46, 94);
    pub const RGB_BORDER_HI: Rgb = (238, 102, 154);
    pub const RGB_PINK: Rgb = (255, 79, 163);
    pub const RGB_CYAN: Rgb = (92, 235, 255);
    pub const RGB_MINT: Rgb = (92, 255, 184);
    pub const RGB_AMBER: Rgb = (255, 184, 92);
    pub const RGB_DANGER: Rgb = (255, 110, 138);
    pub const RGB_TEXT: Rgb = (238, 232, 248);
    pub const RGB_LABEL: Rgb = (206, 196, 224);
    pub const RGB_MUTED: Rgb = (152, 140, 178);
    pub const RGB_DARK_INK: Rgb = (18, 12, 26);

    pub const COLOR_BG: u32 = rgb_to_colorref(RGB_BG);
    pub const COLOR_CARD: u32 = rgb_to_colorref(RGB_CARD);
    pub const COLOR_INPUT: u32 = rgb_to_colorref(RGB_INPUT);
    pub const COLOR_BORDER: u32 = rgb_to_colorref(RGB_BORDER);
    pub const COLOR_BANNER: u32 = rgb_to_colorref(RGB_BANNER_L);
    pub const COLOR_ACCENT: u32 = rgb_to_colorref(RGB_PINK);
    pub const COLOR_SUBTITLE: u32 = rgb_to_colorref(RGB_LABEL);
    pub const COLOR_TEXT: u32 = rgb_to_colorref(RGB_TEXT);
    pub const COLOR_LABEL: u32 = rgb_to_colorref(RGB_LABEL);
    pub const COLOR_MUTED: u32 = rgb_to_colorref(RGB_MUTED);
    pub const COLOR_MINT: u32 = rgb_to_colorref(RGB_MINT);
    pub const COLOR_AMBER: u32 = rgb_to_colorref(RGB_AMBER);
    pub const COLOR_DANGER: u32 = rgb_to_colorref(RGB_DANGER);

    const ODS_SELECTED: u32 = 0x0001;
    const ODS_DISABLED: u32 = 0x0004;
    const ODS_FOCUS: u32 = 0x0010;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOSIZE: u32 = 0x0001;

    pub const fn rgb_to_colorref((r, g, b): Rgb) -> u32 {
        (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
    }

    pub fn mix_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
        (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
    }

    pub fn scale(px: i32, dpi: u32) -> i32 {
        (px as i64 * dpi as i64 / 96) as i32
    }

    pub fn window_dpi(hwnd: HWND) -> u32 {
        let d = unsafe { GetDpiForWindow(hwnd) };
        if d == 0 { 96 } else { d }
    }

    /// Requests Windows 10/11 dark immersive titlebar matching AndCity's dark theme.
    pub fn enable_dark_titlebar(hwnd: HWND) {
        type DwmSetAttr = unsafe extern "system" fn(HWND, u32, *const i32, u32) -> i32;
        let dll = super::to_wide("dwmapi.dll");
        unsafe {
            let hmod = LoadLibraryW(dll.as_ptr());
            if hmod.is_null() {
                return;
            }
            if let Some(raw) = GetProcAddress(hmod, c"DwmSetWindowAttribute".as_ptr().cast()) {
                let f: DwmSetAttr = std::mem::transmute(raw);
                let dark: i32 = 1;
                let _ = f(hwnd, 20, &dark, 4);
                let _ = f(hwnd, 19, &dark, 4);
            }
        }
    }

    pub fn create_font(height_px: i32, weight: i32, face: &str) -> HFONT {
        let wface = super::to_wide(face);
        unsafe {
            CreateFontW(
                -height_px,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                (DEFAULT_PITCH | FF_SWISS) as u32,
                wface.as_ptr(),
            )
        }
    }

    pub fn set_text(hwnd: HWND, text: &str) {
        let w = super::to_wide(text);
        unsafe {
            SetWindowTextW(hwnd, w.as_ptr());
        }
    }

    pub fn set_font(hwnd: HWND, font: HFONT) {
        unsafe {
            SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
        }
    }

    pub fn set_enabled(hwnd: HWND, enabled: bool) {
        unsafe {
            let mut style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            if enabled {
                style &= !WS_DISABLED;
            } else {
                style |= WS_DISABLED;
            }
            SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            );
            InvalidateRect(hwnd, std::ptr::null(), 1);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_child(
        parent: HWND,
        class: &str,
        text: &str,
        style: u32,
        ex_style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: isize,
        dpi: u32,
        font: HFONT,
    ) -> HWND {
        let wc = super::to_wide(class);
        let wt = super::to_wide(text);
        unsafe {
            let hwnd = CreateWindowExW(
                ex_style,
                wc.as_ptr(),
                wt.as_ptr(),
                style,
                scale(x, dpi),
                scale(y, dpi),
                scale(w, dpi),
                scale(h, dpi),
                parent,
                id as HMENU,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            if !font.is_null() {
                set_font(hwnd, font);
            }
            hwnd
        }
    }

    pub fn load_app_icon(hinstance: HINSTANCE) -> HICON {
        load_app_icon_sized(hinstance, 0)
    }

    pub fn load_app_icon_sized(hinstance: HINSTANCE, size: i32) -> HICON {
        unsafe {
            let flags = if size == 0 { LR_DEFAULTSIZE | LR_SHARED } else { LR_SHARED };
            let icon = LoadImageW(
                hinstance,
                1usize as *const u16,
                IMAGE_ICON,
                size,
                size,
                flags,
            );
            if icon.is_null() {
                LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
            } else {
                icon
            }
        }
    }

    /// Fills `rc` with a smooth horizontal GDI gradient from `left` to `right`.
    ///
    /// # Safety
    /// `hdc` must be a valid GDI device context.
    pub unsafe fn fill_gradient_h(
        hdc: windows_sys::Win32::Graphics::Gdi::HDC,
        rc: &RECT,
        left: Rgb,
        right: Rgb,
    ) {
        let w = (rc.right - rc.left).max(1);
        let steps = (w / 3).clamp(1, 160);
        for i in 0..steps {
            let x0 = rc.left + (i * w) / steps;
            let x1 = rc.left + ((i + 1) * w) / steps;
            if x1 <= x0 {
                continue;
            }
            let t = if steps > 1 { i as f32 / (steps - 1) as f32 } else { 0.0 };
            let brush = unsafe { CreateSolidBrush(rgb_to_colorref(mix_rgb(left, right, t))) };
            let slice = RECT { left: x0, right: x1, ..*rc };
            unsafe {
                FillRect(hdc, &slice, brush);
                DeleteObject(brush);
            }
        }
    }

    /// Draws a rounded card with solid background and 1px outline.
    ///
    /// # Safety
    /// `hdc` must be a valid GDI device context.
    pub unsafe fn draw_rounded_card(
        hdc: windows_sys::Win32::Graphics::Gdi::HDC,
        rc: &RECT,
        radius: i32,
        bg: Rgb,
        border: Rgb,
    ) {
        unsafe {
            let pen = CreatePen(0, 1, rgb_to_colorref(border));
            let brush = CreateSolidBrush(rgb_to_colorref(bg));
            let old_pen = SelectObject(hdc, pen);
            let old_brush = SelectObject(hdc, brush);
            RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius * 2, radius * 2);
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            DeleteObject(pen);
            DeleteObject(brush);
        }
    }

    /// Draws the shared AndCity Vice dusk top banner with embedded GTA VI icon and neon Pink->Cyan stripe.
    ///
    /// # Safety
    /// `hdc` must be a valid GDI device context.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn draw_header_banner(
        hdc: windows_sys::Win32::Graphics::Gdi::HDC,
        width: i32,
        banner_h: i32,
        stripe_h: i32,
        hicon: HICON,
        title: &str,
        subtitle: &str,
        font_title: HFONT,
        font_sub: HFONT,
        dpi: u32,
    ) {
        unsafe {
            let banner_rc = RECT { left: 0, top: 0, right: width, bottom: banner_h };
            fill_gradient_h(hdc, &banner_rc, RGB_BANNER_L, RGB_BANNER_R);
            let stripe_rc = RECT {
                left: 0,
                top: banner_h,
                right: width,
                bottom: banner_h + stripe_h,
            };
            fill_gradient_h(hdc, &stripe_rc, RGB_PINK, RGB_CYAN);

            let icon_sz = scale(42, dpi);
            let pad_x = scale(20, dpi);
            let mut text_x = pad_x;
            if !hicon.is_null() {
                let iy = ((banner_h - icon_sz) / 2).max(4);
                let _ = DrawIconEx(hdc, pad_x, iy, hicon, icon_sz, icon_sz, 0, std::ptr::null_mut(), DI_NORMAL);
                text_x = pad_x + icon_sz + scale(14, dpi);
            }

            SetBkMode(hdc, TRANSPARENT as i32);
            let old = SelectObject(hdc, font_title);
            SetTextColor(hdc, COLOR_TEXT);
            let wt = super::to_wide(title);
            let mut trc = RECT {
                left: text_x,
                top: scale(13, dpi),
                right: width - pad_x,
                bottom: scale(42, dpi),
            };
            DrawTextW(hdc, wt.as_ptr(), -1, &mut trc, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX);

            SelectObject(hdc, font_sub);
            SetTextColor(hdc, COLOR_LABEL);
            let ws = super::to_wide(subtitle);
            let mut src = RECT {
                left: text_x,
                top: scale(43, dpi),
                right: width - pad_x,
                bottom: banner_h - scale(6, dpi),
            };
            DrawTextW(hdc, ws.as_ptr(), -1, &mut src, DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
            SelectObject(hdc, old);
        }
    }

    /// Renders a rounded Pink->Cyan progress track (`permille` in `0..=1000`, or pulsing sweep if `sweep_tick`).
    ///
    /// # Safety
    /// `hdc` must be a valid GDI device context.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn draw_gradient_progress(
        hdc: windows_sys::Win32::Graphics::Gdi::HDC,
        rc: &RECT,
        permille: u32,
        sweep_tick: Option<u32>,
        font_bold: HFONT,
        pct_text: &str,
        dpi: u32,
    ) {
        unsafe {
            let rad = scale(7, dpi);
            draw_rounded_card(hdc, rc, rad, RGB_INPUT, RGB_BORDER);
            let pad = 2;
            let inner = RECT {
                left: rc.left + pad,
                top: rc.top + pad,
                right: rc.right - pad,
                bottom: rc.bottom - pad,
            };
            let w = (inner.right - inner.left).max(0);
            if let Some(tick) = sweep_tick
                && permille < 50
            {
                let bar_w = (w / 3).max(scale(48, dpi)).min(w);
                let span = (w - bar_w).max(1);
                let phase = (tick % 40) as f32 / 39.0;
                let tri = if phase <= 0.5 { phase * 2.0 } else { (1.0 - phase) * 2.0 };
                let bx0 = inner.left + (span as f32 * tri).round() as i32;
                let seg = RECT { left: bx0, right: (bx0 + bar_w).min(inner.right), ..inner };
                fill_gradient_h(hdc, &seg, RGB_PINK, RGB_CYAN);
            } else if permille > 0 && w > 0 {
                let fill_w = ((w as i64 * permille.min(1000) as i64) / 1000).max(scale(8, dpi).min(w) as i64) as i32;
                let seg = RECT { left: inner.left, right: (inner.left + fill_w).min(inner.right), ..inner };
                let end_col = mix_rgb(RGB_PINK, RGB_CYAN, (permille.min(1000) as f32) / 1000.0);
                fill_gradient_h(hdc, &seg, RGB_PINK, end_col);
            }

            if !pct_text.is_empty() {
                SetBkMode(hdc, TRANSPARENT as i32);
                let old = SelectObject(hdc, font_bold);
                SetTextColor(hdc, COLOR_TEXT);
                let wp = super::to_wide(pct_text);
                let mut trc = *rc;
                DrawTextW(hdc, wp.as_ptr(), -1, &mut trc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                SelectObject(hdc, old);
            }
        }
    }

    /// Renders a styled `BS_OWNERDRAW` AndCity button.
    ///
    /// # Safety
    /// `dis` must point to a valid `DRAWITEMSTRUCT` from `WM_DRAWITEM`.
    pub unsafe fn draw_owner_button(
        dis: &DRAWITEMSTRUCT,
        label: &str,
        primary: bool,
        font: HFONT,
        dpi: u32,
    ) {
        let rc = dis.rcItem;
        let disabled = (dis.itemState & ODS_DISABLED) != 0;
        let pressed = (dis.itemState & ODS_SELECTED) != 0;
        let focused = (dis.itemState & ODS_FOCUS) != 0;
        unsafe {
            let clear = CreateSolidBrush(COLOR_BG);
            FillRect(dis.hDC, &rc, clear);
            DeleteObject(clear);

            let rad = scale(7, dpi);
            let border_col = if disabled {
                (48, 36, 66)
            } else if focused || primary {
                RGB_PINK
            } else {
                RGB_BORDER_HI
            };
            let bg_col = if primary && !disabled {
                if pressed { mix_rgb(RGB_PINK, RGB_DARK_INK, 0.25) } else { RGB_PINK }
            } else if pressed && !disabled {
                (48, 34, 72)
            } else if disabled {
                (26, 18, 40)
            } else {
                RGB_CARD
            };
            draw_rounded_card(dis.hDC, &rc, rad, bg_col, border_col);
            if primary && !disabled && !pressed {
                let inner = RECT {
                    left: rc.left + 2,
                    top: rc.top + 2,
                    right: rc.right - 2,
                    bottom: rc.bottom - 2,
                };
                fill_gradient_h(dis.hDC, &inner, RGB_PINK, mix_rgb(RGB_PINK, RGB_CYAN, 0.35));
            }
            SetBkMode(dis.hDC, TRANSPARENT as i32);
            let old = SelectObject(dis.hDC, font);
            let txt_col = if disabled {
                RGB_MUTED
            } else if primary {
                RGB_DARK_INK
            } else {
                RGB_TEXT
            };
            SetTextColor(dis.hDC, rgb_to_colorref(txt_col));
            let wl = super::to_wide(label);
            let mut trc = rc;
            DrawTextW(dis.hDC, wl.as_ptr(), -1, &mut trc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(dis.hDC, old);
            let _ = GetStockObject(0);
        }
    }

    /// Renders a styled dark Vice checkbox (`BS_OWNERDRAW`) with GTA VI pink check indicator.
    ///
    /// # Safety
    /// `dis` must point to a valid `DRAWITEMSTRUCT` from `WM_DRAWITEM`.
    pub unsafe fn draw_owner_checkbox(
        dis: &DRAWITEMSTRUCT,
        label: &str,
        checked: bool,
        font: HFONT,
        dpi: u32,
    ) {
        let rc = dis.rcItem;
        let disabled = (dis.itemState & ODS_DISABLED) != 0;
        let focused = (dis.itemState & ODS_FOCUS) != 0;
        unsafe {
            let bg = CreateSolidBrush(COLOR_CARD);
            FillRect(dis.hDC, &rc, bg);
            DeleteObject(bg);

            let box_sz = scale(16, dpi);
            let bx0 = rc.left + scale(2, dpi);
            let by0 = rc.top + ((rc.bottom - rc.top - box_sz) / 2);
            let box_rc = RECT {
                left: bx0,
                top: by0,
                right: bx0 + box_sz,
                bottom: by0 + box_sz,
            };
            let box_bg = if checked {
                if disabled { mix_rgb(RGB_PINK, RGB_CARD, 0.55) } else { RGB_PINK }
            } else {
                RGB_INPUT
            };
            let box_rim = if focused {
                RGB_CYAN
            } else if checked {
                RGB_PINK
            } else {
                RGB_BORDER
            };
            draw_rounded_card(dis.hDC, &box_rc, scale(4, dpi), box_bg, box_rim);

            SetBkMode(dis.hDC, TRANSPARENT as i32);
            let old = SelectObject(dis.hDC, font);
            if checked {
                SetTextColor(dis.hDC, rgb_to_colorref(RGB_DARK_INK));
                let chk = super::to_wide("✓");
                let mut crc = box_rc;
                DrawTextW(dis.hDC, chk.as_ptr(), -1, &mut crc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }

            SetTextColor(dis.hDC, rgb_to_colorref(if disabled { RGB_MUTED } else { RGB_TEXT }));
            let wl = super::to_wide(label);
            let mut trc = RECT {
                left: bx0 + box_sz + scale(10, dpi),
                top: rc.top,
                right: rc.right,
                bottom: rc.bottom,
            };
            DrawTextW(dis.hDC, wl.as_ptr(), -1, &mut trc, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
            SelectObject(dis.hDC, old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_dlss_models_copies_missing_dlssg_from_streamline() {
        let root = std::env::temp_dir().join(format!("ac_pkg_sync_dlss_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dlss = root.join("dlss");
        let sl = root.join("streamline");
        std::fs::create_dir_all(&dlss).unwrap();
        std::fs::create_dir_all(&sl).unwrap();
        std::fs::write(dlss.join("nvngx_dlss.dll"), b"EXISTING_DLSS").unwrap();
        std::fs::write(sl.join("nvngx_dlssg.dll"), b"SL_DLSSG").unwrap();

        sync_dlss_models(&root);
        assert_eq!(std::fs::read(dlss.join("nvngx_dlss.dll")).unwrap(), b"EXISTING_DLSS");
        assert_eq!(std::fs::read(dlss.join("nvngx_dlssg.dll")).unwrap(), b"SL_DLSSG");
        let _ = std::fs::remove_dir_all(&root);
    }
}
