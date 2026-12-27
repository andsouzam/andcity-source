//! Player profiles: several people on one PC, each with their own game saves.
//!
//! The list is `profiles.txt` in the title's data folder (`<data>\<title id>`), one profile a
//! line: its id, its colour (an index of the picker's palette) and its name, tab-separated.
//! The first profile, [`MAIN`], always exists and is the folder as it was before profiles:
//! its saves and storage stay where they are. Every other profile has a folder of its own,
//! `<data>\<title id>\profiles\<id>`, laid out the same way (`saves`, `storage`, a waiting
//! save import), so everything that works on the data folder works on a profile's.
//!
//! `DARNER_PROFILE` names the one that plays, else it is the first; the menu starts the game again with another
//! ([`super::switch_profile`]). From Darner's `profiles.rs` (GPL-3.0-or-later).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The first profile's id: the data folder itself.
pub const MAIN: &str = "main";
/// Whoever plays the menu's benchmark (`panels/f1/base/optimise.rs`): a folder like any other profile's, in no list. Only `DARNER_PROFILE` names it.
pub const BENCHMARK: &str = "benchmark";

pub fn benchmark() -> Profile {
    Profile { id: BENCHMARK.to_owned(), colour: 0, name: "Benchmark".to_owned() }
}

/// Names are cut to this many characters.
pub const NAME_CHARS: usize = 16;
/// Colours the picker has; a new profile takes the next.
pub const COLOURS: u8 = 8;
/// At most this many profiles (the picker shows them in one row).
pub const MOST: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    pub colour: u8,
    pub name: String,
}

fn list_file(data: &Path) -> PathBuf {
    data.join("profiles.txt")
}

/// A name as kept: no control characters, trimmed, at most [`NAME_CHARS`]; `None` if nothing
/// is left.
pub fn clean_name(raw: &str) -> Option<String> {
    let name: String = raw.chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(NAME_CHARS).collect();
    let name = name.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

/// Whether `id` is one we give out (`main`, `p2`...): it becomes a folder name.
fn valid_id(id: &str) -> bool {
    id == MAIN || (id.len() <= 4 && id.strip_prefix('p').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

fn parse(text: &str) -> Vec<Profile> {
    let mut out: Vec<Profile> = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(id), Some(colour), Some(name)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let id = id.trim();
        if !valid_id(id) || out.iter().any(|p| p.id == id) || out.len() >= MOST {
            continue;
        }
        let Some(name) = clean_name(name) else { continue };
        out.push(Profile { id: id.to_owned(), colour: colour.trim().parse::<u8>().unwrap_or(0) % COLOURS, name });
    }
    if let Some(at) = out.iter().position(|p| p.id == MAIN)
        && at != 0
    {
        let main = out.remove(at);
        out.insert(0, main);
    }
    out
}

fn print(profiles: &[Profile]) -> String {
    profiles.iter().map(|p| format!("{}\t{}\t{}\n", p.id, p.colour, p.name)).collect()
}

/// The profiles recorded in `data`'s `profiles.txt`, empty if none exist yet or all were deleted.
pub fn load(data: &Path) -> Vec<Profile> {
    parse(&std::fs::read_to_string(list_file(data)).unwrap_or_default())
}

/// Writes the list: to a new file, renamed over the old one.
pub fn save(data: &Path, profiles: &[Profile]) -> std::io::Result<()> {
    std::fs::create_dir_all(data)?;
    let file = list_file(data);
    let new = file.with_extension("txt.new");
    std::fs::write(&new, print(profiles))?;
    std::fs::rename(&new, &file)
}

/// Adds a new profile with auto-generated name ("Player N"); `None` when there are [`MOST`] already.
pub fn add(data: &Path) -> std::io::Result<Option<Profile>> {
    let profiles = load(data);
    let next_idx = if !profiles.iter().any(|p| p.id == MAIN) {
        1
    } else {
        (2..).find(|n| !profiles.iter().any(|p| p.id == format!("p{n}"))).unwrap_or(2)
    };
    let taken = |name: &str| profiles.iter().any(|p| p.name.eq_ignore_ascii_case(name));
    let name = (next_idx..).map(|k| format!("Player {k}")).find(|name| !taken(name)).unwrap_or_default();
    create_profile(data, &name, None)
}

/// Creates a new profile with an explicit `raw_name` and optional preset `avatar_key`.
/// Uses slot [`MAIN`] if unassigned, otherwise `p2..`.
pub fn create_profile(data: &Path, raw_name: &str, avatar_key: Option<&str>) -> std::io::Result<Option<Profile>> {
    let mut profiles = load(data);
    if profiles.len() >= MOST {
        return Ok(None);
    }
    let name = clean_name(raw_name).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "profile name cannot be blank")
    })?;
    let id = if !profiles.iter().any(|p| p.id == MAIN) {
        MAIN.to_owned()
    } else {
        let n = (2..).find(|n| !profiles.iter().any(|p| p.id == format!("p{n}"))).unwrap_or(2);
        format!("p{n}")
    };
    let colour = (0..COLOURS).find(|c| !profiles.iter().any(|p| p.colour == *c)).unwrap_or(0);
    let profile = Profile { id: id.clone(), colour, name };
    if id == MAIN {
        profiles.insert(0, profile.clone());
    } else {
        profiles.push(profile.clone());
    }
    save(data, &profiles)?;
    let chosen_key = avatar_key
        .filter(|k| PRESET_AVATARS.iter().any(|(pk, _)| pk == k))
        .unwrap_or_else(|| default_preset_key(&id));
    let _ = set_avatar(data, &id, chosen_key);
    Ok(Some(profile))
}

