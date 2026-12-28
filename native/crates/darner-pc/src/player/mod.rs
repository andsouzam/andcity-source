//! What the player has besides the game's own (docs/PC_SYSTEM.md, "The player's things"): profiles, saves to share, logs to send, and the game
//! begun anew. The menu's rows call these; each of them comes back at once or after some reading and writing, and none asks anybody anything: what
//! could lose something says [`Done::AsksFirst`] until it is called with `sure`.
pub mod logs;
pub mod profiles;
pub mod save_share;
pub mod saves_import;
pub mod zip;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use crate::system;
use profiles::Profile;

/// Which profile plays.
pub(crate) const PROFILE: &str = "DARNER_PROFILE";

/// What came of a wish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Yes,
    /// Nothing has changed yet: the player has to say yes to this first.
    AsksFirst(&'static str),
}

/// The folder of the player's data that all profiles share (`settings.ini`, `crashes.log`).
static SHARED: OnceLock<PathBuf> = OnceLock::new();

/// At the start, once nobody else plays: settles who does, puts a save in place that waits for it, and says where the profile's `saves` and `storage`
/// are. `data`: the player's folder, `game`: the one with the game's files.
pub(crate) fn begins(data: &Path, game: &Path) -> PathBuf {
    let _ = SHARED.set(data.to_owned());
    let mut all = profiles::load(data);
    let listed = all.len();
    all.push(profiles::benchmark());
    let wanted_env = std::env::var(PROFILE).ok().map(|id| id.trim().to_owned()).filter(|id| !id.is_empty());
    let wanted = wanted_env.clone().or_else(|| profiles::remembered(data));
    let found = wanted.as_ref().and_then(|id| all.iter().find(|p| p.id == *id));
    if let (Some(id), None) = (&wanted_env, found) {
        tracing::warn!("{PROFILE}={id}: there is no such profile; the first one plays");
    }
    let plays = found.cloned().unwrap_or_else(|| Profile {
        id: profiles::MAIN.to_owned(),
        colour: 0,
        name: "Player 1".to_owned(),
    });
    let own = profiles::folder(data, &plays.id);
    if listed == 0 {
        tracing::info!("profile: no existing profile found on disk -> prompting creator on start menu");
    } else if listed > 1 || plays.id != profiles::MAIN {
        tracing::info!("profile {} of {} plays ({}), with its saves in {}", plays.id, listed, plays.name, own.display());
    }
    profiles::set_active(data, plays);
    if let Some(said) = save_share::start(&own, game) {
        tracing::info!("{said}");
    }
    own
}

// ---- Profiles ----------------------------------------------------------------------------------------------------------------------------

/// All profiles, the first one first.
pub fn all_profiles() -> Vec<Profile> {
    SHARED.get().map(|data| profiles::load(data)).unwrap_or_default()
}

/// One more, with saves of its own; `None`: there are as many as there can be. It plays once it is switched to.
pub fn add_profile() -> std::io::Result<Option<Profile>> {
    profiles::add(shared()?)
}

pub fn profile_meta(id: &str) -> profiles::ProfileMeta {
    let Some(data) = profiles::data_folder().or_else(|| SHARED.get().cloned()) else {
        return profiles::ProfileMeta::default();
    };
    profiles::meta_of(&data, id)
}

pub fn resolved_profile_avatar(id: &str) -> String {
    let Some(data) = profiles::data_folder().or_else(|| SHARED.get().cloned()) else {
        return profiles::default_preset_key(id).to_owned();
    };
    profiles::resolved_avatar_key(&data, id)
}

pub fn avatar_pixels_256(id: &str) -> Option<Vec<u8>> {
    let data = profiles::data_folder().or_else(|| SHARED.get().cloned())?;
    profiles::avatar_pixels_256(&data, id)
}

pub fn rename_profile(id: &str, name: &str) -> std::io::Result<bool> {
    profiles::rename(shared()?, id, name)
}

pub fn verify_profile_password(id: &str, attempt: &str) -> bool {
    let Some(data) = profiles::data_folder().or_else(|| SHARED.get().cloned()) else {
        return false;
    };
    profiles::verify_password(&data, id, attempt)
}

pub fn set_profile_password(id: &str, current: Option<&str>, new_pw: &str) -> Result<(), profiles::ProfileError> {
    let data = shared().map_err(|_| profiles::ProfileError::Io)?;
    profiles::set_password(data, id, current, new_pw)
}

