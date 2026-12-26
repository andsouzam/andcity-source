//! Checks our public GitHub Releases repository for newer GTAVI (AndCity Native) releases
//! using Windows' built-in `curl.exe` with a 5 s timeout. Set `DARNER_UPDATE_CHECK=0` to disable.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;

const DOWNLOAD_AT: &str = "https://github.com/andsouzam/gtavi-releases/releases";
const LATEST_RELEASE_API: &str = "https://api.github.com/repos/andsouzam/gtavi-releases/releases/latest";

/// Reads the installed release tag (`vYYYY.MM.DD.NN`) from `version.txt` beside the executable
/// or `DARNER_HOME`, falling back to `DARNER_BUILD_ID` when compiled with a release tag.
fn installed_tag() -> Option<String> {
    let mut dirs = Vec::<PathBuf>::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        dirs.push(dir.to_path_buf());
        if let Some(parent) = dir.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    if let Some(home) = std::env::var_os("DARNER_HOME").map(PathBuf::from)
        && let Some(parent) = home.parent()
    {
        dirs.push(parent.to_path_buf());
    }
    for dir in dirs {
        if let Ok(raw) = std::fs::read_to_string(dir.join("version.txt")) {
            let trimmed = raw.trim();
            if release_of(trimmed).is_some() {
                return Some(trimmed.to_owned());
            }
        }
    }
    let build = option_env!("DARNER_BUILD_ID").unwrap_or("dev").trim();
    release_of(build).map(str::to_owned)
}

/// The release tag a build name stands on: `v2026.12.02.01-3` (three commits
/// after the tag) is `v2026.12.02.01`; a name that is no release tag has none.
fn release_of(build: &str) -> Option<&str> {
    let (tag, since) = build.split_once('-').unwrap_or((build, "0"));
    if since.is_empty() || !since.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let digits = tag.strip_prefix('v')?;
    let parts: Vec<&str> = digits.split('.').collect();
    (parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))).then_some(tag)
}

/// Whether `latest` (a release tag) is newer than the release `build` stands on.
fn newer_release<'a>(build: &str, latest: &'a str) -> Option<&'a str> {
    let ours = release_of(build)?;
    let theirs = release_of(latest)?;
    (theirs.len() == ours.len() && theirs > ours).then_some(theirs)
}

/// The `tag_name` of the API's release JSON.
fn tag_name(json: &str) -> Option<&str> {
    let at = json.find("\"tag_name\"")? + "\"tag_name\"".len();
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(&rest[..rest.find('"')?])
}

/// Once, at the start.
pub(crate) fn start() {
    if std::env::var("DARNER_UPDATE_CHECK").is_ok_and(|v| v.trim() == "0") {
        return tracing::info!("update check: disabled by env");
    }
    let Some(build) = installed_tag() else {
        return tracing::info!("update check: no version tag present");
    };
    let ask = move || {
        const NO_WINDOW: u32 = 0x0800_0000;
        let mut curl = std::process::Command::new("curl.exe");
        curl.args([
            "-s",
            "-f",
            "-L",
            "--max-time",
            "5",
            "-H",
            "Accept: application/vnd.github+json",
            "-A",
            "GTAVI-Native/1.0",
            LATEST_RELEASE_API,
        ])
        .creation_flags(NO_WINDOW);
        let Ok(out) = curl.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output() else {
            return tracing::info!("update check: Windows' curl did not start");
        };
        let said = String::from_utf8_lossy(&out.stdout);
        match tag_name(&said) {
            None => tracing::info!("update check: no answer"),
            Some(latest) => match newer_release(&build, latest) {
                None => tracing::info!("update check: {latest} is the newest release, this is {build}"),
                Some(newer) => {
                    tracing::info!("update check: {newer} is out, this is {build}");
                    let pt = darner_core::i18n::language().starts_with("pt");
                    let head = if pt {
                        format!("Nova atualização {newer} disponível")
                    } else {
                        format!("New version {newer} is out")
                    };
                    let sub = if pt {
                        "Abra pelo GTAVI.exe para atualizar automaticamente".to_owned()
                    } else {
                        DOWNLOAD_AT.trim_start_matches("https://").to_owned()
                    };
                    crate::panels::notice(head, sub);
                }
            },
        }
    };
    let _ = std::thread::Builder::new().name("pc-update-check".into()).spawn(ask);
}

#[cfg(test)]
mod tests {
    use super::{newer_release, release_of, tag_name};

    #[test]
    fn release_names_and_others() {
        assert_eq!(release_of("v2026.12.08.01"), Some("v2026.12.08.01"));
        assert_eq!(release_of("v2026.12.08.01-12"), Some("v2026.12.08.01"));
        assert_eq!(release_of("dev"), None);
        assert_eq!(release_of("dev-2026.12.10"), None);
        assert_eq!(release_of("v2026.12.08.01-test"), None);
    }

    #[test]
    fn only_a_later_release_is_newer() {
        assert_eq!(newer_release("v2026.12.08.01", "v2026.12.09.01"), Some("v2026.12.09.01"));
        assert_eq!(newer_release("v2026.12.08.01-4", "v2026.12.08.02"), Some("v2026.12.08.02"));
        assert_eq!(newer_release("v2026.12.10.01", "v2026.12.08.01"), None);
        assert_eq!(newer_release("v2026.12.08.01", "v2026.12.08.01"), None);
        assert_eq!(newer_release("dev", "v2026.12.08.01"), None);
    }

    #[test]
    fn the_tag_is_read_from_the_json() {
        assert_eq!(tag_name(r#"{"id":1,"tag_name" : "v2026.12.08.01","name":"x"}"#), Some("v2026.12.08.01"));
        assert_eq!(tag_name("{}"), None);
    }
}