/// Gives profile `id` another name; `false` if there is no such profile or no name is left.
pub fn rename(data: &Path, id: &str, name: &str) -> std::io::Result<bool> {
    let mut profiles = load(data);
    let (Some(name), Some(profile)) = (clean_name(name), profiles.iter_mut().find(|p| p.id == id)) else {
        return Ok(false);
    };
    profile.name = name.clone();
    save(data, &profiles)?;
    let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, cur)) = active.as_mut()
        && cur.id == id
    {
        cur.name = name;
    }
    Ok(true)
}

fn discard_main_slot(data: &Path) -> std::io::Result<()> {
    for sub in ["saves", "storage", "temp", "import-pending"] {
        let p = data.join(sub);
        if p.exists() {
            discard(&p)?;
        }
    }
    let custom = custom_avatar_path(data, MAIN);
    if custom.exists() {
        let _ = std::fs::remove_file(custom);
    }
    Ok(())
}

/// Deletes profile `id` cleanly (including [`MAIN`], removing only its own saves/storage/avatar slot
/// so `settings.ini`, `profiles.txt`, and sibling `profiles/` directories stay intact).
pub fn remove(data: &Path, id: &str) -> std::io::Result<bool> {
    let mut profiles = load(data);
    if !profiles.iter().any(|p| p.id == id) {
        return Ok(false);
    }
    if id == MAIN {
        discard_main_slot(data)?;
    } else {
        let own = folder(data, id);
        if own.exists() {
            discard(&own)?;
        }
    }
    profiles.retain(|p| p.id != id);
    save(data, &profiles)?;
    let _ = clear_meta_for(data, id);
    if remembered(data).as_deref() == Some(id) {
        let _ = std::fs::remove_file(data.join(ACTIVE_PROFILE_FILE));
    }
    Ok(true)
}

/// Sends `folder` to the Recycle Bin (deleted outright on a drive without one).
#[cfg(not(test))]
fn discard(folder: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW};
    // The shell wants a full path without the `\\?\` prefix, in a list ended by two NULs.
    let full = std::path::absolute(folder)?;
    let plain = full.to_str().and_then(|s| s.strip_prefix(r"\\?\")).map_or(full.clone(), PathBuf::from);
    let from: Vec<u16> = plain.as_os_str().encode_wide().chain([0, 0]).collect();
    // SAFETY: a structure of numbers and pointers that may be null.
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16;
    // SAFETY: `from` outlives the call and ends in two NULs; no window, no progress title.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted != 0 || plain.exists() {
        return Err(std::io::Error::other(format!("not moved to the Recycle Bin (code {code:#x})")));
    }
    Ok(())
}

/// Tests delete outright: no test fills the Recycle Bin.
#[cfg(test)]
fn discard(folder: &Path) -> std::io::Result<()> {
    std::fs::remove_dir_all(folder)
}

/// Profile `id`'s folder: `data` itself for the first, `data\profiles\<id>` for the others.
pub fn folder(data: &Path, id: &str) -> PathBuf {
    if id == MAIN { data.to_path_buf() } else { data.join("profiles").join(id) }
}