pub fn set_profile_protected(id: &str, on: bool, password: Option<&str>) -> Result<(), profiles::ProfileError> {
    let data = shared().map_err(|_| profiles::ProfileError::Io)?;
    profiles::set_protected(data, id, on, password)
}

pub fn delete_profile_checked(id: &str, password: Option<&str>) -> Result<(), profiles::ProfileError> {
    let data = shared().map_err(|_| profiles::ProfileError::Io)?;
    let was_active = profiles::active().is_some_and(|p| p.id == id);
    profiles::remove_checked(data, id, password)?;
    let remaining = profiles::load(data);
    if let Some(first) = remaining.first() {
        if was_active {
            let _ = try_switch_profile_in_process(&first.id);
        }
    } else {
        profiles::clear_active();
        let _ = system::set_profile_dirs(data);
    }
    Ok(())
}

pub fn create_profile_with_avatar(name: &str, avatar_key: &str, custom_bgra_512: Option<&[u8]>) -> Result<Profile, String> {
    let data = shared().map_err(|e| e.to_string())?;
    let key_arg = if avatar_key == "custom" { None } else { Some(avatar_key) };
    let profile = profiles::create_profile(data, name, key_arg)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Limite máximo de perfis atingido.".to_owned())?;
    if avatar_key == "custom"
        && let Some(bytes) = custom_bgra_512
    {
        profiles::write_custom_avatar_512(data, &profile.id, bytes)?;
    }
    let _ = try_switch_profile_in_process(&profile.id);
    Ok(profile)
}

/// Imports saves and syncs achievements from `source` directly into the currently active profile.
pub fn import_save_into_active_profile(source: &saves_import::SaveSource) -> Result<saves_import::ImportSummary, String> {
    let dst_data = save_share::data().ok_or_else(|| "pasta de saves do perfil ainda nao iniciada".to_owned())?;
    saves_import::import_from_source(source, &dst_data).map_err(|e| format!("falha ao importar saves: {e}"))
}

pub fn pick_custom_avatar_preview() -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
    let Some(bytes_512) = profiles::pick_and_decode_custom_avatar()? else {
        return Ok(None);
    };
    let preview_256 = profiles::downsample_512_to_256(&bytes_512);
    Ok(Some((bytes_512, preview_256)))
}

pub fn preset_avatar_pixels_256(key: &str) -> Option<Vec<u8>> {
    profiles::preset_pixels_256(key)
}

pub fn set_profile_avatar(id: &str, key: &str) -> std::io::Result<()> {
    profiles::set_avatar(shared()?, id, key)
}

pub fn choose_custom_profile_avatar(id: &str) -> Result<bool, String> {
    let data = shared().map_err(|e| e.to_string())?;
    profiles::choose_custom_avatar(data, id)
}

/// Whether `profile_id` currently has a saved game on disk (excluding standalone settings containers).
pub(crate) fn has_game_save(id: &str) -> bool {
    let Some(base) = profiles::data_folder().or_else(|| SHARED.get().cloned()) else {
        return false;
    };
    save_share::folder_has_game_save(&profiles::folder(&base, id))
}

/// Starts the game again with this profile.
pub fn switch_profile(id: &str) -> Result<(), String> {
    let target = all_profiles().into_iter().find(|p| p.id == id).ok_or_else(|| format!("there is no profile {id}"))?;
    if let Ok(data) = shared() {
        let _ = profiles::remember(data, &target.id);
    }
    crate::panels::show_restart_curtain(Some(&target.name));
    system::again(vec![(PROFILE, target.id)], Vec::new());
    Ok(())
}

/// Switches to `id` instantaneously in-process before campaign saves/world are active (`Ok(true)`).
/// Returns `Ok(false)` without restarting when campaign saves or the world are already loaded.
pub fn try_switch_profile_in_process(id: &str) -> Result<bool, String> {
    let all = all_profiles();
    let target = all.iter().find(|p| p.id == id).cloned().ok_or_else(|| format!("there is no profile {id}"))?;
    if system::campaign_save_active() || crate::render::frames::world_drawn() {
        tracing::info!(
            "profile: in-process switch deferred to restart for {} ({}) (campaign_active={}, world_drawn={})",
            target.name,
            target.id,
            system::campaign_save_active(),
            crate::render::frames::world_drawn()
        );
        return Ok(false);
    }
    let data = shared().map_err(|e| e.to_string())?;
    let _ = profiles::remember(data, &target.id);
    let own = profiles::folder(data, &target.id);
    system::set_profile_dirs(&own)?;
    profiles::set_active(data, target.clone());
    if let Some(said) = save_share::switch_active(&own) {
        tracing::info!("{said}");
    }
    tracing::info!("profile: switched live in-process to {} ({})", target.name, target.id);
    Ok(true)
}

