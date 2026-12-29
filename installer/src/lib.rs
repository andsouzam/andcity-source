pub mod update_ui;
pub mod updater;
pub mod win;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Executable filename of the Xbox Scarlett title expected in the user's game folder.
pub const GAME_EXE_NAME: &str = "game_scarlett_master.exe";
/// Config file stored beside `GTAVI.exe` holding the friend's chosen game folder.
pub const GAME_PATH_FILE: &str = "game-path.txt";
/// Launcher / main user-facing executable filename placed in the installation root.
pub const LAUNCHER_EXE_NAME: &str = "GTAVI.exe";
/// Installed release version file stored beside `GTAVI.exe`.
pub const VERSION_FILE: &str = "version.txt";
/// Optional removal manifest packaged in Setup / Update archives to clean up obsolete files.
pub const REMOVAL_MANIFEST_NAME: &str = ".andcity-remove.txt";
/// Public releases-only GitHub repository (`owner/repo`).
pub const RELEASES_REPO: &str = "andsouzam/gtavi-releases";
/// Public GitHub Releases API endpoint checked automatically by the launcher.
pub const RELEASE_API_URL: &str = "https://api.github.com/repos/andsouzam/gtavi-releases/releases/latest";
/// Binary patch archive name uploaded to each GitHub Release.
pub const UPDATE_ASSET_NAME: &str = "GTAVI-Update.zip";
/// SHA-256 manifest uploaded alongside each GitHub Release.
pub const CHECKSUM_ASSET_NAME: &str = "SHA256SUMS.txt";
/// Darner binary filename placed in the installation root.
pub const DARNER_EXE_NAME: &str = "darner.exe";
/// Required Visual C++ x64 runtime DLLs needed by `darner.exe` and `darner_native.dll`.
pub const VC_REDIST_DLLS: [&str; 3] = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"];
/// Official Microsoft Visual C++ 2015-2022 Redistributable (x64) permalink.
pub const VC_REDIST_URL: &str = "https://aka.ms/vs/17/release/vc_redist.x64.exe";
/// Official Resizable BAR info page fallback/note; title ID used inside `home\data\`.
pub const TITLE_DATA_ID: &str = "7952987A";
/// Trailer magic appended after the embedded ZIP payload in `AndCity-Darner-Nativo-Setup.exe`.
pub const TRAILER_MAGIC: &[u8; 8] = b"ACDNSET1";
pub const TRAILER_LEN: u64 = 24;

/// Default starter `menu_style.ini` for new users:
/// sets Native engine, Brazilian Portuguese UI, ReBAR awareness, and automatic DLSS preset
/// while leaving console preset, aspect ratio, overlays, and custom tuning in clean default mode.
pub const STARTER_MENU_STYLE_INI: &str = "\
dlss_preset = auto
engine = native
language = pt-BR
rebar = 1
";

/// Default starter `settings.ini` for new users:
/// keeps borderless fullscreen, V-Sync enabled, and default rain/weather fixes while omitting
/// hardware-specific resolution, aspect ratio, GPU adapter, frame-gen, and personal preferences.
pub const STARTER_SETTINGS_INI: &str = "\
; Configuracao inicial padrao AndCity
; Resolucao, proporcao, qualidade grafica e GPU sao detectados automaticamente no primeiro inicio.
; Abra Opcoes no menu inicial ou pressione F1 / F10 no jogo para personalizar.

[picture]
display_mode = borderless
sync_interval = 1
weather = rain
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcRuntimeStatus {
    pub missing_in_system: Vec<&'static str>,
    pub missing_effective: Vec<&'static str>,
}

impl VcRuntimeStatus {
    pub fn is_ready(&self) -> bool {
        self.missing_effective.is_empty()
    }
}

/// Checks whether the required VC++ x64 DLLs exist in `system_dir`, beside the exe (`exe_dir`),
/// or in the resolved `game_dir`.
pub fn vcruntime_status(
    system_dir: &Path,
    exe_dir: &Path,
    game_dir: Option<&Path>,
) -> VcRuntimeStatus {
    let mut missing_in_system = Vec::new();
    let mut missing_effective = Vec::new();
    for dll in VC_REDIST_DLLS {
        let in_sys = system_dir.join(dll).is_file();
        if !in_sys {
            missing_in_system.push(dll);
        }
        let beside = exe_dir.join(dll).is_file();
        let in_game = game_dir.is_some_and(|g| g.join(dll).is_file());
        if !in_sys && !beside && !in_game {
            missing_effective.push(dll);
        }
    }
    VcRuntimeStatus {
        missing_in_system,
        missing_effective,
    }
}

/// Copies missing VC++ runtime DLLs from `source_dir` into `dest_dir` when Windows lacks them.
pub fn copy_missing_vc_dlls(
    system_dir: &Path,
    source_dir: &Path,
    dest_dir: &Path,
) -> io::Result<Vec<&'static str>> {
    let mut copied = Vec::new();
    for dll in VC_REDIST_DLLS {
        let in_sys = system_dir.join(dll).is_file();
        let to = dest_dir.join(dll);
        if in_sys || to.is_file() {
            continue;
        }
        let from = source_dir.join(dll);
        if from.is_file() {
            fs::copy(&from, &to)?;
            copied.push(dll);
        }
    }
    Ok(copied)
}

/// Checks if `dir\game_scarlett_master.exe` exists.
pub fn has_game_exe(dir: &Path) -> bool {
    dir.join(GAME_EXE_NAME).is_file()
}

/// Checks if the game executables sit directly in `install_dir` or inside standard bundled subfolders
/// (`install_dir\game`, `install_dir\game\scarlet`, `install_dir\scarlet`), supporting unified portable
/// `AndCity\game` folders automatically with zero configuration.
pub fn resolve_bundled_game_dir(install_dir: &Path) -> Option<Option<PathBuf>> {
    if has_game_exe(install_dir) {
        return Some(None);
    }
    for sub in [
        Path::new("game").to_path_buf(),
        Path::new("game").join("scarlet"),
        Path::new("game").join("scarlett"),
        Path::new("scarlet").to_path_buf(),
        Path::new("scarlett").to_path_buf(),
    ] {
        let cand = install_dir.join(sub);
        if has_game_exe(&cand) {
            return Some(Some(cand));
        }
    }
    None
}

/// Resolves a user-picked or candidate folder to the actual directory containing
/// `game_scarlett_master.exe`, checking `picked` itself as well as `\game`, `\game\scarlet`,
/// and `\scarlet` subfolders.
pub fn resolve_game_dir_candidate(picked: &Path) -> Option<PathBuf> {
    if has_game_exe(picked) {
        return Some(picked.to_path_buf());
    }
    for sub in [
        Path::new("game").to_path_buf(),
        Path::new("game").join("scarlet"),
        Path::new("game").join("scarlett"),
        Path::new("scarlet").to_path_buf(),
        Path::new("scarlett").to_path_buf(),
    ] {
        let nested = picked.join(sub);
        if has_game_exe(&nested) {
            return Some(nested);
        }
    }
    // Also tolerate selecting `game_scarlett_master.exe` path directly if passed programmatically.
    if picked
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(GAME_EXE_NAME))
        && picked.is_file()
    {
        return picked.parent().map(Path::to_path_buf);
    }
    None
}

/// Reads the saved game folder path from `<dir>\game-path.txt`, resolving `picked` or `picked\game`.
pub fn read_game_path_file(config_file: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(config_file).ok()?;
    for raw in text.lines() {
        let line = raw.trim().trim_matches('"');
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let candidate = if Path::new(line).is_relative() {
            config_file
                .parent()
                .map(|p| p.join(line))
                .unwrap_or_else(|| PathBuf::from(line))
        } else {
            PathBuf::from(line)
        };
        if let Some(resolved) = resolve_game_dir_candidate(&candidate) {
            return Some(resolved);
        }
    }
    None
}

/// Writes the validated game folder path to `game-path.txt`.
pub fn write_game_path_file(config_file: &Path, game_dir: &Path) -> io::Result<()> {
    if let Some(parent) = config_file.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = format!(
        "# Caminho da pasta contendo {GAME_EXE_NAME}\r\n# Para alterar depois, execute \"{LAUNCHER_EXE_NAME}\" --config\r\n{}\r\n",
        game_dir.display()
    );
    fs::write(config_file, content)
}

