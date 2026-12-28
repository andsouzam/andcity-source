//! Automatic discovery & safe import of pre-existing saves from Clancy (`clancy-larp`),
//! Tequila (`recompdev/tequila`), VODKA, `larp-more-better`, and prior Darner installations
//! into the active profile.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const TITLE_DATA_ID: &str = "7952987A";
const USER_DIR: &str = "0009000000000001";
const SCID_DIR: &str = "00000000-0000-0000-0000-00007952987a";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveSource {
    pub source_label: String,
    pub data_root: PathBuf,
    pub saves_dir: PathBuf,
    pub file_count: usize,
    pub modified_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportSummary {
    pub source_label: String,
    pub files_copied: usize,
    pub backup_dir: Option<PathBuf>,
    pub synced_achievements: usize,
}

fn is_settings_container(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    up == "SETTINGSPROFILESETTINGS" || up.starts_with("SETTINGSPROFILESETTINGS~")
}

fn is_hex16(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_container_dir(name: &str) -> bool {
    let Some((_, suf)) = name.rsplit_once('~') else { return false };
    is_hex16(suf)
}

fn count_and_newest_save(dir: &Path) -> (usize, u64) {
    let mut files = 0usize;
    let mut newest = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = fs::read_dir(&cur) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if !is_settings_container(&name) && !name.to_ascii_lowercase().starts_with("saves-backup") {
                    stack.push(p);
                }
            } else if ft.is_file() {
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".tmp") || lower == "backup.json" {
                    continue;
                }
                files += 1;
                if let Ok(meta) = entry.metadata()
                    && let Ok(mod_t) = meta.modified()
                    && let Ok(dur) = mod_t.duration_since(UNIX_EPOCH)
                {
                    newest = newest.max(dur.as_secs());
                }
            }
        }
    }
    (files, newest)
}

fn extract_json_string_field(text: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let pos = text.find(&pat)?;
    let rest = text[pos + pat.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

fn parse_ini_key(text: &str, keys: &[&str]) -> Option<String> {
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') || line.starts_with('[') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = k.trim();
        if keys.iter().any(|want| k.eq_ignore_ascii_case(want)) {
            let clean = v.trim().trim_matches('"');
            if !clean.is_empty() {
                return Some(clean.to_owned());
            }
        }
    }
    None
}

fn parse_toml_data_dir(text: &str) -> Option<String> {
    let mut in_section = false;
    let mut top_level = true;
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let s = sec.trim().to_ascii_lowercase();
            top_level = false;
            in_section = matches!(s.as_str(), "overrides" | "meta" | "paths" | "clancy" | "data");
            continue;
        }
        if !(in_section || top_level) {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = k.trim();
        if !k.eq_ignore_ascii_case("LARP_DATA_DIR")
            && !k.eq_ignore_ascii_case("CLANCY_DATA_DIR")
            && !k.eq_ignore_ascii_case("data_dir")
        {
            continue;
        }
        let v = v.trim();
        let clean = if let Some(s) = v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            s.to_owned()
        } else if let Some(s) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            s.replace("\\\\", "\\")
        } else {
            v.to_owned()
        };
        if !clean.trim().is_empty() {
            return Some(clean);
        }
    }
    None
}

fn has_clancy_marker(dir: &Path) -> bool {
    dir.join("clancy.toml").is_file()
        || dir.join("clancy.exe").is_file()
        || dir.join("Clancy Launcher.exe").is_file()
        || dir.join("bin").join("clancy.exe").is_file()
}

fn has_tequila_marker(dir: &Path) -> bool {
    dir.join("tequila-portable.txt").is_file()
        || dir.join("tequila.exe").is_file()
        || dir.join("Tequila.exe").is_file()
}

fn has_lmb_marker(dir: &Path) -> bool {
    dir.join("lmb.toml").is_file() || dir.join("larp.exe").is_file() || dir.join("larp-manifest.json").is_file()
}

fn resolve_rel(base: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() { p } else { base.join(p) }
}