/// The title's data folder (the shared one, where the list is) and the profile playing.
static ACTIVE: Mutex<Option<(PathBuf, Profile)>> = Mutex::new(None);

/// Says which profile this run plays (before the title starts).
pub fn set_active(data: &Path, profile: Profile) {
    *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some((data.to_path_buf(), profile));
}

/// Where the last chosen profile id is persisted across launches (overridden by `DARNER_PROFILE`).
const ACTIVE_PROFILE_FILE: &str = "active-profile.txt";

/// Persists the selected profile id for the next start.
pub fn remember(data: &Path, id: &str) -> std::io::Result<()> {
    if !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid profile id"));
    }
    let path = data.join(ACTIVE_PROFILE_FILE);
    let tmp = data.join(format!("{ACTIVE_PROFILE_FILE}.part"));
    std::fs::write(&tmp, format!("{id}\n"))?;
    std::fs::rename(&tmp, &path).inspect_err(|_| drop(std::fs::remove_file(&tmp)))
}

/// Clears active-profile handle when no profile currently exists on disk.
pub fn clear_active() {
    *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Returns the remembered profile id if saved and valid.
pub fn remembered(data: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(data.join(ACTIVE_PROFILE_FILE)).ok()?;
    let id = raw.trim();
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then(|| id.to_owned())
}

/// The profile playing, once the start has said it.
pub fn active() -> Option<Profile> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|a| a.1.clone())
}

/// The title's shared data folder, where the list is.
pub fn data_folder() -> Option<PathBuf> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|a| a.0.clone())
}

// ---- Extended Metadata: Protection, Password & Character Avatars -------------------------------------------

pub const AVATAR_SIDE: usize = 256;
pub const CUSTOM_AVATAR_SIDE: usize = 512;
const META_FILE: &str = "profiles-meta.ini";

pub const PRESET_AVATARS: [(&str, &str); 8] = [
    ("jason", "Jason Duval"),
    ("lucia", "Lucia Caminos"),
    ("boobie", "Boobie Ike"),
    ("brian", "Brian Heder"),
    ("cal", "Cal Hampton"),
    ("drequan", "Dre'Quan Priest"),
    ("raul", "Raul Bautista"),
    ("real_dimez", "Real Dimez"),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileMeta {
    pub protected: bool,
    pub password_hash: Option<String>,
    pub avatar: Option<String>,
}

impl ProfileMeta {
    pub fn has_password(&self) -> bool {
        self.password_hash.as_deref().is_some_and(|h| !h.is_empty())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileError {
    NotFound,
    CannotDeleteMain,
    Protected,
    WrongPassword,
    InvalidPassword,
    Io,
}

fn meta_file(data: &Path) -> PathBuf {
    data.join(META_FILE)
}

fn parse_meta_map(text: &str) -> std::collections::BTreeMap<String, ProfileMeta> {
    let mut map: std::collections::BTreeMap<String, ProfileMeta> = std::collections::BTreeMap::new();
    let mut current: Option<String> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let id = sec.trim();
            if valid_id(id) {
                map.entry(id.to_owned()).or_default();
                current = Some(id.to_owned());
            } else {
                current = None;
            }
            continue;
        }
        let Some(ref id) = current else { continue };
        let Some((k, v)) = line.split_once('=') else { continue };
        let entry = map.entry(id.clone()).or_default();
        let val = v.trim();
        match k.trim() {
            "protected" => entry.protected = matches!(val, "1" | "true" | "on" | "yes"),
            "password_hash" => {
                if !val.is_empty() && val.contains('$') {
                    entry.password_hash = Some(val.to_owned());
                }
            }
            "avatar" => {
                if !val.is_empty() {
                    entry.avatar = Some(val.to_owned());
                }
            }
            _ => {}
        }
    }
    map
}

fn write_meta_map(data: &Path, map: &std::collections::BTreeMap<String, ProfileMeta>) -> std::io::Result<()> {
    use std::fmt::Write;
    std::fs::create_dir_all(data)?;
    let mut out = String::new();
    for (id, meta) in map {
        if !meta.protected && meta.password_hash.is_none() && meta.avatar.is_none() {
            continue;
        }
        let _ = writeln!(out, "[{id}]");
        if meta.protected {
            let _ = writeln!(out, "protected = 1");
        }
        if let Some(ref hash) = meta.password_hash {
            let _ = writeln!(out, "password_hash = {hash}");
        }
        if let Some(ref avatar) = meta.avatar {
            let _ = writeln!(out, "avatar = {avatar}");
        }
        let _ = writeln!(out);
    }
    let file = meta_file(data);
    let tmp = file.with_extension("ini.new");
    std::fs::write(&tmp, out)?;
    std::fs::rename(&tmp, &file)
}

pub fn meta_of(data: &Path, id: &str) -> ProfileMeta {
    let text = std::fs::read_to_string(meta_file(data)).unwrap_or_default();
    parse_meta_map(&text).remove(id).unwrap_or_default()
}

fn update_meta(data: &Path, id: &str, f: impl FnOnce(&mut ProfileMeta)) -> std::io::Result<()> {
    let text = std::fs::read_to_string(meta_file(data)).unwrap_or_default();
    let mut map = parse_meta_map(&text);
    let entry = map.entry(id.to_owned()).or_default();
    f(entry);
    write_meta_map(data, &map)
}

fn clear_meta_for(data: &Path, id: &str) -> std::io::Result<()> {
    let path = meta_file(data);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(());
    };
    let mut map = parse_meta_map(&text);
    if map.remove(id).is_some() {
        write_meta_map(data, &map)?;
    }
    Ok(())
}

