//! Windows UAC elevation for the System Tunnel.
//!
//! The TUN front-end (sing-box/Wintun) needs an elevated token. Instead
//! of failing with "restart as administrator" (0.9.13 behaviour, which
//! the single-instance guard could even defeat by resurfacing the old
//! non-elevated window), pressing Connect with TUN on relaunches the
//! whole UI elevated via `ShellExecuteExW` verb `runas`. Elevating the
//! whole UI — not only the core — keeps the stdout pipe, the
//! kill-on-close Job and the ability to stop the core. The prompt only
//! ever appears on an explicit Connect/Reconnect action, never on app
//! launch, and declining leaves the current state untouched.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// Pure decision: prompt only on Windows, TUN on, not yet elevated.
pub fn needs_elevation(is_windows: bool, tun_enabled: bool, elevated: bool) -> bool {
    is_windows && tun_enabled && !elevated
}

/// Set by the elevated child so the frontend auto-connects once.
pub static AUTO_CONNECT: AtomicBool = AtomicBool::new(false);

static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// Quote one argument per CommandLineToArgvW rules.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

#[derive(Debug, Default, PartialEq)]
pub struct Handoff {
    pub parent_pid: Option<u32>,
    pub config: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub xdg_config: Option<PathBuf>,
    pub xdg_data: Option<PathBuf>,
    pub xdg_cache: Option<PathBuf>,
}

/// Parse the elevated-relaunch arguments. Unknown/invalid pieces are
/// ignored; paths are only honoured when they exist.
pub fn parse_handoff(args: &[String]) -> Option<Handoff> {
    if !args.iter().any(|a| a == "--duru-elevated-connect") {
        return None;
    }
    let mut handoff = Handoff::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let value = match arg.as_str() {
            "--duru-parent-pid" | "--duru-config" | "--duru-localappdata"
            | "--duru-xdg-config" | "--duru-xdg-data" | "--duru-xdg-cache" => {
                iter.next().cloned()
            }
            _ => None,
        };
        let Some(value) = value else { continue };
        match arg.as_str() {
            "--duru-parent-pid" => handoff.parent_pid = value.parse().ok(),
            "--duru-config" => {
                let path = PathBuf::from(value);
                if path.exists() {
                    handoff.config = Some(path);
                }
            }
            "--duru-localappdata" => {
                let path = PathBuf::from(value);
                if path.is_dir() {
                    handoff.local_app_data = Some(path);
                }
            }
            "--duru-xdg-config" => handoff.xdg_config = Some(PathBuf::from(value)),
            "--duru-xdg-data" => handoff.xdg_data = Some(PathBuf::from(value)),
            "--duru-xdg-cache" => handoff.xdg_cache = Some(PathBuf::from(value)),
            _ => {}
        }
    }
    Some(handoff)
}

/// Apply a handoff before anything reads paths, so config/status/data
/// stay in the original user's profile even when UAC used different
/// administrator credentials. Returns the parent pid to wait for.
pub fn apply_handoff() -> Option<u32> {
    let args: Vec<String> = std::env::args().collect();
    let handoff = parse_handoff(&args)?;
    if let Some(path) = &handoff.local_app_data {
        std::env::set_var("LOCALAPPDATA", path);
    }
    if let Some(path) = &handoff.xdg_config {
        std::env::set_var("XDG_CONFIG_HOME", path);
    }
    if let Some(path) = &handoff.xdg_data {
        std::env::set_var("XDG_DATA_HOME", path);
    }
    if let Some(path) = &handoff.xdg_cache {
        std::env::set_var("XDG_CACHE_HOME", path);
    }
    if let Some(path) = &handoff.config {
        std::env::set_var("DURU_VPN_CONFIG", path);
    }
    AUTO_CONNECT.store(true, Ordering::SeqCst);
    handoff.parent_pid
}

pub enum ElevateOutcome {
    /// Elevated child is running; caller should stop and exit.
    Relaunched,
    /// User declined the UAC prompt; stay exactly as we are.
    Declined,
    Failed(String),
}

/// Relaunch this UI elevated, carrying the config/profile paths.
/// Windows-only; other platforms report failure (never called there).
#[cfg(windows)]
pub fn relaunch_elevated(config: &std::path::Path) -> ElevateOutcome {
    use std::os::windows::ffi::OsStrExt;

    if IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return ElevateOutcome::Failed("admin_launch_failed".to_owned());
    }
    let outcome = relaunch_elevated_inner(config);
    if !matches!(outcome, ElevateOutcome::Relaunched) {
        IN_FLIGHT.store(false, Ordering::SeqCst);
    }
    outcome
}

