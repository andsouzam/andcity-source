#![windows_subsystem = "windows"]

use std::path::{Path, PathBuf};

use andcity_nativo_pkg::{
    DARNER_EXE_NAME, GAME_EXE_NAME, GAME_PATH_FILE, LAUNCHER_EXE_NAME, auto_detect_game_dirs,
    copy_missing_vc_dlls, read_game_path_file, resolve_bundled_game_dir, resolve_game_dir_candidate,
    updater, vcruntime_status, win, write_game_path_file, write_starter_home,
};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

const TITLE: &str = "Grand Theft Auto VI";

fn resolve_install_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("caminho do executavel: {e}"))?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "pasta de instalacao invalida".to_owned())
}

fn ensure_runtime_files(install_dir: &Path) -> Result<(), String> {
    let darner = install_dir.join(DARNER_EXE_NAME);
    let sdl = install_dir.join("SDL3.dll");
    if !darner.is_file() || !sdl.is_file() {
        return Err(format!(
            "Arquivos principais ausentes na pasta:\n{}\n\nVerifique se {} e SDL3.dll estao ao lado de {}.",
            install_dir.display(),
            DARNER_EXE_NAME,
            LAUNCHER_EXE_NAME
        ));
    }
    Ok(())
}

fn prompt_and_pick_game_dir(initial: Option<&Path>, auto_found: Option<&Path>) -> Option<PathBuf> {
    if let Some(found) = auto_found {
        let msg = format!(
            "Jogo encontrado automaticamente em:\n{}\n\nDeseja usar esta pasta para o GTA VI?\n(Clique em Nao para escolher outra pasta manualmente)",
            found.display()
        );
        if win::msg_yes_no(0, TITLE, &msg, false) {
            return Some(found.to_path_buf());
        }
    } else {
        let msg = format!(
            "Selecione a pasta do jogo onde esta o arquivo:\n{GAME_EXE_NAME}\n\n(Recomendado: coloque a pasta \"game\" dentro de \"AndCity\" para deteccao automatica.)"
        );
        win::msg_info(0, TITLE, &msg);
    }

    loop {
        let picked = win::pick_folder_dialog(
            0,
            "Selecione a pasta contendo game_scarlett_master.exe",
            initial,
        )?;
        if let Some(resolved) = resolve_game_dir_candidate(&picked) {
            return Some(resolved);
        }
        let retry = win::msg_yes_no(
            0,
            TITLE,
            &format!(
                "O arquivo {GAME_EXE_NAME} nao foi encontrado em:\n{}\n\nDeseja tentar outra pasta?",
                picked.display()
            ),
            true,
        );
        if !retry {
            return None;
        }
    }
}

fn ensure_vc_runtime(install_dir: &Path, game_dir: Option<&Path>) -> Result<(), String> {
    let sys = win::system32_dir();
    let status = vcruntime_status(&sys, install_dir, game_dir);
    if status.is_ready() {
        if !status.missing_in_system.is_empty()
            && let Some(gd) = game_dir
        {
            let _ = copy_missing_vc_dlls(&sys, gd, install_dir);
        }
        return Ok(());
    }

    let missing_list = status.missing_effective.join(", ");
    let ask = format!(
        "O Windows ainda nao possui as DLLs do Microsoft Visual C++ 2015-2022 (x64):\n{}\n\nElas sao necessarias para executar o jogo.\nDeseja baixar e instalar automaticamente pelo site oficial da Microsoft agora?",
        missing_list
    );
    if !win::msg_yes_no(0, TITLE, &ask, true) {
        return Err("Instalacao do VC++ Redistributable (x64) cancelada pelo usuario.".to_owned());
    }
    win::install_vc_redist_x64(0, true)?;

    let recheck = vcruntime_status(&sys, install_dir, game_dir);
    if !recheck.is_ready() {
        return Err(format!(
            "As bibliotecas ({}) ainda nao foram encontradas apos a instalacao.\nReinicie o PC ou instale manualmente o VC++ Redistributable x64.",
            recheck.missing_effective.join(", ")
        ));
    }
    Ok(())
}