fn stretch_hash(salt_hex: &str, password: &str) -> String {
    let mut acc = blake3::Hasher::new();
    acc.update(b"andcity-profile-v1:");
    acc.update(salt_hex.as_bytes());
    acc.update(b":");
    acc.update(password.as_bytes());
    let mut digest = *acc.finalize().as_bytes();
    for round in 0u32..4096 {
        let mut h = blake3::Hasher::new();
        h.update(&digest);
        h.update(salt_hex.as_bytes());
        h.update(&round.to_le_bytes());
        h.update(password.as_bytes());
        digest = *h.finalize().as_bytes();
    }
    blake3::Hash::from_bytes(digest).to_hex().to_string()
}

fn new_salt_hex() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut h = blake3::Hasher::new();
    h.update(&nanos.to_le_bytes());
    h.update(&std::process::id().to_le_bytes());
    let stack = 0u64;
    h.update(&((&stack as *const u64) as usize).to_le_bytes());
    h.finalize().to_hex()[..16].to_owned()
}

fn ct_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.as_bytes().iter().zip(b.as_bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn has_password(data: &Path, id: &str) -> bool {
    meta_of(data, id).has_password()
}

pub fn verify_password(data: &Path, id: &str, attempt: &str) -> bool {
    let Some(stored) = meta_of(data, id).password_hash else {
        return false;
    };
    let Some((salt, digest)) = stored.split_once('$') else {
        return false;
    };
    ct_eq(&stretch_hash(salt, attempt), digest)
}

pub fn set_password(data: &Path, id: &str, current: Option<&str>, new_password: &str) -> Result<(), ProfileError> {
    if !load(data).iter().any(|p| p.id == id) {
        return Err(ProfileError::NotFound);
    }
    if has_password(data, id) && !current.is_some_and(|pw| verify_password(data, id, pw)) {
        return Err(ProfileError::WrongPassword);
    }
    let clean = new_password.trim();
    if clean.chars().any(|c| c.is_control()) {
        return Err(ProfileError::InvalidPassword);
    }
    let next = if clean.is_empty() {
        None
    } else {
        let salt = new_salt_hex();
        let digest = stretch_hash(&salt, clean);
        Some(format!("{salt}${digest}"))
    };
    update_meta(data, id, |m| m.password_hash = next).map_err(|_| ProfileError::Io)
}

pub fn is_protected(data: &Path, id: &str) -> bool {
    meta_of(data, id).protected
}

pub fn set_protected(data: &Path, id: &str, on: bool, password: Option<&str>) -> Result<(), ProfileError> {
    if !load(data).iter().any(|p| p.id == id) {
        return Err(ProfileError::NotFound);
    }
    if !on && has_password(data, id) && !password.is_some_and(|pw| verify_password(data, id, pw)) {
        return Err(ProfileError::WrongPassword);
    }
    update_meta(data, id, |m| m.protected = on).map_err(|_| ProfileError::Io)
}

pub fn remove_checked(data: &Path, id: &str, password: Option<&str>) -> Result<(), ProfileError> {
    if !load(data).iter().any(|p| p.id == id) {
        return Err(ProfileError::NotFound);
    }
    if is_protected(data, id) {
        return Err(ProfileError::Protected);
    }
    if has_password(data, id) && !password.is_some_and(|pw| verify_password(data, id, pw)) {
        return Err(ProfileError::WrongPassword);
    }
    match remove(data, id) {
        Ok(true) => Ok(()),
        Ok(false) => Err(ProfileError::NotFound),
        Err(_) => Err(ProfileError::Io),
    }
}

pub fn default_preset_key(id: &str) -> &'static str {
    let idx = if id == MAIN {
        0
    } else if let Some(n) = id.strip_prefix('p').and_then(|s| s.parse::<usize>().ok()) {
        n.saturating_sub(1) % PRESET_AVATARS.len()
    } else {
        0
    };
    PRESET_AVATARS[idx].0
}

