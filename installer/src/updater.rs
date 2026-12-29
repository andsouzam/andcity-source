use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::{
    CHECKSUM_ASSET_NAME, LAUNCHER_EXE_NAME, RELEASE_API_URL, UPDATE_ASSET_NAME, VERSION_FILE,
    is_homestead_file,
    update_ui::{self, NoticeTone, ProgressDialog},
    win,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const USER_AGENT: &str = "GTAVI-Launcher/1.0";

pub fn compiled_release_tag() -> &'static str {
    option_env!("GTAVI_RELEASE_TAG").unwrap_or("v2026.12.28.02")
}

/// Reads `<install_dir>\version.txt` if present and non-empty, falling back to [`compiled_release_tag`].
pub fn installed_version(install_dir: &Path) -> String {
    let path = install_dir.join(VERSION_FILE);
    if let Ok(raw) = fs::read_to_string(path) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    compiled_release_tag().to_owned()
}

pub fn write_version_file(install_dir: &Path, tag: &str) -> io::Result<()> {
    fs::create_dir_all(install_dir)?;
    fs::write(install_dir.join(VERSION_FILE), format!("{}\n", tag.trim()))
}

/// Deletes temporary leftover `.old` / `.new` executables from a prior self-update.
pub fn cleanup_old_executables(install_dir: &Path) {
    for suffix in ["old", "new"] {
        let p = install_dir.join(format!("{LAUNCHER_EXE_NAME}.{suffix}"));
        if p.is_file() {
            let _ = fs::remove_file(p);
        }
        let legacy = install_dir.join(format!("AndCity Nativo.exe.{suffix}"));
        if legacy.is_file() {
            let _ = fs::remove_file(legacy);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub asset_url: String,
    pub asset_size: Option<u64>,
    pub checksum_url: Option<String>,
    pub notes: String,
}

fn parse_version_parts(tag: &str) -> Option<Vec<u64>> {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    if clean.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for seg in clean.split(['.', '-', '_']) {
        if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        parts.push(seg.parse::<u64>().ok()?);
    }
    (!parts.is_empty()).then_some(parts)
}

/// Returns `true` if `remote_tag` represents a strictly newer version than `local_tag`.
pub fn is_newer(local_tag: &str, remote_tag: &str) -> bool {
    let Some(a) = parse_version_parts(local_tag) else {
        return false;
    };
    let Some(b) = parse_version_parts(remote_tag) else {
        return false;
    };
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let av = a.get(i).copied().unwrap_or(0);
        let bv = b.get(i).copied().unwrap_or(0);
        if bv != av {
            return bv > av;
        }
    }
    false
}

/// Reads a JSON string starting at the opening quote `bytes[start] == b'"'`, returning `(unescaped, next_index)`.
fn read_json_string(src: &str, start: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            return Some((out, i + 1));
        }
        if b == b'\\' {
            i += 1;
            let esc = *bytes.get(i)?;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'n' => out.push('\n'),
                b'r' => {}
                b't' => out.push('\t'),
                b'u' => {
                    let hex = src.get(i + 1..i + 5)?;
                    if let Ok(code) = u32::from_str_radix(hex, 16)
                        && let Some(ch) = char::from_u32(code)
                    {
                        out.push(ch);
                    }
                    i += 4;
                }
                other => out.push(other as char),
            }
            i += 1;
        } else {
            let ch = src[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    None
}

fn find_json_string_field(obj: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut pos = 0;
    while let Some(found) = obj[pos..].find(&needle) {
        let mut i = pos + found + needle.len();
        let bytes = obj.as_bytes();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) == Some(&b':') {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if bytes.get(i) == Some(&b'"') {
                return read_json_string(obj, i).map(|(s, _)| s);
            }
        }
        pos += found + needle.len();
    }
    None
}

fn find_json_u64_field(obj: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let mut pos = 0;
    while let Some(found) = obj[pos..].find(&needle) {
        let mut i = pos + found + needle.len();
        let bytes = obj.as_bytes();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) == Some(&b':') {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i > start {
                return obj[start..i].parse::<u64>().ok();
            }
        }
        pos += found + needle.len();
    }
    None
}

