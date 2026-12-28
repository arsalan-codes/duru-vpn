//! Windows in-app update: run the downloaded Inno Setup `Setup.exe`
//! silently, in place, and relaunch afterwards.
//!
//! The previous flow spawned the installer with no arguments and exited
//! the app 900 ms later. That showed the full wizard (defaulting to an
//! all-users Program Files install, even for per-user and portable
//! users), never relaunched reliably, and — worst — if the user
//! declined the UAC or SmartScreen prompt the app was already gone with
//! no error shown.
//!
//! Now: detect how this copy was installed (Inno's uninstall registry
//! entry vs. the running exe's folder), pass explicit silent-upgrade
//! flags for that mode and folder, stay alive while Setup runs so a
//! declined prompt or a failed install surfaces as an error, and let
//! Setup's Restart Manager close us (the close-to-tray handler stands
//! down while `update_installing` is set) so our files unlock. Setup
//! relaunches the new build via the `/RELAUNCH=1` run entry in
//! installer.iss. Settings live in the user profile and are never
//! touched by the installer, in any mode.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// True while Setup.exe is running: the window-close handler must let
/// Restart Manager actually close the app instead of hiding to tray.
static UPDATE_INSTALLING: AtomicBool = AtomicBool::new(false);

pub fn update_installing() -> bool {
    UPDATE_INSTALLING.load(Ordering::SeqCst)
}

fn set_update_installing(value: bool) {
    UPDATE_INSTALLING.store(value, Ordering::SeqCst);
}

/// How this copy of the app got onto the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMode {
    /// Installed for all users (Program Files); Setup needs UAC.
    AllUsers,
    /// Installed for this user only; Setup needs no elevation.
    CurrentUser,
    /// Portable ZIP (or unknown): no matching uninstall entry. Setup
    /// installs per-user into the current folder, converting this copy
    /// to an installed one in place instead of creating a second copy
    /// in Program Files and leaving this folder stale.
    Portable,
}

/// Compare folders the Windows way: case-insensitive, either slash,
/// no trailing slash, no `\\?\` verbatim prefix.
fn normalize_dir(dir: &str) -> String {
    let dir = dir.strip_prefix(r"\\?\").unwrap_or(dir);
    dir.replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// Decide the upgrade mode + target folder from the running exe's
/// folder and Inno's recorded install locations (HKLM / HKCU).
pub fn decide(
    exe_dir: &str,
    all_users_dir: Option<&str>,
    current_user_dir: Option<&str>,
) -> (InstallMode, String) {
    let exe = normalize_dir(exe_dir);
    if all_users_dir.is_some_and(|dir| normalize_dir(dir) == exe) {
        (InstallMode::AllUsers, exe_dir.to_owned())
    } else if current_user_dir.is_some_and(|dir| normalize_dir(dir) == exe) {
        (InstallMode::CurrentUser, exe_dir.to_owned())
    } else {
        (InstallMode::Portable, exe_dir.to_owned())
    }
}

/// Silent in-place upgrade flags for Inno Setup. `/RELAUNCH=1` is read
/// by installer.iss to relaunch the app after a silent install (the
/// interactive post-install checkbox is `skipifsilent`).
pub fn installer_args(mode: InstallMode, dir: &str, log: &Path) -> Vec<String> {
    vec![
        "/VERYSILENT".into(),
        "/SUPPRESSMSGBOXES".into(),
        "/NORESTART".into(),
        "/CLOSEAPPLICATIONS".into(),
        "/FORCECLOSEAPPLICATIONS".into(),
        match mode {
            InstallMode::AllUsers => "/ALLUSERS".into(),
            InstallMode::CurrentUser | InstallMode::Portable => "/CURRENTUSER".into(),
        },
        format!("/DIR={dir}"),
        "/RELAUNCH=1".into(),
        format!("/LOG={}", log.display()),
    ]
}

/// Inno's uninstall key for our fixed AppId (see installer.iss; never
/// change either side alone).
#[cfg(windows)]
const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{0CF32AF6-A733-431E-91B3-605D0BEA5D3D}_is1";

#[cfg(windows)]
fn registry_install_dir(hive: windows_sys::Win32::System::Registry::HKEY) -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        HKEY, KEY_READ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    for key_path in [
        UNINSTALL_KEY.to_owned(),
        // 32-bit view fallback, in case an older installer registered there.
        UNINSTALL_KEY.replacen(r"SOFTWARE\", r"SOFTWARE\WOW6432Node\", 1),
    ] {
        let mut key: HKEY = std::ptr::null_mut();
        let opened =
            unsafe { RegOpenKeyExW(hive, wide(&key_path).as_ptr(), 0, KEY_READ, &mut key) };
        if opened != 0 {
            continue;
        }
        // InstallLocation is the standard value; "Inno Setup: App Path"
        // is Inno's own record of the same folder.
        for value_name in ["InstallLocation", "Inno Setup: App Path"] {
            let mut kind = 0u32;
            let mut size = 0u32;
            let name = wide(value_name);
            let sized = unsafe {
                RegQueryValueExW(
                    key,
                    name.as_ptr(),
                    std::ptr::null(),
                    &mut kind,
                    std::ptr::null_mut(),
                    &mut size,
                )
            };
            if sized != 0 || kind != REG_SZ || size < 2 {
                continue;
            }
            let mut buf = vec![0u8; size as usize];
            let read = unsafe {
                RegQueryValueExW(
                    key,
                    name.as_ptr(),
                    std::ptr::null(),
                    &mut kind,
                    buf.as_mut_ptr(),
                    &mut size,
                )
            };
            if read != 0 {
                continue;
            }
            let units: Vec<u16> = buf[..size as usize]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .take_while(|unit| *unit != 0)
                .collect();
            let value = String::from_utf16_lossy(&units);
            if !value.trim().is_empty() {
                unsafe { RegCloseKey(key) };
                return Some(value);
            }
        }
        unsafe { RegCloseKey(key) };
    }
    None
}

/// Detect the install mode of the running copy (Windows only).
#[cfg(windows)]
pub fn detect() -> (InstallMode, String) {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_string_lossy().into_owned()))
        .unwrap_or_default();
    decide(
        &exe_dir,
        registry_install_dir(HKEY_LOCAL_MACHINE).as_deref(),
        registry_install_dir(HKEY_CURRENT_USER).as_deref(),
    )
}