/// Whether saves can be imported/modified directly in-process without restarting the game.
pub(crate) fn can_modify_saves_live() -> bool {
    !system::campaign_save_active() && !crate::render::frames::world_drawn()
}

/// Re-applies active profile save/storage directory pointers cleanly in-process.
pub(crate) fn refresh_active_profile_dirs() -> Result<(), String> {
    let data = shared().map_err(|e| e.to_string())?;
    let active = profiles::active().ok_or_else(|| "nenhum perfil ativo".to_owned())?;
    let own = profiles::folder(data, &active.id);
    system::set_profile_dirs(&own)?;
    let _ = save_share::switch_active(&own);
    Ok(())
}

/// Switches to `id` instantaneously in-process before campaign saves mount (returning `Ok(true)`),
/// showing a fullscreen transition canvas and restarting only if gameplay/saves have already loaded.
pub fn switch_profile_live(id: &str) -> Result<bool, String> {
    if try_switch_profile_in_process(id)? {
        return Ok(true);
    }
    switch_profile(id)?;
    Ok(false)
}

fn shared() -> std::io::Result<&'static Path> {
    SHARED.get().map(PathBuf::as_path).ok_or_else(|| std::io::Error::other("the game has not begun"))
}

// ---- Saves -------------------------------------------------------------------------------------------------------------------------------

fn save_folders() -> std::io::Result<(PathBuf, PathBuf)> {
    save_share::data().zip(save_share::share()).ok_or_else(|| std::io::Error::other("the game has not begun"))
}

/// The save of the profile that plays, in a new zip in `Saves` beside the game's program. (What the game handed in is on disk first.)
pub fn export_save() -> std::io::Result<PathBuf> {
    const AT_MOST: Duration = Duration::from_secs(5);
    let (data, share) = save_folders()?;
    if !system::saves_settle(AT_MOST) {
        return Err(std::io::Error::other("the game is still saving"));
    }
    save_share::export(&data, &share, &format!("save {}", save_share::stamp()))
}

/// What [`import_save`] can take, the newest first.
pub fn saves_to_import() -> Vec<String> {
    save_share::share().map(|share| save_share::exports(&share)).unwrap_or_default()
}

/// Has the save `name` of `Saves` wait for the next start, which puts the one it replaces into a zip first. Behind a yes [`restart`] is next: what
/// the game saves until then is in that zip only.
pub fn import_save(name: &str, sure: bool) -> std::io::Result<Done> {
    let (data, share) = save_folders()?;
    import(&data, &share, name, sure)
}

fn import(data: &Path, share: &Path, name: &str, sure: bool) -> std::io::Result<Done> {
    if !saves_to(share, name) {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{name} is not in {}", share.display())));
    }
    if !sure && has_a_save(data) {
        return Ok(Done::AsksFirst("This save takes the place of the one you have. That one is zipped into the Saves folder first."));
    }
    save_share::stage(data, share, name)?;
    tracing::info!("the save {name} takes the place of the one there is at the next start");
    Ok(Done::Yes)
}

/// (Only what is offered: a name is no path to somewhere else.)
fn saves_to(share: &Path, name: &str) -> bool {
    save_share::exports(share).iter().any(|n| n == name)
}

/// Whether there is a file in the save's folder.
fn has_a_save(data: &Path) -> bool {
    fn file_in(folder: &Path) -> bool {
        // (A folder that cannot be read may have one.)
        std::fs::read_dir(folder).map_or_else(|e| e.kind() != std::io::ErrorKind::NotFound, |all| all.flatten().any(|e| e.path().is_file() || file_in(&e.path())))
    }
    file_in(&data.join("saves"))
}

// ---- Logs --------------------------------------------------------------------------------------------------------------------------------