fn probe_clancy_dir(out: &mut Vec<(String, PathBuf)>, dir: &Path) {
    if let Ok(text) = fs::read_to_string(dir.join("clancy.toml"))
        && let Some(dir_val) = parse_toml_data_dir(&text)
    {
        push_candidate_root(out, "Clancy", resolve_rel(dir, &dir_val));
    }
    for ini in [dir.join("launcher.ini"), dir.join("bin").join("launcher.ini")] {
        if let Ok(text) = fs::read_to_string(ini)
            && let Some(dir_val) = parse_ini_key(&text, &["data_dir", "dataDir", "save_dir"])
        {
            push_candidate_root(out, "Clancy", resolve_rel(dir, &dir_val));
        }
    }
    push_candidate_root(out, "Clancy", dir.to_path_buf());
}

fn probe_tequila_dir(out: &mut Vec<(String, PathBuf)>, dir: &Path) {
    for cfg_name in ["launcher-config.json", "config.json"] {
        if let Ok(text) = fs::read_to_string(dir.join(cfg_name)) {
            for key in ["dataDirectory", "dataDir", "savePath"] {
                if let Some(val) = extract_json_string_field(&text, key) {
                    push_candidate_root(out, "Tequila", resolve_rel(dir, &val));
                }
            }
        }
    }
    if dir.join("tequila-portable.txt").is_file() {
        push_candidate_root(out, "Tequila", dir.join("data"));
    }
    let folders_txt = dir.join(TITLE_DATA_ID).join("folders.txt");
    if let Ok(text) = fs::read_to_string(folders_txt) {
        for line in text.lines() {
            let p = line.trim().trim_matches('"');
            if !p.is_empty() && !p.starts_with('#') {
                push_candidate_root(out, "Tequila", PathBuf::from(p));
            }
        }
    }
    push_candidate_root(out, "Tequila", dir.to_path_buf());
}

fn probe_lmb_toml(out: &mut Vec<(String, PathBuf)>, dir: &Path) {
    let Ok(text) = fs::read_to_string(dir.join("lmb.toml")) else { return };
    if let Some(dir_val) = parse_toml_data_dir(&text) {
        push_candidate_root(out, "larp-more-better", resolve_rel(dir, &dir_val));
    }
}

fn push_candidate_root(out: &mut Vec<(String, PathBuf)>, label: &str, root: PathBuf) {
    let candidate = if root.join("saves").is_dir() {
        root
    } else if root.join(TITLE_DATA_ID).join("saves").is_dir() {
        root.join(TITLE_DATA_ID)
    } else if root.join("data").join(TITLE_DATA_ID).join("saves").is_dir() {
        root.join("data").join(TITLE_DATA_ID)
    } else if root.join("home").join("data").join(TITLE_DATA_ID).join("saves").is_dir() {
        root.join("home").join("data").join(TITLE_DATA_ID)
    } else if root.file_name().is_some_and(|n| n.eq_ignore_ascii_case("saves")) && root.is_dir() {
        let Some(parent) = root.parent() else { return };
        parent.to_path_buf()
    } else {
        return;
    };
    out.push((label.to_owned(), candidate));
}

fn same_path_win(a: &Path, b: &Path) -> bool {
    let ca = fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca.to_string_lossy().eq_ignore_ascii_case(&cb.to_string_lossy())
}

fn infer_label_from_dir(dir: &Path) -> String {
    let s = dir.to_string_lossy().to_ascii_lowercase();
    if has_clancy_marker(dir) || s.contains("clancy") {
        "Clancy".to_owned()
    } else if has_tequila_marker(dir) || s.contains("tequila") {
        "Tequila".to_owned()
    } else if s.contains("vodka") {
        "VODKA".to_owned()
    } else if has_lmb_marker(dir) || s.contains("larp") {
        "larp-more-better".to_owned()
    } else if s.contains("darner") || s.contains("andcity") {
        "Darner".to_owned()
    } else {
        dir.file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .map_or_else(|| "Custom".to_owned(), str::to_owned)
    }
}

