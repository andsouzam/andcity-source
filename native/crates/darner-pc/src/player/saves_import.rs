//! Automatic discovery & safe import of pre-existing saves from VODKA, `larp-more-better`,
//! and prior Darner installations into the active profile.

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

fn parse_lmb_toml_data_dir(text: &str) -> Option<String> {
    let mut in_overrides = false;
    let mut top_level = true;
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let s = sec.trim().to_ascii_lowercase();
            top_level = false;
            in_overrides = s == "overrides" || s == "meta";
            continue;
        }
        if !(in_overrides || top_level) {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = k.trim();
        if !k.eq_ignore_ascii_case("LARP_DATA_DIR") && !k.eq_ignore_ascii_case("data_dir") {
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

fn has_lmb_marker(dir: &Path) -> bool {
    dir.join("lmb.toml").is_file() || dir.join("larp.exe").is_file() || dir.join("larp-manifest.json").is_file()
}

fn probe_lmb_toml(out: &mut Vec<(String, PathBuf)>, dir: &Path) {
    let Ok(text) = fs::read_to_string(dir.join("lmb.toml")) else { return };
    if let Some(dir_val) = parse_lmb_toml_data_dir(&text) {
        push_candidate_root(out, "larp-more-better", PathBuf::from(dir_val));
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

/// Discovers external save sources across VODKA, `larp-more-better`, and Darner, sorted newest first.
pub fn discover_save_sources(exclude_data_root: Option<&Path>) -> Vec<SaveSource> {
    let mut raw: Vec<(String, PathBuf)> = Vec::new();

    if let Some(roaming) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(PathBuf::from) {
        let vodka_cfg = roaming.join("app.skuza.vodka").join("launcher-config.json");
        if let Ok(text) = fs::read_to_string(&vodka_cfg)
            && let Some(dir) = extract_json_string_field(&text, "dataDir")
        {
            push_candidate_root(&mut raw, "VODKA", PathBuf::from(dir));
        }
        push_candidate_root(&mut raw, "VODKA", roaming.join("app.skuza.vodka").join("data"));
        for sub in ["larp", "larp-more-better", "LarpMoreBetter", "larp-epoch3-frontier"] {
            let sub_dir = roaming.join(sub);
            probe_lmb_toml(&mut raw, &sub_dir);
            push_candidate_root(&mut raw, "larp-more-better", sub_dir);
        }
    }

    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(PathBuf::from) {
        let lmb_ini = local.join("larp-launcher").join("launcher.ini");
        if let Ok(text) = fs::read_to_string(&lmb_ini)
            && let Some(dir) = parse_ini_key(&text, &["data_dir", "dataDir", "save_dir"])
        {
            push_candidate_root(&mut raw, "larp-more-better", PathBuf::from(dir));
        }
        for sub in ["larp", "larp-more-better", "LarpMoreBetter", "larp-epoch3-frontier"] {
            let sub_dir = local.join(sub);
            probe_lmb_toml(&mut raw, &sub_dir);
            push_candidate_root(&mut raw, "larp-more-better", sub_dir.clone());
            push_candidate_root(&mut raw, "larp-more-better", sub_dir.join("data"));
        }
        if let Ok(rd) = fs::read_dir(&local) {
            for ent in rd.flatten() {
                let p = ent.path();
                let nm = ent.file_name().to_string_lossy().to_ascii_lowercase();
                if nm.contains("larp") || has_lmb_marker(&p) {
                    probe_lmb_toml(&mut raw, &p);
                    push_candidate_root(&mut raw, "larp-more-better", p);
                } else if nm.contains("vodka") {
                    push_candidate_root(&mut raw, "VODKA", p);
                }
            }
        }
        push_candidate_root(&mut raw, "VODKA", local.join("app.skuza.vodka").join("data"));
        push_candidate_root(&mut raw, "Darner", local.join("darner").join("data"));
        let folders_txt = local.join("darner").join("folders.txt");
        if let Ok(text) = fs::read_to_string(&folders_txt) {
            for line in text.lines() {
                let p = line.trim().trim_matches('"');
                if !p.is_empty() && !p.starts_with('#') {
                    push_candidate_root(&mut raw, "Darner", PathBuf::from(p));
                }
            }
        }
    }

    // Portable/sibling folders near exe & standard C:/F: game roots
    let mut scan_roots = Vec::new();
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
    }
    for root in scan_roots {
        if let Ok(rd) = fs::read_dir(&root) {
            for ent in rd.flatten() {
                let p = ent.path();
                if !p.is_dir() {
                    continue;
                }
                let nm = ent.file_name().to_string_lossy().to_ascii_lowercase();
                if nm.contains("vodka") {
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

/// Imports the newest detected VODKA / `larp-more-better` save for the active profile.
pub fn import_latest_for_active_profile() -> Result<ImportSummary, String> {
    let dst_data = super::save_share::data().ok_or_else(|| "perfil ainda nao iniciado".to_owned())?;
    let sources = discover_save_sources(Some(&dst_data));
    let best = sources
        .into_iter()
        .find(|s| s.source_label != "Darner")
        .or_else(|| discover_save_sources(Some(&dst_data)).into_iter().next())
        .ok_or_else(|| "nenhum save do VODKA ou larp-more-better encontrado neste PC".to_owned())?;
    import_from_source(&best, &dst_data).map_err(|e| format!("falha ao importar saves: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
