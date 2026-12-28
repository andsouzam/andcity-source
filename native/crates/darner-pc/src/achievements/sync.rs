//! Quiet external achievement progress discovery & engine save-table synchronization.
//!
//! Imports progress created by Meritline / Victory (`%LOCALAPPDATA%\victory\Achievements\progress.txt`),
//! `larp-more-better` / LarpCity (`achievements.json` / `achievements.txt`), VODKA, ViceTrack,
//! SumoNoir, and portable `home\` installs, and safely inspects the running game's in-memory
//! achievement state table so pre-existing saves and external profiles populate seamlessly.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use super::{ENTRY_COUNT, Progress};

/// Title 1.0.2.1 static RVAs populated alongside [`super::COUNTED`]:
/// `G_ACH_COUNT` (`u32`) and `G_ACH_VEC` (`*const [u8; 24]`).
const G_ACH_COUNT: usize = 0x7EFF_F24;
const G_ACH_VEC: usize = 0x7EFF_F28;
const ACH_VEC_STRIDE: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SyncedEntry {
    pub id: u32,
    pub percent: u8,
    pub unlocked_at: u64,
}

pub(super) fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_secs().max(1))
}

fn normalize_timestamp(raw: u64) -> u64 {
    if raw > 1_000_000_000_000 { raw / 1000 } else { raw }
}

/// Parses `progress.txt` (3 cols: `id pct ts`), `achievements.txt` (2 cols: `id pct`), or single-id lines.
pub(super) fn parse_text_entries(text: &str) -> Vec<SyncedEntry> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let parts: Vec<&str> = line.split(|c: char| c.is_ascii_whitespace() || c == ',' || c == ';').filter(|s| !s.is_empty()).collect();
        let Some(Ok(id)) = parts.first().map(|s| s.parse::<u32>()) else { continue };
        if id == 0 || id as usize > ENTRY_COUNT {
            continue;
        }
        match parts.len() {
            1 => out.push(SyncedEntry { id, percent: 100, unlocked_at: 0 }),
            2 => {
                if let Ok(pct) = parts[1].parse::<u32>() {
                    let p = pct.min(100) as u8;
                    if p > 0 {
                        out.push(SyncedEntry { id, percent: p, unlocked_at: 0 });
                    }
                }
            }
            _ => {
                let Ok(pct) = parts[1].parse::<u32>() else { continue };
                let Ok(ts) = parts[2].parse::<u64>() else { continue };
                let p = pct.min(100) as u8;
                if p > 0 || ts > 0 {
                    out.push(SyncedEntry { id, percent: p, unlocked_at: normalize_timestamp(ts) });
                }
            }
        }
    }
    out
}

