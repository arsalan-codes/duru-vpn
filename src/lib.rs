//! Duru VPN library: the configuration and the Tor engine, shared by the CLI
//! binary, the desktop backend and the Android app.

pub mod cli;
pub mod config;
pub mod engine;
pub mod pt_launch;

/// Windows files inherit the ACL of the user's profile directory.
pub fn private_file() -> std::fs::OpenOptions {
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}
