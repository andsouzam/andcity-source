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

/// Returns whether a frame-generator value resolves to DLSS (explicit `"dlss"`/`"1"` or default/auto).
pub fn is_dlss_or_default_generator(value: Option<&str>) -> bool {
    !matches!(
        value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("fsr" | "2" | "mvfg" | "3" | "ditto" | "4" | "xess" | "5")
    )
}

/// Returns whether picking `(frame_gen, frame_generator)` requests multi-frame generation (`3x`..`6x` or `auto`)
/// through DLSS (`"dlss"` or default), which relies on the MFG Unlocker on RTX 20/30/40.
pub fn wants_mfg_for_selection(frame_gen: Option<&str>, frame_generator: Option<&str>) -> bool {
    parse_frame_gen_count(frame_gen) >= 2 && is_dlss_or_default_generator(frame_generator)
}

/// Returns whether MFG Unlocker should engage implicitly at startup when neither `DARNER_MFG_UNLOCKER`
/// nor `menu_style.ini`'s `mfg_unlocker` was explicitly set (`None`), yet `settings.ini` asks for `3x+`/`auto`
/// with DLSS (or default) frame generation.
pub fn wants_auto_mfg_unlocker(
    frame_gen: Option<&str>,
    frame_generator: Option<&str>,
    explicit_menu_value: Option<&str>,
    env_override: Option<&str>,
) -> bool {
    let unset = |v: Option<&str>| v.map(str::trim).is_none_or(str::is_empty);
    unset(env_override) && unset(explicit_menu_value) && wants_mfg_for_selection(frame_gen, frame_generator)
}

/// Parses INI strings (`frame_generation`, `frame_generator`, `force_mfg_rtx40`) before engine startup
/// to decide whether [`needs_rtx30_distinct`] applies.
pub fn wants_rtx30_distinct_from_ini(
    frame_gen: Option<&str>,
    frame_generator: Option<&str>,
    force_mfg_rtx40: Option<&str>,
    override_env: Option<&str>,
) -> bool {
    let asked_generated = parse_frame_gen_count(frame_gen);
    let dlss_or_auto = is_dlss_or_default_generator(frame_generator);
    let forced_3x = force_mfg_rtx40
        .map(str::trim)
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"));
    needs_rtx30_distinct(asked_generated, forced_3x, dlss_or_auto, override_env)
}

/// Parses a `frame_generation` choice or env value into generated-frame count
/// (`0` = off/default, `1` = 2x, `2..=5` = 3x..6x, `6` = auto/adaptive).
pub fn parse_frame_gen_count(value: Option<&str>) -> u32 {
    let Some(raw) = value.map(str::trim) else {
        return 0;
    };
    let lower = raw.to_ascii_lowercase();
    if matches!(lower.as_str(), "auto" | "adaptive") {
        return 6;
    }
    if matches!(lower.as_str(), "" | "0" | "off" | "false" | "no" | "default") {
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
        assert!(!wants_rtx30_distinct_from_ini(Some("4x"), Some("5"), Some("1"), None));
        assert!(!wants_rtx30_distinct_from_ini(Some("4x"), Some("fsr"), Some("1"), None));
        assert!(!wants_rtx30_distinct_from_ini(Some("4x"), Some("dlss"), Some("0"), Some("0")));
        assert!(wants_rtx30_distinct_from_ini(Some("2x"), Some("xess"), Some("0"), Some("1")));
    }

    #[test]
    fn auto_mfg_unlocker_engages_only_when_unset_and_requesting_dlss_multiframe() {
        assert!(wants_auto_mfg_unlocker(Some("3x"), None, None, None));
        assert!(wants_auto_mfg_unlocker(Some("3x"), Some("dlss"), None, None));
        assert!(wants_auto_mfg_unlocker(Some("auto"), Some("default"), None, None));
        assert!(!wants_auto_mfg_unlocker(Some("2x"), Some("dlss"), None, None));
        assert!(!wants_auto_mfg_unlocker(Some("3x"), Some("xess"), None, None));
        assert!(!wants_auto_mfg_unlocker(Some("3x"), Some("fsr"), None, None));
        // Explicit user/env setting of mfg_unlocker keeps control with the user.
        assert!(!wants_auto_mfg_unlocker(Some("3x"), Some("dlss"), Some("0"), None));
        assert!(!wants_auto_mfg_unlocker(Some("3x"), Some("dlss"), None, Some("0")));
    }
}