/// Scans common locations across fixed/removable drive letters and relative folders
/// to auto-detect `game_scarlett_master.exe` without slow recursive traversal.
pub fn auto_detect_game_dirs(extra_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for root in extra_roots {
        candidates.push(root.clone());
        candidates.push(root.join("game"));
        candidates.push(root.join("Grand Theft Auto VI"));
        candidates.push(root.join("Grand Theft Auto VI").join("game"));
        candidates.push(root.join("GTA VI"));
        candidates.push(root.join("GTA VI").join("game"));
        if let Some(parent) = root.parent() {
            candidates.push(parent.to_path_buf());
            candidates.push(parent.join("game"));
            candidates.push(parent.join("Grand Theft Auto VI"));
            candidates.push(parent.join("Grand Theft Auto VI").join("game"));
            candidates.push(parent.join("GTA VI"));
            candidates.push(parent.join("GTA VI").join("game"));
        }
    }

    let drive_subpaths = [
        r"Games\AndCity\game",
        r"AndCity\game",
        r"Jogos\AndCity\game",
        r"Games\AndCity\game\scarlet",
        r"AndCity\game\scarlet",
        r"Games\Grand Theft Auto VI\game",
        r"Games\Grand Theft Auto VI",
        r"Games\GTA VI\game",
        r"Games\GTA6\game",
        r"Jogos\Grand Theft Auto VI\game",
        r"Jogos\GTA VI\game",
        r"Grand Theft Auto VI\game",
        r"GTA VI\game",
        r"XboxGames\Grand Theft Auto VI\Content",
        r"Program Files\Grand Theft Auto VI\game",
        r"Program Files (x86)\Steam\steamapps\common\Grand Theft Auto VI",
        r"SteamLibrary\steamapps\common\Grand Theft Auto VI",
    ];
    let mut drive_roots = Vec::new();
    for letter in 'C'..='Z' {
        let root = format!("{letter}:\\");
        if Path::new(&root).exists() {
            for sub in drive_subpaths {
                candidates.push(Path::new(&root).join(sub));
            }
            for base in ["", "Games", "Jogos", "XboxGames"] {
                let p = if base.is_empty() { PathBuf::from(&root) } else { Path::new(&root).join(base) };
                if p.is_dir() {
                    drive_roots.push(p);
                }
            }
        }
    }
    if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        for sub in ["Desktop", "Downloads", "Games"] {
            let p = profile.join(sub);
            if p.is_dir() {
                drive_roots.push(p);
            }
        }
    }
    for parent in drive_roots {
        if let Ok(rd) = fs::read_dir(&parent) {
            for ent in rd.flatten() {
                let p = ent.path();
                if !p.is_dir() {
                    continue;
                }
                let name = ent.file_name().to_string_lossy().to_ascii_lowercase();
                if matches!(
                    name.as_str(),
                    "windows" | "$recycle.bin" | "programdata" | "recovery" | "system volume information"
                ) {
                    continue;
                }
                if name.contains("gta")
                    || name.contains("grand")
                    || name.contains("scarlet")
                    || name.contains("vice")
                    || name.contains("andcity")
                {
                    candidates.push(p);
                }
            }
        }
    }

    let mut found = Vec::new();
    for cand in candidates {
        if let Some(resolved) = resolve_game_dir_candidate(&cand) {
            let norm = fs::canonicalize(&resolved).unwrap_or(resolved);
            let display_clean = strip_unc_prefix(norm);
            if !found.iter().any(|p: &PathBuf| p.eq_ignore_ascii_case_win(&display_clean)) {
                found.push(display_clean);
            }
        }
    }
    found
}

trait PathEqWin {
    fn eq_ignore_ascii_case_win(&self, other: &Path) -> bool;
}

impl PathEqWin for Path {
    fn eq_ignore_ascii_case_win(&self, other: &Path) -> bool {
        self.to_string_lossy()
            .eq_ignore_ascii_case(&other.to_string_lossy())
    }
}

fn strip_unc_prefix(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path
    }
}

/// Writes starter `home\data\7952987A\{menu_style.ini, settings.ini}` files.
/// Never overwrites existing user preferences unless `overwrite` is true.
pub fn write_starter_home(home_dir: &Path, overwrite: bool) -> io::Result<()> {
    let data_dir = home_dir.join("data").join(TITLE_DATA_ID);
    fs::create_dir_all(&data_dir)?;

    let menu_path = data_dir.join("menu_style.ini");
    if overwrite || !menu_path.is_file() {
        fs::write(&menu_path, STARTER_MENU_STYLE_INI)?;
    }

    let settings_path = data_dir.join("settings.ini");
    if overwrite || !settings_path.is_file() {
        fs::write(&settings_path, STARTER_SETTINGS_INI)?;
    }

    Ok(())
}

/// Updates only specific `key = value` entries in `menu_style.ini` while preserving other keys.
pub fn ensure_menu_defaults(home_dir: &Path, defaults: &[(&str, &str)]) -> io::Result<()> {
    let data_dir = home_dir.join("data").join(TITLE_DATA_ID);
    fs::create_dir_all(&data_dir)?;
    let menu_path = data_dir.join("menu_style.ini");
    let existing = fs::read_to_string(&menu_path).unwrap_or_default();
    let mut map: BTreeMap<String, String> = existing
        .lines()
        .filter_map(|line| {
            let (k, v) = line.split_once('=')?;
            let k = k.trim();
            if k.is_empty() {
                None
            } else {
                Some((k.to_owned(), v.trim().to_owned()))
            }
        })
        .collect();
    for &(k, v) in defaults {
        map.entry(k.to_owned()).or_insert_with(|| v.to_owned());
    }
    let out: String = map.into_iter().map(|(k, v)| format!("{k} = {v}\n")).collect();
    fs::write(menu_path, out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trailer {
    pub payload_offset: u64,
    pub payload_len: u64,
}

/// Reads the 24-byte SFX trailer from the end of `reader`.
pub fn read_sfx_trailer<R: Read + Seek>(reader: &mut R) -> io::Result<Option<Trailer>> {
    let total_len = reader.seek(SeekFrom::End(0))?;
    if total_len < TRAILER_LEN {
        return Ok(None);
    }
    reader.seek(SeekFrom::End(-(TRAILER_LEN as i64)))?;
    let mut buf = [0u8; 24];
    reader.read_exact(&mut buf)?;
    if &buf[16..24] != TRAILER_MAGIC {
        return Ok(None);
    }
    let payload_offset = u64::from_le_bytes(buf[0..8].try_into().unwrap());
    let payload_len = u64::from_le_bytes(buf[8..16].try_into().unwrap());
    let end = payload_offset
        .checked_add(payload_len)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "trailer overflow"))?;
    if end > total_len - TRAILER_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "trailer payload bounds exceed file size",
        ));
    }
    Ok(Some(Trailer {
        payload_offset,
        payload_len,
    }))
}

/// Encodes a 24-byte SFX trailer `[offset: u64 LE][len: u64 LE][b"ACDNSET1"]`.
pub fn encode_sfx_trailer(trailer: Trailer) -> [u8; 24] {
    let mut buf = [0u8; 24];
    buf[0..8].copy_from_slice(&trailer.payload_offset.to_le_bytes());
    buf[8..16].copy_from_slice(&trailer.payload_len.to_le_bytes());
    buf[16..24].copy_from_slice(TRAILER_MAGIC);
    buf
}

/// `Read + Seek` window over a byte range `[offset, offset + len)` in an underlying file.
pub struct SubFileReader {
    inner: BufReader<File>,
    offset: u64,
    len: u64,
    pos: u64,
}

impl SubFileReader {
    pub fn new(mut file: File, trailer: Trailer) -> io::Result<Self> {
        file.seek(SeekFrom::Start(trailer.payload_offset))?;
        Ok(Self {
            inner: BufReader::with_capacity(256 * 1024, file),
            offset: trailer.payload_offset,
            len: trailer.payload_len,
            pos: 0,
        })
    }
}

impl Read for SubFileReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.len.saturating_sub(self.pos);
        if remaining == 0 {
            return Ok(0);
        }
        let max_read = (buf.len() as u64).min(remaining) as usize;
        let n = self.inner.read(&mut buf[..max_read])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for SubFileReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let target: i64 = match pos {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::End(d) => (self.len as i64).checked_add(d).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "seek overflow")
            })?,
            SeekFrom::Current(d) => (self.pos as i64).checked_add(d).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "seek overflow")
            })?,
        };
        if target < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid seek before start of embedded payload",
            ));
        }
        let target_u = target as u64;
        self.inner.seek(SeekFrom::Start(self.offset + target_u))?;
        self.pos = target_u;
        Ok(self.pos)
    }
}

#[derive(Debug, Clone)]
pub struct ExtractStats {
    pub files_written: usize,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct ExtractOptions {
    /// If false, entries under `home/data/7952987A/saves/` or `online/` are skipped.
    pub include_saves_and_extras: bool,
    /// If false, entries belonging to the bundled Homestead mod (`mods/homestead.dll` and `mods/Homestead/`) are skipped.
    pub include_homestead: bool,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            include_saves_and_extras: true,
            include_homestead: true,
        }
    }
}

/// Normalizes a ZIP path separator check and reports whether an entry is the obsolete-file removal manifest.
pub fn is_removal_manifest_entry(rel_lower: &str) -> bool {
    rel_lower == REMOVAL_MANIFEST_NAME
}

fn is_protected_ancestor_dir(rel_lower: &str) -> bool {
    matches!(
        rel_lower,
        "home"
            | "home/data"
            | "home/data/7952987a"
            | "home/data/7952987a/saves"
            | "home/data/7952987a/profiles"
            | "home/data/7952987a/storage"
            | "home/data/7952987a/online"
            | "home/achievements"
            | "home/logs"
            | "mods"
            | "mods/homestead"
    )
}

fn parse_removal_target(raw_line: &str) -> Option<(String, bool)> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
        return None;
    }
    let normalized = trimmed.replace('\\', "/");
    let stripped = normalized.strip_prefix("./").unwrap_or(&normalized);
    if stripped.starts_with('/') || stripped.contains(':') || stripped.bytes().any(|b| b < 0x20) {
        return None;
    }
    let is_dir = stripped.ends_with('/');
    let rel = stripped.trim_end_matches('/');
    if rel.is_empty() {
        return None;
    }
    if rel.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return None;
    }
    let rel_lower = rel.to_ascii_lowercase();
    if is_user_state_entry(&rel_lower)
        || is_protected_ancestor_dir(&rel_lower)
        || matches!(
            rel_lower.as_str(),
            ".andcity-remove.txt" | "gtavi.exe" | "gtavi.ico"
        )
    {
        return None;
    }
    Some((rel.to_owned(), is_dir))
}