/// Resolves a user-picked folder (Clancy, Tequila, VODKA, `larp-more-better`, Darner, or direct `saves/` root)
/// into a validated [`SaveSource`].
pub fn resolve_save_source_from_dir(dir: &Path) -> Option<SaveSource> {
    if !dir.exists() {
        return None;
    }
    let mut raw = Vec::new();
    let label = infer_label_from_dir(dir);
    if has_clancy_marker(dir) {
        probe_clancy_dir(&mut raw, dir);
    }
    if has_tequila_marker(dir) {
        probe_tequila_dir(&mut raw, dir);
    }
    if dir.join("lmb.toml").is_file() {
        probe_lmb_toml(&mut raw, dir);
    }
    push_candidate_root(&mut raw, &label, dir.to_path_buf());
    raw.into_iter().find_map(|(lbl, data_root)| {
        let saves_dir = data_root.join("saves");
        if !saves_dir.is_dir() {
            return None;
        }
        let (file_count, modified_secs) = count_and_newest_save(&saves_dir);
        (file_count > 0).then_some(SaveSource {
            source_label: lbl,
            data_root,
            saves_dir,
            file_count,
            modified_secs,
        })
    })
}

/// Opens a native Windows folder picker (`IFileOpenDialog`) and resolves any game save source inside.
#[cfg(windows)]
pub fn pick_and_resolve_save_source() -> Result<Option<SaveSource>, String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    use windows::core::{HRESULT, w};

    const ERROR_CANCELLED: u32 = 1223;
    let folder = unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if init.is_err() {
            return Err(format!("COM falhou ao abrir seletor ({init:?})"));
        }
        let picked = (|| -> windows::core::Result<Option<PathBuf>> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let opts = dialog.GetOptions()?;
            dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR)?;
            dialog.SetTitle(w!("Selecionar pasta do Clancy, Tequila, VODKA, larp-more-better ou saves"))?;
            if let Err(e) = dialog.Show(None) {
                if e.code() == HRESULT::from_win32(ERROR_CANCELLED) {
                    return Ok(None);
                }
                return Err(e);
            }
            let item = dialog.GetResult()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = PathBuf::from(OsString::from_wide(name.as_wide()));
            CoTaskMemFree(Some(name.0 as *const core::ffi::c_void));
            Ok(Some(path))
        })();
        CoUninitialize();
        picked.map_err(|e| e.to_string())?
    };
    match folder {
        None => Ok(None),
        Some(path) => resolve_save_source_from_dir(&path)
            .map(Some)
            .ok_or_else(|| format!("Nenhum save de GTA VI encontrado em {}", path.display())),
    }
}

#[cfg(not(windows))]
pub fn pick_and_resolve_save_source() -> Result<Option<SaveSource>, String> {
    Err("Folder picker unsupported on this platform".to_owned())
}

/// Discovers external save sources across Clancy, Tequila, VODKA, `larp-more-better`, and Darner, sorted newest first.
pub fn discover_save_sources(exclude_data_root: Option<&Path>) -> Vec<SaveSource> {
    let roaming = std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(PathBuf::from);
    discover_save_sources_in(roaming.as_deref(), local.as_deref(), &[], exclude_data_root, true)
}