#[derive(Clone, Debug)]
enum JsonVal {
    Bool(bool),
    Num(u64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
    Null,
}

struct JsonCur<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> JsonCur<'a> {
    fn skip_ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.b.get(self.i).copied()
    }

    fn string(&mut self) -> Option<String> {
        self.skip_ws();
        if self.b.get(self.i).copied() != Some(b'"') {
            return None;
        }
        self.i += 1;
        let mut s = String::new();
        while self.i < self.b.len() {
            let c = self.b[self.i];
            self.i += 1;
            match c {
                b'"' => return Some(s),
                b'\\' => {
                    let esc = *self.b.get(self.i)?;
                    self.i += 1;
                    match esc {
                        b'"' | b'\\' | b'/' => s.push(esc as char),
                        b'n' => s.push('\n'),
                        b'r' => s.push('\r'),
                        b't' => s.push('\t'),
                        b'u' => {
                            let hex = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
                            self.i += 4;
                            if let Ok(cp) = u32::from_str_radix(hex, 16)
                                && let Some(ch) = char::from_u32(cp)
                            {
                                s.push(ch);
                            }
                        }
                        _ => s.push(esc as char),
                    }
                }
                _ => {
                    let start = self.i - 1;
                    while self.i < self.b.len() && self.b[self.i] != b'"' && self.b[self.i] != b'\\' {
                        self.i += 1;
                    }
                    s.push(c as char);
                    if self.i > start + 1 {
                        s.pop();
                        s.push_str(&String::from_utf8_lossy(&self.b[start..self.i]));
                    }
                }
            }
        }
        None
    }

    fn number(&mut self) -> Option<u64> {
        self.skip_ws();
        let start = self.i;
        if self.b.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        while self.i < self.b.len() && matches!(self.b[self.i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
            self.i += 1;
        }
        let raw = std::str::from_utf8(self.b.get(start..self.i)?).ok()?;
        if let Ok(u) = raw.parse::<u64>() {
            Some(u)
        } else if let Ok(f) = raw.parse::<f64>() {
            Some(f.clamp(0.0, u64::MAX as f64) as u64)
        } else {
            None
        }
    }

    fn value(&mut self, depth: usize) -> Option<JsonVal> {
        if depth > 16 {
            return None;
        }
        match self.peek()? {
            b'"' => Some(JsonVal::Str(self.string()?)),
            b'{' => {
                self.i += 1;
                let mut map = Vec::new();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    return Some(JsonVal::Obj(map));
                }
                loop {
                    let k = self.string()?;
                    if self.peek() != Some(b':') {
                        return None;
                    }
                    self.i += 1;
                    let v = self.value(depth + 1)?;
                    map.push((k, v));
                    match self.peek()? {
                        b',' => self.i += 1,
                        b'}' => {
                            self.i += 1;
                            break;
                        }
                        _ => return None,
                    }
                }
                Some(JsonVal::Obj(map))
            }
            b'[' => {
                self.i += 1;
                let mut arr = Vec::new();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    return Some(JsonVal::Arr(arr));
                }
                loop {
                    arr.push(self.value(depth + 1)?);
                    match self.peek()? {
                        b',' => self.i += 1,
                        b']' => {
                            self.i += 1;
                            break;
                        }
                        _ => return None,
                    }
                }
                Some(JsonVal::Arr(arr))
            }
            b't' if self.b.get(self.i..self.i + 4) == Some(b"true") => {
                self.i += 4;
                Some(JsonVal::Bool(true))
            }
            b'f' if self.b.get(self.i..self.i + 5) == Some(b"false") => {
                self.i += 5;
                Some(JsonVal::Bool(false))
            }
            b'n' if self.b.get(self.i..self.i + 4) == Some(b"null") => {
                self.i += 4;
                Some(JsonVal::Null)
            }
            b'-' | b'0'..=b'9' => Some(JsonVal::Num(self.number()?)),
            _ => None,
        }
    }
}