fn remove_file_with_retry(path: &Path) -> bool {
    for attempt in 0..6u32 {
        match fs::remove_file(path) {
            Ok(()) => return true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied && attempt + 1 < 6 => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(_) => return false,
        }
    }
    false
}

fn prune_obsolete_dir(root: &Path, dir: &Path, rel_prefix: &str, removed: &mut usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for ent in entries.flatten() {
        let child = ent.path();
        let name = ent.file_name().to_string_lossy().into_owned();
        let child_rel = if rel_prefix.is_empty() {
            name
        } else {
            format!("{rel_prefix}/{name}")
        };
        let child_lower = child_rel.to_ascii_lowercase();
        if is_user_state_entry(&child_lower) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&child) else {
            continue;
        };
        if meta.file_type().is_dir() {
            prune_obsolete_dir(root, &child, &child_rel, removed);
            let _ = fs::remove_dir(&child);
        } else if remove_file_with_retry(&child) {
            *removed += 1;
        }
    }
    if dir != root {
        let _ = fs::remove_dir(dir);
    }
}

/// Deletes obsolete files (and optionally obsolete non-user directories ending in `/`) listed in
/// `.andcity-remove.txt`, while guarding against path traversal and preserving all user state.
pub fn apply_removal_manifest(install_dir: &Path, manifest_text: &str) -> usize {
    let mut removed = 0usize;
    for line in manifest_text.lines() {
        let Some((rel, is_dir)) = parse_removal_target(line) else {
            continue;
        };
        let target = install_dir.join(rel.replace('/', "\\"));
        let Ok(meta) = fs::symlink_metadata(&target) else {
            continue;
        };
        if is_dir {
            if meta.file_type().is_dir() {
                prune_obsolete_dir(install_dir, &target, &rel, &mut removed);
                let _ = fs::remove_dir(&target);
            }
        } else if !meta.file_type().is_dir() && remove_file_with_retry(&target) {
            removed += 1;
        }
    }
    removed
}

/// Normalizes a ZIP path separator check and reports whether an entry belongs to optional extras.
pub fn is_optional_save_or_extra(rel_slash: &str) -> bool {
    let lower = rel_slash.to_ascii_lowercase();
    lower.starts_with("home/data/7952987a/saves/")
        || lower.starts_with("home/data/7952987a/online/")
        || lower == "home/truekeys.ini"
}

/// Returns `true` for user-owned config, profile, password, avatar, achievement, and save
/// paths that must NEVER be overwritten during updates or Setup reinstalls when present.
pub fn is_user_state_entry(rel_lower: &str) -> bool {
    rel_lower == "game-path.txt"
        || rel_lower == "version.txt"
        || rel_lower == "home/truekeys.ini"
        || rel_lower.starts_with("home/achievements/")
        || rel_lower.starts_with("home/logs/")
        || rel_lower == "home/data/7952987a/menu_style.ini"
        || rel_lower == "home/data/7952987a/settings.ini"
        || rel_lower == "home/data/7952987a/trainer.ini"
        || rel_lower == "home/data/7952987a/profiles.txt"
        || rel_lower == "home/data/7952987a/profiles-meta.ini"
        || rel_lower == "home/data/7952987a/active-profile.txt"
        || rel_lower == "home/data/7952987a/dlss5.ini"
        || rel_lower == "home/data/7952987a/bindings.ini"
        || rel_lower == "home/data/7952987a/darner-settings-export.ini"
        || rel_lower == "home/data/7952987a/avatar-512.bgra"
        || rel_lower == "home/data/7952987a/crashes.log"
        || rel_lower.starts_with("home/data/7952987a/saves/")
        || rel_lower.starts_with("home/data/7952987a/saves-backup")
        || rel_lower.starts_with("home/data/7952987a/profiles/")
        || rel_lower.starts_with("home/data/7952987a/storage/")
        || rel_lower.starts_with("home/data/7952987a/online/")
        || is_homestead_player_file(rel_lower)
        || rel_lower == "mods/homestead/homestead.log"
        || rel_lower == "mods/homestead/profile.txt"
        || rel_lower.ends_with(".lock")
}

/// The player's own Homestead records (`homestead-layout.*`, `homestead-ledger.*`, ...). Shipped assets that share
/// the prefix, such as `homestead-keys.png`, are not among them and are refreshed by updates.
fn is_homestead_player_file(rel_lower: &str) -> bool {
    const PLAYER: [&str; 11] = [
        "layout", "ledger", "profile", "settings", "pets", "farm", "partner", "offers", "vehicles",
        "lamps", "parked",
    ];
    rel_lower
        .strip_prefix("mods/homestead/homestead-")
        .is_some_and(|rest| PLAYER.iter().any(|p| rest.starts_with(p) && rest[p.len()..].starts_with('.')))
}

/// Reports whether a ZIP entry belongs to the bundled Homestead mod (`mods/homestead.dll` or `mods/Homestead/`).
pub fn is_homestead_file(rel_slash: &str) -> bool {
    let lower = rel_slash.to_ascii_lowercase();
    lower == "mods/homestead.dll" || lower.starts_with("mods/homestead/")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractPhase {
    Scanning,
    Extracting,
    Finished,
}

#[derive(Debug, Clone)]
pub struct ExtractProgress {
    pub phase: ExtractPhase,
    pub permille: u32,
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current_file: String,
}

/// Extracts a ZIP archive into `dest_dir`, skipping unsafe paths and invoking `on_progress`
/// with rich phase, byte, and file-count progress right from the initial index scan.
pub fn extract_zip_archive_detailed<R, F>(
    reader: R,
    dest_dir: &Path,
    opts: ExtractOptions,
    mut on_progress: F,
) -> io::Result<ExtractStats>
where
    R: Read + Seek,
    F: FnMut(&ExtractProgress),
{
    on_progress(&ExtractProgress {
        phase: ExtractPhase::Scanning,
        permille: 0,
        files_done: 0,
        files_total: 0,
        bytes_done: 0,
        bytes_total: 0,
        current_file: "Abrindo indice do pacote...".to_owned(),
    });

    let mut archive = zip::ZipArchive::new(reader)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("zip invalido: {e}")))?;
    fs::create_dir_all(dest_dir)?;

    let entry_count = archive.len();
    let mut total_uncompressed: u64 = 0;
    let mut total_files: usize = 0;
    for i in 0..entry_count {
        if i % 150 == 0 || i + 1 == entry_count {
            let scan_permille = ((i + 1) * 50 / entry_count.max(1)) as u32;
            on_progress(&ExtractProgress {
                phase: ExtractPhase::Scanning,
                permille: scan_permille.min(50),
                files_done: i + 1,
                files_total: entry_count,
                bytes_done: 0,
                bytes_total: 0,
                current_file: format!("Verificando indice ({}/{})...", i + 1, entry_count),
            });
        }
        let file = archive.by_index(i).map_err(io::Error::other)?;
        if file.is_dir() {
            continue;
        }
        let Some(rel) = file.enclosed_name() else {
            continue;
        };
        let rel_slash = rel.to_string_lossy().replace('\\', "/");
        if is_removal_manifest_entry(&rel_slash.to_ascii_lowercase()) {
            continue;
        }
        if (!opts.include_saves_and_extras && is_optional_save_or_extra(&rel_slash))
            || (!opts.include_homestead && is_homestead_file(&rel_slash))
        {
            continue;
        }
        total_files += 1;
        total_uncompressed = total_uncompressed.saturating_add(file.size());
    }

    let mut done_bytes: u64 = 0;
    let mut files_written: usize = 0;
    let mut files_processed: usize = 0;
    let mut buf = vec![0u8; 256 * 1024];
    let mut removal_manifest: Option<String> = None;

    for i in 0..entry_count {
        let mut file = archive.by_index(i).map_err(io::Error::other)?;
        let Some(rel) = file.enclosed_name() else {
            continue;
        };
        let rel_slash = rel.to_string_lossy().replace('\\', "/");
        let rel_lower = rel_slash.to_ascii_lowercase();
        if is_removal_manifest_entry(&rel_lower) && !file.is_dir() {
            let mut text = String::new();
            if file.read_to_string(&mut text).is_ok() {
                removal_manifest = Some(text);
            }
            continue;
        }
        if (!opts.include_saves_and_extras && is_optional_save_or_extra(&rel_slash))
            || (!opts.include_homestead && is_homestead_file(&rel_slash))
        {
            continue;
        }
        let out_path = dest_dir.join(&rel);
        if file.is_dir() {
            fs::create_dir_all(&out_path)?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Preserve all existing user configs, profiles, saves, and Homestead records on reinstall.
        let preserve_existing = is_user_state_entry(&rel_lower) && out_path.is_file();
        if preserve_existing {
            done_bytes = done_bytes.saturating_add(file.size());
            files_processed += 1;
            let p = 50 + ((done_bytes.saturating_mul(880)) / total_uncompressed.max(1)) as u32;
            on_progress(&ExtractProgress {
                phase: ExtractPhase::Extracting,
                permille: p.min(930),
                files_done: files_processed,
                files_total: total_files,
                bytes_done: done_bytes,
                bytes_total: total_uncompressed,
                current_file: rel_slash,
            });
            continue;
        }

        let mut out = BufWriter::with_capacity(256 * 1024, File::create(&out_path)?);
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            done_bytes = done_bytes.saturating_add(n as u64);
            let p = 50 + ((done_bytes.saturating_mul(880)) / total_uncompressed.max(1)) as u32;
            on_progress(&ExtractProgress {
                phase: ExtractPhase::Extracting,
                permille: p.min(930),
                files_done: files_processed,
                files_total: total_files,
                bytes_done: done_bytes,
                bytes_total: total_uncompressed,
                current_file: rel_slash.clone(),
            });
        }
        out.flush()?;
        files_written += 1;
        files_processed += 1;
        let p = 50 + ((done_bytes.saturating_mul(880)) / total_uncompressed.max(1)) as u32;
        on_progress(&ExtractProgress {
            phase: ExtractPhase::Extracting,
            permille: p.min(930),
            files_done: files_processed,
            files_total: total_files,
            bytes_done: done_bytes,
            bytes_total: total_uncompressed,
            current_file: rel_slash,
        });
    }

    if let Some(manifest) = &removal_manifest {
        apply_removal_manifest(dest_dir, manifest);
    }

    on_progress(&ExtractProgress {
        phase: ExtractPhase::Finished,
        permille: 930,
        files_done: total_files,
        files_total: total_files,
        bytes_done: total_uncompressed,
        bytes_total: total_uncompressed,
        current_file: "Extracao concluida".to_owned(),
    });
    Ok(ExtractStats {
        files_written,
        bytes_written: done_bytes,
    })
}

