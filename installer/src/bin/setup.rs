#![windows_subsystem = "windows"]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use andcity_nativo_pkg::{
    DARNER_EXE_NAME, ExternalImportReport, ExtractOptions, ExtractPhase, GAME_EXE_NAME,
    GAME_PATH_FILE, LAUNCHER_EXE_NAME, SubFileReader, VERSION_FILE, auto_detect_game_dirs,
    copy_missing_vc_dlls, discover_external_report, extract_zip_archive_detailed, read_sfx_trailer,
    resolve_bundled_game_dir, resolve_game_dir_candidate, updater, vcruntime_status, win,
    write_game_path_file, write_starter_home,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
    DeleteObject, EndPaint, FillRect, GetStockObject, HBRUSH, HFONT, InvalidateRect, NULL_BRUSH,
    PAINTSTRUCT, SRCCOPY, SelectObject, SetBkColor, SetTextColor,
};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BS_OWNERDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, ES_AUTOHSCROLL,
    ES_LEFT, GetClientRect, GetMessageW, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW,
    HICON, IDC_ARROW, KillTimer, LoadCursorW, MSG, PostMessageW, PostQuitMessage, RegisterClassExW,
    SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SetTimer, SetWindowPos, ShowWindow,
    TranslateMessage, WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_DRAWITEM, WM_ERASEBKGND, WM_PAINT, WM_TIMER, WNDCLASSEXW,
    WS_BORDER, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE,
};

const SS_LEFT: u32 = 0x0000;
const SS_RIGHT: u32 = 0x0002;
const SS_PATHELLIPSIS: u32 = 0x8000;

const TITLE: &str = "GTA VI • AndCity Instalador";
const CLASS_NAME: &str = "GtaviAndCitySetupWnd";
const DEFAULT_INSTALL_DIR: &str = r"C:\Games\AndCity";

const WM_APP_PROGRESS: u32 = WM_APP + 1;
const WM_APP_DONE: u32 = WM_APP + 2;
const WM_APP_SCAN_DONE: u32 = WM_APP + 3;
const TIMER_ANIM: usize = 1;

const IDC_EDIT_DEST: isize = 101;
const IDC_BTN_BROWSE_DEST: isize = 102;
const IDC_EDIT_GAME: isize = 103;
const IDC_BTN_DETECT_GAME: isize = 104;
const IDC_BTN_BROWSE_GAME: isize = 105;
const IDC_LBL_GAME_STATUS: isize = 106;
const IDC_CHK_DESKTOP: isize = 107;
const IDC_CHK_STARTMENU: isize = 108;
const IDC_CHK_SAVES: isize = 109;
const IDC_CHK_HOMESTEAD: isize = 110;
const IDC_CHK_IMPORT_SAVES: isize = 111;
const IDC_CHK_VCREDIST: isize = 112;
const IDC_LBL_STATUS: isize = 113;
const IDC_LBL_DETAIL: isize = 114;
const IDC_LBL_STATS: isize = 115;
const IDC_BTN_INSTALL: isize = 116;
const IDC_BTN_PLAY: isize = 117;
const IDC_BTN_OPEN_DIR: isize = 118;
const IDC_BTN_CLOSE: isize = 119;

const BN_CLICKED: u16 = 0;
const EN_CHANGE: u16 = 0x0300;
const SWP_NOZORDER: u32 = 0x0004;

struct InstallJob {
    dest_dir: PathBuf,
    game_dir_input: PathBuf,
    create_desktop_shortcut: bool,
    create_start_menu_shortcut: bool,
    include_saves_and_extras: bool,
    include_homestead: bool,
    import_external_saves: bool,
    check_vcredist: bool,
}

struct InstallOutcome {
    dest_dir: PathBuf,
    game_dir: Option<PathBuf>,
    vc_needs_install: bool,
    files_written: usize,
    imported_note: Option<String>,
    warnings: Vec<String>,
}

#[derive(Clone, Debug)]
struct LiveProgress {
    permille: u32,
    indeterminate: bool,
    phase: String,
    stats: String,
    detail: String,
}

impl Default for LiveProgress {
    fn default() -> Self {
        Self {
            permille: 0,
            indeterminate: false,
            phase: "Pronto para instalar. Escolha as pastas acima e clique em \"Instalar\".".to_owned(),
            stats: String::new(),
            detail: "Configuracoes iniciais sao ajustadas automaticamente no primeiro inicio.".to_owned(),
        }
    }
}

struct ScanResult {
    detected_games: Vec<PathBuf>,
    import_report: ExternalImportReport,
}

struct UiHandles {
    dpi: u32,
    hicon: HICON,
    font_regular: HFONT,
    font_bold: HFONT,
    font_title: HFONT,
    font_subtitle: HFONT,
    bg_brush: HBRUSH,
    card_brush: HBRUSH,
    input_brush: HBRUSH,
    installing: AtomicBool,
    scanning_scarlet: AtomicBool,
    progress: Mutex<LiveProgress>,
    scan_result: Mutex<Option<ScanResult>>,
    last_outcome: Mutex<Option<Result<InstallOutcome, String>>>,
    installed_dir: Mutex<Option<PathBuf>>,
    installed_game_dir: Mutex<Option<PathBuf>>,
    // Window handles (immutable after WM_CREATE)
    edit_dest: HWND,
    btn_browse_dest: HWND,
    edit_game: HWND,
    btn_detect_game: HWND,
    btn_browse_game: HWND,
    lbl_game_status: HWND,
    lbl_note: HWND,
    chk_desktop: HWND,
    chk_startmenu: HWND,
    chk_saves: HWND,
    chk_homestead: HWND,
    chk_import_saves: HWND,
    chk_vcredist: HWND,
    lbl_status: HWND,
    lbl_detail: HWND,
    lbl_stats: HWND,
    btn_install: HWND,
    btn_play: HWND,
    btn_open_dir: HWND,
    btn_close: HWND,
}

unsafe impl Send for UiHandles {}
unsafe impl Sync for UiHandles {}

struct UiState {
    finished_ok: bool,
    sweep_tick: u32,
    // Checked states (BS_OWNERDRAW)
    opt_desktop: bool,
    opt_startmenu: bool,
    opt_saves: bool,
    opt_homestead: bool,
    opt_import_saves: bool,
    opt_vcredist: bool,
    // Labels for owner-draw controls
    lbl_chk_desktop: String,
    lbl_chk_startmenu: String,
    lbl_chk_saves: String,
    lbl_chk_homestead: String,
    lbl_chk_import_saves: String,
    lbl_chk_vcredist: String,
    install_btn_label: String,
    close_btn_label: String,
}

static HANDLES: OnceLock<UiHandles> = OnceLock::new();
static STATE: OnceLock<Mutex<UiState>> = OnceLock::new();

fn scale(px: i32, dpi: u32) -> i32 {
    win::ui::scale(px, dpi)
}

fn set_text(hwnd: HWND, text: &str) {
    win::ui::set_text(hwnd, text);
}

fn get_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

fn set_enabled(hwnd: HWND, enabled: bool) {
    win::ui::set_enabled(hwnd, enabled);
}

