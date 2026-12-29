//! Host-side configuration helpers for external MFG Unlocker (`RTX40MFG-UI.ini`).
//!
//! Since MFG-Unlocker 1.8.2, driver flip metering defaults to enabled on RTX 20/30 (`Rtx30FlipMetering`),
//! which caps multi-frame output at 2x unless each generated frame gets its own texture via
//! `Rtx30FlipMetering=0` in `[Compatibility]`.

use std::path::{Path, PathBuf};

/// File read by MFG Unlocker for compatibility and UI settings.
pub const UI_FILE: &str = "RTX40MFG-UI.ini";
const UI_SECTION: &str = "[Compatibility]";
const METERING_KEY: &str = "Rtx30FlipMetering";
const METERING_OFF: &str = "Rtx30FlipMetering=0";
const METERING_MARK: &str = "; ANDCITY: 3x+ on RTX 20/30 uses separate frame textures (disables flip metering).";

/// Rewrites `text` (an `RTX40MFG-UI.ini`) to set `Rtx30FlipMetering=0` when `off` is true, or
/// remove only AndCity's marked entry when `off` is false. Returns `None` if no edit is needed
/// or if the user already configured `Rtx30FlipMetering` manually.
pub fn metering(text: &str, off: bool) -> Option<String> {
    let mut lines: Vec<&str> = text.lines().collect();
    let mark = lines.iter().position(|line| line.trim() == METERING_MARK);
    if !off {
        let at = mark?;
        lines.remove(at);
        if lines.get(at).is_some_and(|line| line.trim() == METERING_OFF) {
            lines.remove(at);
        }
    } else {
        let (mut inside, mut section) = (false, None);
        for (i, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                inside = trimmed.eq_ignore_ascii_case(UI_SECTION);
                if inside && section.is_none() {
                    section = Some(i + 1);
                }
            } else if inside && trimmed.split_once('=').is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case(METERING_KEY)) {
                return None;
            }
        }
        let at = section.unwrap_or_else(|| {
            lines.push(UI_SECTION);
            lines.len()
        });
        lines.splice(at..at, [METERING_MARK, METERING_OFF]);
    }
    Some(if lines.is_empty() { String::new() } else { lines.join("\r\n") + "\r\n" })
}

/// Applies [`metering`] to `dir/RTX40MFG-UI.ini` without creating the file when `off` is false
/// and nothing was previously marked by AndCity.
pub fn settle_metering(dir: &Path, off: bool) -> std::io::Result<()> {
    let path = dir.join(UI_FILE);
    let current = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err),
    };
    let Some(updated) = metering(&current, off) else {
        return Ok(());
    };
    std::fs::create_dir_all(dir)?;
    let tmp = temp_path(&path);
    std::fs::write(&tmp, updated.as_bytes())?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn temp_path(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!("{name}.tmp.{}", std::process::id()))
}

/// Returns whether an RTX 20/30 DLSS MFG start needs `Rtx30FlipMetering=0` (3x+ or adaptive or Force 3x),
/// unless overridden via `DARNER_MFG_RTX30_DISTINCT`.
pub fn needs_rtx30_distinct(asked_generated: u32, forced_3x: bool, dlss_or_auto: bool, override_env: Option<&str>) -> bool {
    match override_env.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("0" | "false" | "off" | "no") => return false,
        Some("1" | "true" | "on" | "yes") => return true,
        _ => {}
    }
    dlss_or_auto && (asked_generated >= 2 || (asked_generated == 1 && forced_3x))
}

/// Parses INI strings (`frame_generation`, `frame_generator`, `force_mfg_rtx40`) before engine startup
/// to decide whether [`needs_rtx30_distinct`] applies.
pub fn wants_rtx30_distinct_from_ini(
    frame_gen: Option<&str>,
    frame_generator: Option<&str>,
    force_mfg_rtx40: Option<&str>,
    override_env: Option<&str>,
) -> bool {
    let asked_generated = parse_frame_gen(frame_gen);
    let dlss_or_auto = !frame_generator
        .map(str::trim)
        .is_some_and(|v| v.eq_ignore_ascii_case("fsr") || v.eq_ignore_ascii_case("xess"));
    let forced_3x = force_mfg_rtx40
        .map(str::trim)
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"));
    needs_rtx30_distinct(asked_generated, forced_3x, dlss_or_auto, override_env)
}

fn parse_frame_gen(value: Option<&str>) -> u32 {
    let Some(raw) = value.map(str::trim) else {
        return 0;
    };
    let lower = raw.to_ascii_lowercase();
    if matches!(lower.as_str(), "auto" | "adaptive") {
        return 6;
    }
    if matches!(lower.as_str(), "" | "0" | "off" | "false" | "no") {
        return 0;
    }
    let digits = lower.trim_end_matches('x');
    match digits.parse::<u32>() {
        Ok(0) => 0,
        Ok(n @ 1..=6) => n.max(2) - 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_and_removes_marked_flip_metering_without_touching_user_entries() {
        let dir = std::env::temp_dir().join(format!("darner-core-mfg-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Off with no prior file creates nothing.
        settle_metering(&dir, false).unwrap();
        assert!(!dir.join(UI_FILE).exists());

        // On inserts [Compatibility] + marker + Rtx30FlipMetering=0.
        settle_metering(&dir, true).unwrap();
        let written = std::fs::read_to_string(dir.join(UI_FILE)).unwrap();
        assert!(written.contains(METERING_MARK) && written.contains(METERING_OFF));

        // Re-running on is idempotent.
        assert_eq!(metering(&written, true), None);

        // Switching off removes only our marked lines.
        settle_metering(&dir, false).unwrap();
        let cleaned = std::fs::read_to_string(dir.join(UI_FILE)).unwrap();
        assert!(!cleaned.contains(METERING_MARK) && !cleaned.contains(METERING_OFF));

        // User-written Rtx30FlipMetering is preserved when switching on or off.
        let manual = "[Compatibility]\r\nRtx30FlipMetering=1\r\n";
        std::fs::write(dir.join(UI_FILE), manual).unwrap();
        settle_metering(&dir, true).unwrap();
        settle_metering(&dir, false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(UI_FILE)).unwrap(), manual);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_rtx30_distinct_modes_and_env_overrides() {
        assert!(!wants_rtx30_distinct_from_ini(Some("off"), Some("dlss"), Some("0"), None));
        assert!(!wants_rtx30_distinct_from_ini(Some("2x"), Some("dlss"), Some("0"), None));
        assert!(wants_rtx30_distinct_from_ini(Some("2x"), Some("dlss"), Some("1"), None));
        assert!(wants_rtx30_distinct_from_ini(Some("3x"), Some("auto"), Some("0"), None));
        assert!(wants_rtx30_distinct_from_ini(Some("4x"), None, Some("0"), None));
        assert!(wants_rtx30_distinct_from_ini(Some("auto"), Some("dlss"), Some("0"), None));
        assert!(!wants_rtx30_distinct_from_ini(Some("4x"), Some("xess"), Some("1"), None));
        assert!(!wants_rtx30_distinct_from_ini(Some("4x"), Some("dlss"), Some("0"), Some("0")));
        assert!(wants_rtx30_distinct_from_ini(Some("2x"), Some("xess"), Some("0"), Some("1")));
    }
}