pub(crate) fn discover_save_sources_in(
    roaming: Option<&Path>,
    local: Option<&Path>,
    extra_roots: &[PathBuf],
    exclude_data_root: Option<&Path>,
    scan_drives: bool,
) -> Vec<SaveSource> {
    let mut raw: Vec<(String, PathBuf)> = Vec::new();
    let mut tequila_active = false;

    if let Some(roam) = roaming {
        for dir_name in ["app.tequila.launcher", "tequila-launcher", "tequila"] {
            let sub = roam.join(dir_name);
            if sub.exists() {
                tequila_active = true;
                probe_tequila_dir(&mut raw, &sub);
            }
        }
        for sub in ["clancy", "clancy-larp"] {
            let sub_dir = roam.join(sub);
            if sub_dir.exists() {
                probe_clancy_dir(&mut raw, &sub_dir);
            }
        }
        let vodka_cfg = roam.join("app.skuza.vodka").join("launcher-config.json");
        if let Ok(text) = fs::read_to_string(&vodka_cfg)
            && let Some(dir) = extract_json_string_field(&text, "dataDir")
        {
            push_candidate_root(&mut raw, "VODKA", PathBuf::from(dir));
        }
        let vodka_user = roam.join("app.skuza.vodka").join("userdata.json");
        if let Ok(text) = fs::read_to_string(&vodka_user)
            && let Some(dir) = extract_json_string_field(&text, "dataDirectory")
                .or_else(|| extract_json_string_field(&text, "dataDir"))
                .or_else(|| extract_json_string_field(&text, "savePath"))
        {
            push_candidate_root(&mut raw, "VODKA", PathBuf::from(dir));
        }
        push_candidate_root(&mut raw, "VODKA", roam.join("app.skuza.vodka").join("data"));
        for sub in ["larp", "larp-more-better", "LarpMoreBetter", "larp-epoch3-frontier"] {
            let sub_dir = roam.join(sub);
            probe_lmb_toml(&mut raw, &sub_dir);
            push_candidate_root(&mut raw, "larp-more-better", sub_dir);
        }
    }

    if let Some(loc) = local {
        for sub in ["clancy", "clancy-larp"] {
            probe_clancy_dir(&mut raw, &loc.join(sub));
        }
        for sub in ["tequila", "app.tequila.launcher", "tequila-launcher"] {
            probe_tequila_dir(&mut raw, &loc.join(sub));
        }
        if tequila_active {
            probe_tequila_dir(&mut raw, &loc.join("larp").join("data"));
        }
        let lmb_ini = loc.join("larp-launcher").join("launcher.ini");
        if let Ok(text) = fs::read_to_string(&lmb_ini)
            && let Some(dir) = parse_ini_key(&text, &["data_dir", "dataDir", "save_dir"])
        {
            push_candidate_root(&mut raw, "larp-more-better", PathBuf::from(dir));
        }
        for sub in ["larp", "larp-more-better", "LarpMoreBetter", "larp-epoch3-frontier"] {
            let sub_dir = loc.join(sub);
            probe_lmb_toml(&mut raw, &sub_dir);
            let fallback = if tequila_active && sub == "larp" && !sub_dir.join("lmb.toml").is_file() {
                "Tequila"
            } else {
                "larp-more-better"
            };
            push_candidate_root(&mut raw, fallback, sub_dir.clone());
            push_candidate_root(&mut raw, fallback, sub_dir.join("data"));
        }
        if let Ok(rd) = fs::read_dir(loc) {
            for ent in rd.flatten() {
                let p = ent.path();
                let nm = ent.file_name().to_string_lossy().to_ascii_lowercase();
                if nm.contains("clancy") || has_clancy_marker(&p) {
                    probe_clancy_dir(&mut raw, &p);
                } else if nm.contains("tequila") || has_tequila_marker(&p) {
                    probe_tequila_dir(&mut raw, &p);
                } else if nm.contains("larp") || has_lmb_marker(&p) {
                    probe_lmb_toml(&mut raw, &p);
                    push_candidate_root(&mut raw, "larp-more-better", p);
                } else if nm.contains("vodka") {
                    push_candidate_root(&mut raw, "VODKA", p);
                }
            }
        }
        push_candidate_root(&mut raw, "VODKA", loc.join("app.skuza.vodka").join("data"));
        push_candidate_root(&mut raw, "Darner", loc.join("darner").join("data"));
        let folders_txt = loc.join("darner").join("folders.txt");
        if let Ok(text) = fs::read_to_string(&folders_txt) {
            for line in text.lines() {
                let p = line.trim().trim_matches('"');
                if !p.is_empty() && !p.starts_with('#') {
                    push_candidate_root(&mut raw, "Darner", PathBuf::from(p));
                }
            }
        }
    }

    // Portable/sibling folders near exe & standard C..G:\Games / C..G:\UserData\tequila-launcher
    let mut scan_roots: Vec<PathBuf> = extra_roots.to_vec();
    if scan_drives {
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            for up in [Some(dir), dir.parent(), dir.parent().and_then(Path::parent)].into_iter().flatten() {
                scan_roots.push(up.to_path_buf());
            }
        }
        for letter in ['C', 'D', 'E', 'F', 'G'] {
            let g = PathBuf::from(format!("{letter}:\\Games"));
            if g.is_dir() {
                scan_roots.push(g);
            }
            let tu = PathBuf::from(format!("{letter}:\\UserData\\tequila-launcher"));
            if tu.is_dir() {
                probe_tequila_dir(&mut raw, &tu);
            }
        }
    }
    for root in scan_roots {
        if let Ok(rd) = fs::read_dir(&root) {
            for ent in rd.flatten() {
                let p = ent.path();
                if !p.is_dir() {
                    continue;
                }
                let nm = ent.file_name().to_string_lossy().to_ascii_lowercase();
                if nm.contains("clancy") || has_clancy_marker(&p) {
                    probe_clancy_dir(&mut raw, &p);
                } else if nm.contains("tequila") || has_tequila_marker(&p) {
                    probe_tequila_dir(&mut raw, &p);
                } else if nm.contains("vodka") {
                    push_candidate_root(&mut raw, "VODKA", p);
                } else if nm.contains("larp") || has_lmb_marker(&p) {
                    probe_lmb_toml(&mut raw, &p);
                    push_candidate_root(&mut raw, "larp-more-better", p);
                } else if nm.contains("darner") {
                    push_candidate_root(&mut raw, "Darner", p);
                }
            }
        }
    }

    let mut unique: Vec<SaveSource> = Vec::new();
    for (label, data_root) in raw {
        if exclude_data_root.is_some_and(|ex| same_path_win(&data_root, ex)) {
            continue;
        }
        let saves_dir = data_root.join("saves");
        if !saves_dir.is_dir() {
            continue;
        }
        if unique.iter().any(|u| same_path_win(&u.data_root, &data_root)) {
            continue;
        }
        let (file_count, modified_secs) = count_and_newest_save(&saves_dir);
        if file_count == 0 {
            continue;
        }
        unique.push(SaveSource {
            source_label: label,
            data_root,
            saves_dir,
            file_count,
            modified_secs,
        });
    }

    unique.sort_by(|a, b| b.modified_secs.cmp(&a.modified_secs).then_with(|| b.file_count.cmp(&a.file_count)));
    unique
}