fn obj_get<'a>(map: &'a [(String, JsonVal)], key: &str) -> Option<&'a JsonVal> {
    map.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn val_u64(v: &JsonVal) -> Option<u64> {
    match v {
        JsonVal::Num(n) => Some(*n),
        JsonVal::Str(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn extract_obj_progress(map: &[(String, JsonVal)]) -> Option<(u8, u64)> {
    let unlocked = obj_get(map, "unlocked")
        .or_else(|| obj_get(map, "completed"))
        .and_then(|v| match v {
            JsonVal::Bool(b) => Some(*b),
            JsonVal::Num(n) => Some(*n > 0),
            _ => None,
        });
    let pct = obj_get(map, "percent")
        .or_else(|| obj_get(map, "percentComplete"))
        .or_else(|| obj_get(map, "percent_complete"))
        .or_else(|| obj_get(map, "progress"))
        .and_then(val_u64)
        .map(|n| n.min(100) as u8)
        .or_else(|| {
            let val = obj_get(map, "value").or_else(|| obj_get(map, "current")).and_then(val_u64)?;
            let max = obj_get(map, "max_value").or_else(|| obj_get(map, "maxValue")).or_else(|| obj_get(map, "max")).and_then(val_u64)?;
            if max == 0 {
                None
            } else if val >= max {
                Some(100)
            } else {
                Some(((val * 100) / max).min(99) as u8)
            }
        });
    let ts = obj_get(map, "unlocked_at")
        .or_else(|| obj_get(map, "unlockedAt"))
        .or_else(|| obj_get(map, "unlocked_unix"))
        .or_else(|| obj_get(map, "timestamp"))
        .and_then(val_u64)
        .map(normalize_timestamp)
        .unwrap_or(0);
    let final_pct = match (unlocked, pct) {
        (Some(true), p) => p.unwrap_or(100).max(100),
        (Some(false), p) => p.unwrap_or(0).min(99),
        (None, Some(p)) => p,
        (None, None) => return None,
    };
    (final_pct > 0 || ts > 0).then_some((final_pct, ts))
}

fn walk_json(v: &JsonVal, out: &mut Vec<SyncedEntry>) {
    match v {
        JsonVal::Arr(arr) => {
            for item in arr {
                match item {
                    JsonVal::Num(id) => {
                        if (1..=ENTRY_COUNT as u64).contains(id) {
                            out.push(SyncedEntry { id: *id as u32, percent: 100, unlocked_at: 0 });
                        }
                    }
                    JsonVal::Str(s) => {
                        if let Ok(id) = s.trim().parse::<u32>()
                            && (1..=ENTRY_COUNT as u32).contains(&id)
                        {
                            out.push(SyncedEntry { id, percent: 100, unlocked_at: 0 });
                        }
                    }
                    JsonVal::Obj(map) => {
                        if let Some(id) = obj_get(map, "id").and_then(val_u64)
                            && (1..=ENTRY_COUNT as u64).contains(&id)
                            && let Some((pct, ts)) = extract_obj_progress(map)
                        {
                            out.push(SyncedEntry { id: id as u32, percent: pct, unlocked_at: ts });
                        }
                    }
                    _ => {}
                }
            }
        }
        JsonVal::Obj(map) => {
            for key in ["entries", "achievements", "progress", "unlocked", "items"] {
                if let Some(sub) = obj_get(map, key) {
                    walk_json(sub, out);
                }
            }
            for (k, val) in map {
                let Ok(id) = k.trim().parse::<u32>() else { continue };
                if id == 0 || id as usize > ENTRY_COUNT {
                    continue;
                }
                match val {
                    JsonVal::Bool(true) => out.push(SyncedEntry { id, percent: 100, unlocked_at: 0 }),
                    JsonVal::Num(n) if *n > 0 => {
                        out.push(SyncedEntry { id, percent: (*n).min(100) as u8, unlocked_at: 0 });
                    }
                    JsonVal::Obj(sub) => {
                        if let Some((pct, ts)) = extract_obj_progress(sub) {
                            out.push(SyncedEntry { id, percent: pct, unlocked_at: ts });
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// Parses `achievements.json` formats used by LarpMoreBetter, VODKA, ViceTrack, and SumoNoir.
pub(super) fn parse_json_entries(text: &str) -> Vec<SyncedEntry> {
    let trimmed = text.trim_start_matches('\u{feff}');
    let mut cur = JsonCur { b: trimmed.as_bytes(), i: 0 };
    let Some(root) = cur.value(0) else { return Vec::new() };
    let mut out = Vec::new();
    walk_json(&root, &mut out);
    out
}

pub(super) fn parse_file_entries(path: &Path, text: &str) -> Vec<SyncedEntry> {
    let is_json = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let first = text.trim_start_matches('\u{feff}').trim_start().as_bytes().first().copied();
    if is_json || matches!(first, Some(b'{' | b'[')) {
        let j = parse_json_entries(text);
        if !j.is_empty() || is_json {
            return j;
        }
    }
    parse_text_entries(text)
}

fn push_if_file(out: &mut Vec<PathBuf>, seen: &mut BTreeSet<PathBuf>, path: PathBuf) {
    if path.is_file() && seen.insert(path.clone()) {
        out.push(path);
    }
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

fn scan_ach_dir(out: &mut Vec<PathBuf>, seen: &mut BTreeSet<PathBuf>, dir: &Path, depth: usize) {
    if !dir.is_dir() {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if depth > 0 {
                scan_ach_dir(out, seen, &p, depth - 1);
            }
        } else if ft.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if matches!(
                name.as_str(),
                "progress.txt" | "achievements.txt" | "achievements.json" | "unlocked_achievements.txt" | "unlocked.txt" | "unlocked.json"
            ) || (name.contains("achiev") && (name.ends_with(".txt") || name.ends_with(".json")))
            {
                push_if_file(out, seen, p);
            }
        }
    }
}

/// Discovers external achievement progress files across Meritline, Victory, LMB, VODKA, and sibling installs.
pub(super) fn discover_external_files(primary: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    seen.insert(primary.to_path_buf());

    for var in ["VICTORY_ACH_DIR", "DARNER_ACHIEVEMENTS_DIR"] {
        if let Some(dir) = std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from) {
            scan_ach_dir(&mut out, &mut seen, &dir, 1);
        }
    }

    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(PathBuf::from) {
        // 1. Victory / Meritline shared default store + known runners
        for sub in [
            "victory",
            "darner",
            "darner-native",
            "AndCity",
            "GTAVI",
            "clancy",
            "clancy-larp",
            "tequila",
            "tequila-launcher",
            "app.tequila.launcher",
            "larp",
            "larp-more-better",
            "LarpMoreBetter",
            "larp-epoch3-frontier",
            "vodka",
            "Achievements Enhanced",
            "ViceTrack",
            "SumoNoir-Achievements",
            "SumoNoir Achievements",
            "SumoNoir",
            "Meritline",
            "local-achievements",
        ] {
            let base = local.join(sub);
            scan_ach_dir(&mut out, &mut seen, &base.join("Achievements"), 1);
            push_if_file(&mut out, &mut seen, base.join("data").join("7952987A").join("achievements.json"));
            push_if_file(&mut out, &mut seen, base.join("data").join("7952987A").join("achievements.txt"));
            scan_ach_dir(&mut out, &mut seen, &base.join("data").join("7952987A").join("Achievements"), 1);
            scan_ach_dir(&mut out, &mut seen, &base, 0);
            for toml_name in ["lmb.toml", "clancy.toml"] {
                if let Ok(text) = fs::read_to_string(base.join(toml_name))
                    && let Some(data_dir) = parse_lmb_toml_data_dir(&text)
                {
                    let d = PathBuf::from(data_dir);
                    scan_ach_dir(&mut out, &mut seen, &d.join("Achievements"), 1);
                    scan_ach_dir(&mut out, &mut seen, &d.join("7952987A"), 1);
                    scan_ach_dir(&mut out, &mut seen, &d, 0);
                }
            }
        }
        scan_ach_dir(&mut out, &mut seen, &local.join("larp").join("mods"), 1);
        scan_ach_dir(&mut out, &mut seen, &local.join("clancy").join("mods"), 1);
    }

    if let Some(roaming) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(PathBuf::from) {
        let vodka = roaming.join("app.skuza.vodka");
        push_if_file(&mut out, &mut seen, vodka.join("data").join("7952987A").join("achievements.json"));
        push_if_file(&mut out, &mut seen, vodka.join("data").join("7952987A").join("achievements.txt"));
        push_if_file(&mut out, &mut seen, vodka.join("data").join("7952987A").join("progress.txt"));
        scan_ach_dir(&mut out, &mut seen, &vodka.join("Achievements"), 1);
        for teq in ["app.tequila.launcher", "tequila-launcher", "tequila"] {
            let dir = roaming.join(teq);
            push_if_file(&mut out, &mut seen, dir.join("data").join("7952987A").join("achievements.json"));
            scan_ach_dir(&mut out, &mut seen, &dir.join("data").join("7952987A").join("Achievements"), 1);
        }
    }

    if let Some(home) = std::env::var_os("DARNER_HOME").filter(|v| !v.is_empty()).map(PathBuf::from) {
        scan_ach_dir(&mut out, &mut seen, &home.join("Achievements"), 1);
        push_if_file(&mut out, &mut seen, home.join("data").join("7952987A").join("achievements.json"));
        push_if_file(&mut out, &mut seen, home.join("data").join("7952987A").join("achievements.txt"));
        if let Some(parent) = home.parent() {
            scan_ach_dir(&mut out, &mut seen, &parent.join("Achievements"), 0);
        }
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for root in [Some(dir), dir.parent(), dir.parent().and_then(Path::parent)].into_iter().flatten() {
            scan_ach_dir(&mut out, &mut seen, &root.join("Achievements"), 0);
            scan_ach_dir(&mut out, &mut seen, &root.join("home").join("Achievements"), 0);
            push_if_file(&mut out, &mut seen, root.join("data").join("7952987A").join("achievements.json"));
            push_if_file(&mut out, &mut seen, root.join("data").join("7952987A").join("achievements.txt"));
        }
        // Check sibling installations (e.g. VODKA or larp-more-better next to AndCity)
        if let Some(games_dir) = dir.parent().and_then(Path::parent)
            && let Ok(siblings) = fs::read_dir(games_dir)
        {
            for sib in siblings.flatten() {
                let p = sib.path();
                if p.is_dir() {
                    push_if_file(&mut out, &mut seen, p.join("data").join("7952987A").join("achievements.json"));
                    push_if_file(&mut out, &mut seen, p.join("data").join("7952987A").join("achievements.txt"));
                    scan_ach_dir(&mut out, &mut seen, &p.join("data").join("7952987A").join("Achievements"), 1);
                    scan_ach_dir(&mut out, &mut seen, &p.join("home").join("Achievements"), 0);
                    if let Ok(text) = fs::read_to_string(p.join("lmb.toml"))
                        && let Some(data_dir) = parse_lmb_toml_data_dir(&text)
                    {
                        let d = PathBuf::from(data_dir);
                        scan_ach_dir(&mut out, &mut seen, &d.join("Achievements"), 1);
                        scan_ach_dir(&mut out, &mut seen, &d.join("7952987A"), 1);
                        scan_ach_dir(&mut out, &mut seen, &d, 0);
                    }
                }
            }
        }
    }

    out
}

fn rpm<const N: usize>(addr: usize) -> Option<[u8; N]> {
    if addr < 0x10000 || addr.checked_add(N).is_none() {
        return None;
    }
    let mut buf = [0u8; N];
    let mut got = 0usize;
    // SAFETY: reading our own address space via ReadProcessMemory; invalid pointers return 0 cleanly.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), addr as *const c_void, buf.as_mut_ptr().cast(), N, &mut got) };
    (ok != 0 && got == N).then_some(buf)
}

/// Safely reads the running game's `g_ach_vec` (`base + 0x7EFF_F24` / `0x7EFF_F28`) on build 1.0.2.1.
pub(super) fn read_engine_table(base: usize) -> Vec<SyncedEntry> {
    if base == 0 {
        return Vec::new();
    }
    let Some(cnt_b) = rpm::<4>(base + G_ACH_COUNT) else { return Vec::new() };
    let count = u32::from_le_bytes(cnt_b) as usize;
    if count == 0 || count > 64 {
        return Vec::new();
    }
    let Some(vec_b) = rpm::<8>(base + G_ACH_VEC) else { return Vec::new() };
    let vec_ptr = u64::from_le_bytes(vec_b) as usize;
    if vec_ptr < 0x10000 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0..count {
        let Some(entry) = rpm::<ACH_VEC_STRIDE>(vec_ptr + i * ACH_VEC_STRIDE) else { break };
        let id = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]);
        if id == 0 || id as usize > ENTRY_COUNT {
            continue;
        }
        let raw_pct = u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]);
        let unlocked = entry[0x16] != 0 || raw_pct >= 100;
        let percent = if unlocked { 100 } else { raw_pct.min(99) as u8 };
        if percent > 0 {
            out.push(SyncedEntry { id, percent, unlocked_at: 0 });
        }
    }
    out
}

/// Merges discovered entries quietly into `dst` without triggering toast bombardment.
pub(super) fn merge_entries(dst: &mut Progress, entries: &[SyncedEntry], fallback_now: u64) -> usize {
    let mut changed = 0usize;
    for &e in entries {
        let Some(slot) = e.id.checked_sub(1).and_then(|idx| dst.0.get_mut(idx as usize)) else { continue };
        let before = *slot;
        let next_pct = before.percent.max(e.percent.min(100));
        let next_got = if next_pct == 100 {
            if before.got != 0 && e.unlocked_at != 0 {
                before.got.min(e.unlocked_at)
            } else if before.got != 0 {
                before.got
            } else if e.unlocked_at != 0 {
                e.unlocked_at
            } else {
                fallback_now.max(1)
            }
        } else {
            before.got
        };
        slot.percent = next_pct;
        slot.got = next_got;
        if *slot != before {
            changed += 1;
        }
    }
    changed
}

/// Scans external achievement stores (and optionally the live engine table) into `dst`.
pub(super) fn merge_from_sources(dst: &mut Progress, primary: &Path, base: usize, now: u64) -> usize {
    let mut changed = 0usize;
    for path in discover_external_files(primary) {
        if let Ok(bytes) = fs::read(&path) {
            let text = String::from_utf8_lossy(&bytes);
            let entries = parse_file_entries(&path, &text);
            changed += merge_entries(dst, &entries, now);
        }
    }
    if base != 0 {
        let engine_entries = read_engine_table(base);
        changed += merge_entries(dst, &engine_entries, now);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_and_json_external_achievement_formats() {
        let txt = "\u{feff}# id pct\n1\t100\n2 45\n3 100 1798158751000\n";
        let t = parse_text_entries(txt);
        assert_eq!(
            t,
            vec![
                SyncedEntry { id: 1, percent: 100, unlocked_at: 0 },
                SyncedEntry { id: 2, percent: 45, unlocked_at: 0 },
                SyncedEntry { id: 3, percent: 100, unlocked_at: 1798158751 },
            ]
        );

        let lmb_json = r#"{"entries":[{"id":5,"percent":100,"unlocked":true,"unlocked_at":1798200000},{"id":"14","value":125,"max_value":250}]}"#;
        let j = parse_file_entries(Path::new("achievements.json"), lmb_json);
        assert_eq!(
            j,
            vec![
                SyncedEntry { id: 5, percent: 100, unlocked_at: 1798200000 },
                SyncedEntry { id: 14, percent: 50, unlocked_at: 0 },
            ]
        );

        let map_json = r#"{"7":100,"9":{"percentComplete":60}}"#;
        let m = parse_json_entries(map_json);
        assert_eq!(
            m,
            vec![
                SyncedEntry { id: 7, percent: 100, unlocked_at: 0 },
                SyncedEntry { id: 9, percent: 60, unlocked_at: 0 },
            ]
        );
    }

    #[test]
    fn quiet_merge_keeps_earliest_unlock_and_highest_percent() {
        let mut p = Progress::default();
        p.apply(1, 100, 5000);
        let entries = [
            SyncedEntry { id: 1, percent: 40, unlocked_at: 3000 },
            SyncedEntry { id: 4, percent: 100, unlocked_at: 0 },
            SyncedEntry { id: 8, percent: 55, unlocked_at: 0 },
        ];
        let changed = merge_entries(&mut p, &entries, 9999);
        assert_eq!(changed, 3);
        assert_eq!((p.0[0].percent, p.0[0].got), (100, 3000));
        assert_eq!((p.0[3].percent, p.0[3].got), (100, 9999));
        assert_eq!((p.0[7].percent, p.0[7].got), (55, 0));
    }
}