pub fn resolved_avatar_key(data: &Path, id: &str) -> String {
    let meta = meta_of(data, id);
    if let Some(av) = meta.avatar {
        if av == "custom" && custom_avatar_path(data, id).is_file() {
            return av;
        }
        if PRESET_AVATARS.iter().any(|(k, _)| *k == av) {
            return av;
        }
    }
    if custom_avatar_path(data, id).is_file() {
        return "custom".to_owned();
    }
    default_preset_key(id).to_owned()
}

pub fn set_avatar(data: &Path, id: &str, key: &str) -> std::io::Result<()> {
    update_meta(data, id, |m| m.avatar = Some(key.to_owned()))
}

fn custom_avatar_path(data: &Path, id: &str) -> PathBuf {
    folder(data, id).join("avatar-512.bgra")
}

pub fn write_custom_avatar_512(data: &Path, id: &str, pixels_512: &[u8]) -> Result<(), String> {
    let expected = CUSTOM_AVATAR_SIDE * CUSTOM_AVATAR_SIDE * 4;
    if pixels_512.len() != expected {
        return Err("Invalid custom avatar pixel buffer size.".to_owned());
    }
    let dest = custom_avatar_path(data, id);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension("bgra.new");
    std::fs::write(&tmp, pixels_512).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    set_avatar(data, id, "custom").map_err(|e| e.to_string())
}

pub fn import_custom_avatar(src: &Path, data: &Path, id: &str) -> Result<(), String> {
    let pixels = crate::achievements::pictures::decode_file_square(src, CUSTOM_AVATAR_SIDE as u32)
        .ok_or_else(|| "Falha ao decodificar imagem selecionada.".to_owned())?;
    write_custom_avatar_512(data, id, &pixels)
}

pub fn pick_and_decode_custom_avatar() -> Result<Option<Vec<u8>>, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let mut buf = vec![0u16; 32768];
    let filter: Vec<u16> = "Imagens (PNG, JPEG, BMP)\0*.png;*.jpg;*.jpeg;*.bmp\0\0".encode_utf16().collect();
    // SAFETY: synchronous Win32 open file dialog using pinned stack struct and owned heap buffers.
    let picked = unsafe {
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = std::ptr::null_mut();
        dialog.lpstrFile = buf.as_mut_ptr();
        dialog.nMaxFile = buf.len() as u32;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
        if GetOpenFileNameW(&mut dialog) == 0 {
            let err = CommDlgExtendedError();
            if err == 0 {
                return Ok(None);
            }
            return Err(format!("Erro ao abrir seletor de arquivo ({err:#x})."));
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        PathBuf::from(std::ffi::OsString::from_wide(&buf[..end]))
    };
    let pixels = crate::achievements::pictures::decode_file_square(&picked, CUSTOM_AVATAR_SIDE as u32)
        .ok_or_else(|| "Falha ao decodificar imagem selecionada.".to_owned())?;
    Ok(Some(pixels))
}

pub fn choose_custom_avatar(data: &Path, id: &str) -> Result<bool, String> {
    let Some(pixels) = pick_and_decode_custom_avatar()? else {
        return Ok(false);
    };
    write_custom_avatar_512(data, id, &pixels)?;
    Ok(true)
}

fn characters_strip() -> Option<&'static [u8]> {
    static STRIP: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    STRIP
        .get_or_init(|| {
            let (w, h, px) = crate::achievements::pictures::decode_bytes(include_bytes!("characters.jpg"))?;
            (w as usize == AVATAR_SIDE && h as usize == AVATAR_SIDE * PRESET_AVATARS.len()).then_some(px)
        })
        .as_deref()
}

