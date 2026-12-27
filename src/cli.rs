use clap::{Args, Parser, Subcommand};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Config created on first run when no system or repository config exists.
/// Kept identical to the desktop app's template.
pub const DEFAULT_CONFIG: &str = r#"# Duru VPN configuration.
# The desktop app and `duru-vpn core` both read this file.

[tor]
# Independent circuit lanes. 1 = share circuits, 2+ = isolate destinations.
lanes = 4
# "optimistic" replies before the exit stream is confirmed; "strict" waits.
connect_mode = "optimistic"
connect_timeout_s = 20
connect_attempts = 2
request_timeout_s = 20
request_max_retries = 3
prewarm = true
prewarm_target = "example.com:443"
# Prefer Tor exits from one country (ISO 3166-1 alpha-2, e.g. "NL").
# exit_country = "NL"

[socks]
# Loopback is required unless allow_non_loopback is true.
listen = "127.0.0.1:19050"
username = "duru-vpn"
allow_non_loopback = false

[log]
level = "info"
# Log destination hostnames at info level (off for privacy).
log_targets = false

[tun]
# TUN mode routes the system's TCP traffic through Tor. It needs root or
# CAP_NET_ADMIN (`sudo setcap cap_net_admin=ep $(command -v duru-vpn)`).
enabled = false
name = "duru0"
# "virtual" answers DNS locally with fake IPs, so names are resolved at the
# Tor exit and never leak. Other options: "over-tcp" and "direct".
dns = "virtual"
# dns_addr = "9.9.9.9"  # when dns = "over-tcp"
ip_leak_protection = true
bypass_enabled = true
# bypass_services = ["ChatGPT"]  # Android, virtual DNS, exclude mode
# Private/LAN ranges bypass the tunnel and DHCP keeps working.
bypass_lan = true
# Fail-closed nftables kill switch.
kill_switch = true
# Android per-app split tunneling (also edited in Settings -> Bypass).
# "exclude" bypasses the selected apps; "only" routes only the selected apps.
# bypass_mode = "exclude"
# bypass_apps = ["com.example.app"]

[bridges]
# Route through bridges (obfs4, WebTunnel, Snowflake) when Tor is blocked.
enabled = false
# "auto" probes candidates and uses the fastest working ones; "manual" uses
# the bridge you selected in the app.
mode = "auto"
# selected = "Bridge obfs4 192.0.2.1:443 FINGERPRINT cert=... iat-mode=0"
# Also include Tor Browser's built-in bridges as candidates.
include_builtin = true
# Extra bridge lines can be added under [tor] as: bridges = ["Bridge ..."]
# Run `duru-vpn bridges --probe` to probe and rank candidates now.
"#;

#[derive(Parser, Debug)]
#[command(name = "duru-vpn", version, about = "Duru VPN · Multi-engine VPN client")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Run the selected engine and the local SOCKS5 listener in the foreground
    Core(ConfigArgs),
    /// Show the status of the running VPN engine
    Status(StatusArgs),
    /// Validate and print the configuration
    Check(ConfigArgs),
    /// Remove leftover TUN routing and kill switch rules after a crash
    Recover,
    /// List, probe and rank bridges
    Bridges(BridgesArgs),
    /// Internal: run a pluggable transport without a console window
    #[command(hide = true)]
    PtLaunch(PtLaunchArgs),
}

#[derive(Args, Debug)]
pub struct PtLaunchArgs {
    /// The real transport program and its arguments, after `--`
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub program: Vec<std::ffi::OsString>,
}

#[derive(Args, Debug)]
pub struct BridgesArgs {
    /// Path to the configuration file
    #[arg(short, long, env = "DURU_VPN_CONFIG")]
    pub config: Option<PathBuf>,

    /// Probe every candidate now and update the ranking
    #[arg(long)]
    pub probe: bool,

    /// Fetch fresh bridge lines from Tor Project Moat/BridgeDB and Onionoo now
    #[arg(long)]
    pub update: bool,

    /// Refresh and test a daily batch of Tor bridge candidates when due
    #[arg(long, conflicts_with_all = ["probe", "update"])]
    pub daily: bool,

    /// Print machine-readable JSON
    #[arg(long)]
    pub json: bool,
}

impl BridgesArgs {
    pub fn path(&self) -> Result<PathBuf> {
        match &self.config {
            Some(explicit) => Ok(explicit.clone()),
            None => resolve_default_config(),
        }
    }
}

#[derive(Args, Debug)]
pub struct ConfigArgs {
    /// Path to the configuration file
    #[arg(short, long, env = "DURU_VPN_CONFIG")]
    pub config: Option<PathBuf>,

    /// Force TUN mode on (overrides [tun] enabled)
    #[arg(long, conflicts_with = "no_tun")]
    pub tun: bool,

    /// Force TUN mode off (overrides [tun] enabled)
    #[arg(long, conflicts_with = "tun")]
    pub no_tun: bool,
}

impl ConfigArgs {
    pub fn path(&self) -> Result<PathBuf> {
        match &self.config {
            Some(explicit) => Ok(explicit.clone()),
            None => resolve_default_config(),
        }
    }
}

#[derive(Args, Debug)]
pub struct StatusArgs {
    /// Path to the configuration file
    #[arg(short, long, env = "DURU_VPN_CONFIG")]
    pub config: Option<PathBuf>,

    /// Print the raw status as JSON
    #[arg(long)]
    pub json: bool,
}

impl StatusArgs {
    pub fn path(&self) -> Result<PathBuf> {
        match &self.config {
            Some(explicit) => Ok(explicit.clone()),
            None => resolve_default_config(),
        }
    }
}

/// Mirrors the desktop app: explicit path → /etc/duru-vpn → a repository
/// checkout → ~/.config/duru-vpn (created from the default template).
fn resolve_default_config() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("TORBOR_CONFIG") {
        return Ok(path.into());
    }
    let system = crate::config::default_config_path(Path::new("/etc"));
    if system.is_file() {
        return Ok(system);
    }

    if let Some(found) = find_upward(Path::new("examples/duru-vpn.toml")) {
        return Ok(found);
    }

    let user = crate::config::default_config_path(&xdg_config_home());
    if !user.is_file() {
        if let Some(parent) = user.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        std::fs::write(&user, DEFAULT_CONFIG)
            .with_context(|| format!("failed to create {}", user.display()))?;
    }
    Ok(user)
}

fn find_upward(relative: &Path) -> Option<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.to_path_buf());
        }
    }
    for root in roots {
        for ancestor in root.ancestors() {
            let candidate = ancestor.join(relative);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn xdg_config_home() -> PathBuf {
    if let Some(value) = std::env::var_os("XDG_CONFIG_HOME") {
        if !value.is_empty() {
            return PathBuf::from(value);
        }
    }
    let home = std::env::var_os(if cfg!(windows) { "LOCALAPPDATA" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(".config")
}