fn create_label(
    parent: HWND,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: isize,
    dpi: u32,
    font: HFONT,
    extra_style: u32,
) -> HWND {
    win::ui::create_child(
        parent,
        "STATIC",
        text,
        WS_CHILD | WS_VISIBLE | SS_LEFT | extra_style,
        0,
        x,
        y,
        w,
        h,
        id,
        dpi,
        font,
    )
}

fn format_mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn perform_install(
    job: &InstallJob,
    mut on_progress: impl FnMut(LiveProgress),
) -> Result<InstallOutcome, String> {
    if job.dest_dir.as_os_str().is_empty() {
        return Err("Informe uma pasta de instalacao valida.".to_owned());
    }

    on_progress(LiveProgress {
        permille: 15,
        indeterminate: true,
        phase: "Etapa 1/4 • Abrindo pacote do instalador...".to_owned(),
        stats: "2%".to_owned(),
        detail: "Lendo cabecalho e indice de arquivos...".to_owned(),
    });

    let exe_path = std::env::current_exe().map_err(|e| format!("executavel atual: {e}"))?;
    let mut exe_file = File::open(&exe_path).map_err(|e| format!("abrir instalador: {e}"))?;
    let trailer = read_sfx_trailer(&mut exe_file)
        .map_err(|e| format!("ler cabecalho do pacote: {e}"))?
        .ok_or_else(|| {
            "Este executavel nao contem o pacote de arquivos embutido (use pack_installer)."
                .to_owned()
        })?;
    let payload_reader = SubFileReader::new(exe_file, trailer)
        .map_err(|e| format!("abrir payload: {e}"))?;

    let started = Instant::now();
    let stats = extract_zip_archive_detailed(
        payload_reader,
        &job.dest_dir,
        ExtractOptions {
            include_saves_and_extras: job.include_saves_and_extras,
            include_homestead: job.include_homestead,
        },
        |p| match p.phase {
            ExtractPhase::Scanning => {
                on_progress(LiveProgress {
                    permille: p.permille,
                    indeterminate: p.permille < 10,
                    phase: format!("Etapa 1/4 • Verificando pacote ({}%)...", p.permille / 10),
                    stats: format!("{} / {} entradas", p.files_done, p.files_total.max(1)),
                    detail: p.current_file.clone(),
                });
            }
            ExtractPhase::Extracting => {
                let elapsed = started.elapsed().as_secs_f64().max(0.2);
                let speed = format_mb(p.bytes_done) / elapsed;
                let pct10 = p.permille / 10;
                on_progress(LiveProgress {
                    permille: p.permille,
                    indeterminate: false,
                    phase: format!(
                        "Etapa 2/4 • Extraindo arquivos ({pct10}% • {:.0} / {:.0} MB)",
                        format_mb(p.bytes_done),
                        format_mb(p.bytes_total)
                    ),
                    stats: format!("{}/{} • {:.1} MB/s", p.files_done, p.files_total, speed),
                    detail: p.current_file.clone(),
                });
            }
            ExtractPhase::Finished => {
                on_progress(LiveProgress {
                    permille: 930,
                    indeterminate: false,
                    phase: "Etapa 3/4 • Aplicando configuracao padrao AndCity...".to_owned(),
                    stats: "93%".to_owned(),
                    detail: "Preparando perfil portatil sem saves ou dados anteriores...".to_owned(),
                });
            }
        },
    )
    .map_err(|e| format!("Erro ao extrair arquivos: {e}"))?;

    on_progress(LiveProgress {
        permille: 940,
        indeterminate: false,
        phase: "Etapa 3/4 • Configurando perfil inicial padrao...".to_owned(),
        stats: "94%".to_owned(),
        detail: "Configurando engine nativa, idioma pt-BR e correcoes de clima...".to_owned(),
    });
    let home_dir = job.dest_dir.join("home");
    write_starter_home(&home_dir, false)
        .map_err(|e| format!("Erro ao gravar configuracoes iniciais: {e}"))?;
    if !job.dest_dir.join(VERSION_FILE).is_file() {
        let _ = updater::write_version_file(&job.dest_dir, updater::compiled_release_tag());
    }

    let mut warnings = Vec::new();
    let bundled_dest = resolve_bundled_game_dir(&job.dest_dir);
    let resolved_game = if !job.game_dir_input.as_os_str().is_empty() {
        resolve_game_dir_candidate(&job.game_dir_input)
    } else {
        bundled_dest
            .clone()
            .map(|inner| inner.unwrap_or_else(|| job.dest_dir.clone()))
    };

    let bundled_inside_dest = bundled_dest.is_some();
    if let Some(ref gd) = resolved_game
        && !bundled_inside_dest
    {
        on_progress(LiveProgress {
            permille: 950,
            indeterminate: false,
            phase: "Etapa 3/4 • Salvando localizacao do Scarlet...".to_owned(),
            stats: "95%".to_owned(),
            detail: format!("Pasta do jogo: {}", gd.display()),
        });
        let cfg = job.dest_dir.join(GAME_PATH_FILE);
        if let Err(e) = write_game_path_file(&cfg, gd) {
            warnings.push(format!("Nao foi possivel gravar {GAME_PATH_FILE}: {e}"));
        }
    }

    let mut imported_note = None;
    if job.import_external_saves {
        on_progress(LiveProgress {
            permille: 960,
            indeterminate: false,
            phase: "Etapa 3/4 • Importando saves e conquistas selecionados...".to_owned(),
            stats: "96%".to_owned(),
            detail: "Verificando Clancy / Tequila / VODKA / larp-more-better...".to_owned(),
        });
        let mut extra_roots = vec![job.dest_dir.clone()];
        if let Some(ref gd) = resolved_game {
            extra_roots.push(gd.clone());
        }
        match andcity_nativo_pkg::import_external_saves_and_achievements(&extra_roots, &home_dir) {
            Ok(out) => {
                if out.files_copied > 0 || out.achievements_merged > 0 {
                    let src = out.save_source.as_deref().unwrap_or("externo");
                    imported_note = Some(format!(
                        "Importado: {src} ({} save(s), {} conquista(s))",
                        out.files_copied, out.achievements_merged
                    ));
                }
            }
            Err(e) => warnings.push(format!("Aviso ao importar saves anteriores: {e}")),
        }
    }

    let launcher_exe = job.dest_dir.join(LAUNCHER_EXE_NAME);
    let icon_exe = launcher_exe.clone();

    if job.create_desktop_shortcut
        && let Some(desktop) = win::desktop_dir()
    {
        on_progress(LiveProgress {
            permille: 970,
            indeterminate: false,
            phase: "Etapa 4/4 • Criando atalho na Area de Trabalho...".to_owned(),
            stats: "97%".to_owned(),
            detail: "GTA VI.lnk".to_owned(),
        });
        let lnk = desktop.join("GTA VI.lnk");
        if let Err(e) = win::create_shortcut(
            &lnk,
            &launcher_exe,
            "",
            &job.dest_dir,
            &icon_exe,
            "Iniciar Grand Theft Auto VI (AndCity)",
        ) {
            warnings.push(e);
        }
    }

    if job.create_start_menu_shortcut
        && let Some(programs) = win::start_menu_programs_dir()
    {
        on_progress(LiveProgress {
            permille: 980,
            indeterminate: false,
            phase: "Etapa 4/4 • Criando atalhos no Menu Iniciar...".to_owned(),
            stats: "98%".to_owned(),
            detail: "Menu Iniciar\\Programas\\GTA VI".to_owned(),
        });
        let folder = programs.join("GTA VI");
        for (name, args, desc) in [
            ("GTA VI.lnk", "", "Iniciar Grand Theft Auto VI (AndCity)"),
            ("Configurar Pasta do Jogo.lnk", "--config", "Alterar a pasta contendo game_scarlett_master.exe"),
            ("Verificar Atualizacoes.lnk", "--check-update", "Verificar e instalar novas atualizacoes do GitHub"),
        ] {
            if let Err(e) = win::create_shortcut(&folder.join(name), &launcher_exe, args, &job.dest_dir, &icon_exe, desc) {
                warnings.push(e);
            }
        }
    }

    win::refresh_shell_icons(&job.dest_dir);

    let mut vc_needs_install = false;
    if job.check_vcredist {
        on_progress(LiveProgress {
            permille: 990,
            indeterminate: false,
            phase: "Etapa 4/4 • Verificando Microsoft Visual C++ x64...".to_owned(),
            stats: "99%".to_owned(),
            detail: "Conferindo DLLs de sistema...".to_owned(),
        });
        let sys = win::system32_dir();
        let st = vcruntime_status(&sys, &job.dest_dir, resolved_game.as_deref());
        if !st.missing_in_system.is_empty()
            && let Some(ref gd) = resolved_game
        {
            let _ = copy_missing_vc_dlls(&sys, gd, &job.dest_dir);
        }
        let st_after = vcruntime_status(&sys, &job.dest_dir, resolved_game.as_deref());
        vc_needs_install = !st_after.is_ready();
    }

    if !launcher_exe.is_file() || !job.dest_dir.join(DARNER_EXE_NAME).is_file() {
        return Err("Verificacao pos-extracao falhou: darner.exe ou GTAVI.exe ausente.".to_owned());
    }

    on_progress(LiveProgress {
        permille: 1000,
        indeterminate: false,
        phase: "Instalacao concluida com sucesso!".to_owned(),
        stats: format!("100% • {} arquivo(s)", stats.files_written),
        detail: "Tudo pronto. Clique em \"Jogar Agora\" para iniciar!".to_owned(),
    });
    Ok(InstallOutcome {
        dest_dir: job.dest_dir.clone(),
        game_dir: resolved_game,
        vc_needs_install,
        files_written: stats.files_written,
        imported_note,
        warnings,
    })
}