fn extract_assets_slice(json: &str) -> Option<&str> {
    let key_at = json.find("\"assets\"")?;
    let rest = &json[key_at + "\"assets\"".len()..];
    let bracket_rel = rest.find('[')?;
    let arr_start = key_at + "\"assets\"".len() + bracket_rel;
    let bytes = json.as_bytes();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut i = arr_start;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
        } else {
            match b {
                b'"' => in_str = true,
                b'[' => depth += 1,
                b']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(&json[arr_start + 1..i]);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn split_top_level_objects(arr_body: &str) -> Vec<&str> {
    let mut objs = Vec::new();
    let bytes = arr_body.as_bytes();
    let mut depth = 0usize;
    let mut obj_start = None;
    let mut in_str = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
        } else {
            match b {
                b'"' => in_str = true,
                b'{' => {
                    if depth == 0 {
                        obj_start = Some(i);
                    }
                    depth += 1;
                }
                b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0
                        && let Some(s) = obj_start.take()
                    {
                        objs.push(&arr_body[s..=i]);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    objs
}

pub fn parse_release_json(json: &str) -> Option<ReleaseInfo> {
    let tag_name = find_json_string_field(json, "tag_name")?;
    let assets_slice = extract_assets_slice(json)?;
    let mut asset_url = None;
    let mut asset_size = None;
    let mut checksum_url = None;

    for obj in split_top_level_objects(assets_slice) {
        let Some(name) = find_json_string_field(obj, "name") else {
            continue;
        };
        if name.eq_ignore_ascii_case(UPDATE_ASSET_NAME) {
            asset_url = find_json_string_field(obj, "browser_download_url");
            asset_size = find_json_u64_field(obj, "size");
        } else if name.eq_ignore_ascii_case(CHECKSUM_ASSET_NAME) {
            checksum_url = find_json_string_field(obj, "browser_download_url");
        }
    }

    let asset_url = asset_url?;
    let raw_notes = find_json_string_field(json, "body").unwrap_or_default();
    let notes = raw_notes
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join("\n");

    Some(ReleaseInfo {
        tag_name,
        asset_url,
        asset_size,
        checksum_url,
        notes,
    })
}

pub fn parse_sha256sums(text: &str, filename: &str) -> Option<String> {
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?.trim_start_matches("sha256:").to_ascii_lowercase();
        let name = parts.next().unwrap_or_default().trim_start_matches('*');
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && (name.eq_ignore_ascii_case(filename) || name.is_empty())
        {
            return Some(hash);
        }
    }
    None
}

// --- Pure-Rust FIPS 180-4 SHA-256 (zero external crate dependencies) -------------------------------

pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut s = Sha256::new();
    s.update(data);
    s.finish()
}

pub fn sha256_file_hex(path: &Path) -> io::Result<String> {
    sha256_file_hex_with_progress(path, |_, _| {})
}

/// Computes lowercase hex SHA-256 of `path`, invoking `on_progress(bytes_read, total_bytes)`.
pub fn sha256_file_hex_with_progress(
    path: &Path,
    mut on_progress: impl FnMut(u64, u64),
) -> io::Result<String> {
    let total = fs::metadata(path)?.len();
    let mut file = BufReader::with_capacity(256 * 1024, File::open(path)?);
    let mut s = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut done = 0u64;
    let mut last_report = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        s.update(&buf[..n]);
        done = done.saturating_add(n as u64);
        if done - last_report >= 1024 * 1024 || done >= total {
            on_progress(done, total);
            last_report = done;
        }
    }
    let digest = s.finish();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

struct Sha256 {
    state: [u32; 8],
    len_bits: u64,
    buf: [u8; 64],
    filled: usize,
}

impl Sha256 {
    const H0: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: Self::H0,
            len_bits: 0,
            buf: [0; 64],
            filled: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(Self::K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len_bits = self.len_bits.wrapping_add((data.len() as u64) * 8);
        if self.filled > 0 {
            let take = (64 - self.filled).min(data.len());
            self.buf[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled == 64 {
                let block = self.buf;
                self.compress(&block);
                self.filled = 0;
            }
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().unwrap();
            self.compress(block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.filled = data.len();
        }
    }

    fn finish(mut self) -> [u8; 32] {
        let bit_len = self.len_bits;
        self.buf[self.filled] = 0x80;
        self.filled += 1;
        if self.filled > 56 {
            self.buf[self.filled..].fill(0);
            let block = self.buf;
            self.compress(&block);
            self.filled = 0;
        }
        self.buf[self.filled..56].fill(0);
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

// --- Network & Safe Self-Updating Extraction --------------------------------------------------------

fn run_curl_text(url: &str, timeout_secs: u32) -> Result<String, String> {
    let mut cmd = Command::new("curl.exe");
    cmd.args([
        "-s",
        "-f",
        "-L",
        "--max-time",
        &timeout_secs.to_string(),
        "-H",
        "Accept: application/vnd.github+json",
        "-A",
        USER_AGENT,
        url,
    ])
    .creation_flags(CREATE_NO_WINDOW)
    .stdin(Stdio::null())
    .stderr(Stdio::null());
    let out = cmd.output().map_err(|e| format!("falha ao executar curl.exe: {e}"))?;
    if !out.status.success() {
        return Err(format!("falha HTTP ao consultar GitHub ({})", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadError {
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateStage {
    Download,
    Verify,
    Extract,
}

/// Maps per-stage progress onto `0..=1000` permille (`0.0%..100.0%`).
pub fn progress_permille(stage: UpdateStage, done: u64, total: u64) -> u32 {
    match stage {
        UpdateStage::Download => {
            if total > 0 {
                ((done.min(total).saturating_mul(650)) / total) as u32
            } else {
                // Unknown Content-Length: gently advance up to 62% based on megabytes transferred.
                (((done / (512 * 1024)).saturating_mul(15)).min(620)) as u32
            }
        }
        UpdateStage::Verify => {
            let inner = if total > 0 {
                (done.min(total).saturating_mul(100)) / total
            } else {
                100
            };
            (650 + inner).min(750) as u32
        }
        UpdateStage::Extract => {
            let inner = if total > 0 {
                (done.min(total).saturating_mul(240)) / total
            } else {
                240
            };
            (750 + inner).min(990) as u32
        }
    }
}

fn format_mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn download_curl_file_with_progress(
    url: &str,
    dest: &Path,
    expected_len: Option<u64>,
    cancelled: &AtomicBool,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<(), DownloadError> {
    let dest_str = dest.to_string_lossy().into_owned();
    let mut cmd = Command::new("curl.exe");
    cmd.args([
        "-f",
        "-s",
        "-S",
        "-L",
        "--retry",
        "2",
        "--connect-timeout",
        "10",
        "--max-time",
        "600",
        "-A",
        USER_AGENT,
        "-o",
        &dest_str,
        url,
    ])
    .creation_flags(CREATE_NO_WINDOW)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|e| DownloadError::Failed(format!("falha ao iniciar download: {e}")))?;

    let expected = expected_len.unwrap_or(0);
    on_progress(0, expected);

    loop {
        if cancelled.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(dest);
            return Err(DownloadError::Cancelled);
        }

        let cur = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        on_progress(cur, expected);

        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() || !dest.is_file() {
                    let _ = fs::remove_file(dest);
                    return Err(DownloadError::Failed(
                        "falha ao baixar pacote de atualizacao do GitHub".to_owned(),
                    ));
                }
                let final_size = fs::metadata(dest).map(|m| m.len()).unwrap_or(cur);
                on_progress(final_size, expected.max(final_size));
                return Ok(());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(80)),
            Err(e) => {
                let _ = child.kill();
                let _ = fs::remove_file(dest);
                return Err(DownloadError::Failed(format!("erro ao acompanhar download: {e}")));
            }
        }
    }
}

/// Applies a downloaded update archive onto `install_dir`, safely swapping a running
/// `GTAVI.exe` through `.old` / `.new` and preserving user config & save files.
pub fn apply_update_zip(zip_path: &Path, install_dir: &Path, new_version: &str) -> Result<usize, String> {
    apply_update_zip_with_progress(zip_path, install_dir, new_version, |_, _, _, _, _| {})
}

fn should_skip_update_entry(rel_lower: &str) -> bool {
    crate::is_user_state_entry(rel_lower) || crate::is_removal_manifest_entry(rel_lower)
}

/// Applies a downloaded update archive onto `install_dir`, invoking
/// `on_progress(done_files, total_files, done_bytes, total_bytes, current_rel_path)`.
pub fn apply_update_zip_with_progress(
    zip_path: &Path,
    install_dir: &Path,
    new_version: &str,
    mut on_progress: impl FnMut(usize, usize, u64, u64, &str),
) -> Result<usize, String> {
    let file = File::open(zip_path).map_err(|e| format!("abrir zip de atualizacao: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("pacote ZIP invalido: {e}"))?;

    let mut total_files = 0usize;
    let mut total_bytes = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| format!("ler item zip: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let rel_lower = rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
        if !should_skip_update_entry(&rel_lower) {
            total_files += 1;
            total_bytes = total_bytes.saturating_add(entry.size());
        }
    }

    let mut written = 0usize;
    let mut done_bytes = 0u64;
    let mut buf = vec![0u8; 256 * 1024];
    let mut removal_manifest: Option<String> = None;
    on_progress(0, total_files, 0, total_bytes, "Preparando extracao...");

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("ler item zip: {e}"))?;
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let rel_slash = rel.to_string_lossy().replace('\\', "/");
        let rel_lower = rel_slash.to_ascii_lowercase();

        if crate::is_removal_manifest_entry(&rel_lower) && !entry.is_dir() {
            let mut text = String::new();
            if entry.read_to_string(&mut text).is_ok() {
                removal_manifest = Some(text);
            }
            continue;
        }
        if entry.is_dir() {
            let _ = fs::create_dir_all(install_dir.join(&rel));
            continue;
        }
        if should_skip_update_entry(&rel_lower) {
            continue;
        }

        let target = install_dir.join(&rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("criar pasta {}: {e}", parent.display()))?;
        }

        let is_self_launcher = rel_lower == LAUNCHER_EXE_NAME.to_ascii_lowercase();
        let write_path = if is_self_launcher && target.is_file() {
            install_dir.join(format!("{LAUNCHER_EXE_NAME}.new"))
        } else {
            target.clone()
        };

        {
            let out_f = File::create(&write_path)
                .map_err(|e| format!("gravar arquivo {}: {e}", write_path.display()))?;
            let mut out = BufWriter::with_capacity(256 * 1024, out_f);
            loop {
                let n = entry.read(&mut buf).map_err(|e| format!("descomprimir {rel_slash}: {e}"))?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])
                    .map_err(|e| format!("escrever {rel_slash}: {e}"))?;
                done_bytes = done_bytes.saturating_add(n as u64);
                if entry.size() > 1024 * 1024 {
                    on_progress(written, total_files, done_bytes, total_bytes, &rel_slash);
                }
            }
            out.flush().map_err(|e| format!("finalizar {rel_slash}: {e}"))?;
        }

        if write_path != target {
            let old_path = install_dir.join(format!("{LAUNCHER_EXE_NAME}.old"));
            let _ = fs::remove_file(&old_path);
            fs::rename(&target, &old_path)
                .map_err(|e| format!("preparar substituicao de {LAUNCHER_EXE_NAME}: {e}"))?;
            if let Err(e) = fs::rename(&write_path, &target) {
                let _ = fs::rename(&old_path, &target);
                return Err(format!("concluir substituicao de {LAUNCHER_EXE_NAME}: {e}"));
            }
        }
        written += 1;
        on_progress(written, total_files, done_bytes, total_bytes, &rel_slash);
    }

    if let Some(manifest) = &removal_manifest {
        crate::apply_removal_manifest(install_dir, manifest);
    }

    // Keep version.txt accurate even if an entry tried to skip it.
    write_version_file(install_dir, new_version)
        .map_err(|e| format!("gravar {VERSION_FILE}: {e}"))?;
    let _ = is_homestead_file;
    Ok(written)
}

/// Checks GitHub Releases for a newer version of GTAVI. When found and accepted by the user,
/// downloads, verifies SHA-256 (if provided), applies the update cleanly, and returns `Some(new_tag)`.
pub fn maybe_update_interactive(install_dir: &Path, _title: &str, explicit: bool) -> Option<String> {
    if !explicit && std::env::var("GTAVI_NO_UPDATE").is_ok_and(|v| v.trim() == "1") {
        return None;
    }

    let current = installed_version(install_dir);
    let json = match run_curl_text(RELEASE_API_URL, if explicit { 8 } else { 4 }) {
        Ok(s) => s,
        Err(e) => {
            if explicit {
                update_ui::show_notice_modal(
                    "AndCity • Verificação de atualização",
                    "Não foi possível verificar atualizações",
                    &format!("Erro ao consultar o GitHub:\n{e}"),
                    "Fechar",
                    NoticeTone::Warn,
                );
            }
            return None;
        }
    };

    let Some(rel) = parse_release_json(&json) else {
        if explicit {
            update_ui::show_notice_modal(
                "AndCity • Verificação de atualização",
                "Nenhuma versão encontrada",
                &format!(
                    "Nenhuma release válida foi encontrada em github.com/{}.",
                    crate::RELEASES_REPO
                ),
                "Fechar",
                NoticeTone::Info,
            );
        }
        return None;
    };

    if !is_newer(&current, &rel.tag_name) {
        if explicit {
            update_ui::show_notice_modal(
                "AndCity • Atualizações",
                "Você já está na versão mais recente",
                &format!("Versão instalada atualmente: {current}"),
                "OK",
                NoticeTone::Success,
            );
        }
        return None;
    }

    let size_text = rel
        .asset_size
        .map(|b| format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)))
        .unwrap_or_else(|| "desconhecido".to_owned());

    let dialog = match ProgressDialog::spawn_prompt(&current, &rel.tag_name, &size_text, &rel.notes)
    {
        Some(mut dlg) => {
            if !dlg.wait_for_decision() {
                return None;
            }
            Some(dlg)
        }
        None => {
            let notes_block = if rel.notes.is_empty() {
                String::new()
            } else {
                format!("\n\nNovidades:\n{}", rel.notes)
            };
            let prompt = format!(
                "Nova atualização do GTAVI disponível!\n\nVersão atual: {current}\nNova versão: {}\nTamanho: {size_text}{notes_block}\n\nDeseja baixar e instalar agora? (Seus saves e configurações em home\\ serão preservados.)",
                rel.tag_name
            );
            if !win::msg_yes_no(0, _title, &prompt, false) {
                return None;
            }
            ProgressDialog::spawn(&current, &rel.tag_name)
        }
    };

    let tmp_zip = std::env::temp_dir().join(format!("gtavi_update_{}.zip", std::process::id()));
    let _ = fs::remove_file(&tmp_zip);

    let fallback_cancel = AtomicBool::new(false);
    let cancel_flag: &AtomicBool = dialog
        .as_ref()
        .map(|d| d.cancel_flag().as_ref())
        .unwrap_or(&fallback_cancel);

    let dl_started = Instant::now();
    let dl_res = download_curl_file_with_progress(
        &rel.asset_url,
        &tmp_zip,
        rel.asset_size,
        cancel_flag,
        |done, total| {
            let Some(ref d) = dialog else { return };
            let permille = progress_permille(UpdateStage::Download, done, total);
            let pct = permille / 10;
            let elapsed = dl_started.elapsed().as_secs_f64().max(0.2);
            let speed_mbs = format_mb(done) / elapsed;
            let stats = if total > 0 {
                format!("{pct}%  •  {:.1} / {:.1} MB", format_mb(done), format_mb(total))
            } else {
                format!("{pct}%  •  {:.1} MB", format_mb(done))
            };
            let detail = if speed_mbs >= 0.05 && done > 0 {
                format!("Baixando {UPDATE_ASSET_NAME} ({speed_mbs:.1} MB/s)...")
            } else {
                format!("Conectando e baixando {UPDATE_ASSET_NAME}...")
            };
            d.set_progress(
                permille,
                true,
                "Etapa 1/3 • Baixando atualização do GitHub...",
                stats,
                detail,
                false,
            );
        },
    );

    if let Err(err) = dl_res {
        let _ = fs::remove_file(&tmp_zip);
        match err {
            DownloadError::Cancelled => {
                if let Some(d) = dialog {
                    if explicit {
                        d.finish_with_notice_and_wait(
                            "AndCity • Atualização cancelada",
                            "Atualização cancelada",
                            "O download foi cancelado. O GTA VI continuará usando a versão atual.",
                            "OK",
                            NoticeTone::Info,
                        );
                    } else {
                        d.close();
                    }
                }
            }
            DownloadError::Failed(msg) => {
                if let Some(d) = dialog {
                    d.finish_with_notice_and_wait(
                        "AndCity • Erro na atualização",
                        "Falha ao baixar atualização",
                        &msg,
                        "Fechar",
                        NoticeTone::Error,
                    );
                } else {
                    update_ui::show_notice_modal(
                        "AndCity • Erro na atualização",
                        "Falha ao baixar atualização",
                        &msg,
                        "Fechar",
                        NoticeTone::Error,
                    );
                }
            }
        }
        return None;
    }

    if let Some(expected_len) = rel.asset_size
        && let Ok(meta) = fs::metadata(&tmp_zip)
        && meta.len() != expected_len
    {
        let _ = fs::remove_file(&tmp_zip);
        let msg = format!(
            "Download incompleto ({} bytes de {} esperados). Tente novamente em instantes.",
            meta.len(),
            expected_len
        );
        if let Some(d) = dialog {
            d.finish_with_notice_and_wait(
                "AndCity • Erro na atualização",
                "Download incompleto",
                &msg,
                "Fechar",
                NoticeTone::Error,
            );
        } else {
            update_ui::show_notice_modal(
                "AndCity • Erro na atualização",
                "Download incompleto",
                &msg,
                "Fechar",
                NoticeTone::Error,
            );
        }
        return None;
    }

    if let Some(ref d) = dialog {
        d.set_progress(
            progress_permille(UpdateStage::Verify, 0, 1),
            true,
            "Etapa 2/3 • Verificando integridade SHA-256...",
            "65%",
            "Conferindo assinatura do pacote baixado...",
            true,
        );
    }

    if let Some(sum_url) = &rel.checksum_url
        && let Ok(sums) = run_curl_text(sum_url, 6)
        && let Some(expected_hex) = parse_sha256sums(&sums, UPDATE_ASSET_NAME)
    {
        let actual_res = sha256_file_hex_with_progress(&tmp_zip, |done, total| {
            if cancel_flag.load(Ordering::Relaxed) {
                return;
            }
            if let Some(ref d) = dialog {
                let permille = progress_permille(UpdateStage::Verify, done, total);
                let pct = permille / 10;
                d.set_progress(
                    permille,
                    true,
                    "Etapa 2/3 • Verificando integridade SHA-256...",
                    format!("{pct}%  •  {:.0} / {:.0} MB", format_mb(done), format_mb(total)),
                    "Validando checksum SHA-256...",
                    false,
                );
            }
        });

        if cancel_flag.load(Ordering::SeqCst) {
            let _ = fs::remove_file(&tmp_zip);
            if let Some(d) = dialog {
                if explicit {
                    d.finish_with_notice_and_wait(
                        "AndCity • Atualização cancelada",
                        "Atualização cancelada",
                        "A verificação foi cancelada. O GTA VI continuará usando a versão atual.",
                        "OK",
                        NoticeTone::Info,
                    );
                } else {
                    d.close();
                }
            }
            return None;
        }

        match actual_res {
            Ok(actual) if actual == expected_hex => {}
            Ok(actual) => {
                let _ = fs::remove_file(&tmp_zip);
                let msg = format!(
                    "O arquivo baixado não corresponde ao checksum SHA-256.\nEsperado: {expected_hex}\nObtido: {actual}"
                );
                if let Some(d) = dialog {
                    d.finish_with_notice_and_wait(
                        "AndCity • Erro de integridade",
                        "Falha na verificação SHA-256",
                        &msg,
                        "Fechar",
                        NoticeTone::Error,
                    );
                } else {
                    update_ui::show_notice_modal(
                        "AndCity • Erro de integridade",
                        "Falha na verificação SHA-256",
                        &msg,
                        "Fechar",
                        NoticeTone::Error,
                    );
                }
                return None;
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp_zip);
                let msg = format!("Erro ao conferir SHA-256: {e}");
                if let Some(d) = dialog {
                    d.finish_with_notice_and_wait(
                        "AndCity • Erro de integridade",
                        "Erro na verificação SHA-256",
                        &msg,
                        "Fechar",
                        NoticeTone::Error,
                    );
                } else {
                    update_ui::show_notice_modal(
                        "AndCity • Erro de integridade",
                        "Erro na verificação SHA-256",
                        &msg,
                        "Fechar",
                        NoticeTone::Error,
                    );
                }
                return None;
            }
        }
    }

    if let Some(ref d) = dialog {
        d.set_progress(
            progress_permille(UpdateStage::Extract, 0, 1),
            false,
            "Etapa 3/3 • Instalando arquivos (saves preservados)...",
            "75%",
            "Preparando extração...",
            true,
        );
    }

    let res = apply_update_zip_with_progress(
        &tmp_zip,
        install_dir,
        &rel.tag_name,
        |done_files, total_files, done_bytes, total_bytes, rel_path| {
            let Some(ref d) = dialog else { return };
            let permille = progress_permille(UpdateStage::Extract, done_bytes, total_bytes);
            let pct = permille / 10;
            d.set_progress(
                permille,
                false,
                "Etapa 3/3 • Instalando arquivos (saves preservados)...",
                format!("{pct}%  •  {done_files} / {total_files} arquivos"),
                format!("Extraindo: {rel_path}"),
                done_files == total_files,
            );
        },
    );
    let _ = fs::remove_file(&tmp_zip);

    match res {
        Ok(written) => {
            win::refresh_shell_icons(install_dir);
            if let Some(d) = dialog {
                d.set_progress(
                    1000,
                    false,
                    "Atualização concluída com sucesso!",
                    format!("100%  •  {written} arquivo(s)"),
                    format!("Preparando inicialização ({})...", rel.tag_name),
                    true,
                );
                std::thread::sleep(Duration::from_millis(250));
                d.close();
            }
            Some(rel.tag_name)
        }
        Err(e) => {
            let msg = format!("Erro ao aplicar atualização:\n{e}");
            if let Some(d) = dialog {
                d.finish_with_notice_and_wait(
                    "AndCity • Erro na atualização",
                    "Erro ao instalar atualização",
                    &msg,
                    "Fechar",
                    NoticeTone::Error,
                );
            } else {
                update_ui::show_notice_modal(
                    "AndCity • Erro na atualização",
                    "Erro ao instalar atualização",
                    &msg,
                    "Fechar",
                    NoticeTone::Error,
                );
            }
            None
        }
    }
}

pub fn relaunch_updated(install_dir: &Path, new_tag: &str) -> Result<(), String> {
    let exe = install_dir.join(LAUNCHER_EXE_NAME);
    Command::new(exe)
        .current_dir(install_dir)
        .args(["--no-update", "--updated", new_tag])
        .spawn()
        .map_err(|e| format!("reabrir GTAVI atualizado: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use zip::write::SimpleFileOptions;

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gtavi-updater-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sha256_matches_nist_vectors() {
        let hex = |b: &[u8]| sha256_bytes(b).iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn version_comparison_handles_date_tags() {
        assert!(is_newer("v2026.12.26.01", "v2026.12.26.02"));
        assert!(is_newer("v2026.12.26.01", "v2027.01.01.01"));
        assert!(is_newer("v2026.12.26.01", "v2026.12.26.01.1"));
        assert!(!is_newer("v2026.12.26.02", "v2026.12.26.01"));
        assert!(!is_newer("v2026.12.26.01", "v2026.12.26.01"));
    }

    #[test]
    fn github_release_json_and_checksums_parse_cleanly() {
        let json = r#"{
          "tag_name": "v2026.12.27.01",
          "body": "- Mapa de Leonida no F1\n- Opcao \"Sair do jogo\"",
          "assets": [
            {
              "name": "SHA256SUMS.txt",
              "size": 100,
              "browser_download_url": "https://github.com/andsouzam/gtavi-releases/releases/download/v2026.12.27.01/SHA256SUMS.txt"
            },
            {
              "name": "GTAVI-Update.zip",
              "size": 62914560,
              "browser_download_url": "https://github.com/andsouzam/gtavi-releases/releases/download/v2026.12.27.01/GTAVI-Update.zip"
            }
          ]
        }"#;
        let info = parse_release_json(json).expect("release info");
        assert_eq!(info.tag_name, "v2026.12.27.01");
        assert_eq!(info.asset_size, Some(62_914_560));
        assert!(info.asset_url.ends_with("GTAVI-Update.zip"));
        assert!(info.checksum_url.as_deref().unwrap().ends_with("SHA256SUMS.txt"));
        assert!(info.notes.contains("Opcao \"Sair do jogo\""));

        let sums = "deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef *GTAVI-Update.zip\n";
        assert_eq!(
            parse_sha256sums(sums, UPDATE_ASSET_NAME).as_deref(),
            Some("deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef")
        );
    }

    #[test]
    fn apply_update_zip_replaces_binaries_and_preserves_user_data() {
        let root = scratch_dir("apply");
        let install = root.join("install");
        let home_cfg = install.join("home/data/7952987A");
        let p2_dir = home_cfg.join("profiles/p2");
        fs::create_dir_all(&p2_dir).unwrap();
        fs::write(home_cfg.join("settings.ini"), b"USER_SETTINGS").unwrap();
        fs::write(home_cfg.join("profiles.txt"), b"main\t0\tAnderson\np2\t1\tLucia\n").unwrap();
        fs::write(home_cfg.join("profiles-meta.ini"), b"[main]\nprotected = 1\n").unwrap();
        fs::write(p2_dir.join("avatar-512.bgra"), b"USER_AVATAR").unwrap();
        fs::write(install.join(LAUNCHER_EXE_NAME), b"OLD_LAUNCHER").unwrap();

        let zip_path = root.join("patch.zip");
        {
            let mut zw = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            let opts = SimpleFileOptions::default();
            zw.start_file("GTAVI.exe", opts).unwrap();
            zw.write_all(b"NEW_LAUNCHER").unwrap();
            zw.start_file("native/darner_native.dll", opts).unwrap();
            zw.write_all(b"NEW_NATIVE_DLL").unwrap();
            zw.start_file("home/data/7952987A/settings.ini", opts).unwrap();
            zw.write_all(b"DEFAULT_SHOULD_NOT_OVERWRITE").unwrap();
            zw.start_file("home/data/7952987A/profiles.txt", opts).unwrap();
            zw.write_all(b"OVERWRITE_PROFILES").unwrap();
            zw.start_file("home/data/7952987A/profiles-meta.ini", opts).unwrap();
            zw.write_all(b"OVERWRITE_META").unwrap();
            zw.start_file("home/data/7952987A/profiles/p2/avatar-512.bgra", opts).unwrap();
            zw.write_all(b"OVERWRITE_AVATAR").unwrap();
            zw.finish().unwrap();
        }

        let count = apply_update_zip(&zip_path, &install, "v2026.12.27.01").unwrap();
        assert_eq!(count, 2);
        assert_eq!(fs::read(install.join("GTAVI.exe")).unwrap(), b"NEW_LAUNCHER");
        assert_eq!(fs::read(install.join("GTAVI.exe.old")).unwrap(), b"OLD_LAUNCHER");
        assert_eq!(fs::read(install.join("native/darner_native.dll")).unwrap(), b"NEW_NATIVE_DLL");
        assert_eq!(fs::read(home_cfg.join("settings.ini")).unwrap(), b"USER_SETTINGS");
        assert_eq!(fs::read(home_cfg.join("profiles.txt")).unwrap(), b"main\t0\tAnderson\np2\t1\tLucia\n");
        assert_eq!(fs::read(home_cfg.join("profiles-meta.ini")).unwrap(), b"[main]\nprotected = 1\n");
        assert_eq!(fs::read(p2_dir.join("avatar-512.bgra")).unwrap(), b"USER_AVATAR");
        assert_eq!(installed_version(&install), "v2026.12.27.01");

        cleanup_old_executables(&install);
        assert!(!install.join("GTAVI.exe.old").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn apply_update_zip_removes_obsolete_files_from_manifest_while_protecting_user_state() {
        let root = scratch_dir("remove-obsolete");
        let install = root.join("install");
        let home_cfg = install.join("home/data/7952987A");
        fs::create_dir_all(home_cfg.join("saves")).unwrap();
        fs::create_dir_all(install.join("mods/obsolete_dir")).unwrap();
        fs::create_dir_all(install.join("native")).unwrap();
        fs::write(install.join("mods/dead.asi"), b"DEAD").unwrap();
        fs::write(install.join("mods/obsolete_dir/old.dll"), b"DEAD_DLL").unwrap();
        fs::write(install.join("native/obsolete.dll"), b"DEAD_NAT").unwrap();
        fs::write(home_cfg.join("settings.ini"), b"KEEP_SETTINGS").unwrap();

        let zip_path = root.join("patch.zip");
        {
            let mut zw = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            let opts = SimpleFileOptions::default();
            zw.start_file("GTAVI.exe", opts).unwrap();
            zw.write_all(b"NEW_EXE").unwrap();
            zw.start_file(crate::REMOVAL_MANIFEST_NAME, opts).unwrap();
            zw.write_all(
                b"# remove dead binaries\nmods/dead.asi\nmods/obsolete_dir/\nnative/obsolete.dll\nhome/data/7952987a/settings.ini\n../escape.txt\n",
            )
            .unwrap();
            zw.finish().unwrap();
        }

        let written = apply_update_zip(&zip_path, &install, "v2026.12.29.01").unwrap();
        assert_eq!(written, 1);
        assert!(!install.join(crate::REMOVAL_MANIFEST_NAME).exists());
        assert!(!install.join("mods/dead.asi").exists());
        assert!(!install.join("mods/obsolete_dir").exists());
        assert!(!install.join("native/obsolete.dll").exists());
        assert_eq!(fs::read(home_cfg.join("settings.ini")).unwrap(), b"KEEP_SETTINGS");
        assert_eq!(fs::read(install.join("GTAVI.exe")).unwrap(), b"NEW_EXE");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn progress_callbacks_cover_sha256_extract_and_permille_ranges() {
        assert_eq!(progress_permille(UpdateStage::Download, 0, 100), 0);
        assert_eq!(progress_permille(UpdateStage::Download, 50, 100), 325);
        assert_eq!(progress_permille(UpdateStage::Download, 100, 100), 650);
        assert_eq!(progress_permille(UpdateStage::Verify, 50, 100), 700);
        assert_eq!(progress_permille(UpdateStage::Verify, 100, 100), 750);
        assert_eq!(progress_permille(UpdateStage::Extract, 50, 100), 870);
        assert_eq!(progress_permille(UpdateStage::Extract, 100, 100), 990);

        let root = scratch_dir("progress");
        let zip_path = root.join("payload.zip");
        let install = root.join("install");
        fs::create_dir_all(&install).unwrap();

        {
            let mut zw = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            let opts = SimpleFileOptions::default();
            zw.start_file("GTAVI.exe", opts).unwrap();
            zw.write_all(&vec![b'X'; 4096]).unwrap();
            zw.start_file("native/data.bin", opts).unwrap();
            zw.write_all(&vec![b'Y'; 8192]).unwrap();
            zw.finish().unwrap();
        }

        let mut sha_events = Vec::new();
        let hex = sha256_file_hex_with_progress(&zip_path, |done, total| {
            sha_events.push((done, total));
        })
        .unwrap();
        assert_eq!(hex.len(), 64);
        assert!(!sha_events.is_empty());
        assert_eq!(sha_events.last().unwrap().0, sha_events.last().unwrap().1);

        let mut extract_events = Vec::new();
        let written = apply_update_zip_with_progress(
            &zip_path,
            &install,
            "v2026.12.26.06",
            |done_f, total_f, done_b, total_b, rel| {
                extract_events.push((done_f, total_f, done_b, total_b, rel.to_owned()));
            },
        )
        .unwrap();
        assert_eq!(written, 2);
        let last = extract_events.last().unwrap();
        assert_eq!(last.0, 2);
        assert_eq!(last.1, 2);
        assert_eq!(last.2, 4096 + 8192);
        assert_eq!(last.3, 4096 + 8192);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn download_with_progress_reports_bytes_and_supports_cancellation() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let root = scratch_dir("dl-progress");

        // 1. Successful chunked HTTP transfer reports increasing progress up to 256 KiB.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 512];
                let _ = stream.read(&mut req_buf);
                let total = 262_144usize;
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(hdr.as_bytes());
                let chunk = vec![b'Z'; 65_536];
                for _ in 0..4 {
                    let _ = stream.write_all(&chunk);
                    let _ = stream.flush();
                    std::thread::sleep(Duration::from_millis(60));
                }
            }
        });

        let dest_ok = root.join("ok.bin");
        let cancel_ok = AtomicBool::new(false);
        let mut seen = Vec::new();
        download_curl_file_with_progress(
            &format!("http://{addr}/ok.bin"),
            &dest_ok,
            Some(262_144),
            &cancel_ok,
            |done, total| seen.push((done, total)),
        )
        .unwrap();
        let _ = srv.join();
        assert_eq!(fs::metadata(&dest_ok).unwrap().len(), 262_144);
        assert!(seen.iter().any(|&(d, _)| d > 0 && d < 262_144) || seen.last() == Some(&(262_144, 262_144)));
        assert_eq!(seen.last().copied(), Some((262_144, 262_144)));

        // 2. Cancelling mid-download terminates curl cleanly and deletes partial file.
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let srv2 = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener2.accept() {
                let mut req_buf = [0u8; 512];
                let _ = stream.read(&mut req_buf);
                let hdr = "HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(hdr.as_bytes());
                let chunk = vec![b'C'; 32_768];
                for _ in 0..16 {
                    if stream.write_all(&chunk).is_err() {
                        break;
                    }
                    let _ = stream.flush();
                    std::thread::sleep(Duration::from_millis(80));
                }
            }
        });

        let dest_cancel = root.join("cancel.bin");
        let cancel_flag = AtomicBool::new(false);
        let err = download_curl_file_with_progress(
            &format!("http://{addr2}/cancel.bin"),
            &dest_cancel,
            Some(1_048_576),
            &cancel_flag,
            |done, _| {
                if done >= 32_768 {
                    cancel_flag.store(true, Ordering::SeqCst);
                }
            },
        )
        .unwrap_err();
        assert_eq!(err, DownloadError::Cancelled);
        assert!(!dest_cancel.exists());
        let _ = srv2.join();
        let _ = fs::remove_dir_all(&root);
    }
}
