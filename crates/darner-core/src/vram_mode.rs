//! "Modo VRAM" (inspired by `OSPDavid/modo-vram`, MIT): optionally closes `explorer.exe`
//! and Windows shell UI components while the game runs to reclaim desktop/shell VRAM, and
//! guarantees restoration on toggle off, normal exit, settings restart, or unexpected termination.

use std::path::{Path, PathBuf};

/// Windows shell UI helper executables closed alongside `explorer.exe` when VRAM Mode is enabled.
pub const SHELL_PROCESSES: &[&str] = &[
    "StartMenuExperienceHost.exe",
    "SearchHost.exe",
    "SearchApp.exe",
    "ShellExperienceHost.exe",
    "ShellHost.exe",
    "Widgets.exe",
    "WidgetService.exe",
    "TextInputHost.exe",
];

fn sentinel_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|v| !v.is_empty())
                .map(|p| PathBuf::from(p).join("AppData").join("Local"))
        })?;
    Some(local.join("darner").join("vram-mode-shell.lock"))
}

fn encode_lock(pid: u32, session_id: u32) -> String {
    format!("{pid}\n{session_id}\n")
}

fn decode_lock(raw: &str) -> Option<(u32, u32)> {
    let mut lines = raw.lines().map(str::trim).filter(|l| !l.is_empty());
    let pid: u32 = lines.next()?.parse().ok()?;
    let session_id: u32 = lines.next()?.parse().ok()?;
    Some((pid, session_id))
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: isize = -1;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const STILL_ACTIVE: u32 = 259;

    #[repr(C)]
    #[allow(non_snake_case)]
    pub(super) struct ProcessEntry32W {
        pub dwSize: u32,
        pub cntUsage: u32,
        pub th32ProcessID: u32,
        pub th32DefaultHeapID: usize,
        pub th32ModuleID: u32,
        pub cntThreads: u32,
        pub th32ParentProcessID: u32,
        pub pcPriClassBase: i32,
        pub dwFlags: u32,
        pub szExeFile: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn ProcessIdToSessionId(dwProcessId: u32, pSessionId: *mut u32) -> i32;
        fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> isize;
        fn Process32FirstW(hSnapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(hSnapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> isize;
        fn TerminateProcess(hProcess: isize, uExitCode: u32) -> i32;
        fn GetExitCodeProcess(hProcess: isize, lpExitCode: *mut u32) -> i32;
        fn WaitForSingleObject(hHandle: isize, dwMilliseconds: u32) -> u32;
        fn CloseHandle(hObject: isize) -> i32;
    }

    fn session_of(pid: u32) -> Option<u32> {
        let mut sid = 0u32;
        // SAFETY: valid pointer to stack u32.
        (unsafe { ProcessIdToSessionId(pid, &mut sid) } != 0).then_some(sid)
    }

    pub(super) fn current_session_id() -> u32 {
        // SAFETY: no arguments.
        let pid = unsafe { GetCurrentProcessId() };
        session_of(pid).unwrap_or(0)
    }

    fn matching_pids_in_session(names: &[&str], target_session: u32) -> Vec<u32> {
        let mut pids = Vec::new();
        // SAFETY: snapshot of process table.
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE || snap == 0 {
            return pids;
        }
        let mut entry = ProcessEntry32W {
            dwSize: std::mem::size_of::<ProcessEntry32W>() as u32,
            cntUsage: 0,
            th32ProcessID: 0,
            th32DefaultHeapID: 0,
            th32ModuleID: 0,
            cntThreads: 0,
            th32ParentProcessID: 0,
            pcPriClassBase: 0,
            dwFlags: 0,
            szExeFile: [0; 260],
        };
        // SAFETY: properly sized ProcessEntry32W on stack.
        let mut ok = unsafe { Process32FirstW(snap, &mut entry) } != 0;
        while ok {
            let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let exe = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if names.iter().any(|n| exe.eq_ignore_ascii_case(n))
                && session_of(entry.th32ProcessID) == Some(target_session)
            {
                pids.push(entry.th32ProcessID);
            }
            // SAFETY: enumerating next snapshot entry.
            ok = unsafe { Process32NextW(snap, &mut entry) } != 0;
        }
        // SAFETY: valid snapshot handle.
        unsafe { CloseHandle(snap) };
        pids
    }

    pub(super) fn explorer_running(session_id: u32) -> bool {
        !matching_pids_in_session(&["explorer.exe"], session_id).is_empty()
    }

    pub(super) fn process_alive(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        // SAFETY: querying process exit status.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h == 0 || h == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut code = 0u32;
        // SAFETY: valid handle & stack u32.
        let ok = unsafe { GetExitCodeProcess(h, &mut code) } != 0;
        unsafe { CloseHandle(h) };
        ok && code == STILL_ACTIVE
    }

    pub(super) fn wait_step_if_alive(pid: u32, millis: u32) -> bool {
        if pid == 0 {
            return false;
        }
        // SAFETY: wait handle on active process.
        let h = unsafe { OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h == 0 || h == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut code = 0u32;
        let active = unsafe { GetExitCodeProcess(h, &mut code) } != 0 && code == STILL_ACTIVE;
        if active {
            unsafe { WaitForSingleObject(h, millis) };
        }
        let _unused: *const c_void = std::ptr::null();
        let _ = _unused;
        unsafe { CloseHandle(h) };
        active
    }

    pub(super) fn kill_shell_ui(session_id: u32) {
        // Use taskkill.exe for explorer.exe so Windows Shell AutoRestartShell does not immediately respawn it.
        let _ = Command::new("taskkill.exe")
            .args(["/F", "/IM", "explorer.exe", "/FI", &format!("SESSION eq {session_id}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output();

        let self_pid = std::process::id();
        for pid in matching_pids_in_session(SHELL_PROCESSES, session_id) {
            if pid == self_pid {
                continue;
            }
            // SAFETY: terminating desktop shell UI helper processes in our own session.
            let h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
            if h != 0 && h != INVALID_HANDLE_VALUE {
                unsafe {
                    TerminateProcess(h, 0);
                    CloseHandle(h);
                }
            }
        }
    }

    pub(super) fn spawn_explorer() {
        let _ = Command::new("explorer.exe")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

#[cfg(not(windows))]
mod imp {
    pub(super) fn current_session_id() -> u32 { 0 }
    pub(super) fn explorer_running(_: u32) -> bool { false }
    pub(super) fn process_alive(_: u32) -> bool { false }
    pub(super) fn wait_step_if_alive(_: u32, _: u32) -> bool { false }
    pub(super) fn kill_shell_ui(_: u32) {}
    pub(super) fn spawn_explorer() {}
}

fn write_lock(path: &Path, pid: u32, session_id: u32) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, encode_lock(pid, session_id));
}

/// Closes `explorer.exe` and desktop shell UI components to free VRAM while playing.
pub fn suspend_for_game() {
    if cfg!(test) {
        return;
    }
    let session = imp::current_session_id();
    let Some(lock) = sentinel_path() else {
        imp::kill_shell_ui(session);
        return;
    };
    if !lock.exists() && imp::explorer_running(session) {
        write_lock(&lock, std::process::id(), session);
    }
    imp::kill_shell_ui(session);
}

/// Re-opens `explorer.exe` if Modo VRAM previously suspended it and removes the session lock.
pub fn restore_if_suspended() {
    if cfg!(test) {
        return;
    }
    let Some(lock) = sentinel_path() else {
        return;
    };
    let Ok(raw) = std::fs::read_to_string(&lock) else {
        return;
    };
    let session = decode_lock(&raw).map_or_else(imp::current_session_id, |(_, s)| s);
    let _ = std::fs::remove_file(&lock);
    if !imp::explorer_running(session) {
        imp::spawn_explorer();
    }
}

/// Transfers ownership of the active Modo VRAM lock to a restarted child process PID.
pub fn transfer_owner(new_pid: u32) {
    if cfg!(test) || new_pid == 0 {
        return;
    }
    let Some(lock) = sentinel_path() else {
        return;
    };
    let Ok(raw) = std::fs::read_to_string(&lock) else {
        return;
    };
    let session = decode_lock(&raw).map_or_else(imp::current_session_id, |(_, s)| s);
    write_lock(&lock, new_pid, session);
}

/// Restores the Windows desktop only if the recorded owner PID has already terminated.
pub fn restore_if_owner_dead() {
    if cfg!(test) {
        return;
    }
    let Some(lock) = sentinel_path() else {
        return;
    };
    let Ok(raw) = std::fs::read_to_string(&lock) else {
        return;
    };
    if let Some((pid, _)) = decode_lock(&raw)
        && imp::process_alive(pid)
    {
        return;
    }
    restore_if_suspended();
}

/// Waits while a transferred restart owner process remains alive, then restores `explorer.exe`.
pub fn wait_if_owner_alive_then_restore() {
    if cfg!(test) {
        return;
    }
    let Some(lock) = sentinel_path() else {
        return;
    };
    loop {
        let Ok(raw) = std::fs::read_to_string(&lock) else {
            return;
        };
        let Some((pid, _)) = decode_lock(&raw) else {
            break;
        };
        if !imp::wait_step_if_alive(pid, 500) {
            break;
        }
    }
    restore_if_suspended();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_roundtrip_parses_pid_and_session() {
        let encoded = encode_lock(4242, 1);
        assert_eq!(decode_lock(&encoded), Some((4242, 1)));
        assert_eq!(decode_lock(""), None);
        assert_eq!(decode_lock("abc\n1"), None);
    }

    #[cfg(windows)]
    #[test]
    fn process_entry_matches_win64_abi_size() {
        assert_eq!(std::mem::size_of::<imp::ProcessEntry32W>(), 568);
        assert!(SHELL_PROCESSES.contains(&"StartMenuExperienceHost.exe"));
        assert!(SHELL_PROCESSES.contains(&"Widgets.exe"));
    }
}