fn update_game_status_label(h: &UiHandles) {
    let raw = get_text(h.edit_game);
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        if h.scanning_scarlet.load(Ordering::Relaxed) {
            set_text(
                h.lbl_game_status,
                "• Procurando game_scarlett_master.exe automaticamente neste PC...",
            );
        } else {
            let dest = PathBuf::from(get_text(h.edit_dest).trim().trim_matches('"'));
            if let Some(bundled) = resolve_bundled_game_dir(&dest) {
                let shown = bundled.unwrap_or(dest);
                set_text(
                    h.lbl_game_status,
                    &format!("✓ Scarlet encontrado dentro da pasta destino: {}", shown.display()),
                );
            } else {
                set_text(
                    h.lbl_game_status,
                    "! Selecione a pasta com game_scarlett_master.exe (ou coloque-a em AndCity\\game).",
                );
            }
        }
        return;
    }
    match resolve_game_dir_candidate(Path::new(trimmed)) {
        Some(resolved) => {
            set_text(
                h.lbl_game_status,
                &format!("✓ Scarlet validado: {}", resolved.display()),
            );
        }
        None => {
            set_text(
                h.lbl_game_status,
                &format!("✗ Arquivo {GAME_EXE_NAME} nao encontrado nesta pasta."),
            );
        }
    }
}

fn trigger_background_scarlet_scan(hwnd: HWND) {
    let Some(h) = HANDLES.get() else { return };
    if h.scanning_scarlet.swap(true, Ordering::SeqCst) {
        return;
    }
    update_game_status_label(h);
    let dest_text = get_text(h.edit_dest);
    let hwnd_raw = hwnd as isize;
    std::thread::spawn(move || {
        let mut extra = Vec::new();
        let trimmed = dest_text.trim().trim_matches('"');
        if !trimmed.is_empty() {
            extra.push(PathBuf::from(trimmed));
        }
        let detected_games = auto_detect_game_dirs(&extra);
        let import_report = discover_external_report(&[], None);
        if let Some(h) = HANDLES.get() {
            *h.scan_result.lock().unwrap() = Some(ScanResult {
                detected_games,
                import_report,
            });
            h.scanning_scarlet.store(false, Ordering::Release);
            unsafe {
                PostMessageW(hwnd_raw as HWND, WM_APP_SCAN_DONE, 0, 0);
            }
        }
    });
}