pub fn downsample_512_to_256(src: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; AVATAR_SIDE * AVATAR_SIDE * 4];
    for y in 0..AVATAR_SIDE {
        let y0 = y * 2;
        for x in 0..AVATAR_SIDE {
            let x0 = x * 2;
            let mut sum = [0u32; 4];
            for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let i = ((y0 + dy) * CUSTOM_AVATAR_SIDE + (x0 + dx)) * 4;
                for c in 0..4 {
                    sum[c] += u32::from(src[i + c]);
                }
            }
            let o = (y * AVATAR_SIDE + x) * 4;
            for c in 0..4 {
                out[o + c] = (sum[c] / 4) as u8;
            }
        }
    }
    out
}

pub fn preset_pixels_256(key: &str) -> Option<Vec<u8>> {
    let idx = PRESET_AVATARS.iter().position(|(k, _)| *k == key).unwrap_or(0);
    let len = AVATAR_SIDE * AVATAR_SIDE * 4;
    characters_strip()?.get(idx * len..(idx + 1) * len).map(<[u8]>::to_vec)
}

pub fn avatar_pixels_256(data: &Path, id: &str) -> Option<Vec<u8>> {
    let key = resolved_avatar_key(data, id);
    if key == "custom" {
        let raw = std::fs::read(custom_avatar_path(data, id)).ok()?;
        let expected_512 = CUSTOM_AVATAR_SIDE * CUSTOM_AVATAR_SIDE * 4;
        if raw.len() == expected_512 {
            return Some(downsample_512_to_256(&raw));
        }
    }
    preset_pixels_256(&key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_for(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("larp-profiles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn without_a_list_no_profile_exists_until_created() {
        let data = folder_for("none");
        assert!(load(&data).is_empty());
        let first = create_profile(&data, "Anderson", Some("jason")).unwrap().unwrap();
        assert_eq!((first.id.as_str(), first.name.as_str()), (MAIN, "Anderson"));
        assert_eq!(folder(&data, MAIN), data);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn added_profiles_get_the_next_id_name_colour_and_their_own_folder() {
        let data = folder_for("add");
        let first = add(&data).unwrap().unwrap();
        let second = add(&data).unwrap().unwrap();
        let third = add(&data).unwrap().unwrap();
        assert_eq!((first.id.as_str(), first.name.as_str(), first.colour), (MAIN, "Player 1", 0));
        assert_eq!((second.id.as_str(), second.name.as_str(), second.colour), ("p2", "Player 2", 1));
        assert_eq!((third.id.as_str(), third.name.as_str(), third.colour), ("p3", "Player 3", 2));
        assert_eq!(load(&data).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), [MAIN, "p2", "p3"]);
        assert_eq!(folder(&data, "p2"), data.join("profiles").join("p2"));
        for _ in 0..MOST {
            let _ = add(&data).unwrap();
        }
        assert_eq!(load(&data).len(), MOST);
        assert_eq!(add(&data).unwrap(), None);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn names_are_cleaned_and_renaming_is_kept() {
        let data = folder_for("rename");
        add(&data).unwrap();
        add(&data).unwrap();
        assert!(rename(&data, "p2", "  Lu\tcia the very long name here ").unwrap());
        assert_eq!(load(&data)[1].name, "Lucia the very l");
        assert!(!rename(&data, "p2", " \t ").unwrap());
        assert!(!rename(&data, "p9", "Nobody").unwrap());
        assert!(rename(&data, MAIN, "Jason").unwrap());
        assert_eq!(load(&data)[0].name, "Jason");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn deleting_profiles_including_last_empties_list_safely() {
        let data = folder_for("remove");
        std::fs::write(data.join("settings.ini"), b"keep=1").unwrap();
        add(&data).unwrap();
        add(&data).unwrap();
        add(&data).unwrap();
        let saves = folder(&data, "p2").join("saves");
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("slot0"), b"x").unwrap();
        assert!(remove(&data, "p2").unwrap());
        assert!(!folder(&data, "p2").exists());
        assert_eq!(load(&data).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), [MAIN, "p3"]);
        // The next profile takes the id, with none of the old one's saves.
        let next = add(&data).unwrap().unwrap();
        assert_eq!((next.id.as_str(), next.name.as_str()), ("p2", "Player 2"));
        assert!(!folder(&data, "p2").exists());
        assert!(remove(&data, "p3").unwrap());
        assert!(remove(&data, "p2").unwrap());
        assert!(!remove(&data, "p9").unwrap());
        // Deleting the last remaining (`main`) profile removes only its save slot and leaves empty list.
        let main_saves = data.join("saves");
        std::fs::create_dir_all(&main_saves).unwrap();
        std::fs::write(main_saves.join("slot0"), b"m").unwrap();
        assert!(remove(&data, MAIN).unwrap());
        assert!(!main_saves.exists());
        assert!(load(&data).is_empty());
        assert!(data.join("settings.ini").exists());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_list_changed_by_hand_cannot_name_a_folder_outside() {
        let profiles = parse("..\\..\\x\t1\tEvil\np2\t3\tReal\np2\t4\tTwice\nmain\t9\tMe\n");
        assert_eq!(profiles.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), [MAIN, "p2"]);
        assert_eq!((profiles[0].name.as_str(), profiles[0].colour), ("Me", 1));
        assert_eq!(profiles[1].name, "Real");
        assert!(parse("").is_empty());
    }

    #[test]
    fn password_and_protection_govern_deletion_and_unprotection() {
        let data = folder_for("meta-sec");
        let main_p = add(&data).unwrap().unwrap();
        let p2 = add(&data).unwrap().unwrap();
        assert!(!has_password(&data, &p2.id));
        assert!(!is_protected(&data, &p2.id));

        // Setting a password and verifying it.
        set_password(&data, &p2.id, None, "vice6").unwrap();
        assert!(has_password(&data, &p2.id));
        assert!(verify_password(&data, &p2.id, "vice6"));
        assert!(!verify_password(&data, &p2.id, "wrong"));

        // Changing/removing password requires the current password.
        assert_eq!(set_password(&data, &p2.id, Some("wrong"), "newpw"), Err(ProfileError::WrongPassword));
        assert_eq!(set_password(&data, &p2.id, None, ""), Err(ProfileError::WrongPassword));

        // Protecting blocks deletion even with the right password.
        set_protected(&data, &p2.id, true, None).unwrap();
        assert!(is_protected(&data, &p2.id));
        assert_eq!(remove_checked(&data, &p2.id, Some("vice6")), Err(ProfileError::Protected));

        // Removing protection on a passworded profile requires its password.
        assert_eq!(set_protected(&data, &p2.id, false, None), Err(ProfileError::WrongPassword));
        assert_eq!(set_protected(&data, &p2.id, false, Some("wrong")), Err(ProfileError::WrongPassword));
        set_protected(&data, &p2.id, false, Some("vice6")).unwrap();
        assert!(!is_protected(&data, &p2.id));

        // Deleting an unprotected passworded profile still requires the password.
        assert_eq!(remove_checked(&data, &p2.id, None), Err(ProfileError::WrongPassword));
        assert_eq!(remove_checked(&data, &p2.id, Some("wrong")), Err(ProfileError::WrongPassword));
        remove_checked(&data, &p2.id, Some("vice6")).unwrap();
        assert!(!has_password(&data, &p2.id));

        // Deleting the remaining profile also succeeds once unprotected.
        set_protected(&data, &main_p.id, true, None).unwrap();
        assert_eq!(remove_checked(&data, &main_p.id, None), Err(ProfileError::Protected));
        set_protected(&data, &main_p.id, false, None).unwrap();
        remove_checked(&data, &main_p.id, None).unwrap();
        assert!(load(&data).is_empty());

        // Unpassworded protected profile can unprotect without password.
        let p_free = add(&data).unwrap().unwrap();
        set_protected(&data, &p_free.id, true, None).unwrap();
        assert_eq!(remove_checked(&data, &p_free.id, None), Err(ProfileError::Protected));
        set_protected(&data, &p_free.id, false, None).unwrap();
        remove_checked(&data, &p_free.id, None).unwrap();
        assert!(load(&data).is_empty());

        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn bundled_character_avatars_decode_for_every_character() {
        let data = folder_for("avatars");
        add(&data).unwrap();
        for (key, _) in PRESET_AVATARS {
            set_avatar(&data, MAIN, key).unwrap();
            let px = avatar_pixels_256(&data, MAIN).expect("portrait decodes");
            assert_eq!(px.len(), AVATAR_SIDE * AVATAR_SIDE * 4);
        }
        let _ = std::fs::remove_dir_all(&data);
    }
}
