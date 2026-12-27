//! Single-instance guard for the desktop UI.
//!
//! Two UI instances would both spawn/fight over the engine and rewrite
//! the same config. The first instance holds a lock file (with its pid)
//! beside the user config; a second launch writes a "show" request and
//! exits, and the first instance polls for that request and brings its
//! window forward. A stale lock (dead pid, e.g. after a crash) is taken
//! over. No new dependency: the official single-instance plugin line
//! compatible with this project's Rust version could not be proven.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

fn lock_path() -> PathBuf {
    super::user_config_path().with_file_name("ui-instance.lock")
}

fn show_path() -> PathBuf {
    super::user_config_path().with_file_name("ui-instance.show")
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    pid != 0 && fs::metadata(format!("/proc/{pid}")).is_ok()
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }
    // PROCESS_QUERY_LIMITED_INFORMATION
    let handle = unsafe { OpenProcess(0x1000, 0, pid) };
    if handle.is_null() {
        return false;
    }
    unsafe { CloseHandle(handle) };
    true
}

#[cfg(not(any(unix, windows)))]
fn pid_alive(_pid: u32) -> bool {
    false
}

/// Release our lock on clean exit/handoff (only if it is still ours).
pub fn release() {
    let lock = lock_path();
    if let Ok(raw) = fs::read_to_string(&lock) {
        if raw.trim().parse::<u32>().ok() == Some(std::process::id()) {
            let _ = fs::remove_file(&lock);
        }
    }
}

/// Returns true when this process is the primary instance. When another
/// live instance exists, asks it to show its window and returns false.
/// With `handoff_parent` (elevated relaunch), wait for that parent to
/// exit and take over instead of showing its non-elevated window.
pub fn acquire(handoff_parent: Option<u32>) -> bool {
    if let Some(parent) = handoff_parent {
        for _ in 0..150 {
            let owner = fs::read_to_string(lock_path())
                .ok()
                .and_then(|raw| raw.trim().parse::<u32>().ok());
            match owner {
                Some(pid) if pid == parent && pid_alive(pid) => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                _ => break,
            }
        }
    }
    let lock = lock_path();
    if let Some(parent) = lock.parent() {
        let _ = fs::create_dir_all(parent);
    }
    for _ in 0..2 {
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
        {
            Ok(mut file) => {
                let _ = writeln!(file, "{}", std::process::id());
                return true;
            }
            Err(_) => {
                let mut owner = fs::read_to_string(&lock)
                    .ok()
                    .and_then(|raw| raw.trim().parse::<u32>().ok());
                for _ in 0..5 {
                    if owner.is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                    owner = fs::read_to_string(&lock)
                        .ok()
                        .and_then(|raw| raw.trim().parse::<u32>().ok());
                }
                match owner {
                    Some(pid) if pid != std::process::id() && pid_alive(pid) => {
                        // Ask the running instance to come forward.
                        let _ = fs::write(show_path(), b"show");
                        return false;
                    }
                    _ => {
                        // Stale or unreadable lock: take over.
                        let _ = fs::remove_file(&lock);
                    }
                }
            }
        }
    }
    // Could not take the lock after retries; run anyway rather than
    // leaving the user with no window at all.
    true
}

/// Poll for show requests from later launches and bring the window up.
pub fn watch_show_requests(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        use tauri::Manager;
        let path = show_path();
        let mut seen: Option<SystemTime> = fs::metadata(&path).and_then(|m| m.modified()).ok();
        loop {
            std::thread::sleep(Duration::from_millis(700));
            let modified = fs::metadata(&path).and_then(|m| m.modified()).ok();
            if modified.is_some() && modified != seen {
                seen = modified;
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_pid_is_alive_and_zero_is_not() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
    }
}