/// Run Setup.exe silently and wait for it. Blocking; call from a
/// blocking thread. The app stays alive during the wait: Setup closes
/// it via Restart Manager once elevation is granted and files must be
/// replaced, and if the user declines UAC/SmartScreen (or Setup fails)
/// the error returns to the UI instead of the app vanishing.
///
/// On success the caller should exit promptly: Setup has already
/// relaunched the new build, and this old process must not hold the
/// single-instance lock against it.
#[cfg(windows)]
pub fn run_installer(setup: &Path, log: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let (mode, dir) = detect();
    if dir.is_empty() {
        return Err("Could not find the Duru VPN install folder.".into());
    }
    set_update_installing(true);
    // Free the single-instance lock before Setup relaunches the new
    // build, or the new copy would see this process as the owner,
    // ask it to show its window, and exit.
    super::single_instance::release();
    let result = std::process::Command::new(setup)
        .args(installer_args(mode, &dir, log))
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match result {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => {
            set_update_installing(false);
            // Take the lock back; we are staying alive after all.
            let _ = super::single_instance::acquire(None);
            Err(format!(
                "The update installer did not finish (exit code {}). If Windows asked for administrator approval or showed a SmartScreen warning, approve it and try again — the verified download is kept, so retrying will not download it again. Installer log: {}",
                status.code().unwrap_or(-1),
                log.display()
            ))
        }
        Err(err) => {
            set_update_installing(false);
            let _ = super::single_instance::acquire(None);
            Err(format!(
                "Could not start the update installer ({err}). If Windows SmartScreen blocked it, choose More info, then Run anyway, and try again."
            ))
        }
    }
}

/// Path of the installer log inside the updates folder.
pub fn log_path(updates_dir: &Path) -> PathBuf {
    updates_dir.join("setup-update.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_matches_registry_install_locations() {
        let pf = r"C:\Program Files\Duru VPN";
        assert_eq!(
            decide(pf, Some(r"C:\Program Files\Duru VPN\"), None).0,
            InstallMode::AllUsers
        );
        // Case and slash differences still match.
        assert_eq!(
            decide(r"c:/program files/duru vpn", Some(pf), None).0,
            InstallMode::AllUsers
        );
        let local = r"C:\Users\a\AppData\Local\Programs\Duru VPN";
        assert_eq!(
            decide(local, Some(pf), Some(local)).0,
            InstallMode::CurrentUser
        );
        // Portable copy next to an installed one updates in place,
        // per-user, instead of touching the Program Files install.
        let portable = r"D:\Apps\DuruVPN";
        assert_eq!(
            decide(portable, Some(pf), Some(local)),
            (InstallMode::Portable, portable.to_owned())
        );
        assert_eq!(decide(portable, None, None).0, InstallMode::Portable);
    }

    #[test]
    fn installer_args_are_silent_in_place_and_relaunch() {
        let log = Path::new(r"C:\cache\updates\setup-update.log");
        let all = installer_args(InstallMode::AllUsers, r"C:\Program Files\Duru VPN", log);
        assert!(all.iter().any(|a| a == "/VERYSILENT"));
        assert!(all.iter().any(|a| a == "/ALLUSERS"));
        assert!(all.iter().any(|a| a == r"/DIR=C:\Program Files\Duru VPN"));
        assert!(all.iter().any(|a| a == "/RELAUNCH=1"));
        assert!(all.iter().any(|a| a == "/NORESTART"));
        let portable = installer_args(InstallMode::Portable, r"D:\Apps\DuruVPN", log);
        assert!(portable.iter().any(|a| a == "/CURRENTUSER"));
        assert!(!portable.iter().any(|a| a == "/ALLUSERS"));
    }
}