/// The logs and settings in a new zip in Darner's folder `logs`, with the player's name left out of paths.
pub fn zip_logs() -> std::io::Result<PathBuf> {
    let data = shared()?;
    let of = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = of("DARNER_HOME").or_else(|| Some(of("LOCALAPPDATA")?.join("darner")));
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("logs")));
    let mut logs: Vec<_> = home.iter().map(|home| ("logs", home.join("logs"))).chain(beside.map(|at| ("logs-beside-the-game", at))).collect();
    let keys = home.as_deref().map(logs::keys).unwrap_or_default();
    let to = home.map_or_else(|| data.to_owned(), |home| home.join("logs"));
    let mut files = vec![("settings.ini", data.join("settings.ini")), ("crashes.log", data.join("crashes.log"))];
    files.extend(darner_input::mnk::bindings_path().map(|path| ("bindings.ini", path)));
    files.extend(darner_input::controls_ini_path().map(|path| ("controls.ini", path)));
    files.extend(keys.iter().map(|(name, path)| (name.as_str(), path.clone())));
    files.extend(of("DARNER_LOG_FILE").filter(|own| logs.iter().all(|(_, folder)| own.parent() != Some(folder))).map(|own| ("this-run.log", own)));
    logs.retain(|(_, folder)| folder.is_dir());
    logs::collect(&logs, &files, &to, &save_share::stamp().replace(' ', "_"), save_share::dos_now())
}

// ---- The end, and anew -------------------------------------------------------------------------------------------------------------------

/// The game ends as if its window were closed: it is told, and what it handed in to be saved is on disk before it is gone. (Every setting is written
/// as it is changed.)
pub fn save_and_quit() {
    system::end("the player leaves by the menu");
}

/// The same, and it begins again with the profile that plays now.
pub fn restart() {
    system::again(Vec::new(), Vec::new());
}

/// Begins again, and looks before play whether every pipeline is there for this card and its driver; those that are not are compiled.
pub fn preload_and_restart() {
    system::again(vec![(crate::render::ANEW, "look".to_owned())], Vec::new());
}

/// Begins again without the pipelines compiled for this card, which are then all compiled anew. (The programs and lists they are made of stay.)
pub fn clear_shaders_and_restart(sure: bool) -> Done {
    if !sure {
        return Done::AsksFirst("Every shader is compiled again before the game starts. That takes many minutes.");
    }
    system::again(vec![(crate::render::ANEW, "clear".to_owned())], Vec::new());
    Done::Yes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_that_is_there_is_not_replaced_without_a_yes() {
        let at = std::env::temp_dir().join(format!("larp-player-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let (data, share) = (at.join("data"), at.join("share"));
        let put = |path: PathBuf, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        put(share.join("theirs/saves/a/0"), "theirs");
        // Nothing to lose.
        std::fs::create_dir_all(data.join("saves/a")).unwrap();
        assert!(!has_a_save(&data) && !has_a_save(&at.join("nowhere")));
        assert_eq!(import(&data, &share, "theirs", false).unwrap(), Done::Yes);
        std::fs::remove_dir_all(data.join("import-pending")).unwrap();
        put(data.join("saves/a/0"), "mine");
        assert!(matches!(import(&data, &share, "theirs", false).unwrap(), Done::AsksFirst(_)));
        assert!(!save_share::staged(&data));
        assert_eq!(import(&data, &share, "theirs", true).unwrap(), Done::Yes);
        assert!(save_share::staged(&data) && std::fs::read_to_string(data.join("saves/a/0")).unwrap() == "mine");
        assert!(import(&data, &share, r"..\data", true).is_err());
        std::fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn live_profile_switch_updates_dirs_and_persists_choice() {
        let _profile_lock = system::test_profile_lock();
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                system::clear_profile_dirs_for_test();
            }
        }
        let _reset = Reset;
        let at = std::env::temp_dir().join(format!("larp-live-prof-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        let p2 = profiles::add(&at).unwrap().unwrap();
        profiles::remember(&at, &p2.id).unwrap();
        assert_eq!(profiles::remembered(&at).as_deref(), Some(p2.id.as_str()));

        let own_p2 = profiles::folder(&at, &p2.id);
        system::set_profile_dirs(&own_p2).unwrap();
        assert_eq!(system::active_saves(), own_p2.join("saves"));
        assert_eq!(system::active_storage(), own_p2.join("storage"));
        assert!(own_p2.join("temp").is_dir());

        // Switching live in-process via SHARED + set_profile_dirs succeeds without restart before campaign launch.
        let _ = SHARED.set(at.clone());
        if SHARED.get() == Some(&at) {
            assert_eq!(try_switch_profile_in_process(&p2.id), Ok(true));
        }

        drop(_reset);
        std::fs::remove_dir_all(&at).unwrap();
    }
}