#[cfg(not(windows))]
pub fn relaunch_elevated(_config: &std::path::Path) -> ElevateOutcome {
    ElevateOutcome::Failed("admin_launch_failed".to_owned())
}

#[cfg(windows)]
fn relaunch_elevated_inner(config: &std::path::Path) -> ElevateOutcome {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Threading::{WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(_) => return ElevateOutcome::Failed("admin_launch_failed".to_owned()),
    };
    let mut params = vec![
        "--duru-elevated-connect".to_owned(),
        "--duru-parent-pid".to_owned(),
        std::process::id().to_string(),
        "--duru-config".to_owned(),
        config.display().to_string(),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        params.push("--duru-localappdata".to_owned());
        params.push(local);
    }
    for (env, flag) in [
        ("XDG_CONFIG_HOME", "--duru-xdg-config"),
        ("XDG_DATA_HOME", "--duru-xdg-data"),
        ("XDG_CACHE_HOME", "--duru-xdg-cache"),
    ] {
        if let Ok(value) = std::env::var(env) {
            params.push(flag.to_owned());
            params.push(value);
        }
    }
    let params = params
        .iter()
        .map(|arg| quote_arg(arg))
        .collect::<Vec<_>>()
        .join(" ");
    let wide = |text: &str| -> Vec<u16> {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let verb = wide("runas");
    let file: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let params_w = wide(&params);
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cwd_w: Vec<u16> = cwd.as_os_str().encode_wide().chain(std::iter::once(0)).collect();

    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params_w.as_ptr();
    info.lpDirectory = cwd_w.as_ptr();
    info.nShow = SW_SHOWNORMAL;
    // Stage timing: the UAC prompt itself dominates this call, and a
    // slow handoff used to be indistinguishable from a TUN hang.
    let shell_started = std::time::Instant::now();
    let ok = unsafe { ShellExecuteExW(&mut info) };
    tracing::info!(
        shell_execute_ms = shell_started.elapsed().as_millis() as u64,
        ok = ok != 0,
        "UAC elevation ShellExecuteExW returned"
    );
    if ok == 0 {
        let error = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        // ERROR_CANCELLED: the user declined the UAC prompt.
        if error == 1223 {
            return ElevateOutcome::Declined;
        }
        return ElevateOutcome::Failed("admin_launch_failed".to_owned());
    }
    // Give the child a moment: if it dies immediately (bad handoff),
    // stay alive and report instead of exiting into nothing. 200ms is
    // enough to catch an instant crash without adding a visible stall
    // to every TUN connect.
    if !info.hProcess.is_null() {
        let wait_started = std::time::Instant::now();
        let waited = unsafe { WaitForSingleObject(info.hProcess, 200) };
        unsafe { windows_sys::Win32::Foundation::CloseHandle(info.hProcess) };
        tracing::info!(
            child_wait_ms = wait_started.elapsed().as_millis() as u64,
            child_exited = waited == 0,
            "UAC elevation child handoff wait finished"
        );
        if waited == 0 {
            return ElevateOutcome::Failed("admin_launch_failed".to_owned());
        }
        let _ = INFINITE;
    }
    ElevateOutcome::Relaunched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_only_for_windows_tun_unelevated() {
        assert!(needs_elevation(true, true, false));
        assert!(!needs_elevation(true, true, true));
        assert!(!needs_elevation(true, false, false));
        assert!(!needs_elevation(false, true, false));
    }

    #[test]
    fn quote_arg_round_trips_spaces_and_trailing_backslash() {
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(
            quote_arg(r"C:\Users\a b\config.toml"),
            r#""C:\Users\a b\config.toml""#
        );
        assert_eq!(quote_arg(r"C:\dir with space\"), r#""C:\dir with space\\""#);
        assert_eq!(quote_arg("پوشه من"), "\"پوشه من\"");
    }

    #[test]
    fn parse_handoff_requires_flag_and_validates_paths() {
        assert!(parse_handoff(&["--other".to_owned()]).is_none());
        let args: Vec<String> = [
            "--duru-elevated-connect",
            "--duru-parent-pid",
            "4242",
            "--duru-config",
            "/definitely/not/here.toml",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let handoff = parse_handoff(&args).unwrap();
        assert_eq!(handoff.parent_pid, Some(4242));
        assert!(handoff.config.is_none());
    }
}