fn init_controls(hwnd: HWND) {
    win::ui::enable_dark_titlebar(hwnd);
    let dpi = win::ui::window_dpi(hwnd);
    let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let hicon = win::ui::load_app_icon_sized(hinstance, scale(42, dpi));
    let font_regular = win::ui::create_font(scale(14, dpi), 400, "Bahnschrift");
    let font_bold = win::ui::create_font(scale(14, dpi), 700, "Bahnschrift");
    let font_title = win::ui::create_font(scale(22, dpi), 700, "Bahnschrift");
    let font_subtitle = win::ui::create_font(scale(13, dpi), 400, "Bahnschrift");

    let bg_brush = unsafe { CreateSolidBrush(win::ui::COLOR_BG) };
    let card_brush = unsafe { CreateSolidBrush(win::ui::COLOR_CARD) };
    let input_brush = unsafe { CreateSolidBrush(win::ui::COLOR_INPUT) };

    // Card 1: Install destination
    let _lbl1 = create_label(hwnd, "1. PASTA DE INSTALACAO DO ANDCITY (GTA VI)", 34, 98, 560, 18, 0, dpi, font_bold, 0);
    let edit_dest = win::ui::create_child(
        hwnd,
        "EDIT",
        DEFAULT_INSTALL_DIR,
        WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_LEFT as u32 | ES_AUTOHSCROLL as u32,
        0,
        34,
        120,
        466,
        26,
        IDC_EDIT_DEST,
        dpi,
        font_regular,
    );
    let btn_browse_dest = win::ui::create_child(
        hwnd,
        "BUTTON",
        "Procurar...",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        510,
        119,
        106,
        28,
        IDC_BTN_BROWSE_DEST,
        dpi,
        font_bold,
    );

    // Card 2: Scarlet game directory
    let _lbl2 = create_label(
        hwnd,
        "2. PASTA DO JOGO (contendo game_scarlett_master.exe):",
        34,
        172,
        580,
        18,
        0,
        dpi,
        font_bold,
        0,
    );
    let edit_game = win::ui::create_child(
        hwnd,
        "EDIT",
        "",
        WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_LEFT as u32 | ES_AUTOHSCROLL as u32,
        0,
        34,
        194,
        366,
        26,
        IDC_EDIT_GAME,
        dpi,
        font_regular,
    );
    let btn_detect_game = win::ui::create_child(
        hwnd,
        "BUTTON",
        "Detectar",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        408,
        193,
        94,
        28,
        IDC_BTN_DETECT_GAME,
        dpi,
        font_bold,
    );
    let btn_browse_game = win::ui::create_child(
        hwnd,
        "BUTTON",
        "Procurar...",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        510,
        193,
        106,
        28,
        IDC_BTN_BROWSE_GAME,
        dpi,
        font_bold,
    );
    let lbl_game_status = create_label(
        hwnd,
        "• Procurando game_scarlett_master.exe automaticamente...",
        34,
        226,
        582,
        18,
        IDC_LBL_GAME_STATUS,
        dpi,
        font_regular,
        SS_PATHELLIPSIS,
    );

    // Card 3: Options
    let _lbl3 = create_label(hwnd, "3. OPCOES CLICK-AND-PLAY", 34, 268, 560, 18, 0, dpi, font_bold, 0);
    let lbl_chk_desktop = "Criar atalho na Area de Trabalho (\"GTA VI\")".to_owned();
    let lbl_chk_startmenu = "Criar atalhos no Menu Iniciar (Jogar + Configurar + Atualizacoes)".to_owned();
    let lbl_chk_saves = "Configurar controles de teclado/mouse TrueKeys padrao".to_owned();
    let lbl_chk_homestead = "Incluir mod Homestead v0.5.2 (casas, garagens, decoracao e pets)".to_owned();
    let lbl_chk_import_saves = "Importar saves e conquistas de Clancy / Tequila / VODKA / LMB (buscando...)".to_owned();
    let lbl_chk_vcredist = "Verificar / instalar Microsoft Visual C++ 2015-2022 x64 (se faltar)".to_owned();

    let mk_chk = |text: &str, y: i32, id: isize| {
        win::ui::create_child(
            hwnd,
            "BUTTON",
            text,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
            0,
            34,
            y,
            582,
            24,
            id,
            dpi,
            font_regular,
        )
    };
    let chk_desktop = mk_chk(&lbl_chk_desktop, 294, IDC_CHK_DESKTOP);
    let chk_startmenu = mk_chk(&lbl_chk_startmenu, 320, IDC_CHK_STARTMENU);
    let chk_saves = mk_chk(&lbl_chk_saves, 346, IDC_CHK_SAVES);
    let chk_homestead = mk_chk(&lbl_chk_homestead, 372, IDC_CHK_HOMESTEAD);
    let chk_import_saves = mk_chk(&lbl_chk_import_saves, 398, IDC_CHK_IMPORT_SAVES);
    let chk_vcredist = mk_chk(&lbl_chk_vcredist, 424, IDC_CHK_VCREDIST);

    let lbl_note = create_label(
        hwnd,
        "Dica: A 1ª execucao compila shaders para a sua GPU e exibe a tela de criacao de perfil (nome + avatar). Tudo em modo padrao limpo.",
        22,
        464,
        604,
        34,
        0,
        dpi,
        font_subtitle,
        0,
    );

    // Live progress area
    let def_prog = LiveProgress::default();
    let lbl_status = create_label(hwnd, &def_prog.phase, 22, 506, 420, 20, IDC_LBL_STATUS, dpi, font_bold, SS_PATHELLIPSIS);
    let lbl_stats = win::ui::create_child(
        hwnd,
        "STATIC",
        "",
        WS_CHILD | WS_VISIBLE | SS_RIGHT,
        0,
        444,
        506,
        182,
        20,
        IDC_LBL_STATS,
        dpi,
        font_bold,
    );
    let lbl_detail = create_label(
        hwnd,
        &def_prog.detail,
        22,
        564,
        604,
        18,
        IDC_LBL_DETAIL,
        dpi,
        font_regular,
        SS_PATHELLIPSIS,
    );

    let btn_install = win::ui::create_child(
        hwnd,
        "BUTTON",
        "Instalar Agora",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        360,
        594,
        152,
        34,
        IDC_BTN_INSTALL,
        dpi,
        font_bold,
    );
    let btn_play = win::ui::create_child(
        hwnd,
        "BUTTON",
        "Jogar Agora",
        WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        236,
        594,
        134,
        34,
        IDC_BTN_PLAY,
        dpi,
        font_bold,
    );
    let btn_open_dir = win::ui::create_child(
        hwnd,
        "BUTTON",
        "Abrir Pasta",
        WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        378,
        594,
        134,
        34,
        IDC_BTN_OPEN_DIR,
        dpi,
        font_bold,
    );
    let btn_close = win::ui::create_child(
        hwnd,
        "BUTTON",
        "Sair",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
        0,
        520,
        594,
        106,
        34,
        IDC_BTN_CLOSE,
        dpi,
        font_bold,
    );

    let handles = UiHandles {
        dpi,
        hicon,
        font_regular,
        font_bold,
        font_title,
        font_subtitle,
        bg_brush,
        card_brush,
        input_brush,
        installing: AtomicBool::new(false),
        scanning_scarlet: AtomicBool::new(false),
        progress: Mutex::new(def_prog),
        scan_result: Mutex::new(None),
        last_outcome: Mutex::new(None),
        installed_dir: Mutex::new(None),
        installed_game_dir: Mutex::new(None),
        edit_dest,
        btn_browse_dest,
        edit_game,
        btn_detect_game,
        btn_browse_game,
        lbl_game_status,
        lbl_note,
        chk_desktop,
        chk_startmenu,
        chk_saves,
        chk_homestead,
        chk_import_saves,
        chk_vcredist,
        lbl_status,
        lbl_detail,
        lbl_stats,
        btn_install,
        btn_play,
        btn_open_dir,
        btn_close,
    };
    let ui = UiState {
        finished_ok: false,
        sweep_tick: 0,
        opt_desktop: true,
        opt_startmenu: true,
        opt_saves: true,
        opt_homestead: true,
        opt_import_saves: false,
        opt_vcredist: true,
        lbl_chk_desktop,
        lbl_chk_startmenu,
        lbl_chk_saves,
        lbl_chk_homestead,
        lbl_chk_import_saves,
        lbl_chk_vcredist,
        install_btn_label: "Instalar Agora".to_owned(),
        close_btn_label: "Sair".to_owned(),
    };
    let _ = HANDLES.set(handles);
    let _ = STATE.set(Mutex::new(ui));
    unsafe {
        SetTimer(hwnd, TIMER_ANIM, 70, None);
    }
    trigger_background_scarlet_scan(hwnd);
}

fn progress_bar_rect(dpi: u32) -> RECT {
    RECT {
        left: scale(22, dpi),
        top: scale(532, dpi),
        right: scale(626, dpi),
        bottom: scale(556, dpi),
    }
}