/// Extracts a ZIP archive into `dest_dir`, skipping unsafe paths and invoking `on_progress`
/// with `(done_bytes, total_bytes, current_rel_path)`.
pub fn extract_zip_archive<R, F>(
    reader: R,
    dest_dir: &Path,
    opts: ExtractOptions,
    mut on_progress: F,
) -> io::Result<ExtractStats>
where
    R: Read + Seek,
    F: FnMut(u64, u64, &str),
{
    extract_zip_archive_detailed(reader, dest_dir, opts, |p| {
        on_progress(p.bytes_done, p.bytes_total.max(1), &p.current_file);
    })
}

const SAVE_USER_DIR: &str = "0009000000000001";
const SAVE_SCID_DIR: &str = "00000000-0000-0000-0000-00007952987a";
const ACH_MAX_ID: u32 = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalSaveSource {
    pub source_label: String,
    pub data_root: PathBuf,
    pub saves_dir: PathBuf,
    pub file_count: usize,
    pub modified_secs: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalImportReport {
    pub sources: Vec<ExternalSaveSource>,
    pub total_save_files: usize,
    pub achievement_files: Vec<PathBuf>,
    pub achievement_entries: usize,
}

impl ExternalImportReport {
    pub fn has_any(&self) -> bool {
        self.total_save_files > 0 || self.achievement_entries > 0
    }

    pub fn source_summary(&self) -> String {
        let mut names: Vec<&str> = Vec::new();
        for src in &self.sources {
            if !names.contains(&src.source_label.as_str()) {
                names.push(&src.source_label);
            }
        }
        names.join(", ")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalImportOutcome {
    pub save_source: Option<String>,
    pub files_copied: usize,
    pub achievements_merged: usize,
    pub backup_dir: Option<PathBuf>,
}

fn is_settings_container(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    up == "SETTINGSPROFILESETTINGS" || up.starts_with("SETTINGSPROFILESETTINGS~")
}

fn is_hex16(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_container_dir(name: &str) -> bool {
    let Some((_, suf)) = name.rsplit_once('~') else {
        return false;
    };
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
                if !is_settings_container(&name)
                    && !name.to_ascii_lowercase().starts_with("saves-backup")
                    && !name.to_ascii_lowercase().starts_with("save-backups")
                {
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
        if let Some((k, v)) = line.split_once('=') {
            let kt = k.trim();
            if keys.iter().any(|want| kt.eq_ignore_ascii_case(want)) {
                let val = v.trim().trim_matches('"').trim();
                if !val.is_empty() {
                    return Some(val.to_owned());
                }
            }
        }
    }
    None
}

fn push_candidate_root(out: &mut Vec<(&'static str, PathBuf)>, label: &'static str, base: PathBuf) {
    if !base.exists() {
        return;
    }
    if base.join("saves").is_dir() {
        out.push((label, base.clone()));
    }
    let title_sub = base.join(TITLE_DATA_ID);
    if title_sub.join("saves").is_dir() {
        out.push((label, title_sub));
    }
    let data_title = base.join("data").join(TITLE_DATA_ID);
    if data_title.join("saves").is_dir() {
        out.push((label, data_title));
    }
    let home_title = base.join("home").join("data").join(TITLE_DATA_ID);
    if home_title.join("saves").is_dir() {
        out.push((label, home_title));
    }
}

fn push_ach_file(out: &mut Vec<PathBuf>, p: PathBuf) {
    if p.is_file() && !out.iter().any(|x| x.eq_ignore_ascii_case_win(&p)) {
        out.push(p);
    }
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
        let kt = k.trim();
        if !kt.eq_ignore_ascii_case("LARP_DATA_DIR")
            && !kt.eq_ignore_ascii_case("CLANCY_DATA_DIR")
            && !kt.eq_ignore_ascii_case("data_dir")
        {
            continue;
        }
        let v = v.trim();
        let val = if let Some(s) = v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            s.to_owned()
        } else if let Some(s) = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            s.replace("\\\\", "\\")
        } else {
            v.to_owned()
        };
        if !val.trim().is_empty() {
            return Some(val);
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

fn resolve_rel_path(base: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() { p } else { base.join(p) }
}

fn probe_clancy_dir(raw: &mut Vec<(&'static str, PathBuf)>, ach_files: &mut Vec<PathBuf>, dir: &Path) {
    if let Ok(text) = fs::read_to_string(dir.join("clancy.toml"))
        && let Some(data_dir) = parse_toml_data_dir(&text)
    {
        let p = resolve_rel_path(dir, &data_dir);
        scan_ach_dir(ach_files, &p);
        push_candidate_root(raw, "Clancy", p);
    }
    for ini in [dir.join("launcher.ini"), dir.join("bin").join("launcher.ini")] {
        if let Ok(text) = fs::read_to_string(ini)
            && let Some(dir_val) = parse_ini_key(&text, &["data_dir", "dataDir", "save_dir"])
        {
            let p = resolve_rel_path(dir, &dir_val);
            scan_ach_dir(ach_files, &p);
            push_candidate_root(raw, "Clancy", p);
        }
    }
    scan_ach_dir(ach_files, dir);
    scan_ach_dir(ach_files, &dir.join("mods"));
    push_candidate_root(raw, "Clancy", dir.to_path_buf());
}

fn probe_tequila_dir(raw: &mut Vec<(&'static str, PathBuf)>, ach_files: &mut Vec<PathBuf>, dir: &Path) {
    for cfg_name in ["launcher-config.json", "config.json"] {
        if let Ok(text) = fs::read_to_string(dir.join(cfg_name)) {
            for key in ["dataDirectory", "dataDir", "savePath"] {
                if let Some(val) = extract_json_string_field(&text, key) {
                    let p = resolve_rel_path(dir, &val);
                    scan_ach_dir(ach_files, &p);
                    if let Some(parent) = p.parent() {
                        scan_ach_dir(ach_files, parent);
                    }
                    push_candidate_root(raw, "Tequila", p);
                }
            }
        }
    }
    if dir.join("tequila-portable.txt").is_file() {
        scan_ach_dir(ach_files, &dir.join("data"));
        push_candidate_root(raw, "Tequila", dir.join("data"));
    }
    let folders_txt = dir.join(TITLE_DATA_ID).join("folders.txt");
    if let Ok(text) = fs::read_to_string(folders_txt) {
        for line in text.lines() {
            let t = line.trim().trim_matches('"');
            if !t.is_empty() && !t.starts_with('#') {
                let p = PathBuf::from(t);
                scan_ach_dir(ach_files, &p);
                push_candidate_root(raw, "Tequila", p);
            }
        }
    }
    scan_ach_dir(ach_files, dir);
    push_candidate_root(raw, "Tequila", dir.to_path_buf());
}

fn has_lmb_marker(dir: &Path) -> bool {
    dir.join("lmb.toml").is_file()
        || dir.join("larp.exe").is_file()
        || dir.join("larp-manifest.json").is_file()
}

fn probe_lmb_toml(
    raw: &mut Vec<(&'static str, PathBuf)>,
    ach_files: &mut Vec<PathBuf>,
    dir: &Path,
) {
    let toml = dir.join("lmb.toml");
    let Ok(text) = fs::read_to_string(&toml) else { return };
    if let Some(data_dir) = parse_toml_data_dir(&text) {
        let p = resolve_rel_path(dir, &data_dir);
        scan_ach_dir(ach_files, &p);
        if let Some(parent) = p.parent() {
            scan_ach_dir(ach_files, parent);
        }
        push_candidate_root(raw, "larp-more-better", p);
    }
}

fn scan_ach_dir(out: &mut Vec<PathBuf>, dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    for base in [
        dir.to_path_buf(),
        dir.join(TITLE_DATA_ID),
        dir.join("data"),
        dir.join("data").join(TITLE_DATA_ID),
    ] {
        if !base.is_dir() {
            continue;
        }
        for rel in [
            "Achievements/progress.txt",
            "progress.txt",
            "achievements.json",
            "achievements.txt",
        ] {
            push_ach_file(out, base.join(rel));
        }
    }
}

fn normalize_ts(raw: u64) -> u64 {
    if raw > 1_000_000_000_000 {
        raw / 1000
    } else {
        raw
    }
}

fn parse_ach_text(text: &str, merged: &mut BTreeMap<u32, (u8, u64)>) {
    for raw in text.lines() {
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let parts: Vec<&str> = line
            .split(|c: char| c.is_ascii_whitespace() || c == ',' || c == ';')
            .filter(|s| !s.is_empty())
            .collect();
        let Some(Ok(id)) = parts.first().map(|s| s.parse::<u32>()) else {
            continue;
        };
        if id == 0 || id > ACH_MAX_ID {
            continue;
        }
        let (pct, ts) = match parts.len() {
            1 => (100u8, 0u64),
            2 => {
                let Ok(p) = parts[1].parse::<u32>() else { continue };
                if p == 0 { continue; }
                (p.min(100) as u8, 0)
            }
            _ => {
                let Ok(p) = parts[1].parse::<u32>() else { continue };
                let Ok(t) = parts[2].parse::<u64>() else { continue };
                if p == 0 && t == 0 { continue; }
                (p.min(100) as u8, normalize_ts(t))
            }
        };
        merge_ach_entry(merged, id, pct, ts);
    }
}

fn merge_ach_entry(merged: &mut BTreeMap<u32, (u8, u64)>, id: u32, pct: u8, ts: u64) {
    if id == 0 || id > ACH_MAX_ID || (pct == 0 && ts == 0) {
        return;
    }
    let entry = merged.entry(id).or_insert((0, 0));
    entry.0 = entry.0.max(pct.min(100));
    if ts > 0 && (entry.1 == 0 || ts < entry.1) {
        entry.1 = ts;
    }
}

fn parse_ach_json_loose(text: &str, merged: &mut BTreeMap<u32, (u8, u64)>) {
    // Handles {"1":{"percent":100,"unlocked_at":...}} and [{"id":1,"unlocked":true,...}].
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        // Look for JSON object keys or "id": N
        if bytes[pos] == b'"' {
            let end = text[pos + 1..].find('"').map(|d| pos + 1 + d);
            if let Some(end) = end {
                let token = &text[pos + 1..end];
                let after = text[end + 1..].trim_start();
                if let Some(rhs) = after.strip_prefix(':') {
                    let rhs_t = rhs.trim_start();
                    if let Ok(key_id) = token.parse::<u32>()
                        && (1..=ACH_MAX_ID).contains(&key_id)
                        && rhs_t.starts_with('{')
                        && let Some(close) = rhs_t.find('}')
                    {
                        let obj = &rhs_t[..=close];
                        let pct = extract_json_u64(obj, "percent")
                            .or_else(|| extract_json_u64(obj, "progress"))
                            .map(|v| v.min(100) as u8)
                            .unwrap_or_else(|| {
                                if obj.contains("true") { 100 } else { 0 }
                            });
                        let ts = extract_json_u64(obj, "unlocked_at")
                            .or_else(|| extract_json_u64(obj, "timestamp"))
                            .or_else(|| extract_json_u64(obj, "unlockedAt"))
                            .map(normalize_ts)
                            .unwrap_or(0);
                        merge_ach_entry(merged, key_id, pct, ts);
                    } else if matches!(token, "id" | "achievementId" | "achievement_id") {
                        let digits: String = rhs_t.chars().take_while(|c| c.is_ascii_digit()).collect();
                        if let Ok(id) = digits.parse::<u32>()
                            && (1..=ACH_MAX_ID).contains(&id)
                        {
                            let window_end = text.len().min(end + 256);
                            let obj_start = text[..pos].rfind('{').unwrap_or(pos);
                            let obj_end = text[pos..window_end].find('}').map_or(window_end, |d| pos + d + 1);
                            let obj = &text[obj_start..obj_end];
                            let unlocked = obj.contains("\"unlocked\":true")
                                || obj.contains("\"unlocked\": true")
                                || obj.contains("\"isUnlocked\":true")
                                || obj.contains("\"isUnlocked\": true");
                            let pct = extract_json_u64(obj, "percent")
                                .or_else(|| extract_json_u64(obj, "progress"))
                                .map(|v| v.min(100) as u8)
                                .unwrap_or(if unlocked { 100 } else { 0 });
                            let ts = extract_json_u64(obj, "unlocked_at")
                                .or_else(|| extract_json_u64(obj, "timestamp"))
                                .or_else(|| extract_json_u64(obj, "unlockedAt"))
                                .map(normalize_ts)
                                .unwrap_or(0);
                            merge_ach_entry(merged, id, pct, ts);
                        }
                    }
                }
                pos = end + 1;
                continue;
            }
        }
        pos += 1;
    }
}

fn extract_json_u64(text: &str, key: &str) -> Option<u64> {
    let pat = format!("\"{key}\"");
    let pos = text.find(&pat)?;
    let rest = text[pos + pat.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u64>().ok()
}

fn collect_ach_entries(files: &[PathBuf]) -> BTreeMap<u32, (u8, u64)> {
    let mut merged = BTreeMap::new();
    for path in files {
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"))
            || text.trim_start().starts_with('{')
            || text.trim_start().starts_with('[')
        {
            parse_ach_json_loose(&text, &mut merged);
        } else {
            parse_ach_text(&text, &mut merged);
        }
    }
    merged
}

pub fn discover_external_report(
    extra_roots: &[PathBuf],
    exclude_data_root: Option<&Path>,
) -> ExternalImportReport {
    let roaming = std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    discover_external_report_inner(
        roaming.as_deref(),
        local.as_deref(),
        extra_roots,
        exclude_data_root,
        true,
    )
}

pub fn discover_external_report_in(
    roaming: Option<&Path>,
    local: Option<&Path>,
    extra_roots: &[PathBuf],
    exclude_data_root: Option<&Path>,
) -> ExternalImportReport {
    discover_external_report_inner(roaming, local, extra_roots, exclude_data_root, false)
}

fn discover_external_report_inner(
    roaming: Option<&Path>,
    local: Option<&Path>,
    extra_roots: &[PathBuf],
    exclude_data_root: Option<&Path>,
    scan_drive_games: bool,
) -> ExternalImportReport {
    let mut raw: Vec<(&'static str, PathBuf)> = Vec::new();
    let mut ach_files: Vec<PathBuf> = Vec::new();
    let mut tequila_active = false;

    if let Some(roam) = roaming {
        for sub in ["app.tequila.launcher", "tequila-launcher", "tequila"] {
            let sub_dir = roam.join(sub);
            if sub_dir.exists() {
                tequila_active = true;
                probe_tequila_dir(&mut raw, &mut ach_files, &sub_dir);
            }
        }
        for sub in ["clancy", "clancy-larp"] {
            let sub_dir = roam.join(sub);
            if sub_dir.exists() {
                probe_clancy_dir(&mut raw, &mut ach_files, &sub_dir);
            }
        }
        let vodka_user = roam.join("app.skuza.vodka").join("userdata.json");
        if let Ok(text) = fs::read_to_string(&vodka_user)
            && let Some(dir) = extract_json_string_field(&text, "dataDirectory")
                .or_else(|| extract_json_string_field(&text, "dataDir"))
                .or_else(|| extract_json_string_field(&text, "savePath"))
        {
            let p = PathBuf::from(dir);
            scan_ach_dir(&mut ach_files, &p);
            if let Some(parent) = p.parent() {
                scan_ach_dir(&mut ach_files, parent);
            }
            push_candidate_root(&mut raw, "VODKA", p);
        }
        scan_ach_dir(&mut ach_files, &roam.join("app.skuza.vodka"));
        scan_ach_dir(&mut ach_files, &roam.join("app.skuza.vodka").join("data"));
        push_candidate_root(&mut raw, "VODKA", roam.join("app.skuza.vodka").join("data"));
        for sub in ["larp", "larp-more-better", "LarpMoreBetter", "larp-epoch3-frontier"] {
            let sub_dir = roam.join(sub);
            probe_lmb_toml(&mut raw, &mut ach_files, &sub_dir);
            scan_ach_dir(&mut ach_files, &sub_dir);
            push_candidate_root(&mut raw, "larp-more-better", sub_dir);
        }
    }

    if let Some(loc) = local {
        for sub in ["clancy", "clancy-larp"] {
            probe_clancy_dir(&mut raw, &mut ach_files, &loc.join(sub));
        }
        for sub in ["tequila", "app.tequila.launcher", "tequila-launcher"] {
            probe_tequila_dir(&mut raw, &mut ach_files, &loc.join(sub));
        }
        if tequila_active {
            probe_tequila_dir(&mut raw, &mut ach_files, &loc.join("larp").join("data"));
        }
        let lmb_ini = loc.join("larp-launcher").join("launcher.ini");
        if let Ok(text) = fs::read_to_string(&lmb_ini)
            && let Some(dir) = parse_ini_key(&text, &["data_dir", "dataDir", "save_dir"])
        {
            let p = PathBuf::from(dir);
            scan_ach_dir(&mut ach_files, &p);
            if let Some(parent) = p.parent() {
                scan_ach_dir(&mut ach_files, parent);
            }
            push_candidate_root(&mut raw, "larp-more-better", p);
        }
        for sub in ["larp", "larp-more-better", "LarpMoreBetter", "larp-epoch3-frontier"] {
            let sub_dir = loc.join(sub);
            probe_lmb_toml(&mut raw, &mut ach_files, &sub_dir);
            scan_ach_dir(&mut ach_files, &sub_dir);
            let fallback = if tequila_active && sub == "larp" && !sub_dir.join("lmb.toml").is_file() {
                "Tequila"
            } else {
                "larp-more-better"
            };
            push_candidate_root(&mut raw, fallback, sub_dir.clone());
            push_candidate_root(&mut raw, fallback, sub_dir.join("data"));
        }
        for sub in [
            "victory",
            "Victory",
            "Meritline",
            "Achievements Enhanced",
            "ViceTrack",
            "local-achievements",
        ] {
            scan_ach_dir(&mut ach_files, &loc.join(sub));
        }
        if let Ok(rd) = fs::read_dir(loc) {
            for ent in rd.flatten() {
                let p = ent.path();
                let nm = ent.file_name().to_string_lossy().to_ascii_lowercase();
                if nm.contains("clancy") || has_clancy_marker(&p) {
                    probe_clancy_dir(&mut raw, &mut ach_files, &p);
                } else if nm.contains("tequila") || has_tequila_marker(&p) {
                    probe_tequila_dir(&mut raw, &mut ach_files, &p);
                } else if nm.contains("larp") || has_lmb_marker(&p) {
                    probe_lmb_toml(&mut raw, &mut ach_files, &p);
                    scan_ach_dir(&mut ach_files, &p);
                    push_candidate_root(&mut raw, "larp-more-better", p);
                } else if nm.contains("vodka") {
                    scan_ach_dir(&mut ach_files, &p);
                    push_candidate_root(&mut raw, "VODKA", p);
                } else if nm.contains("sumonoir") || nm.contains("victory") {
                    scan_ach_dir(&mut ach_files, &p);
                }
            }
        }
        scan_ach_dir(&mut ach_files, &loc.join("app.skuza.vodka"));
        scan_ach_dir(&mut ach_files, &loc.join("darner"));
        push_candidate_root(&mut raw, "VODKA", loc.join("app.skuza.vodka").join("data"));
        push_candidate_root(&mut raw, "Darner", loc.join("darner").join("data"));

        let folders_txt = loc.join("darner").join("folders.txt");
        if let Ok(text) = fs::read_to_string(&folders_txt) {
            for line in text.lines() {
                let t = line.trim().trim_matches('"');
                if !t.is_empty() && !t.starts_with('#') {
                    let p = PathBuf::from(t);
                    scan_ach_dir(&mut ach_files, &p);
                    push_candidate_root(&mut raw, "Darner", p);
                }
            }
        }
    }

    let mut scan_roots: Vec<PathBuf> = Vec::new();
    for root in extra_roots {
        scan_roots.push(root.clone());
        if let Some(parent) = root.parent() {
            scan_roots.push(parent.to_path_buf());
        }
    }
    if scan_drive_games {
        for letter in 'C'..='G' {
            let g = PathBuf::from(format!("{letter}:\\Games"));
            if g.is_dir() {
                scan_roots.push(g);
            }
            let tu = PathBuf::from(format!("{letter}:\\UserData\\tequila-launcher"));
            if tu.is_dir() {
                probe_tequila_dir(&mut raw, &mut ach_files, &tu);
            }
        }
    }
    for root in scan_roots {
        let Ok(rd) = fs::read_dir(&root) else { continue };
        for ent in rd.flatten() {
            let p = ent.path();
            if !p.is_dir() {
                continue;
            }
            let nm = ent.file_name().to_string_lossy().to_ascii_lowercase();
            if nm.contains("clancy") || has_clancy_marker(&p) {
                probe_clancy_dir(&mut raw, &mut ach_files, &p);
            } else if nm.contains("tequila") || has_tequila_marker(&p) {
                probe_tequila_dir(&mut raw, &mut ach_files, &p);
            } else if nm.contains("vodka") {
                scan_ach_dir(&mut ach_files, &p);
                push_candidate_root(&mut raw, "VODKA", p);
            } else if nm.contains("larp") || has_lmb_marker(&p) {
                probe_lmb_toml(&mut raw, &mut ach_files, &p);
                scan_ach_dir(&mut ach_files, &p);
                push_candidate_root(&mut raw, "larp-more-better", p);
            } else if nm.contains("darner") || nm == "andcity" {
                scan_ach_dir(&mut ach_files, &p.join("home"));
                push_candidate_root(&mut raw, "Darner", p);
            }
        }
    }

    let mut sources: Vec<ExternalSaveSource> = Vec::new();
    let mut total_save_files = 0usize;
    let excl_norm = exclude_data_root.map(|p| strip_unc_prefix(fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())));
    for (label, data_root) in raw {
        let root_norm = strip_unc_prefix(fs::canonicalize(&data_root).unwrap_or_else(|_| data_root.clone()));
        if excl_norm.as_ref().is_some_and(|ex| root_norm.eq_ignore_ascii_case_win(ex)) {
            continue;
        }
        let saves_dir = data_root.join("saves");
        if !saves_dir.is_dir() {
            continue;
        }
        if sources.iter().any(|s| {
            let s_norm = strip_unc_prefix(fs::canonicalize(&s.data_root).unwrap_or_else(|_| s.data_root.clone()));
            s_norm.eq_ignore_ascii_case_win(&root_norm)
        }) {
            continue;
        }
        let (file_count, modified_secs) = count_and_newest_save(&saves_dir);
        if file_count == 0 {
            continue;
        }
        total_save_files += file_count;
        sources.push(ExternalSaveSource {
            source_label: label.to_owned(),
            data_root,
            saves_dir,
            file_count,
            modified_secs,
        });
    }
    sources.sort_by(|a, b| {
        b.modified_secs
            .cmp(&a.modified_secs)
            .then_with(|| b.file_count.cmp(&a.file_count))
    });

    let ach_count = collect_ach_entries(&ach_files).len();
    ExternalImportReport {
        sources,
        total_save_files,
        achievement_files: ach_files,
        achievement_entries: ach_count,
    }
}

fn find_containers_copy(dir: &Path, dst_base: &Path, files: &mut usize) -> io::Result<()> {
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
            copy_dir_filtered(&entry.path(), &dst_base.join(&name), false, files)?;
        } else {
            find_containers_copy(&entry.path(), dst_base, files)?;
        }
    }
    Ok(())
}

fn copy_dir_filtered(src: &Path, dst: &Path, skip_settings: bool, count: &mut usize) -> io::Result<()> {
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
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("saves-backup") || lower.starts_with("save-backups") {
                continue;
            }
            copy_dir_filtered(&entry.path(), &dst.join(&name), skip_settings, count)?;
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

pub fn import_external_report(
    report: &ExternalImportReport,
    home_dir: &Path,
    local_appdata: Option<&Path>,
) -> io::Result<ExternalImportOutcome> {
    let mut outcome = ExternalImportOutcome::default();
    let dst_data = home_dir.join("data").join(TITLE_DATA_ID);

    if let Some(best) = report
        .sources
        .iter()
        .find(|s| s.source_label != "Darner")
        .or_else(|| report.sources.first())
    {
        let dst_saves = dst_data.join("saves");
        let (existing_count, _) = count_and_newest_save(&dst_saves);
        if existing_count > 0 || dst_data.join("storage").is_dir() {
            let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let backup = dst_data.join("save-backups").join(format!("pre-import-{ts}"));
            let mut dummy = 0usize;
            if dst_saves.is_dir() {
                copy_dir_filtered(&dst_saves, &backup.join("saves"), false, &mut dummy)?;
            }
            if dst_data.join("storage").is_dir() {
                copy_dir_filtered(&dst_data.join("storage"), &backup.join("storage"), false, &mut dummy)?;
            }
            outcome.backup_dir = Some(backup);
        }

        let dst_home = dst_saves.join(SAVE_USER_DIR).join(SAVE_SCID_DIR);
        fs::create_dir_all(&dst_home)?;
        let mut files_copied = 0usize;
        let std_src = best.saves_dir.join(SAVE_USER_DIR).join(SAVE_SCID_DIR);
        if std_src.is_dir() {
            copy_dir_filtered(&std_src, &dst_home, true, &mut files_copied)?;
        } else {
            find_containers_copy(&best.saves_dir, &dst_home, &mut files_copied)?;
            if files_copied == 0 {
                copy_dir_filtered(&best.saves_dir, &dst_home, true, &mut files_copied)?;
            }
        }
        let src_storage = best.data_root.join("storage");
        if src_storage.is_dir() {
            let mut storage_n = 0usize;
            copy_dir_filtered(&src_storage, &dst_data.join("storage"), true, &mut storage_n)?;
        }
        outcome.save_source = Some(best.source_label.clone());
        outcome.files_copied = files_copied;
    }

    let mut all_ach_files: BTreeSet<PathBuf> = report.achievement_files.iter().cloned().collect();
    let home_progress = home_dir.join("Achievements").join("progress.txt");
    if home_progress.is_file() {
        all_ach_files.insert(home_progress.clone());
    }
    let darner_progress = local_appdata.map(|l| l.join("darner").join("Achievements").join("progress.txt"));
    if let Some(ref dp) = darner_progress
        && dp.is_file()
    {
        all_ach_files.insert(dp.clone());
    }
    let file_vec: Vec<PathBuf> = all_ach_files.into_iter().collect();
    let merged = collect_ach_entries(&file_vec);
    if !merged.is_empty() {
        let mut content = String::new();
        for (id, (pct, ts)) in &merged {
            content.push_str(&format!("{id}\t{pct}\t{ts}\n"));
        }
        if let Some(p) = home_progress.parent() {
            fs::create_dir_all(p)?;
        }
        fs::write(&home_progress, &content)?;
        if let Some(ref dp) = darner_progress {
            if let Some(p) = dp.parent() {
                fs::create_dir_all(p)?;
            }
            fs::write(dp, &content)?;
        }
        outcome.achievements_merged = merged.len();
    }

    Ok(outcome)
}

pub fn import_external_saves_and_achievements(
    extra_roots: &[PathBuf],
    home_dir: &Path,
) -> io::Result<ExternalImportOutcome> {
    let local = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let exclude = home_dir.join("data").join(TITLE_DATA_ID);
    let report = discover_external_report(extra_roots, Some(&exclude));
    if !report.has_any() {
        return Ok(ExternalImportOutcome::default());
    }
    import_external_report(&report, home_dir, local.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("andcity-pkg-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn resolves_direct_or_nested_game_folder() {
        let root = scratch_dir("resolve-game");
        let parent = root.join("Grand Theft Auto VI");
        let game = parent.join("game");
        fs::create_dir_all(&game).unwrap();
        assert_eq!(resolve_game_dir_candidate(&parent), None);

        fs::write(game.join(GAME_EXE_NAME), b"MZ").unwrap();
        assert_eq!(resolve_game_dir_candidate(&game), Some(game.clone()));
        assert_eq!(resolve_game_dir_candidate(&parent), Some(game.clone()));
        assert_eq!(
            resolve_game_dir_candidate(&game.join(GAME_EXE_NAME)),
            Some(game.clone())
        );

        let scarlet = root.join("AndCity").join("game").join("scarlet");
        fs::create_dir_all(&scarlet).unwrap();
        fs::write(scarlet.join(GAME_EXE_NAME), b"MZ").unwrap();
        assert_eq!(
            resolve_bundled_game_dir(root.join("AndCity").as_path()),
            Some(Some(scarlet))
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_and_writes_game_path_file_with_comments_and_spaces() {
        let root = scratch_dir("game-path-file");
        let game = root.join("Jogos Especiais").join("GTA VI").join("game");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join(GAME_EXE_NAME), b"MZ").unwrap();

        let cfg = root.join("install").join(GAME_PATH_FILE);
        write_game_path_file(&cfg, &game).unwrap();
        assert_eq!(read_game_path_file(&cfg), Some(game.clone()));

        // Parent path stored instead of `\game` should also resolve cleanly.
        fs::write(&cfg, format!("\"{}\"\n", game.parent().unwrap().display())).unwrap();
        assert_eq!(read_game_path_file(&cfg), Some(game));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_missing_vc_runtime_and_copies_fallback() {
        let root = scratch_dir("vcredist");
        let (sys, exe, game) = (root.join("sys"), root.join("exe"), root.join("game"));
        fs::create_dir_all(&sys).unwrap();
        fs::create_dir_all(&exe).unwrap();
        fs::create_dir_all(&game).unwrap();

        fs::write(sys.join("vcruntime140.dll"), b"sys").unwrap();
        fs::write(game.join("vcruntime140_1.dll"), b"game").unwrap();
        fs::write(game.join("msvcp140.dll"), b"game").unwrap();

        let s1 = vcruntime_status(&sys, &exe, None);
        assert_eq!(s1.missing_in_system, vec!["vcruntime140_1.dll", "msvcp140.dll"]);
        assert!(!s1.is_ready());

        let s2 = vcruntime_status(&sys, &exe, Some(&game));
        assert!(s2.is_ready());

        let copied = copy_missing_vc_dlls(&sys, &game, &exe).unwrap();
        assert_eq!(copied, vec!["vcruntime140_1.dll", "msvcp140.dll"]);
        assert!(exe.join("vcruntime140_1.dll").is_file());
        assert!(!exe.join("vcruntime140.dll").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn starter_home_never_clobbers_existing_user_config() {
        let root = scratch_dir("starter-home");
        let home = root.join("home");
        write_starter_home(&home, false).unwrap();

        let menu = home.join("data").join(TITLE_DATA_ID).join("menu_style.ini");
        let settings = home.join("data").join(TITLE_DATA_ID).join("settings.ini");
        let mtext = fs::read_to_string(&menu).unwrap();
        let stext = fs::read_to_string(&settings).unwrap();
        assert!(mtext.contains("engine = native"));
        assert!(!mtext.contains("21:9"));
        assert!(!mtext.contains("console ="));
        assert!(!mtext.contains("perf_overlay ="));
        assert!(!stext.contains("2560x1080"));
        assert!(!stext.contains("adapter ="));
        assert!(stext.contains("sync_interval = 1"));
        assert!(stext.contains("weather = rain"));

        fs::write(&settings, "custom = user\n").unwrap();
        write_starter_home(&home, false).unwrap();
        assert_eq!(fs::read_to_string(&settings).unwrap(), "custom = user\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn user_state_entry_guards_all_personal_profiles_configs_and_saves() {
        for protected in [
            "home/data/7952987a/settings.ini",
            "home/data/7952987a/trainer.ini",
            "home/data/7952987a/menu_style.ini",
            "home/data/7952987a/profiles.txt",
            "home/data/7952987a/profiles-meta.ini",
            "home/data/7952987a/active-profile.txt",
            "home/data/7952987a/profiles/p2/saves/slot0",
            "home/data/7952987a/profiles/p2/avatar-512.bgra",
            "home/data/7952987a/online/menyooConfig.ini",
            "home/truekeys.ini",
            "mods/homestead/homestead-layout.tsv",
            "mods/homestead/profile.txt",
        ] {
            assert!(is_user_state_entry(&protected.to_ascii_lowercase()), "{protected}");
        }
        assert!(!is_user_state_entry("gtavi.exe"));
        assert!(!is_user_state_entry("native/darner_native.dll"));
        assert!(is_user_state_entry("mods/homestead/homestead-ledger.tsv"));
        assert!(!is_user_state_entry("mods/homestead/homestead-keys.png"), "shipped asset must be refreshed");
        assert!(!is_user_state_entry("mods/homestead/listings.tsv"));
    }

    #[test]
    fn sfx_trailer_and_subfile_zip_roundtrip() {
        let root = scratch_dir("sfx-roundtrip");
        let installer_path = root.join("setup-test.exe");
        let out_dir = root.join("out");

        // Build a synthetic ZIP buffer using `zip::ZipWriter`.
        let mut zip_cursor = io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut zip_cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("darner.exe", opts).unwrap();
            zw.write_all(b"DARNER_BIN").unwrap();
            zw.start_file("home/data/7952987A/saves/save01.dat", opts)
                .unwrap();
            zw.write_all(b"SAVE_DATA").unwrap();
            zw.start_file("mods/homestead.dll", opts).unwrap();
            zw.write_all(b"HS_DLL").unwrap();
            zw.start_file("mods/Homestead/listings.tsv", opts).unwrap();
            zw.write_all(b"HS_LISTINGS").unwrap();
            zw.finish().unwrap();
        }
        let zip_bytes = zip_cursor.into_inner();
        let stub = b"MZ_FAKE_STUB_EXE_BYTES";
        let trailer = Trailer {
            payload_offset: stub.len() as u64,
            payload_len: zip_bytes.len() as u64,
        };
        {
            let mut f = File::create(&installer_path).unwrap();
            f.write_all(stub).unwrap();
            f.write_all(&zip_bytes).unwrap();
            f.write_all(&encode_sfx_trailer(trailer)).unwrap();
        }

        let mut f = File::open(&installer_path).unwrap();
        let parsed = read_sfx_trailer(&mut f).unwrap().unwrap();
        assert_eq!(parsed, trailer);

        let reader = SubFileReader::new(f, parsed).unwrap();
        let stats = extract_zip_archive(
            reader,
            &out_dir,
            ExtractOptions {
                include_saves_and_extras: false,
                include_homestead: false,
            },
            |_, _, _| {},
        )
        .unwrap();
        assert_eq!(stats.files_written, 1);
        assert_eq!(fs::read(out_dir.join("darner.exe")).unwrap(), b"DARNER_BIN");
        assert!(!out_dir.join("home/data/7952987A/saves/save01.dat").exists());
        assert!(!out_dir.join("mods/homestead.dll").exists());

        // Second pass with Homestead enabled extracts mods/ and preserves user homestead-layout.tsv.
        fs::create_dir_all(out_dir.join("mods/Homestead")).unwrap();
        fs::write(out_dir.join("mods/Homestead/homestead-layout.tsv"), b"USER_HOME").unwrap();
        let f2 = File::open(&installer_path).unwrap();
        let reader2 = SubFileReader::new(f2, parsed).unwrap();
        extract_zip_archive(reader2, &out_dir, ExtractOptions::default(), |_, _, _| {}).unwrap();
        assert!(out_dir.join("mods/homestead.dll").is_file());
        assert!(out_dir.join("mods/Homestead/listings.tsv").is_file());
        assert_eq!(
            fs::read(out_dir.join("mods/Homestead/homestead-layout.tsv")).unwrap(),
            b"USER_HOME"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn imports_vodka_lmb_saves_and_achievements_using_scratch_dirs() {
        let root = scratch_dir("import-ext");
        let roam = root.join("Roaming");
        let local = root.join("Local");
        let home_dir = root.join("AndCity").join("home");

        let vodka_data = root.join("CustomVodka").join("data").join(TITLE_DATA_ID);
        let vodka_slot = vodka_data
            .join("saves")
            .join("000900000a1b2c3d")
            .join(SAVE_SCID_DIR)
            .join("Player~1122334455667788");
        fs::create_dir_all(&vodka_slot).unwrap();
        fs::write(vodka_slot.join("SARC0000"), b"VODKA_SAVE").unwrap();
        let vodka_settings = vodka_data
            .join("saves")
            .join("000900000a1b2c3d")
            .join(SAVE_SCID_DIR)
            .join("SettingsProfileSettings~aaaaaaaaaaaaaaaa");
        fs::create_dir_all(&vodka_settings).unwrap();
        fs::write(vodka_settings.join("data"), b"FOREIGN_SETTINGS").unwrap();

        fs::create_dir_all(roam.join("app.skuza.vodka")).unwrap();
        fs::write(
            roam.join("app.skuza.vodka").join("userdata.json"),
            format!("{{\"dataDirectory\": \"{}\"}}", vodka_data.display().to_string().replace('\\', "\\\\")),
        )
        .unwrap();

        fs::create_dir_all(local.join("victory").join("Achievements")).unwrap();
        fs::write(
            local.join("victory").join("Achievements").join("progress.txt"),
            "1\t100\t1700000000\n",
        )
        .unwrap();
        fs::create_dir_all(local.join("larp-more-better")).unwrap();
        fs::write(
            local.join("larp-more-better").join("achievements.json"),
            "{\"2\": {\"percent\": 50, \"unlocked_at\": 1700000100}}",
        )
        .unwrap();

        let report = discover_external_report_in(Some(&roam), Some(&local), &[], None);
        assert_eq!(report.sources.len(), 1);
        assert_eq!(report.sources[0].source_label, "VODKA");
        assert_eq!(report.total_save_files, 1);
        assert_eq!(report.achievement_entries, 2);

        let outcome = import_external_report(&report, &home_dir, Some(&local)).unwrap();
        assert_eq!(outcome.save_source.as_deref(), Some("VODKA"));
        assert_eq!(outcome.files_copied, 1);
        assert_eq!(outcome.achievements_merged, 2);
        assert_eq!(
            fs::read(
                home_dir
                    .join("data")
                    .join(TITLE_DATA_ID)
                    .join("saves")
                    .join(SAVE_USER_DIR)
                    .join(SAVE_SCID_DIR)
                    .join("Player~1122334455667788")
                    .join("SARC0000")
            )
            .unwrap(),
            b"VODKA_SAVE"
        );
        assert!(
            !home_dir
                .join("data")
                .join(TITLE_DATA_ID)
                .join("saves")
                .join(SAVE_USER_DIR)
                .join(SAVE_SCID_DIR)
                .join("SettingsProfileSettings~aaaaaaaaaaaaaaaa")
                .exists()
        );
        let prog = fs::read_to_string(home_dir.join("Achievements").join("progress.txt")).unwrap();
        assert!(prog.contains("1\t100\t1700000000"));
        assert!(prog.contains("2\t50\t1700000100"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discovers_lmb_v09_toml_override_and_custom_folder() {
        let root = scratch_dir("lmb-v09");
        let loc = root.join("Local");
        let roam = root.join("Roaming");
        let moonshot_install = root.join("MoonshotBuild");
        let custom_data = root.join("CustomLmbData");

        fs::create_dir_all(&moonshot_install).unwrap();
        fs::write(moonshot_install.join("larp-manifest.json"), "{}").unwrap();
        fs::write(
            moonshot_install.join("lmb.toml"),
            format!("[meta]\nversion = \"0.9.1\"\n[overrides]\nLARP_DATA_DIR = '{}'\n", custom_data.display()),
        )
        .unwrap();

        let slot = custom_data
            .join(TITLE_DATA_ID)
            .join("saves")
            .join("000900000a1b2c3d")
            .join(SAVE_SCID_DIR)
            .join("Player~fedcba9876543210");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("SARC0001"), b"LMB_091_SAVE").unwrap();

        let ach_dir = moonshot_install.join("data").join(TITLE_DATA_ID).join("Achievements");
        fs::create_dir_all(&ach_dir).unwrap();
        fs::write(ach_dir.join("progress.txt"), "7\t100\t1700000999\n").unwrap();

        let report = discover_external_report_in(Some(&roam), Some(&loc), &[root.clone()], None);
        assert_eq!(report.sources.len(), 1);
        assert_eq!(report.sources[0].source_label, "larp-more-better");
        assert_eq!(report.total_save_files, 1);
        assert_eq!(report.achievement_entries, 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discovers_and_imports_clancy_and_tequila_saves_and_achievements() {
        let root = scratch_dir("clancy-tequila");
        let loc = root.join("Local");
        let roam = root.join("Roaming");
        let games = root.join("Games");

        // Clancy with versioned container `0009000000000001\<config>\<container>~<hash>\v1`
        let clancy_root = games.join("clancy-larp");
        let clancy_data = root.join("ClancyData");
        let clancy_slot = clancy_data
            .join(TITLE_DATA_ID)
            .join("saves")
            .join("0009000000000001")
            .join("cfg1")
            .join("Player~1234567890abcdef")
            .join("v1");
        fs::create_dir_all(&clancy_root).unwrap();
        fs::create_dir_all(&clancy_slot).unwrap();
        fs::write(
            clancy_root.join("clancy.toml"),
            format!("CLANCY_DATA_DIR = '{}'\n", clancy_data.display()),
        )
        .unwrap();
        fs::write(clancy_slot.join("SARC0000"), b"CLANCY_DATA").unwrap();
        fs::write(
            clancy_data.join(TITLE_DATA_ID).join("achievements.json"),
            r#"{"12":{"percent":100,"unlocked_at":1700001234}}"#,
        )
        .unwrap();

        // Tequila launcher-config.json pointing to custom dataDirectory
        let teq_cfg = roam.join("app.tequila.launcher");
        let teq_data = root.join("TequilaData");
        let teq_slot = teq_data
            .join(TITLE_DATA_ID)
            .join("saves")
            .join("0009000000000001")
            .join(SAVE_SCID_DIR)
            .join("Player~abcdef0123456789");
        fs::create_dir_all(&teq_cfg).unwrap();
        fs::create_dir_all(&teq_slot).unwrap();
        fs::write(
            teq_cfg.join("launcher-config.json"),
            format!("{{\"dataDirectory\":\"{}\"}}", teq_data.display().to_string().replace('\\', "\\\\")),
        )
        .unwrap();
        fs::write(teq_slot.join("SARC0002"), b"TEQUILA_DATA").unwrap();

        let report = discover_external_report_in(Some(&roam), Some(&loc), &[games], None);
        assert!(report.sources.iter().any(|s| s.source_label == "Clancy"));
        assert!(report.sources.iter().any(|s| s.source_label == "Tequila"));
        assert_eq!(report.total_save_files, 2);
        assert_eq!(report.achievement_entries, 1);

        let home = root.join("Home");
        fs::create_dir_all(&home).unwrap();
        let outcome = import_external_report(&report, &home, Some(&loc)).unwrap();
        assert!(outcome.files_copied >= 1);
        assert_eq!(outcome.achievements_merged, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn removal_manifest_deletes_obsolete_files_and_guards_user_state() {
        let root = scratch_dir("removal-manifest");
        fs::create_dir_all(root.join("mods/dead_addon")).unwrap();
        fs::create_dir_all(root.join("mods/Homestead")).unwrap();
        fs::create_dir_all(root.join("home/data/7952987A/saves")).unwrap();
        fs::write(root.join("mods/dead_script.asi"), b"OLD").unwrap();
        fs::write(root.join("mods/dead_addon/plugin.dll"), b"OLD").unwrap();
        fs::write(root.join("mods/Homestead/homestead-ledger.tsv"), b"USER_TSV").unwrap();
        fs::write(root.join("home/data/7952987A/settings.ini"), b"USER_INI").unwrap();
        fs::write(root.join("home/data/7952987A/saves/slot0"), b"SAVE").unwrap();
        fs::write(root.join("GTAVI.exe"), b"KEEP_EXE").unwrap();

        let manifest = "\
# comentario
mods/dead_script.asi
mods/dead_addon/
../outside.txt
home/data/7952987a/settings.ini
home/data/7952987a/
mods/homestead/
mods/Homestead/homestead-ledger.tsv
GTAVI.exe
";
        let removed = apply_removal_manifest(&root, manifest);
        assert_eq!(removed, 2);
        assert!(!root.join("mods/dead_script.asi").exists());
        assert!(!root.join("mods/dead_addon").exists());
        assert!(root.join("home/data/7952987A/settings.ini").is_file());
        assert!(root.join("home/data/7952987A/saves/slot0").is_file());
        assert!(root.join("mods/Homestead/homestead-ledger.tsv").is_file());
        assert!(root.join("GTAVI.exe").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn extract_zip_archive_runs_removal_manifest_on_reinstall_without_writing_manifest() {
        let root = scratch_dir("extract-removal");
        let out_dir = root.join("install");
        fs::create_dir_all(out_dir.join("mods")).unwrap();
        fs::write(out_dir.join("mods/old_mod.asi"), b"OLD_ASI").unwrap();

        let mut zip_cursor = io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut zip_cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("darner.exe", opts).unwrap();
            zw.write_all(b"NEW_EXE").unwrap();
            zw.start_file(REMOVAL_MANIFEST_NAME, opts).unwrap();
            zw.write_all(b"mods/old_mod.asi\n").unwrap();
            zw.finish().unwrap();
        }

        zip_cursor.set_position(0);
        let stats = extract_zip_archive(zip_cursor, &out_dir, ExtractOptions::default(), |_, _, _| {}).unwrap();
        assert_eq!(stats.files_written, 1);
        assert!(out_dir.join("darner.exe").is_file());
        assert!(!out_dir.join("mods/old_mod.asi").exists());
        assert!(!out_dir.join(REMOVAL_MANIFEST_NAME).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