fn find_containers(dir: &Path, dst_base: &Path, files: &mut usize) -> io::Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type()?.is_dir() || is_settings_container(&name) {
            continue;
        }
        if is_container_dir(&name) {
            copy_recursive(&entry.path(), &dst_base.join(&name), false, files)?;
        } else {
            find_containers(&entry.path(), dst_base, files)?;
        }
    }
    Ok(())
}

fn copy_recursive(src: &Path, dst: &Path, skip_settings: bool, count: &mut usize) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if skip_settings && is_settings_container(&name) {
                continue;
            }
            if name.to_ascii_lowercase().starts_with("saves-backup") {
                continue;
            }
            copy_recursive(&entry.path(), &dst.join(&name), skip_settings, count)?;
        } else if ft.is_file() {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".tmp") || lower.ends_with(".lock") {
                continue;
            }
            fs::copy(entry.path(), dst.join(&name))?;
            *count += 1;
        }
    }
    Ok(())
}

fn backup_existing_saves(dst_data: &Path) -> io::Result<Option<PathBuf>> {
    let dst_saves = dst_data.join("saves");
    let (existing_count, _) = count_and_newest_save(&dst_saves);
    if existing_count == 0 && !dst_data.join("storage").is_dir() {
        return Ok(None);
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let backup = dst_data.join("save-backups").join(format!("pre-import-{now}"));
    let mut dummy = 0usize;
    if dst_saves.is_dir() {
        copy_recursive(&dst_saves, &backup.join("saves"), false, &mut dummy)?;
    }
    let dst_storage = dst_data.join("storage");
    if dst_storage.is_dir() {
        copy_recursive(&dst_storage, &backup.join("storage"), false, &mut dummy)?;
    }
    Ok(Some(backup))
}

/// Safely imports saves from `source` into `dst_data` (backing up destination saves first,
/// preserving `SettingsProfileSettings`, normalizing XUID/SCID paths, and syncing achievements).
pub fn import_from_source(source: &SaveSource, dst_data: &Path) -> io::Result<ImportSummary> {
    let backup_dir = backup_existing_saves(dst_data)?;
    let dst_home = dst_data.join("saves").join(USER_DIR).join(SCID_DIR);
    fs::create_dir_all(&dst_home)?;

    let mut files_copied = 0usize;
    let std_src = source.saves_dir.join(USER_DIR).join(SCID_DIR);
    if std_src.is_dir() {
        copy_recursive(&std_src, &dst_home, true, &mut files_copied)?;
    } else {
        find_containers(&source.saves_dir, &dst_home, &mut files_copied)?;
        if files_copied == 0 {
            copy_recursive(&source.saves_dir, &dst_home, true, &mut files_copied)?;
        }
    }

    let src_storage = source.data_root.join("storage");
    if src_storage.is_dir() {
        let mut storage_files = 0usize;
        copy_recursive(&src_storage, &dst_data.join("storage"), true, &mut storage_files)?;
    }

    let synced_achievements = crate::achievements::sync_now();
    Ok(ImportSummary {
        source_label: source.source_label.clone(),
        files_copied,
        backup_dir,
        synced_achievements,
    })
}

/// Imports the newest detected Clancy / Tequila / VODKA / `larp-more-better` save for the active profile.
pub fn import_latest_for_active_profile() -> Result<ImportSummary, String> {
    let dst_data = super::save_share::data().ok_or_else(|| "perfil ainda nao iniciado".to_owned())?;
    let sources = discover_save_sources(Some(&dst_data));
    let best = sources
        .into_iter()
        .find(|s| s.source_label != "Darner")
        .or_else(|| discover_save_sources(Some(&dst_data)).into_iter().next())
        .ok_or_else(|| "nenhum save do Clancy, Tequila, VODKA ou larp-more-better encontrado neste PC".to_owned())?;
    import_from_source(&best, &dst_data).map_err(|e| format!("falha ao importar saves: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_and_imports_clancy_and_tequila_saves() {
        let root = std::env::temp_dir().join(format!("andcity-clancy-tequila-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let roaming = root.join("roaming");
        let local = root.join("local");
        let games = root.join("games");

        // Clancy portable + versioned config container (`<config>/<container>~<hash>/v1`)
        let clancy_install = games.join("clancy-larp");
        let clancy_data = root.join("clancy-custom-data");
        let clancy_slot = clancy_data
            .join("7952987A")
            .join("saves")
            .join("0009000000000001")
            .join("default-config")
            .join("Player~1234567890abcdef")
            .join("v2");
        fs::create_dir_all(&clancy_install).unwrap();
        fs::create_dir_all(&clancy_slot).unwrap();
        fs::write(clancy_install.join("clancy.toml"), format!("CLANCY_DATA_DIR = \"{}\"\n", clancy_data.display().to_string().replace('\\', "\\\\"))).unwrap();
        fs::write(clancy_slot.join("SARC0000"), b"CLANCY_SAVE").unwrap();

        // Tequila launcher-config.json pointing to custom dataDir
        let tequila_cfg = roaming.join("app.tequila.launcher");
        let tequila_data = root.join("tequila-data");
        let tequila_slot = tequila_data
            .join("7952987A")
            .join("saves")
            .join(USER_DIR)
            .join(SCID_DIR)
            .join("Player~fedcba0987654321");
        fs::create_dir_all(&tequila_cfg).unwrap();
        fs::create_dir_all(&tequila_slot).unwrap();
        fs::write(
            tequila_cfg.join("launcher-config.json"),
            format!("{{\"dataDir\":\"{}\"}}", tequila_data.display().to_string().replace('\\', "\\\\")),
        )
        .unwrap();
        fs::write(tequila_slot.join("SARC0001"), b"TEQUILA_SAVE").unwrap();

        let found = discover_save_sources_in(Some(&roaming), Some(&local), &[games], None, false);
        assert!(found.iter().any(|s| s.source_label == "Clancy" && s.file_count == 1), "{found:?}");
        assert!(found.iter().any(|s| s.source_label == "Tequila" && s.file_count == 1), "{found:?}");

        let clancy_src = found.iter().find(|s| s.source_label == "Clancy").unwrap();
        let dst = root.join("dst").join("7952987A");
        let sum = import_from_source(clancy_src, &dst).unwrap();
        assert_eq!(sum.files_copied, 1);
        assert_eq!(
            fs::read(dst.join("saves").join(USER_DIR).join(SCID_DIR).join("Player~1234567890abcdef").join("v2").join("SARC0000")).unwrap(),
            b"CLANCY_SAVE"
        );

        assert_eq!(resolve_save_source_from_dir(&clancy_install).map(|s| s.source_label), Some("Clancy".to_owned()));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn imports_external_saves_while_backing_up_existing_and_preserving_settings() {
        let root = std::env::temp_dir().join(format!("andcity-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);

        let src_data = root.join("vodka_data").join("7952987A");
        let src_slot = src_data.join("saves").join("000900000a1b2c3d").join(SCID_DIR).join("Player~1122334455667788");
        fs::create_dir_all(&src_slot).unwrap();
        fs::write(src_slot.join("SARC0000"), b"VODKA_SAVE").unwrap();
        let src_settings = src_data.join("saves").join("000900000a1b2c3d").join(SCID_DIR).join("SettingsProfileSettings~aaaaaaaaaaaaaaaa");
        fs::create_dir_all(&src_settings).unwrap();
        fs::write(src_settings.join("data"), b"FOREIGN_SETTINGS").unwrap();

        let dst_data = root.join("andcity_data").join("7952987A");
        let dst_old = dst_data.join("saves").join(USER_DIR).join(SCID_DIR).join("Player~9999999999999999");
        fs::create_dir_all(&dst_old).unwrap();
        fs::write(dst_old.join("SARC0000"), b"OLD_ANDCITY").unwrap();
        let dst_settings = dst_data.join("saves").join(USER_DIR).join(SCID_DIR).join("SettingsProfileSettings~bbbbbbbbbbbbbbbb");
        fs::create_dir_all(&dst_settings).unwrap();
        fs::write(dst_settings.join("data"), b"USER_SETTINGS").unwrap();

        let source = SaveSource {
            source_label: "VODKA".to_owned(),
            saves_dir: src_data.join("saves"),
            data_root: src_data,
            file_count: 1,
            modified_secs: 100,
        };
        let summary = import_from_source(&source, &dst_data).unwrap();
        assert_eq!(summary.files_copied, 1);
        assert!(summary.backup_dir.is_some());
        assert_eq!(
            fs::read(dst_data.join("saves").join(USER_DIR).join(SCID_DIR).join("Player~1122334455667788").join("SARC0000")).unwrap(),
            b"VODKA_SAVE"
        );
        assert_eq!(fs::read(dst_settings.join("data")).unwrap(), b"USER_SETTINGS");
        assert!(!dst_data.join("saves").join(USER_DIR).join(SCID_DIR).join("SettingsProfileSettings~aaaaaaaaaaaaaaaa").exists());

        let _ = fs::remove_dir_all(&root);
    }
}