fn set_inputs_enabled(h: &UiHandles, enabled: bool) {
    set_enabled(h.edit_dest, enabled);
    set_enabled(h.btn_browse_dest, enabled);
    set_enabled(h.edit_game, enabled);
    set_enabled(h.btn_detect_game, enabled);
    set_enabled(h.btn_browse_game, enabled);
    set_enabled(h.chk_desktop, enabled);
    set_enabled(h.chk_startmenu, enabled);
    set_enabled(h.chk_saves, enabled);
    set_enabled(h.chk_homestead, enabled);
    set_enabled(h.chk_import_saves, enabled);
    set_enabled(h.chk_vcredist, enabled);
    set_enabled(h.btn_install, enabled);
    set_enabled(h.btn_close, enabled);
}

fn confirm_scarlet_before_install(hwnd: HWND, dest: &Path, raw_game: &mut String) -> bool {
    let trimmed = raw_game.trim().trim_matches('"').to_owned();
    if !trimmed.is_empty() {
        if let Some(resolved) = resolve_game_dir_candidate(Path::new(&trimmed)) {
            *raw_game = resolved.display().to_string();
            return true;
        }
        let pick = win::msg_yes_no(
            hwnd as isize,
            TITLE,
            &format!(
                "O caminho informado nao contem o arquivo {GAME_EXE_NAME}:\n{trimmed}\n\nDeseja selecionar a pasta correta agora?"
            ),
            true,
        );
        if pick {
            if let Some(picked) = win::pick_folder_dialog(
                hwnd as isize,
                "Selecione a pasta do GTA VI contendo game_scarlett_master.exe",
                None,
            ) {
                if let Some(resolved) = resolve_game_dir_candidate(&picked) {
                    *raw_game = resolved.display().to_string();
                    return true;
                }
                win::msg_warn(
                    hwnd as isize,
                    TITLE,
                    &format!("O arquivo {GAME_EXE_NAME} nao foi encontrado na pasta selecionada."),
                );
            }
            return false;
        }
        return win::msg_yes_no(
            hwnd as isize,
            TITLE,
            "Deseja continuar a instalacao agora e apontar a pasta do jogo ao abrir o GTA VI depois?",
            false,
        );
    }

    if let Some(bundled) = resolve_bundled_game_dir(dest) {
        let resolved = bundled.unwrap_or_else(|| dest.to_path_buf());
        *raw_game = resolved.display().to_string();
        return true;
    }

    let pick_now = win::msg_yes_no(
        hwnd as isize,
        TITLE,
        "A pasta contendo \"game_scarlett_master.exe\" (pasta Scarlet/game) ainda nao foi definida.\n\nDeseja localizar a pasta do GTA VI agora antes de instalar?\n(Dica: clique em Nao apenas se quiser copiar a pasta \"game\" para dentro de AndCity depois.)",
        false,
    );
    if pick_now {
        if let Some(picked) = win::pick_folder_dialog(
            hwnd as isize,
            "Selecione a pasta contendo game_scarlett_master.exe",
            Some(dest),
        ) {
            if let Some(resolved) = resolve_game_dir_candidate(&picked) {
                *raw_game = resolved.display().to_string();
                return true;
            }
            win::msg_warn(
                hwnd as isize,
                TITLE,
                &format!("O arquivo {GAME_EXE_NAME} nao foi encontrado em:\n{}", picked.display()),
            );
        }
        return false;
    }
    true
}

fn start_install(hwnd: HWND) {
    let Some(h) = HANDLES.get() else { return };
    if h.installing.load(Ordering::SeqCst) {
        return;
    }
    let dest_initial = get_text(h.edit_dest).trim().trim_matches('"').to_owned();
    let mut game = get_text(h.edit_game).trim().trim_matches('"').to_owned();
    if dest_initial.is_empty() {
        win::msg_warn(hwnd as isize, TITLE, "Informe uma pasta de instalacao valida.");
        return;
    }
    if !confirm_scarlet_before_install(hwnd, Path::new(&dest_initial), &mut game) {
        return;
    }

    set_text(h.edit_game, &game);
    let dest = get_text(h.edit_dest).trim().trim_matches('"').to_owned();
    if h.installing.swap(true, Ordering::SeqCst) {
        return;
    }

    let initial = LiveProgress {
        permille: 10,
        indeterminate: true,
        phase: "Etapa 1/4 • Iniciando instalacao e abrindo pacote...".to_owned(),
        stats: "Iniciando...".to_owned(),
        detail: "Lendo indice dos arquivos do AndCity...".to_owned(),
    };
    *h.progress.lock().unwrap() = initial.clone();

    let job = {
        let mut ui = STATE.get().unwrap().lock().unwrap();
        ui.install_btn_label = "Instalando...".to_owned();
        InstallJob {
            dest_dir: PathBuf::from(dest),
            game_dir_input: PathBuf::from(game),
            create_desktop_shortcut: ui.opt_desktop,
            create_start_menu_shortcut: ui.opt_startmenu,
            include_saves_and_extras: ui.opt_saves,
            include_homestead: ui.opt_homestead,
            import_external_saves: ui.opt_import_saves,
            check_vcredist: ui.opt_vcredist,
        }
    };

    // Update Win32 controls outside every mutex lock so synchronous WM_CTLCOLOR* can never deadlock.
    set_inputs_enabled(h, false);
    set_text(h.lbl_status, &initial.phase);
    set_text(h.lbl_stats, &initial.stats);
    set_text(h.lbl_detail, &initial.detail);

    let pb = progress_bar_rect(h.dpi);
    unsafe {
        InvalidateRect(hwnd, &pb, 0);
        InvalidateRect(h.btn_install, std::ptr::null(), 0);
    }

    let hwnd_raw = hwnd as isize;
    let last_post = AtomicU64::new(0);
    let clock = Instant::now();
    std::thread::spawn(move || {
        let res = perform_install(&job, |prog| {
            let Some(h) = HANDLES.get() else { return };
            let prev_phase_diff = {
                let mut g = h.progress.lock().unwrap();
                let changed = prog.phase != g.phase || prog.permille >= 930 || prog.indeterminate;
                *g = prog;
                changed
            };
            let now_ms = clock.elapsed().as_millis() as u64;
            let prev_ms = last_post.load(Ordering::Relaxed);
            if prev_phase_diff || now_ms.saturating_sub(prev_ms) >= 65 {
                last_post.store(now_ms, Ordering::Relaxed);
                unsafe {
                    PostMessageW(hwnd_raw as HWND, WM_APP_PROGRESS, 0, 0);
                }
            }
        });
        if let Some(h) = HANDLES.get() {
            *h.last_outcome.lock().unwrap() = Some(res);
            h.installing.store(false, Ordering::SeqCst);
        }
        unsafe {
            PostMessageW(hwnd_raw as HWND, WM_APP_DONE, 0, 0);
        }
    });
}