fn run_check_mode(install_dir: &Path) -> i32 {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    let cfg_path = install_dir.join(GAME_PATH_FILE);
    let bundled = resolve_bundled_game_dir(install_dir);
    let has_bundled = bundled.is_some();
    let configured = read_game_path_file(&cfg_path);
    let auto = auto_detect_game_dirs(&[install_dir.to_path_buf()]);
    let chosen_game = match bundled {
        Some(None) => Some(install_dir.to_path_buf()),
        Some(Some(g)) => Some(g),
        None => configured.or_else(|| auto.first().cloned()),
    };
    let sys = win::system32_dir();
    let vc = vcruntime_status(&sys, install_dir, chosen_game.as_deref());
    let has_darner = install_dir.join(DARNER_EXE_NAME).is_file();
    let has_sdl = install_dir.join("SDL3.dll").is_file();
    let has_home = install_dir
        .join("home")
        .join("data")
        .join("7952987A")
        .join("menu_style.ini")
        .is_file();
    let has_native_bin = install_dir.join("native").join("darner_native.dll").is_file()
        && install_dir.join("native").join("darner-native.exe").is_file();
    let has_first_init_done = install_dir.join("native").join("render.pack").is_file()
        && install_dir.join("native").join("darner.exe").is_file();
    let has_homestead = install_dir.join("mods").join("homestead.dll").is_file()
        && install_dir.join("mods").join("Homestead").join("listings.tsv").is_file();
    let installed_ver = updater::installed_version(install_dir);

    println!("install_dir={}", install_dir.display());
    println!("version={installed_ver}");
    println!("bundled_game={has_bundled}");
    println!("darner_exe={has_darner}");
    println!("native_runtime={has_native_bin}");
    println!("first_init_done={has_first_init_done}");
    println!("sdl3_dll={has_sdl}");
    println!("starter_home={has_home}");
    println!("homestead_mod={has_homestead}");
    println!(
        "game_dir={}",
        chosen_game
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<unset>".to_owned())
    );
    println!("vc_ready={}", vc.is_ready());

    if has_darner && has_native_bin && has_sdl && has_home && chosen_game.is_some() {
        0
    } else {
        1
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let force_config = args.iter().any(|a| a.eq_ignore_ascii_case("--config"));
    let check_only = args.iter().any(|a| a.eq_ignore_ascii_case("--check"));
    let check_update = args
        .iter()
        .any(|a| a.eq_ignore_ascii_case("--check-update") || a.eq_ignore_ascii_case("--update"));
    let no_update = args.iter().any(|a| a.eq_ignore_ascii_case("--no-update"));
    let enable_logs = args
        .iter()
        .any(|a| a.eq_ignore_ascii_case("--logs") || a.eq_ignore_ascii_case("--debug"))
        || std::env::var("ANDCITY_LOGS")
            .ok()
            .or_else(|| std::env::var("DARNER_PLAY_LOG").ok())
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"));
    let updated_to = args
        .windows(2)
        .find(|w| w[0].eq_ignore_ascii_case("--updated"))
        .map(|w| w[1].clone());

    let install_dir = match resolve_install_dir() {
        Ok(d) => d,
        Err(e) => {
            win::msg_error(0, TITLE, &e);
            std::process::exit(1);
        }
    };

    updater::cleanup_old_executables(&install_dir);

    if check_only {
        std::process::exit(run_check_mode(&install_dir));
    }

    if let Some(tag) = updated_to {
        win::msg_info(
            0,
            TITLE,
            &format!("Atualizacao concluida!\n\nO GTAVI foi atualizado para a versao {tag} e sera iniciado agora."),
        );
    } else if !no_update && !force_config {
        if let Some(new_tag) = updater::maybe_update_interactive(&install_dir, TITLE, check_update) {
            if let Err(e) = updater::relaunch_updated(&install_dir, &new_tag) {
                win::msg_error(0, TITLE, &e);
                std::process::exit(1);
            }
            std::process::exit(0);
        }
        if check_update {
            std::process::exit(0);
        }
    }

    if let Err(e) = ensure_runtime_files(&install_dir) {
        win::msg_error(0, TITLE, &e);
        std::process::exit(1);
    }

    // Ensure clean portable starter home files exist if missing, without clobbering user configs.
    let home_dir = install_dir.join("home");
    if let Err(e) = write_starter_home(&home_dir, false) {
        win::msg_warn(
            0,
            TITLE,
            &format!("Aviso ao preparar configuracoes iniciais:\n{e}"),
        );
    }

    let cfg_path = install_dir.join(GAME_PATH_FILE);
    let game_dir: Option<PathBuf> = if let Some(bundled) = (!force_config).then(|| resolve_bundled_game_dir(&install_dir)).flatten() {
        bundled
    } else {
        let saved = (!force_config).then(|| read_game_path_file(&cfg_path)).flatten();
        if let Some(s) = saved {
            Some(s)
        } else {
            let detected = auto_detect_game_dirs(&[install_dir.clone()]);
            let auto_cand = detected.first().map(PathBuf::as_path);
            let picked = prompt_and_pick_game_dir(Some(&install_dir), auto_cand);
            match picked {
                Some(valid) => {
                    if let Err(e) = write_game_path_file(&cfg_path, &valid) {
                        win::msg_warn(0, TITLE, &format!("Nao foi possivel salvar {GAME_PATH_FILE}:\n{e}"));
                    }
                    if force_config {
                        let launch_now = win::msg_yes_no(
                            0,
                            TITLE,
                            &format!(
                                "Pasta do jogo configurada com sucesso:\n{}\n\nDeseja iniciar o GTA VI agora?",
                                valid.display()
                            ),
                            false,
                        );
                        if !launch_now {
                            std::process::exit(0);
                        }
                    }
                    Some(valid)
                }
                None => std::process::exit(0),
            }
        }
    };

    let vc_lookup = game_dir.as_deref().or(Some(install_dir.as_path()));
    if let Err(e) = ensure_vc_runtime(&install_dir, vc_lookup) {
        win::msg_error(0, TITLE, &e);
        std::process::exit(1);
    }

    if let Err(e) = win::launch_darner(&install_dir, game_dir.as_deref(), enable_logs) {
        win::msg_error(0, TITLE, &e);
        std::process::exit(1);
    }
}