fn on_paint(hwnd: HWND) {
    let Some(h) = HANDLES.get() else { return };
    let prog = h.progress.lock().unwrap().clone();
    let (finished_ok, sweep_tick) = STATE
        .get()
        .and_then(|m| m.lock().ok())
        .map(|ui| (ui.finished_ok, ui.sweep_tick))
        .unwrap_or((false, 0));
    let installing = h.installing.load(Ordering::Relaxed);

    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, rc.right.max(1), rc.bottom.max(1));
        let old = SelectObject(mem, bmp);

        FillRect(mem, &rc, h.bg_brush);
        let banner_h = scale(76, h.dpi);
        let stripe_h = scale(3, h.dpi);
        win::ui::draw_header_banner(
            mem,
            rc.right,
            banner_h,
            stripe_h,
            h.hicon,
            "GRAND THEFT AUTO VI",
            "ANDCITY • CLICK-AND-PLAY • INSTALADOR NATIVO",
            h.font_title,
            h.font_subtitle,
            h.dpi,
        );

        // Vice dusk section cards behind the 3 groups.
        let rad = scale(10, h.dpi);
        for (top, bot) in [(88, 156), (164, 250), (258, 456)] {
            let card = RECT {
                left: scale(20, h.dpi),
                top: scale(top, h.dpi),
                right: scale(628, h.dpi),
                bottom: scale(bot, h.dpi),
            };
            win::ui::draw_rounded_card(mem, &card, rad, win::ui::RGB_CARD, win::ui::RGB_BORDER);
        }

        let pct_label = if installing || finished_ok {
            format!("{}%", prog.permille / 10)
        } else {
            String::new()
        };
        let pb = progress_bar_rect(h.dpi);
        win::ui::draw_gradient_progress(
            mem,
            &pb,
            prog.permille,
            prog.indeterminate.then_some(sweep_tick),
            h.font_bold,
            &pct_label,
            h.dpi,
        );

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
            init_controls(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            on_paint(hwnd);
            0
        }
        WM_TIMER => {
            if let Some(h) = HANDLES.get()
                && h.installing.load(Ordering::Relaxed)
                && h.progress.lock().unwrap().indeterminate
            {
                if let Some(m) = STATE.get()
                    && let Ok(mut ui) = m.lock()
                {
                    ui.sweep_tick = ui.sweep_tick.wrapping_add(1);
                }
                let pb = progress_bar_rect(h.dpi);
                unsafe {
                    InvalidateRect(hwnd, &pb, 0);
                }
            }
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wparam as windows_sys::Win32::Graphics::Gdi::HDC;
            if let Some(h) = HANDLES.get() {
                unsafe {
                    SetBkColor(hdc, win::ui::COLOR_INPUT);
                    SetTextColor(hdc, win::ui::COLOR_TEXT);
                }
                return h.input_brush as isize;
            }
            unsafe { GetStockObject(NULL_BRUSH as i32) as isize }
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as windows_sys::Win32::Graphics::Gdi::HDC;
            let ctrl = lparam as HWND;
            if let Some(h) = HANDLES.get() {
                let in_card = ctrl != h.lbl_note && ctrl != h.lbl_status && ctrl != h.lbl_detail && ctrl != h.lbl_stats;
                let (bg_col, brush) = if in_card {
                    (win::ui::COLOR_CARD, h.card_brush)
                } else {
                    (win::ui::COLOR_BG, h.bg_brush)
                };
                unsafe {
                    SetBkColor(hdc, bg_col);
                    if ctrl == h.lbl_game_status {
                        let txt = get_text(ctrl);
                        if txt.starts_with('✓') {
                            SetTextColor(hdc, win::ui::COLOR_MINT);
                        } else if txt.starts_with('✗') {
                            SetTextColor(hdc, win::ui::COLOR_DANGER);
                        } else if txt.starts_with('!') || txt.starts_with('•') {
                            SetTextColor(hdc, win::ui::COLOR_AMBER);
                        } else {
                            SetTextColor(hdc, win::ui::COLOR_MUTED);
                        }
                    } else if ctrl == h.lbl_stats {
                        SetTextColor(hdc, win::ui::COLOR_AMBER);
                    } else if ctrl == h.lbl_detail || ctrl == h.lbl_note {
                        SetTextColor(hdc, win::ui::COLOR_MUTED);
                    } else {
                        SetTextColor(hdc, win::ui::COLOR_TEXT);
                    }
                }
                return brush as isize;
            }
            unsafe { GetStockObject(NULL_BRUSH as i32) as isize }
        }
        WM_DRAWITEM => {
            let dis = unsafe { &*(lparam as *const DRAWITEMSTRUCT) };
            let Some(h) = HANDLES.get() else { return 0 };
            let Some(m) = STATE.get() else { return 0 };
            let id = dis.CtlID as isize;
            enum DrawKind {
                Btn(String, bool, HFONT),
                Chk(String, bool),
            }
            let item = {
                let Ok(ui) = m.lock() else { return 0 };
                match id {
                    IDC_BTN_INSTALL => Some(DrawKind::Btn(ui.install_btn_label.clone(), true, h.font_bold)),
                    IDC_BTN_PLAY => Some(DrawKind::Btn("Jogar Agora".to_owned(), true, h.font_bold)),
                    IDC_BTN_BROWSE_DEST | IDC_BTN_BROWSE_GAME => Some(DrawKind::Btn("Procurar...".to_owned(), false, h.font_bold)),
                    IDC_BTN_DETECT_GAME => Some(DrawKind::Btn("Detectar".to_owned(), false, h.font_bold)),
                    IDC_BTN_OPEN_DIR => Some(DrawKind::Btn("Abrir Pasta".to_owned(), false, h.font_bold)),
                    IDC_BTN_CLOSE => Some(DrawKind::Btn(ui.close_btn_label.clone(), false, h.font_bold)),
                    IDC_CHK_DESKTOP => Some(DrawKind::Chk(ui.lbl_chk_desktop.clone(), ui.opt_desktop)),
                    IDC_CHK_STARTMENU => Some(DrawKind::Chk(ui.lbl_chk_startmenu.clone(), ui.opt_startmenu)),
                    IDC_CHK_SAVES => Some(DrawKind::Chk(ui.lbl_chk_saves.clone(), ui.opt_saves)),
                    IDC_CHK_HOMESTEAD => Some(DrawKind::Chk(ui.lbl_chk_homestead.clone(), ui.opt_homestead)),
                    IDC_CHK_IMPORT_SAVES => Some(DrawKind::Chk(ui.lbl_chk_import_saves.clone(), ui.opt_import_saves)),
                    IDC_CHK_VCREDIST => Some(DrawKind::Chk(ui.lbl_chk_vcredist.clone(), ui.opt_vcredist)),
                    _ => None,
                }
            };
            let Some(item) = item else { return 0 };
            unsafe {
                match item {
                    DrawKind::Btn(label, primary, font) => win::ui::draw_owner_button(dis, &label, primary, font, h.dpi),
                    DrawKind::Chk(label, checked) => win::ui::draw_owner_checkbox(dis, &label, checked, h.font_regular, h.dpi),
                }
            }
            1
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as isize;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            match (id, code) {
                (IDC_EDIT_GAME, EN_CHANGE) | (IDC_EDIT_DEST, EN_CHANGE) => {
                    if let Some(h) = HANDLES.get() {
                        update_game_status_label(h);
                    }
                }
                (IDC_BTN_DETECT_GAME, BN_CLICKED) => trigger_background_scarlet_scan(hwnd),
                (IDC_CHK_DESKTOP | IDC_CHK_STARTMENU | IDC_CHK_SAVES | IDC_CHK_HOMESTEAD | IDC_CHK_IMPORT_SAVES | IDC_CHK_VCREDIST, BN_CLICKED) => {
                    if let Some(h) = HANDLES.get()
                        && let Some(m) = STATE.get()
                        && let Ok(mut ui) = m.lock()
                    {
                        let target_hwnd = match id {
                            IDC_CHK_DESKTOP => { ui.opt_desktop = !ui.opt_desktop; h.chk_desktop }
                            IDC_CHK_STARTMENU => { ui.opt_startmenu = !ui.opt_startmenu; h.chk_startmenu }
                            IDC_CHK_SAVES => { ui.opt_saves = !ui.opt_saves; h.chk_saves }
                            IDC_CHK_HOMESTEAD => { ui.opt_homestead = !ui.opt_homestead; h.chk_homestead }
                            IDC_CHK_IMPORT_SAVES => { ui.opt_import_saves = !ui.opt_import_saves; h.chk_import_saves }
                            _ => { ui.opt_vcredist = !ui.opt_vcredist; h.chk_vcredist }
                        };
                        drop(ui);
                        unsafe {
                            InvalidateRect(target_hwnd, std::ptr::null(), 0);
                        }
                    }
                }
                (IDC_BTN_BROWSE_DEST, BN_CLICKED) => {
                    let Some(h) = HANDLES.get() else { return 0 };
                    let cur_text = get_text(h.edit_dest);
                    let cur = PathBuf::from(cur_text);
                    let initial = cur.exists().then_some(cur.as_path());
                    if let Some(picked) = win::pick_folder_dialog(
                        hwnd as isize,
                        "Escolha a pasta onde instalar o AndCity",
                        initial,
                    ) {
                        let final_path = if picked
                            .file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| {
                                n.eq_ignore_ascii_case("AndCity") || n.eq_ignore_ascii_case("GTAVI")
                            }) {
                            picked
                        } else if picked.read_dir().map(|mut d| d.next().is_some()).unwrap_or(false)
                        {
                            picked.join("AndCity")
                        } else {
                            picked
                        };
                        set_text(h.edit_dest, &final_path.display().to_string());
                    }
                }
                (IDC_BTN_BROWSE_GAME, BN_CLICKED) => {
                    let Some(h) = HANDLES.get() else { return 0 };
                    let cur_text = get_text(h.edit_game);
                    let cur = PathBuf::from(cur_text);
                    let initial = cur.exists().then_some(cur.as_path());
                    if let Some(picked) = win::pick_folder_dialog(
                        hwnd as isize,
                        "Selecione a pasta do GTA VI contendo game_scarlett_master.exe",
                        initial,
                    ) {
                        let shown = resolve_game_dir_candidate(&picked).unwrap_or(picked);
                        set_text(h.edit_game, &shown.display().to_string());
                        update_game_status_label(h);
                    }
                }
                (IDC_BTN_INSTALL, BN_CLICKED) => start_install(hwnd),
                (IDC_BTN_PLAY, BN_CLICKED) => {
                    if let Some(h) = HANDLES.get() {
                        let dest = h.installed_dir.lock().unwrap().clone();
                        if let Some(dir) = dest {
                            let launcher = dir.join(LAUNCHER_EXE_NAME);
                            win::shell_open(hwnd as isize, &launcher.display().to_string());
                            unsafe {
                                DestroyWindow(hwnd);
                            }
                        }
                    }
                }
                (IDC_BTN_OPEN_DIR, BN_CLICKED) => {
                    if let Some(h) = HANDLES.get() {
                        let dest = h.installed_dir.lock().unwrap().clone();
                        if let Some(dir) = dest {
                            win::shell_open(hwnd as isize, &dir.display().to_string());
                        }
                    }
                }
                (IDC_BTN_CLOSE, BN_CLICKED) => unsafe {
                    DestroyWindow(hwnd);
                },
                _ => {}
            }
            0
        }
        WM_APP_SCAN_DONE => {
            let Some(h) = HANDLES.get() else { return 0 };
            let res = h.scan_result.lock().unwrap().take();
            if let Some(scan) = res {
                let cur_game = get_text(h.edit_game);
                let cur_valid = !cur_game.trim().is_empty()
                    && resolve_game_dir_candidate(Path::new(cur_game.trim())).is_some();
                if !cur_valid {
                    let dest = PathBuf::from(get_text(h.edit_dest).trim().trim_matches('"'));
                    let auto_pick = resolve_bundled_game_dir(&dest)
                        .map(|inner| inner.unwrap_or_else(|| dest.clone()))
                        .or_else(|| scan.detected_games.first().cloned());
                    if let Some(found) = auto_pick {
                        set_text(h.edit_game, &found.display().to_string());
                    }
                }

                {
                    let mut ui = STATE.get().unwrap().lock().unwrap();
                    if scan.import_report.has_any() {
                        let srcs = scan.import_report.source_summary();
                        let srcs = if srcs.is_empty() { "Perfis locais".to_owned() } else { srcs };
                        ui.lbl_chk_import_saves = format!(
                            "Importar saves e conquistas ({srcs}: {} arq., {} conq.)",
                            scan.import_report.total_save_files, scan.import_report.achievement_entries
                        );
                        ui.opt_import_saves = true;
                    } else {
                        ui.lbl_chk_import_saves =
                            "Importar saves e conquistas de Clancy / Tequila / VODKA / LMB (nenhum encontrado)"
                                .to_owned();
                        ui.opt_import_saves = false;
                    }
                }
                update_game_status_label(h);
                unsafe {
                    InvalidateRect(h.chk_import_saves, std::ptr::null(), 0);
                }
            } else {
                update_game_status_label(h);
            }
            0
        }
        WM_APP_PROGRESS => {
            let Some(h) = HANDLES.get() else { return 0 };
            let prog = h.progress.lock().unwrap().clone();
            {
                let mut ui = STATE.get().unwrap().lock().unwrap();
                ui.install_btn_label = format!("Instalando... {}%", prog.permille / 10);
            }
            set_text(h.lbl_status, &prog.phase);
            set_text(h.lbl_stats, &prog.stats);
            set_text(h.lbl_detail, &prog.detail);
            let pb = progress_bar_rect(h.dpi);
            unsafe {
                InvalidateRect(hwnd, &pb, 0);
                InvalidateRect(h.btn_install, std::ptr::null(), 0);
            }
            0
        }
        WM_APP_DONE => {
            let Some(h) = HANDLES.get() else { return 0 };
            let outcome = h.last_outcome.lock().unwrap().take();
            match outcome {
                Some(Ok(ok)) => {
                    let (vc_ask, dest, gd, warnings, count, imported_note) = (
                        ok.vc_needs_install,
                        ok.dest_dir,
                        ok.game_dir,
                        ok.warnings,
                        ok.files_written,
                        ok.imported_note,
                    );
                    if vc_ask {
                        let yes = win::msg_yes_no(
                            hwnd as isize,
                            TITLE,
                            "O Microsoft Visual C++ 2015-2022 Redistributable (x64) nao foi detectado neste Windows.\n\nDeseja baixar e instalar agora do site oficial da Microsoft?",
                            true,
                        );
                        if yes && let Err(e) = win::install_vc_redist_x64(hwnd as isize, true) {
                            win::msg_warn(hwnd as isize, TITLE, &e);
                        }
                    }

                    *h.installed_dir.lock().unwrap() = Some(dest.clone());
                    *h.installed_game_dir.lock().unwrap() = gd.clone();
                    {
                        let mut p = h.progress.lock().unwrap();
                        p.permille = 1000;
                        p.indeterminate = false;
                    }
                    {
                        let mut ui = STATE.get().unwrap().lock().unwrap();
                        ui.finished_ok = true;
                        ui.close_btn_label = "Fechar".to_owned();
                    }
                    unsafe {
                        ShowWindow(h.btn_install, SW_HIDE);
                        ShowWindow(h.btn_play, SW_SHOW);
                        ShowWindow(h.btn_open_dir, SW_SHOW);
                    }
                    set_enabled(h.btn_close, true);
                    let summary_msg = if let Some(ref note) = imported_note {
                        format!("Instalacao concluida ({count} arq.)! {note}")
                    } else {
                        format!("Instalacao concluida ({count} arquivos)! Clique em \"Jogar Agora\".")
                    };
                    set_text(h.lbl_status, &summary_msg);
                    set_text(h.lbl_stats, &format!("100% • {count} arq."));
                    set_text(h.lbl_detail, &format!("Instalado em: {}", dest.display()));
                    let pb = progress_bar_rect(h.dpi);
                    unsafe {
                        InvalidateRect(hwnd, &pb, 0);
                        InvalidateRect(h.btn_close, std::ptr::null(), 0);
                    }

                    if !warnings.is_empty() {
                        win::msg_warn(
                            hwnd as isize,
                            TITLE,
                            &format!("Instalado com avisos:\n{}", warnings.join("\n")),
                        );
                    } else if gd.is_none() {
                        win::msg_info(
                            hwnd as isize,
                            TITLE,
                            "Instalacao concluida!\n\nAo clicar em \"Jogar Agora\" ou no atalho da Area de Trabalho, sera pedido uma unica vez para apontar a pasta com game_scarlett_master.exe.",
                        );
                    }
                }
                Some(Err(err)) => {
                    {
                        let mut ui = STATE.get().unwrap().lock().unwrap();
                        ui.install_btn_label = "Instalar Agora".to_owned();
                    }
                    {
                        let mut p = h.progress.lock().unwrap();
                        p.indeterminate = false;
                    }
                    set_inputs_enabled(h, true);
                    set_text(h.lbl_status, "Falha durante a instalacao.");
                    set_text(h.lbl_stats, "Erro");
                    set_text(h.lbl_detail, &err);
                    let pb = progress_bar_rect(h.dpi);
                    unsafe {
                        InvalidateRect(hwnd, &pb, 0);
                        InvalidateRect(h.btn_install, std::ptr::null(), 0);
                    }
                    win::msg_error(hwnd as isize, TITLE, &err);
                }
                None => {}
            }
            0
        }
        WM_CLOSE => {
            let busy = HANDLES
                .get()
                .is_some_and(|h| h.installing.load(Ordering::SeqCst));
            if !busy {
                unsafe {
                    let _ = KillTimer(hwnd, TIMER_ANIM);
                    DestroyWindow(hwnd);
                }
            }
            0
        }
        WM_DESTROY => {
            if let Some(h) = HANDLES.get() {
                unsafe {
                    let _ = KillTimer(hwnd, TIMER_ANIM);
                    DeleteObject(h.font_regular);
                    DeleteObject(h.font_bold);
                    DeleteObject(h.font_title);
                    DeleteObject(h.font_subtitle);
                    DeleteObject(h.bg_brush);
                    DeleteObject(h.card_brush);
                    DeleteObject(h.input_brush);
                }
            }
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn run_silent_cli(args: &[String]) -> i32 {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    let mut dest_dir = PathBuf::from(DEFAULT_INSTALL_DIR);
    let mut game_dir_input = PathBuf::new();
    let mut create_shortcuts = true;
    let mut include_saves = true;
    let mut include_homestead = true;
    let mut import_external_saves = true;
    let mut check_vcredist = true;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dir" if i + 1 < args.len() => {
                dest_dir = PathBuf::from(&args[i + 1]);
                i += 1;
            }
            "--game" if i + 1 < args.len() => {
                game_dir_input = PathBuf::from(&args[i + 1]);
                i += 1;
            }
            "--no-shortcuts" => create_shortcuts = false,
            "--no-save" | "--no-saves" => include_saves = false,
            "--no-homestead" => include_homestead = false,
            "--no-import-saves" => import_external_saves = false,
            "--no-vc-check" => check_vcredist = false,
            _ => {}
        }
        i += 1;
    }

    let job = InstallJob {
        dest_dir,
        game_dir_input,
        create_desktop_shortcut: create_shortcuts,
        create_start_menu_shortcut: create_shortcuts,
        include_saves_and_extras: include_saves,
        include_homestead,
        import_external_saves,
        check_vcredist,
    };

    let mut last_pct = u64::MAX;
    match perform_install(&job, |prog| {
        let pct = u64::from(prog.permille / 10);
        if pct != last_pct && (pct % 10 == 0 || pct == 100) {
            println!("[{pct:3}%] {} ({})", prog.phase, prog.detail);
            last_pct = pct;
        }
    }) {
        Ok(ok) => {
            println!(
                "OK: dest={} files_written={} game_dir={} vc_needs_install={}",
                ok.dest_dir.display(),
                ok.files_written,
                ok.game_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<unset>".to_owned()),
                ok.vc_needs_install
            );
            for w in ok.warnings {
                eprintln!("WARN: {w}");
            }
            0
        }
        Err(e) => {
            eprintln!("ERR: {e}");
            1
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a.eq_ignore_ascii_case("--silent")) {
        std::process::exit(run_silent_cli(&args));
    }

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

        if RegisterClassExW(&wc) == 0 {
            win::msg_error(0, TITLE, "Falha ao registrar janela do instalador.");
            std::process::exit(1);
        }

        let scr_w = GetSystemMetrics(SM_CXSCREEN);
        let scr_h = GetSystemMetrics(SM_CYSCREEN);
        let mut win_w = 664;
        let mut win_h = 682;
        let x = ((scr_w - win_w) / 2).max(40);
        let y = ((scr_h - win_h) / 2).max(40);

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
            x,
            y,
            win_w,
            win_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            win::msg_error(0, TITLE, "Falha ao criar janela do instalador.");
            std::process::exit(1);
        }

        let dpi = win::ui::window_dpi(hwnd);
        if dpi != 96 {
            win_w = scale(win_w, dpi);
            win_h = scale(win_h, dpi);
            let nx = ((scr_w - win_w) / 2).max(20);
            let ny = ((scr_h - win_h) / 2).max(20);
            SetWindowPos(hwnd, std::ptr::null_mut(), nx, ny, win_w, win_h, SWP_NOZORDER);
        }

        ShowWindow(hwnd, SW_SHOW);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if windows_sys::Win32::UI::WindowsAndMessaging::IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
