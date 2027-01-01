//! Duru VPN desktop backend.
//!
//! The GUI is a thin controller: it spawns `duru-vpn core --config <file>`,
//! mirrors its status file, keeps a live log buffer and edits the shared TOML
//! configuration in place. No engine logic lives here on purpose, so the CLI
//! and the desktop app always behave the same.

#[cfg(target_os = "android")]
mod mobile;
mod share;
mod tools;
mod win_update;
#[cfg(not(target_os = "android"))]
mod elevation;
#[cfg(not(target_os = "android"))]
mod single_instance;
#[cfg(not(target_os = "android"))]
mod window_size;

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::State;

const LOG_CAP: usize = 4000;
const CHECK_URL: &str = "https://check.torproject.org/api/ip";

/// Android paths, filled in by [`mobile::setup`] before the webview loads.
#[cfg(target_os = "android")]
static ANDROID_CONFIG: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
#[cfg(target_os = "android")]
static ANDROID_DATA: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
#[cfg(target_os = "android")]
static ANDROID_CACHE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
#[cfg(target_os = "android")]
static ANDROID_STATUS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

#[cfg(windows)]
mod windows_job;

const DEFAULT_CONFIG: &str = r#"# Duru VPN configuration.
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

[engine]
# "auto" compares available engines. Select "tor" for Tor-only routing.
backend = "auto"
# Aether route: "aether" (WARP), "aether-tor" (WARP -> Tor), "tor-aether" (Tor -> WARP)
aether_mode = "aether"
# masque, wg, gool or mim
aether_protocol = "masque"
# turbo, balanced, thorough, verified or ironclad
aether_scan = "balanced"
# v4, v6 or dual
aether_ip = "v4"
# default, off, light, firewall, balanced, gfw or aggressive
aether_noize = "default"
aether_h2 = false
aether_fragment = false
aether_quick_reconnect = true

[socks]
# Loopback is required unless allow_non_loopback is true.
listen = "127.0.0.1:19050"
username = "duru-vpn"
allow_non_loopback = false

[share]
# Pair & Share: share the active VPN with nearby devices as a local proxy.
# The app generates the pairing code when sharing is enabled.
enabled = false
port = 19051
username = "duru"

[log]
level = "info"
# Log destination hostnames at info level (off for privacy).
log_targets = false

[tun]
# System-wide TUN mode. Uses CAP_NET_ADMIN (installed by the package).
enabled = false
name = "duru0"
dns = "virtual"
# dns_addr = "9.9.9.9"  # when dns = "over-tcp"
ip_leak_protection = true
bypass_enabled = true
# bypass_services = ["ChatGPT"]  # Android, virtual DNS, exclude mode
bypass_lan = true
kill_switch = true
# Android split tunneling: "exclude" bypasses the selected apps, "only" routes
# just the selected apps. The App Bypass picker edits these automatically.
# bypass_mode = "exclude"
# bypass_apps = ["com.example.app"]
# Desktop per-process bypass (Windows System Tunnel):
# bypass_processes = ["firefox.exe"]

[bridges]
# Route through obfs4 / WebTunnel / Snowflake bridges when Tor is blocked.
enabled = false
# "auto" probes candidates and uses the fastest working ones; "manual" uses
# the bridge selected in the app.
mode = "auto"
include_builtin = true
# Smart bridge feed + background monitoring.
auto_update = true
monitor = true
fetch_relays = true
update_interval_s = 86400
monitor_interval_s = 1200
max_fresh = 24
top_n = 3
startup_probe_limit = 0
"#;

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Inner {
    child: Option<Child>,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
    log: VecDeque<String>,
    error: Option<String>,
    stopping: bool,
}

struct AppState {
    inner: Arc<Mutex<Inner>>,
    writes: Mutex<()>,
    share: share::ShareManager,
    #[cfg(not(target_os = "android"))]
    lifecycle: Arc<Mutex<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runtime platform for the webview: "android" | "linux" | "windows".
fn platform() -> &'static str {
    if cfg!(target_os = "android") {
        "android"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}

// ---------------------------------------------------------------------------
// Types shared with the web view
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Snapshot {
    #[serde(default)]
    auto_route: Option<String>,
    version: String,
    pid: u32,
    running: bool,
    state: String,
    started_at: u64,
    updated_at: u64,
    bootstrap_fraction: f32,
    bootstrap_ready: bool,
    blocked: bool,
    #[serde(default)]
    blocked_reason: Option<String>,
    /// Manual pause reported by the engine; absent on older engines.
    #[serde(default)]
    paused: Option<bool>,
    mode: String,
    #[serde(default)]
    backend: String,
    #[serde(default)]
    aether_mode: Option<String>,
    lanes: usize,
    socks: String,
    #[serde(default)]
    tun: TunSnapshot,
    #[serde(default)]
    bridges: BridgesSnapshot,
    /// Connect stage reported by the engine; absent on older engines.
    #[serde(default)]
    phase: String,
    /// Exact System Tunnel failure; absent on older engines.
    #[serde(default)]
    tun_error: Option<String>,
    /// Free-form connect-stage detail (candidate being tried).
    #[serde(default)]
    connect_phase: Option<String>,
    #[serde(default)]
    connect_detail: Option<String>,
    #[serde(default)]
    candidate: Option<String>,
    /// Per-stage durations, passed through verbatim for diagnostics.
    #[serde(default)]
    stage_timings: Option<serde_json::Value>,
    #[serde(default)]
    phase_timings: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct BridgesSnapshot {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    count: usize,
    #[serde(default)]
    transports: Vec<String>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    fresh: usize,
    #[serde(default)]
    feed_at: u64,
    #[serde(default)]
    feed_source: String,
    #[serde(default)]
    feed_country: Option<String>,
    #[serde(default)]
    feed_error: Option<String>,
    #[serde(default)]
    monitor_at: u64,
    #[serde(default)]
    monitor_interval_s: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct TunSnapshot {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    kill_switch: bool,
    #[serde(default)]
    dns: String,
    /// Exact TUN failure; absent on older engines.
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Settings {
    lanes: usize,
    connect_mode: String,
    connect_timeout_s: u64,
    connect_attempts: usize,
    prewarm: bool,
    #[serde(default)]
    exit_country: Option<String>,
    socks_listen: String,
    #[serde(default)]
    share_enabled: bool,
    #[serde(default = "default_share_port")]
    share_port: u16,
    #[serde(default = "default_share_username")]
    share_username: String,
    #[serde(default)]
    share_password: String,
    log_targets: bool,
    tun_enabled: bool,
    tun_kill_switch: bool,
    #[serde(default = "default_true")]
    ip_leak_protection: bool,
    #[serde(default = "default_true")]
    bypass_enabled: bool,
    tun_dns: String,
    tun_dns_addr: String,
    #[serde(default)]
    bypass: Vec<String>,
    #[serde(default)]
    bypass_processes: Vec<String>,
    #[serde(default)]
    bypass_services: Vec<String>,
    #[serde(default)]
    bypass_apps: Vec<String>,
    #[serde(default = "default_bypass_mode")]
    bypass_mode: String,
    #[serde(default)]
    bypass_lan: bool,
    #[serde(default)]
    bridges_enabled: bool,
    #[serde(default)]
    bridges_mode: String,
    #[serde(default)]
    bridges_selected: Option<String>,
    #[serde(default = "default_true")]
    bridges_include_builtin: bool,
    #[serde(default)]
    bridge_lines: Vec<String>,
    #[serde(default = "default_true")]
    bridges_auto_update: bool,
    #[serde(default = "default_true")]
    bridges_monitor: bool,
    #[serde(default = "default_true")]
    bridges_fetch_relays: bool,
    #[serde(default = "default_bridge_update_interval")]
    bridges_update_interval_s: u64,
    #[serde(default = "default_bridge_monitor_interval")]
    bridges_monitor_interval_s: u64,
    #[serde(default = "default_bridge_max_fresh")]
    bridges_max_fresh: usize,
    #[serde(default = "default_bridge_top_n")]
    bridges_top_n: usize,
    #[serde(default = "default_bridge_startup_probe_limit")]
    bridges_startup_probe_limit: usize,
    #[serde(default)]
    bridges_fetch_country: Option<String>,
    #[serde(default = "default_backend")]
    backend: String,
    #[serde(default)]
    chain: Vec<String>,
    #[serde(default)]
    psiphon_region: String,
    #[serde(default = "default_psiphon_protocol")]
    psiphon_protocol: String,
    #[serde(default)]
    psiphon_aggressive: bool,
    #[serde(default = "default_aether_mode")]
    aether_mode: String,
    #[serde(default = "default_aether_protocol")]
    aether_protocol: String,
    #[serde(default = "default_aether_scan")]
    aether_scan: String,
    #[serde(default = "default_aether_ip")]
    aether_ip: String,
    #[serde(default = "default_aether_noize")]
    aether_noize: String,
    #[serde(default)]
    aether_h2: bool,
    #[serde(default)]
    aether_fragment: bool,
    #[serde(default = "default_true")]
    aether_quick_reconnect: bool,
    #[serde(default)]
    aether_peer: Option<String>,
    #[serde(default)]
    aether_exit_loc: Option<String>,
    #[serde(default)]
    lantern_country: Option<String>,
    #[serde(default = "default_dns_provider")]
    dns_provider: String,
    #[serde(default)]
    dns_domain: String,
    #[serde(default)]
    dns_pubkey: String,
    #[serde(default)]
    dns_resolvers: String,
    #[serde(default = "default_dns_encryption")]
    dns_encryption: String,
    #[serde(default)]
    dns_key: String,
    #[serde(default = "default_dns_transport")]
    dns_transport: String,
    #[serde(default)]
    dns_discovery: bool,
    #[serde(default)]
    dns_country: Option<String>,
}

fn default_dns_provider() -> String { "masterdns".into() }
fn default_dns_encryption() -> String { "chacha20".into() }
fn default_dns_transport() -> String { "auto".into() }

fn default_psiphon_protocol() -> String { "auto".into() }

fn default_backend() -> String {
    "tor".to_owned()
}
fn default_aether_mode() -> String {
    "aether".to_owned()
}
fn default_aether_protocol() -> String {
    "masque".to_owned()
}
fn default_aether_scan() -> String {
    "balanced".to_owned()
}
fn default_aether_ip() -> String {
    "v4".to_owned()
}
fn default_aether_noize() -> String {
    "default".to_owned()
}
fn default_bridge_update_interval() -> u64 {
    24 * 60 * 60
}
fn default_bridge_monitor_interval() -> u64 {
    20 * 60
}
fn default_bridge_max_fresh() -> usize {
    24
}
fn default_bridge_top_n() -> usize {
    3
}
fn default_bridge_startup_probe_limit() -> usize {
    0
}

fn default_true() -> bool {
    true
}

fn default_bypass_mode() -> String {
    "exclude".to_owned()
}

fn default_share_port() -> u16 {
    19051
}

fn default_share_username() -> String {
    "duru".to_owned()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lanes: 4,
            connect_mode: "optimistic".to_owned(),
            connect_timeout_s: 20,
            connect_attempts: 2,
            prewarm: true,
            exit_country: None,
            socks_listen: "127.0.0.1:19050".to_owned(),
            share_enabled: false,
            share_port: default_share_port(),
            share_username: default_share_username(),
            share_password: String::new(),
            log_targets: false,
            tun_enabled: false,
            tun_kill_switch: true,
            ip_leak_protection: true,
            bypass_enabled: true,
            tun_dns: "virtual".into(),
            tun_dns_addr: "8.8.8.8".into(),
            bypass: Vec::new(),
            bypass_processes: Vec::new(),
            bypass_apps: Vec::new(),
            bypass_services: Vec::new(),
            bypass_mode: default_bypass_mode(),
            bypass_lan: true,
            bridges_enabled: false,
            bridges_mode: "auto".to_owned(),
            bridges_selected: None,
            bridges_include_builtin: true,
            bridge_lines: Vec::new(),
            bridges_auto_update: true,
            bridges_monitor: true,
            bridges_fetch_relays: true,
            bridges_update_interval_s: default_bridge_update_interval(),
            bridges_monitor_interval_s: default_bridge_monitor_interval(),
            bridges_max_fresh: default_bridge_max_fresh(),
            bridges_top_n: default_bridge_top_n(),
            bridges_startup_probe_limit: default_bridge_startup_probe_limit(),
            bridges_fetch_country: None,
            backend: default_backend(),
            chain: Vec::new(),
            psiphon_region: String::new(),
            psiphon_protocol: default_psiphon_protocol(),
            psiphon_aggressive: false,
            aether_mode: default_aether_mode(),
            aether_protocol: default_aether_protocol(),
            aether_scan: default_aether_scan(),
            aether_ip: default_aether_ip(),
            aether_noize: default_aether_noize(),
            aether_h2: false,
            aether_fragment: false,
            aether_quick_reconnect: true,
            aether_peer: None,
            aether_exit_loc: None,
            lantern_country: None,
            dns_provider: default_dns_provider(),
            dns_domain: String::new(),
            dns_pubkey: String::new(),
            dns_resolvers: String::new(),
            dns_encryption: default_dns_encryption(),
            dns_key: String::new(),
            dns_transport: default_dns_transport(),
            dns_discovery: false,
            dns_country: None,
        }
    }
}

mod network;

#[tauri::command]
async fn loss_check() -> Result<Vec<bool>, String> {
    let cfg = load_engine_config()?;
    tauri::async_runtime::spawn_blocking(move || network::loss(cfg.socks.listen))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[derive(Serialize)]
struct UiState {
    engine: String,
    managed: bool,
    snapshot: Option<Snapshot>,
    logs: Vec<String>,
    config_path: String,
    settings: Settings,
    error: Option<String>,
    version: String,
    binary_path: Option<String>,
    demo: bool,
    mobile: bool,
    platform: &'static str,
    #[serde(rename = "trafficPaused")]
    traffic_paused: bool,
    /// Desktop Pause-for-5-minutes deadline (epoch ms); null when the
    /// pause is indefinite or not engaged.
    #[cfg(not(target_os = "android"))]
    #[serde(rename = "pauseResumeAt")]
    pause_resume_at: Option<u64>,
    network: Option<serde_json::Value>,
    streams: Option<Vec<String>>,
    /// Windows: this UI process holds an elevated token.
    elevated: bool,
    /// Windows: relaunched elevated for TUN; connect once on load.
    #[serde(rename = "autoConnect")]
    auto_connect: bool,
}

#[derive(Serialize)]
struct ExitCheck {
    ip: String,
    is_tor: bool,
    latency_ms: u64,
}

#[derive(Deserialize)]
struct TorProjectAnswer {
    #[serde(rename = "IP", alias = "ip")]
    ip: String,
    #[serde(rename = "IsTor", alias = "is_tor")]
    is_tor: bool,
}

// ---------------------------------------------------------------------------
// Paths and configuration
// ---------------------------------------------------------------------------

fn home_dir() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "LOCALAPPDATA" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub(crate) fn user_config_path() -> PathBuf {
    if let Some(value) = std::env::var_os("XDG_CONFIG_HOME") {
        if !value.is_empty() {
            return duru_vpn::config::default_config_path(Path::new(&value));
        }
    }
    duru_vpn::config::default_config_path(&home_dir().join(".config"))
}

fn default_status_path() -> PathBuf {
    duru_vpn::config::StatusConfig::default().path
}

fn search_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.to_path_buf());
        }
    }
    roots
}

fn find_upward(start: &Path, relative: &Path) -> Option<PathBuf> {
    for ancestor in start.ancestors() {
        let candidate = ancestor.join(relative);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Mirrors the resolution order documented in the README:
/// DURU_VPN_CONFIG → /etc/duru-vpn → examples/duru-vpn.toml → ~/.config/duru-vpn.
fn resolve_config() -> Result<PathBuf, String> {
    #[cfg(target_os = "android")]
    if let Some(path) = ANDROID_CONFIG.get() {
        return Ok(path.clone());
    }

    for key in ["DURU_VPN_CONFIG", "TORBOR_CONFIG"] {
        let Some(value) = std::env::var_os(key) else { continue };
        let path = PathBuf::from(value);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "{key} points to {}, which does not exist",
            path.display()
        ));
    }

    #[cfg(unix)]
    {
    let system = duru_vpn::config::default_config_path(Path::new("/etc"));
    if system.is_file() {
        return Ok(system);
    }

    let example = Path::new("examples/duru-vpn.toml");
    for root in search_roots() {
        if let Some(found) = find_upward(&root, example) {
            return Ok(found);
        }
    }

    }
    let user = user_config_path();
    if user.is_file() {
        // Tighten legacy permissive config files that may hold a SOCKS password.
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;
        #[cfg(unix)]
        if let Ok(meta) = fs::metadata(&user) {
            if meta.permissions().mode() & 0o077 != 0 {
                let _ = fs::set_permissions(&user, fs::Permissions::from_mode(0o600));
            }
        }
    } else {
        use std::io::Write;

        if let Some(parent) = user.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
        }
        match duru_vpn::private_file()
            .write(true)
            .create_new(true)

            .open(&user)
        {
            Ok(mut file) => {
                file.write_all(DEFAULT_CONFIG.as_bytes())
                    .map_err(|err| format!("failed to write {}: {err}", user.display()))?;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => {
                return Err(format!("failed to create {}: {err}", user.display()));
            }
        }
    }
    Ok(user)
}

struct ConfigInfo {
    path: PathBuf,
    value: Option<toml::Value>,
    error: Option<String>,
}

/// Back up a corrupt user config and restore defaults. Returns the
/// user-facing explanation, or None when recovery was not possible.
fn recover_corrupt_config(path: &Path) -> Option<String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = path.with_extension(format!("toml.corrupt-{stamp}"));
    fs::copy(path, &backup).ok()?;
    let tmp = path.with_extension("toml.recover-tmp");
    fs::write(&tmp, DEFAULT_CONFIG).ok()?;
    fs::rename(&tmp, path).ok()?;
    Some(format!(
        "Your configuration file was corrupt and has been reset to defaults.          The broken file was kept at {} — your previous settings/bridges are in that backup.",
        backup.display()
    ))
}

fn load_config_info() -> ConfigInfo {
    match resolve_config() {
        Ok(path) => match fs::read_to_string(&path) {
            Ok(raw) => match toml::from_str::<toml::Value>(&raw) {
                Ok(value) => ConfigInfo {
                    path,
                    value: Some(value),
                    error: None,
                },
                Err(err) => {
                    // Corrupt user config must not leave the app stuck:
                    // preserve the broken file as a timestamped backup,
                    // restore defaults, and say exactly what happened.
                    // System configs (/etc) are never rewritten.
                    if path == user_config_path() {
                        if let Some(note) = recover_corrupt_config(&path) {
                            return ConfigInfo {
                                path,
                                value: toml::from_str(DEFAULT_CONFIG).ok(),
                                error: Some(note),
                            };
                        }
                    }
                    ConfigInfo {
                        path,
                        value: None,
                        error: Some(format!("invalid configuration: {err}")),
                    }
                }
            },
            Err(err) => ConfigInfo {
                path,
                value: None,
                error: Some(format!("failed to read configuration: {err}")),
            },
        },
        Err(err) => ConfigInfo {
            path: user_config_path(),
            value: None,
            error: Some(err),
        },
    }
}

/// Basename-only, deduped (case-insensitively) process names.
fn normalize_processes(list: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in list {
        let name = raw
            .trim()
            .trim_matches('"')
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .trim()
            .to_owned();
        if name.is_empty()
            || name.len() > 128
            || name.chars().any(|c| c.is_whitespace() || c.is_control())
            || !seen.insert(name.to_ascii_lowercase())
        {
            continue;
        }
        out.push(name);
    }
    out
}

fn settings_from(value: Option<&toml::Value>) -> Settings {
    let mut settings = Settings::default();
    let Some(root) = value else {
        return settings;
    };

    if let Some(tor) = root.get("tor") {
        if let Some(lanes) = tor.get("lanes").and_then(toml::Value::as_integer) {
            settings.lanes = lanes.clamp(1, 16) as usize;
        }
        if let Some(mode) = tor.get("connect_mode").and_then(toml::Value::as_str) {
            settings.connect_mode = if mode.eq_ignore_ascii_case("strict") {
                "strict".to_owned()
            } else {
                "optimistic".to_owned()
            };
        }
        if let Some(timeout) = tor
            .get("connect_timeout_s")
            .and_then(toml::Value::as_integer)
        {
            settings.connect_timeout_s = timeout.clamp(3, 300) as u64;
        }
        if let Some(attempts) = tor
            .get("connect_attempts")
            .and_then(toml::Value::as_integer)
        {
            settings.connect_attempts = attempts.clamp(1, 8) as usize;
        }
        if let Some(prewarm) = tor.get("prewarm").and_then(toml::Value::as_bool) {
            settings.prewarm = prewarm;
        }
        settings.exit_country = tor
            .get("exit_country")
            .and_then(toml::Value::as_str)
            .map(|code| code.trim().to_ascii_uppercase())
            .filter(|code| code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()));
    }

    if let Some(listen) = root
        .get("socks")
        .and_then(|socks| socks.get("listen"))
        .and_then(toml::Value::as_str)
    {
        settings.socks_listen = listen.to_owned();
    }

    if let Some(share) = root.get("share") {
        if let Some(enabled) = share.get("enabled").and_then(toml::Value::as_bool) {
            settings.share_enabled = enabled;
        }
        if let Some(port) = share.get("port").and_then(toml::Value::as_integer) {
            if let Ok(port) = u16::try_from(port) {
                settings.share_port = port;
            }
        }
        if let Some(username) = share.get("username").and_then(toml::Value::as_str) {
            settings.share_username = username.to_owned();
        }
        if let Some(password) = share.get("password").and_then(toml::Value::as_str) {
            settings.share_password = password.to_owned();
        }
    }

    if let Some(targets) = root
        .get("log")
        .and_then(|log| log.get("log_targets"))
        .and_then(toml::Value::as_bool)
    {
        settings.log_targets = targets;
    }

    if let Some(engine) = root.get("engine") {
        let pick = |key: &str, allowed: &[&str], fallback: &str| -> String {
            engine
                .get(key)
                .and_then(toml::Value::as_str)
                .map(str::trim)
                .filter(|value| allowed.iter().any(|item| item.eq_ignore_ascii_case(value)))
                .map(|value| value.to_ascii_lowercase())
                .unwrap_or_else(|| fallback.to_owned())
        };
        settings.backend = pick("backend", &["auto", "tor", "aether", "psiphon", "subscription", "lantern", "xray", "sing-box", "proton", "dns-tunnel", "chain"], "tor");
        if let Some(hops) = engine.get("chain").and_then(toml::Value::as_array) {
            settings.chain = hops.iter().filter_map(toml::Value::as_str).map(str::to_owned).collect();
        }
        settings.psiphon_region = engine.get("psiphon_region").and_then(toml::Value::as_str).unwrap_or("").trim().to_ascii_uppercase();
        settings.psiphon_protocol = pick("psiphon_protocol", &["auto","normal","conduit","cdn","cdn-https","cdn-http","cdn-quic"],"auto");
        settings.psiphon_aggressive = engine.get("psiphon_aggressive").and_then(toml::Value::as_bool).unwrap_or(false);
        settings.aether_mode = pick(
            "aether_mode",
            &["aether", "aether-tor", "tor-aether"],
            "aether",
        );
        settings.aether_protocol = pick(
            "aether_protocol",
            &["masque", "wg", "gool", "mim"],
            "masque",
        );
        settings.aether_scan = pick(
            "aether_scan",
            &["turbo", "balanced", "thorough", "verified", "ironclad"],
            "balanced",
        );
        settings.aether_ip = pick("aether_ip", &["v4", "v6", "dual"], "v4");
        settings.aether_noize = pick(
            "aether_noize",
            &["default", "off", "light", "firewall", "balanced", "gfw", "aggressive"],
            "default",
        );
        if let Some(value) = engine.get("aether_h2").and_then(toml::Value::as_bool) {
            settings.aether_h2 = value;
        }
        if let Some(value) = engine
            .get("aether_fragment")
            .and_then(toml::Value::as_bool)
        {
            settings.aether_fragment = value;
        }
        if let Some(value) = engine
            .get("aether_quick_reconnect")
            .and_then(toml::Value::as_bool)
        {
            settings.aether_quick_reconnect = value;
        }
        settings.aether_peer = engine
            .get("aether_peer")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        settings.aether_exit_loc = engine
            .get("aether_exit_loc")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        settings.lantern_country = engine
            .get("lantern_country")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|value| value.len() == 2 && value.bytes().all(|c| c.is_ascii_alphabetic()))
            .map(|value| value.to_ascii_uppercase());
        settings.dns_provider = pick("dns_provider", &["masterdns", "stormdns", "dnstt", "vaydns", "soar"], "masterdns");
        settings.dns_domain = engine.get("dns_domain").and_then(toml::Value::as_str).unwrap_or("").trim().to_owned();
        settings.dns_pubkey = engine.get("dns_pubkey").and_then(toml::Value::as_str).unwrap_or("").trim().to_owned();
        settings.dns_resolvers = engine.get("dns_resolvers").and_then(toml::Value::as_str).unwrap_or("").trim().to_owned();
        settings.dns_encryption = pick("dns_encryption", &["none", "xor", "chacha20", "aes-128-gcm", "aes-192-gcm", "aes-256-gcm"], "chacha20");
        settings.dns_key = engine.get("dns_key").and_then(toml::Value::as_str).unwrap_or("").to_owned();
        settings.dns_transport = pick("dns_transport", &["auto", "on", "only", "off"], "auto");
        settings.dns_discovery = engine.get("dns_discovery").and_then(toml::Value::as_bool).unwrap_or(false);
        settings.dns_country = engine
            .get("dns_country")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
    }

    if let Some(tun) = root.get("tun") {
        let list = |key: &str| tun.get(key).and_then(toml::Value::as_array).into_iter().flatten()
            .filter_map(toml::Value::as_str).map(str::to_owned).collect::<Vec<_>>();
        settings.bypass = list("bypass");
        settings.bypass_processes = normalize_processes(list("bypass_processes"));
        settings.bypass_services = list("bypass_services");
        settings.ip_leak_protection = tun.get("ip_leak_protection").and_then(toml::Value::as_bool).unwrap_or(true);
        settings.bypass_enabled = tun.get("bypass_enabled").and_then(toml::Value::as_bool).unwrap_or(true);
        if let Some(dns) = tun.get("dns").and_then(toml::Value::as_str) {
            settings.tun_dns = match dns {
                "overtcp" | "over_tcp" => "over-tcp",
                other => other,
            }.to_owned();
        }
        if let Some(addr) = tun.get("dns_addr").and_then(toml::Value::as_str) {
            settings.tun_dns_addr = addr.to_owned();
        }
        settings.bypass_apps = list("bypass_apps")
            .into_iter()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .fold(Vec::new(), |mut apps, value| {
                if !apps.contains(&value) {
                    apps.push(value);
                }
                apps
            });
        settings.bypass_mode = if tun
            .get("bypass_mode")
            .and_then(toml::Value::as_str)
            .is_some_and(|mode| mode.eq_ignore_ascii_case("only"))
        {
            "only".to_owned()
        } else {
            "exclude".to_owned()
        };
        settings.bypass_lan = tun.get("bypass_lan").and_then(toml::Value::as_bool).unwrap_or(true);
        if let Some(enabled) = tun.get("enabled").and_then(toml::Value::as_bool) {
            settings.tun_enabled = enabled;
        }
        if let Some(kill_switch) = tun.get("kill_switch").and_then(toml::Value::as_bool) {
            settings.tun_kill_switch = kill_switch;
        }
    }

    if let Some(bridges) = root.get("bridges") {
        if let Some(enabled) = bridges.get("enabled").and_then(toml::Value::as_bool) {
            settings.bridges_enabled = enabled;
        }
        if let Some(mode) = bridges.get("mode").and_then(toml::Value::as_str) {
            settings.bridges_mode = if mode.eq_ignore_ascii_case("manual") {
                "manual".to_owned()
            } else {
                "auto".to_owned()
            };
        }
        settings.bridges_selected = bridges
            .get("selected")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned);
        if let Some(include) = bridges
            .get("include_builtin")
            .and_then(toml::Value::as_bool)
        {
            settings.bridges_include_builtin = include;
        }
        if let Some(value) = bridges.get("auto_update").and_then(toml::Value::as_bool) {
            settings.bridges_auto_update = value;
        }
        if let Some(value) = bridges.get("monitor").and_then(toml::Value::as_bool) {
            settings.bridges_monitor = value;
        }
        if let Some(value) = bridges
            .get("fetch_relays")
            .and_then(toml::Value::as_bool)
        {
            settings.bridges_fetch_relays = value;
        }
        if let Some(value) = bridges
            .get("update_interval_s")
            .and_then(toml::Value::as_integer)
        {
            settings.bridges_update_interval_s = value.clamp(300, 7 * 86_400) as u64;
        }
        if let Some(value) = bridges
            .get("monitor_interval_s")
            .and_then(toml::Value::as_integer)
        {
            settings.bridges_monitor_interval_s = value.clamp(60, 86_400) as u64;
        }
        if let Some(value) = bridges.get("max_fresh").and_then(toml::Value::as_integer) {
            settings.bridges_max_fresh = value.clamp(4, 64) as usize;
        }
        if let Some(value) = bridges.get("top_n").and_then(toml::Value::as_integer) {
            settings.bridges_top_n = value.clamp(1, 6) as usize;
        }
        if let Some(value) = bridges
            .get("startup_probe_limit")
            .and_then(toml::Value::as_integer)
        {
            settings.bridges_startup_probe_limit = value.clamp(0, 12) as usize;
        }
        settings.bridges_fetch_country = bridges
            .get("fetch_country")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .map(|code| code.to_ascii_uppercase());
    }
    if let Some(lines) = root
        .get("tor")
        .and_then(|tor| tor.get("bridges"))
        .and_then(toml::Value::as_array)
    {
        settings.bridge_lines = lines
            .iter()
            .filter_map(toml::Value::as_str)
            .map(|line| line.trim().to_owned())
            .filter(|line| !line.is_empty())
            .collect();
    }

    settings
}

fn status_path_from(value: Option<&toml::Value>) -> PathBuf {
    #[cfg(target_os = "android")]
    if let Some(path) = ANDROID_STATUS.get() {
        return path.clone();
    }

    value
        .and_then(|root| root.get("status"))
        .and_then(|status| status.get("path"))
        .and_then(toml::Value::as_str)
        .map(|raw| {
            let path = PathBuf::from(raw);
            if path.is_absolute() {
                path
            } else {
                std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join(path)
            }
        })
        .unwrap_or_else(default_status_path)
}

fn current_status_path() -> PathBuf {
    let value = resolve_config()
        .ok()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|raw| toml::from_str::<toml::Value>(&raw).ok());
    status_path_from(value.as_ref())
}

// ---------------------------------------------------------------------------
// Desktop pause (pause.flag polled by the engine)
//
// Pause means direct internet, unprotected, with the engine kept warm
// for a fast Resume — the user's explicit choice, not fail-closed.
// "Pause 5 min" additionally arms a backend timer that resumes
// automatically; any manual Pause/Resume, start, stop or disconnect
// cancels the timer (they all funnel through set_paused/clear_pause_flag).
// ---------------------------------------------------------------------------

/// How long "Pause 5 min" stays paused before auto-resuming.
#[cfg(not(target_os = "android"))]
const PAUSE_FOR_DURATION: Duration = Duration::from_secs(5 * 60);

#[cfg(not(target_os = "android"))]
#[derive(Default)]
struct PauseTimer {
    generation: u64,
    resume_at_ms: Option<u64>,
}

/// Serializes flag writes with timer state so an expiring timer can
/// never cancel a newer pause (or vice versa).
#[cfg(not(target_os = "android"))]
static PAUSE_TIMER: Mutex<PauseTimer> = Mutex::new(PauseTimer {
    generation: 0,
    resume_at_ms: None,
});

#[cfg(not(target_os = "android"))]
fn epoch_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// The pending auto-resume deadline (epoch ms), if a timed pause is
/// still engaged.
#[cfg(not(target_os = "android"))]
fn pause_resume_at() -> Option<u64> {
    let timer = lock(&PAUSE_TIMER);
    match timer.resume_at_ms {
        Some(deadline) if deadline > epoch_ms_now() && pause_flag_present() => Some(deadline),
        _ => None,
    }
}

/// Pause flag locations, in priority order. The engine polls
/// `<data_dir>/pause.flag`; the status file's directory is written too so
/// both stay in sync whichever the running engine watches. Writing is
/// best-effort per location and only fails if none could be written.
#[cfg(not(target_os = "android"))]
fn pause_flag_paths() -> Vec<PathBuf> {
    let data_dir = load_engine_config()
        .map(|cfg| cfg.paths.data_dir)
        .unwrap_or_else(|_| duru_vpn::config::Paths::default().data_dir);
    let mut paths = vec![data_dir.join("pause.flag")];
    if let Some(dir) = current_status_path().parent() {
        let status_flag = dir.join("pause.flag");
        if !paths.contains(&status_flag) {
            paths.push(status_flag);
        }
    }
    paths
}

#[cfg(not(target_os = "android"))]
fn pause_flag_present() -> bool {
    pause_flag_paths().iter().any(|path| path.is_file())
}

#[cfg(not(target_os = "android"))]
fn write_pause_flag(paused: bool) -> Result<(), String> {
    let paths = pause_flag_paths();
    if paused {
        let mut last_error = None;
        let mut written = 0;
        for path in &paths {
            let result = path
                .parent()
                .map(|dir| fs::create_dir_all(dir))
                .transpose()
                .and_then(|_| fs::write(path, b"paused\n"));
            match result {
                Ok(()) => written += 1,
                Err(err) => last_error = Some(format!("{}: {err}", path.display())),
            }
        }
        if written == 0 {
            return Err(format!(
                "could not write the pause flag ({})",
                last_error.unwrap_or_else(|| "no location available".to_owned())
            ));
        }
        Ok(())
    } else {
        for path in &paths {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(format!("could not remove {}: {err}", path.display()));
                }
            }
        }
        Ok(())
    }
}

/// Engage or release indefinite Pause. Either way a pending timed
/// pause is cancelled: the latest explicit action wins.
#[cfg(not(target_os = "android"))]
fn set_paused(paused: bool) -> Result<(), String> {
    let mut timer = lock(&PAUSE_TIMER);
    timer.generation += 1;
    timer.resume_at_ms = None;
    write_pause_flag(paused)
}

/// Pause for `duration`, then resume automatically unless the user
/// pauses indefinitely, resumes, disconnects or restarts first (all of
/// which bump the timer generation). Returns the deadline (epoch ms).
#[cfg(not(target_os = "android"))]
fn pause_for(app: Option<tauri::AppHandle>, duration: Duration) -> Result<u64, String> {
    let (generation, deadline) = {
        let mut timer = lock(&PAUSE_TIMER);
        write_pause_flag(true)?;
        timer.generation += 1;
        let deadline = epoch_ms_now() + duration.as_millis() as u64;
        timer.resume_at_ms = Some(deadline);
        (timer.generation, deadline)
    };
    std::thread::spawn(move || {
        std::thread::sleep(duration);
        let resumed = {
            let mut timer = lock(&PAUSE_TIMER);
            if timer.generation != generation {
                false
            } else {
                timer.generation += 1;
                timer.resume_at_ms = None;
                // Still holding the lock: a newer pause cannot slip
                // between the generation check and the flag write.
                write_pause_flag(false).is_ok()
            }
        };
        if resumed {
            if let Some(app) = app {
                update_tray_tooltip(&app);
            }
        }
    });
    Ok(deadline)
}

/// A fresh start/stop must never inherit a stale pause.
#[cfg(not(target_os = "android"))]
fn clear_pause_flag() {
    let _ = set_paused(false);
}

/// Tray tooltip mirrors the pause state so direct/unprotected is never
/// silent, including the auto-resume countdown.
#[cfg(not(target_os = "android"))]
fn update_tray_tooltip(app: &tauri::AppHandle) {
    use tauri::Manager;
    let Some(tray) = app.tray_by_id("main") else {
        return;
    };
    let tooltip = if !pause_flag_present() {
        "Duru VPN".to_owned()
    } else if let Some(deadline) = pause_resume_at() {
        let minutes = (deadline.saturating_sub(epoch_ms_now()) + 59_999) / 60_000;
        format!(
            "Duru VPN — Paused: direct internet, unprotected · resumes in {minutes} min"
        )
    } else {
        "Duru VPN — Paused: direct internet, unprotected".to_owned()
    };
    let _ = tray.set_tooltip(Some(tooltip.as_str()));
}

// ---------------------------------------------------------------------------
// Binary and process helpers
// ---------------------------------------------------------------------------

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match fs::metadata(path) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

/// Finds `duru-vpn`, preferring a release build (Arti is much faster there).
#[cfg(windows)]
fn find_binary() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.with_file_name("duru-vpn.exe");
    path.is_file().then_some(path)
}

#[cfg(unix)]
fn find_binary() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("DURU_VPN_BIN").or_else(|| std::env::var_os("TORBOR_BIN")) {
        let path = PathBuf::from(value);
        if is_executable(&path) {
            return Some(path);
        }
    }

    let relatives = ["target/release/duru-vpn", "target/debug/duru-vpn"];
    for root in search_roots() {
        for ancestor in root.ancestors() {
            for relative in relatives {
                let candidate = ancestor.join(relative);
                if is_executable(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }

    for fixed in ["/usr/local/bin/duru-vpn", "/usr/bin/duru-vpn"] {
        let path = PathBuf::from(fixed);
        if is_executable(&path) {
            return Some(path);
        }
    }

    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join("duru-vpn");
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }

    None
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(raw) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    // The process name is parenthesized and may contain spaces; the state
    // character is the first field after the closing parenthesis.
    let Some((_, rest)) = raw.rsplit_once(')') else {
        return false;
    };
    let state = rest.split_whitespace().next().unwrap_or("");
    !matches!(state, "Z" | "X" | "x")
}

#[cfg(unix)]
fn pid_is_engine(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|name| matches!(name.trim(), "duru-vpn" | "torbor"))
        .unwrap_or(false)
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
    let handle = unsafe { OpenProcess(0x1000, 0, pid) };
    if handle.is_null() {
        return false;
    }
    unsafe { CloseHandle(handle) };
    true
}

#[cfg(windows)]
fn pid_is_engine(pid: u32) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        fn QueryFullProcessImageNameW(
            process: *mut std::ffi::c_void,
            flags: u32,
            buffer: *mut u16,
            size: *mut u32,
        ) -> i32;
    }
    let handle = unsafe { OpenProcess(0x1000, 0, pid) };
    if handle.is_null() {
        return false;
    }
    let mut buffer = [0u16; 1024];
    let mut size = buffer.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size) };
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        return false;
    }
    let path = String::from_utf16_lossy(&buffer[..size as usize]);
    let name = path.rsplit(['\\', '/']).next().unwrap_or("");
    name.eq_ignore_ascii_case("duru-vpn.exe") || name.eq_ignore_ascii_case("torbor.exe")
}

/// A snapshot is only trusted while the engine keeps publishing it; a
/// hung engine or recycled pid must not read as "running" forever.
fn snapshot_fresh(snapshot: &Snapshot) -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    now.saturating_sub(snapshot.updated_at) <= 15
}

fn read_snapshot(path: &Path) -> Option<Snapshot> {
    let raw = fs::read(path).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn pump<R>(reader: R, inner: Arc<Mutex<Inner>>)
where
    R: std::io::Read + Send + 'static,
{
    std::thread::spawn(move || {
        let reader = BufReader::new(reader);
        for line in reader.lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let mut guard = lock(&inner);
            if guard.log.len() >= LOG_CAP {
                guard.log.pop_front();
            }
            guard.log.push_back(line);
        }
    });
}

fn push_log(inner: &mut Inner, message: impl AsRef<str>) {
    if inner.log.len() >= LOG_CAP {
        inner.log.pop_front();
    }
    inner
        .log
        .push_back(format!("{}  INFO duru-vpn-ui: {}", iso_now(), message.as_ref()));
}

fn log_line(inner: &Arc<Mutex<Inner>>, message: impl AsRef<str>) {
    let mut guard = lock(inner);
    push_log(&mut guard, message);
}

// ---------------------------------------------------------------------------
// Engine lifecycle
// ---------------------------------------------------------------------------

#[cfg(not(target_os = "android"))]
fn start_impl(app: &tauri::AppHandle, inner: &Arc<Mutex<Inner>>) -> Result<(), String> {
    {
        let mut guard = lock(inner);
        if let Some(child) = guard.child.as_mut() {
            match child.try_wait() {
                Ok(None) => return Ok(()),
                Ok(Some(_)) | Err(_) => guard.child = None,
            }
        }
    }

    let config = resolve_config()?;
    // Windows System Tunnel needs an elevated token. Ask via UAC on
    // this explicit connect action instead of spawning a core that
    // bails; declining leaves any running connection untouched.
    #[cfg(windows)]
    {
        let tun_enabled = fs::read_to_string(&config)
            .ok()
            .and_then(|raw| toml::from_str::<toml::Value>(&raw).ok())
            .and_then(|value| {
                value
                    .get("tun")
                    .and_then(|tun| tun.get("enabled"))
                    .and_then(|enabled| enabled.as_bool())
            })
            .unwrap_or(false);
        if elevation::needs_elevation(
            true,
            tun_enabled,
            duru_vpn::engine::tun::has_net_admin(),
        ) {
            match elevation::relaunch_elevated(&config) {
                elevation::ElevateOutcome::Declined => {
                    return Err("admin_declined".to_owned());
                }
                elevation::ElevateOutcome::Failed(code) => return Err(code),
                elevation::ElevateOutcome::Relaunched => {
                    // Hand over: stop our engine/share, release the
                    // single-instance lock, exit; the elevated child
                    // auto-connects with the same config/profile.
                    let _ = stop_impl(inner);
                    single_instance::release();
                    app.exit(0);
                    return Ok(());
                }
            }
        }
    }
    let _ = app;
    let value = fs::read_to_string(&config)
        .ok()
        .and_then(|raw| toml::from_str::<toml::Value>(&raw).ok());
    let status_path = status_path_from(value.as_ref());
    if let Some(snapshot) = read_snapshot(&status_path) {
        if snapshot.pid != std::process::id()
            && snapshot_fresh(&snapshot)
            && pid_alive(snapshot.pid)
            && pid_is_engine(snapshot.pid)
        {
            return Err(
                "the engine is already running outside the app; stop it from the dashboard first"
                    .to_owned(),
            );
        }
    }

    let binary = find_binary().ok_or_else(|| {
        "cannot find the duru-vpn binary; build it with `cargo build --release`".to_owned()
    })?;

    clear_pause_flag();
    let mut command = Command::new(&binary);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .arg("core")
        .arg("--config")
        .arg(&config)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("failed to start {}: {err}", binary.display()))?;

    #[cfg(windows)]
    let job = windows_job::attach(&child).map_err(|err| {
        let _ = child.kill();
        format!("Cannot manage Windows engine: {err}")
    })?;
    let pid = child.id();
    if let Some(stdout) = child.stdout.take() {
        pump(stdout, inner.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        pump(stderr, inner.clone());
    }

    let mut guard = lock(inner);
    guard.error = None;
    guard.stopping = false;
    #[cfg(windows)]
    { guard.job = Some(job); }
    guard.child = Some(child);
    push_log(
        &mut guard,
        format!("engine started pid={pid} config={}", config.display()),
    );
    Ok(())
}

#[cfg(windows)]
fn stop_impl(inner: &Arc<Mutex<Inner>>) -> Result<(), String> {
    let child = {
        let mut state = lock(inner);
        state.error = None;
        state.job.take();
        state.child.take()
    };
    if let Some(mut child) = child {
        let pid = child.id();
        child.wait().map_err(|e| e.to_string())?;
        // Only remove a status file that belongs to the engine we stopped.
        if read_snapshot(&current_status_path()).is_some_and(|s| s.pid == pid) {
            let _ = fs::remove_file(current_status_path());
        }
    } else if let Some(snapshot) = read_snapshot(&current_status_path()).filter(|s| {
        s.pid != std::process::id() && snapshot_fresh(s) && pid_alive(s.pid) && pid_is_engine(s.pid)
    }) {
        // External engine (CLI/service): terminate it like Unix SIGTERM
        // path does, instead of pretending it is not running.
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
            fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
            fn WaitForSingleObject(handle: *mut std::ffi::c_void, millis: u32) -> u32;
            fn TerminateProcess(process: *mut std::ffi::c_void, code: u32) -> i32;
        }
        let handle = unsafe { OpenProcess(0x0010_0001, 0, snapshot.pid) };
        if handle.is_null() {
            // Elevated external engine + non-elevated UI: say so
            // instead of pretending Disconnect worked.
            return Err(
                "the engine is running with administrator rights and this window cannot stop it; reopen Duru VPN as administrator or stop it from there"
                    .to_owned(),
            );
        }
        // TerminateProcess is asynchronous. Wait for the port to be released
        // before reconnecting, and never erase a replacement process's snapshot.
        let stopped = unsafe {
            TerminateProcess(handle, 0);
            let result = WaitForSingleObject(handle, 3000);
            CloseHandle(handle);
            result == 0
        };
        if !stopped {
            return Err("The external engine did not stop. Check its process before reconnecting.".into());
        }
        let path = current_status_path();
        if read_snapshot(&path).is_some_and(|s| s.pid == snapshot.pid) {
            let _ = fs::remove_file(path);
        }
    }
    clear_pause_flag();
    Ok(())
}

#[cfg(all(unix, not(target_os = "android")))]
fn stop_impl(inner: &Arc<Mutex<Inner>>) -> Result<(), String> {
    let path = current_status_path();
    let managed_pid = {
        let mut guard = lock(inner);
        guard.error = None;
        guard.stopping = true;
        guard.child.as_ref().map(Child::id)
    };
    let pid = managed_pid.or_else(|| {
        read_snapshot(&path)
            .filter(|snapshot| snapshot.pid != std::process::id() && pid_is_engine(snapshot.pid))
            .map(|snapshot| snapshot.pid)
    });

    let result = (|| {
        let Some(pid) = pid else { return Ok(()); };
        signal_engine(pid, libc::SIGTERM)?;
        if !wait_for_exit(inner, managed_pid, pid, Duration::from_secs(7))? {
            if managed_pid.is_none() {
                return Err("the external engine did not stop after SIGTERM".to_owned());
            }
            // Only force-stop a child owned by this app.
            signal_engine(pid, libc::SIGKILL)?;
            if !wait_for_exit(inner, managed_pid, pid, Duration::from_secs(2))? {
                return Err("the engine did not exit after SIGKILL".to_owned());
            }
        }
        if read_snapshot(&path).is_some_and(|snapshot| snapshot.pid == pid) {
            let _ = fs::remove_file(&path);
        }
        log_line(inner, format!("engine stopped pid={pid}"));
        Ok(())
    })();
    lock(inner).stopping = false;
    if result.is_ok() {
        clear_pause_flag();
    }
    result
}

#[cfg(not(target_os = "android"))]
#[cfg(unix)]
fn signal_engine(pid: u32, signal: libc::c_int) -> Result<(), String> {
    if unsafe { libc::kill(pid as i32, signal) } == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(());
    }
    Err(format!("could not stop engine process {pid}: {error}"))
}

#[cfg(not(target_os = "android"))]
#[cfg(unix)]
fn wait_for_exit(
    inner: &Arc<Mutex<Inner>>,
    managed_pid: Option<u32>,
    pid: u32,
    timeout: Duration,
) -> Result<bool, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if managed_pid.is_some() {
            let mut guard = lock(inner);
            let Some(child) = guard.child.as_mut() else { return Ok(true); };
            if child.try_wait().map_err(|err| format!("failed to check process {pid}: {err}"))?.is_some() {
                guard.child = None;
                return Ok(true);
            }
        } else if !pid_alive(pid) || !pid_is_engine(pid) {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ---------------------------------------------------------------------------
// State snapshot for the web view
// ---------------------------------------------------------------------------

fn build_state(inner: &Arc<Mutex<Inner>>, include_logs: bool) -> Result<UiState, String> {
    #[cfg(target_os = "android")]
    {
        mobile::build_state(inner, include_logs)
    }
    #[cfg(not(target_os = "android"))]
    {
        build_state_desktop(inner, include_logs)
    }
}

#[cfg(not(target_os = "android"))]
fn build_state_desktop(inner: &Arc<Mutex<Inner>>, include_logs: bool) -> Result<UiState, String> {
    // Reap a managed child that exited between polls.
    {
        let mut guard = lock(inner);
        let mut exited = None;
        let stopping = guard.stopping;
        if let Some(child) = guard.child.as_mut().filter(|_| !stopping) {
            match child.try_wait() {
                Ok(Some(status)) => exited = Some(status),
                Ok(None) => {}
                Err(err) => {
                    guard.error = Some(format!("failed to query the engine process: {err}"));
                }
            }
        }
        if let Some(status) = exited {
            let requested = guard.stopping;
            guard.child = None;
            #[cfg(windows)]
            { guard.job.take(); }
            if !requested {
                if let Some(code) = status.code() {
                    if code != 0 {
                        guard.error = Some(format!("the engine exited with status {code}"));
                    }
                } else {
                    guard.error = Some("the engine was terminated unexpectedly".to_owned());
                }
            }
        }
    }

    let config = load_config_info();
    let mut error = config.error.clone();
    let settings = settings_from(config.value.as_ref());
    let status_path = status_path_from(config.value.as_ref());
    // Managed or external engine, both platforms: only a fresh
    // snapshot from a live duru-vpn process counts as running.
    let live_snapshot = read_snapshot(&status_path).filter(|snapshot| {
        snapshot.pid != std::process::id()
            && snapshot_fresh(snapshot)
            && pid_alive(snapshot.pid)
            && pid_is_engine(snapshot.pid)
    });

    let (managed, managed_pid, engine_error) = {
        let guard = lock(inner);
        (
            guard.child.is_some(),
            guard.child.as_ref().map(|child| child.id()),
            guard.error.clone(),
        )
    };

    let snapshot = match (managed_pid, live_snapshot) {
        (Some(pid), Some(mut snapshot)) if snapshot.pid == pid => {
            snapshot.running = true;
            Some(snapshot)
        }
        // The previous status file belongs to a dead instance; wait for the
        // freshly spawned engine to publish its own.
        (Some(_), _) => None,
        (None, Some(mut snapshot)) => {
            snapshot.running = true;
            Some(snapshot)
        }
        (None, None) => None,
    };

    let engine = if managed {
        match snapshot.as_ref().map(|snapshot| snapshot.state.as_str()) {
            Some("ready") => "running",
            _ => "starting",
        }
    } else if snapshot.is_some() {
        "external"
    } else if engine_error.is_some() {
        "error"
    } else {
        "stopped"
    };

    if error.is_none() && engine == "error" {
        error = engine_error;
    }

    if !managed {
        if let Some(snapshot) = snapshot.as_ref() {
            let marker = format!("external engine pid={}", snapshot.pid);
            let mut guard = lock(inner);
            if !guard.log.iter().any(|line| line.contains(&marker)) {
                push_log(&mut guard, format!("attached to {marker}"));
            }
        }
    }

    let logs = if include_logs {
        let guard = lock(inner);
        guard.log.iter().cloned().collect()
    } else {
        Vec::new()
    };

    // Engine-reported pause wins; the flag covers older engines and the
    // moment before the engine's next status publish.
    let traffic_paused = snapshot
        .as_ref()
        .map(|snapshot| snapshot.paused.unwrap_or_else(pause_flag_present))
        .unwrap_or(false);

    Ok(UiState {
        engine: engine.to_owned(),
        managed,
        streams: snapshot.as_ref().and_then(|s| network::streams(parse_listen(&s.socks).ok()?.port())),
        snapshot,
        logs,
        config_path: config.path.display().to_string(),
        settings,
        error,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        binary_path: find_binary().map(|path| path.display().to_string()),
        demo: false,
        mobile: false,
        platform: platform(),
        traffic_paused,
        pause_resume_at: if traffic_paused {
            pause_resume_at()
        } else {
            None
        },
        network: network::interfaces(),
        elevated: duru_vpn::engine::tun::has_net_admin(),
        auto_connect: elevation::AUTO_CONNECT.load(std::sync::atomic::Ordering::SeqCst),
    })
}

// ---------------------------------------------------------------------------
// Settings writer (toml_edit keeps comments and unknown keys intact)
// ---------------------------------------------------------------------------

fn parse_listen(raw: &str) -> Result<SocketAddr, String> {
    let trimmed = raw.trim();
    if let Ok(address) = trimmed.parse::<SocketAddr>() {
        if address.port() == 0 {
            return Err("the listen port must not be 0".to_owned());
        }
        return Ok(address);
    }
    if let Some((host, port)) = trimmed.rsplit_once(':') {
        if host.eq_ignore_ascii_case("localhost") {
            let address = format!("127.0.0.1:{port}")
                .parse::<SocketAddr>()
                .map_err(|_| format!("`{raw}` is not a valid listen address"))?;
            if address.port() == 0 {
                return Err("the listen port must not be 0".to_owned());
            }
            return Ok(address);
        }
    }
    Err(format!("`{raw}` is not a valid listen address"))
}

fn ensure_table<'a>(
    document: &'a mut toml_edit::DocumentMut,
    name: &str,
) -> Result<&'a mut toml_edit::Table, String> {
    if !document.as_table().contains_key(name) {
        document
            .as_table_mut()
            .insert(name, toml_edit::Item::Table(toml_edit::Table::new()));
    }
    document
        .get_mut(name)
        .and_then(|item| item.as_table_mut())
        .ok_or_else(|| format!("`{name}` must be a TOML table in the configuration"))
}

fn write_settings(path: &Path, settings: &Settings) -> Result<(), String> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => DEFAULT_CONFIG.to_owned(),
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    let mut document = raw
        .parse::<toml_edit::DocumentMut>()
        .map_err(|err| format!("cannot edit {}: {err}", path.display()))?;

    let listen = parse_listen(&settings.socks_listen)?;

    {
        use toml_edit::value;

        let tor = ensure_table(&mut document, "tor")?;
        tor["lanes"] = value(settings.lanes.clamp(1, 16) as i64);
        tor["connect_mode"] = value(if settings.connect_mode == "strict" {
            "strict"
        } else {
            "optimistic"
        });
        tor["connect_timeout_s"] = value(settings.connect_timeout_s.clamp(3, 300) as i64);
        tor["connect_attempts"] = value(settings.connect_attempts.clamp(1, 8) as i64);
        tor["prewarm"] = value(settings.prewarm);
        let exit_country = settings
            .exit_country
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_uppercase)
            .filter(|code| code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()));
        match exit_country {
            Some(code) => tor["exit_country"] = value(code),
            None => {
                tor.remove("exit_country");
            }
        }

        let socks = ensure_table(&mut document, "socks")?;
        socks["listen"] = value(listen.to_string());
        // An explicitly configured non-loopback address opts in to LAN access.
        socks["allow_non_loopback"] = value(!listen.ip().is_loopback());

        let share = ensure_table(&mut document, "share")?;
        share["enabled"] = value(settings.share_enabled);
        share["port"] = value(settings.share_port as i64);
        share["username"] = value(settings.share_username.trim());
        share["password"] = value(settings.share_password.trim());

        let log = ensure_table(&mut document, "log")?;
        log["log_targets"] = value(settings.log_targets);

        let engine = ensure_table(&mut document, "engine")?;
        engine["backend"] = value(match settings.backend.as_str() {
            "auto" => "auto",
            "aether" => "aether",
            "psiphon" => "psiphon",
            "subscription" => "subscription",
            "lantern" => "lantern",
            "xray" => "xray",
            "sing-box" => "sing-box",
            "proton" => "proton",
            "dns-tunnel" => "dns-tunnel",
            "chain" => "chain",
            _ => "tor",
        });
        let hops: toml_edit::Array = settings.chain.iter().map(String::as_str).collect();
        engine["chain"] = value(hops);
        engine["aether_mode"] = value(match settings.aether_mode.as_str() {
            "aether-tor" => "aether-tor",
            "tor-aether" => "tor-aether",
            _ => "aether",
        });
        engine["aether_protocol"] = value(match settings.aether_protocol.as_str() {
            "wg" => "wg",
            "gool" => "gool",
            "mim" => "mim",
            _ => "masque",
        });
        engine["aether_scan"] = value(match settings.aether_scan.as_str() {
            "turbo" => "turbo",
            "thorough" => "thorough",
            "verified" => "verified",
            "ironclad" => "ironclad",
            _ => "balanced",
        });
        engine["aether_ip"] = value(match settings.aether_ip.as_str() {
            "v6" => "v6",
            "dual" => "dual",
            _ => "v4",
        });
        engine["aether_noize"] = value(
            match settings.aether_noize.as_str() {
                "off" => "off",
                "light" => "light",
                "firewall" => "firewall",
                "balanced" => "balanced",
                "gfw" => "gfw",
                "aggressive" => "aggressive",
                _ => "default",
            },
        );
        engine["psiphon_region"] = value(settings.psiphon_region.as_str());
        engine["psiphon_protocol"] = value(settings.psiphon_protocol.as_str());
        engine["psiphon_aggressive"] = value(settings.psiphon_aggressive);
        engine["aether_h2"] = value(settings.aether_h2);
        engine["aether_fragment"] = value(settings.aether_fragment);
        engine["aether_quick_reconnect"] = value(settings.aether_quick_reconnect);
        let peer = settings
            .aether_peer
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        match peer {
            Some(peer) => engine["aether_peer"] = value(peer),
            None => {
                engine.remove("aether_peer");
            }
        }
        let exit_loc = settings
            .aether_exit_loc
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        match exit_loc {
            Some(loc) => engine["aether_exit_loc"] = value(loc),
            None => {
                engine.remove("aether_exit_loc");
            }
        }
        // Smart Location is the absence of the key, like the other
        // optional engine choices.
        let lantern_country = settings
            .lantern_country
            .as_deref()
            .map(str::trim)
            .filter(|value| value.len() == 2 && value.bytes().all(|c| c.is_ascii_alphabetic()))
            .map(|value| value.to_ascii_uppercase());
        match lantern_country {
            Some(code) => engine["lantern_country"] = value(code),
            None => {
                engine.remove("lantern_country");
            }
        }
        engine["dns_provider"] = value(match settings.dns_provider.as_str() {
            "stormdns" => "stormdns",
            "dnstt" => "dnstt",
            "vaydns" => "vaydns",
            "soar" => "soar",
            _ => "masterdns",
        });
        engine["dns_domain"] = value(settings.dns_domain.trim());
        engine["dns_pubkey"] = value(settings.dns_pubkey.trim());
        engine["dns_resolvers"] = value(settings.dns_resolvers.trim());
        engine["dns_encryption"] = value(match settings.dns_encryption.as_str() {
            "none" => "none",
            "xor" => "xor",
            "aes-128-gcm" => "aes-128-gcm",
            "aes-192-gcm" => "aes-192-gcm",
            "aes-256-gcm" => "aes-256-gcm",
            _ => "chacha20",
        });
        if settings.dns_key.is_empty() {
            engine.remove("dns_key");
        } else {
            engine["dns_key"] = value(settings.dns_key.as_str());
        }
        engine["dns_transport"] = value(match settings.dns_transport.as_str() {
            "on" => "on",
            "only" => "only",
            "off" => "off",
            _ => "auto",
        });
        engine["dns_discovery"] = value(settings.dns_discovery);
        let dns_country = settings
            .dns_country
            .as_deref()
            .map(str::trim)
            .filter(|value| value.len() == 2 && value.bytes().all(|c| c.is_ascii_alphabetic()))
            .map(|value| value.to_ascii_uppercase());
        match dns_country {
            Some(code) => engine["dns_country"] = value(code),
            None => {
                engine.remove("dns_country");
            }
        }

        let tun = ensure_table(&mut document, "tun")?;
        tun["enabled"] = value(settings.tun_enabled);
        tun["kill_switch"] = value(settings.tun_kill_switch);
        tun["dns"] = value(settings.tun_dns.as_str());
        tun["dns_addr"] = value(settings.tun_dns_addr.trim());
        tun["ip_leak_protection"] = value(settings.ip_leak_protection);
        tun["bypass_services"] = value(settings.bypass_services.iter().map(String::as_str).collect::<toml_edit::Array>());
        tun["bypass_enabled"] = value(settings.bypass_enabled);
        tun["bypass_lan"] = value(settings.bypass_lan);
        tun["bypass"] = value(settings.bypass.iter().map(String::as_str).collect::<toml_edit::Array>());
        // Only write the key when used (or already present), so saving
        // unrelated settings never depends on engine support for it.
        let bypass_processes = normalize_processes(settings.bypass_processes.clone());
        if !bypass_processes.is_empty() || tun.contains_key("bypass_processes") {
            tun["bypass_processes"] = value(bypass_processes.iter().map(String::as_str).collect::<toml_edit::Array>());
        }
        let bypass_apps: Vec<&str> = settings
            .bypass_apps
            .iter()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .collect();
        tun["bypass_apps"] = value(bypass_apps.into_iter().collect::<toml_edit::Array>());
        tun["bypass_mode"] = value(if settings.bypass_mode == "only" {
            "only"
        } else {
            "exclude"
        });

        let bridge_lines: Vec<String> = settings
            .bridge_lines
            .iter()
            .map(|line| line.trim().to_owned())
            .filter(|line| !line.is_empty())
            .collect();
        let tor = ensure_table(&mut document, "tor")?;
        if bridge_lines.is_empty() {
            tor.remove("bridges");
        } else {
            let mut array = toml_edit::Array::new();
            for line in &bridge_lines {
                array.push(line.as_str());
            }
            tor["bridges"] = value(array);
        }

        let bridges = ensure_table(&mut document, "bridges")?;
        bridges["enabled"] = value(settings.bridges_enabled);
        bridges["mode"] = value(if settings.bridges_mode == "manual" {
            "manual"
        } else {
            "auto"
        });
        bridges["include_builtin"] = value(settings.bridges_include_builtin);
        let selected = settings
            .bridges_selected
            .as_deref()
            .map(str::trim)
            .filter(|line| !line.is_empty());
        match selected {
            Some(line) => bridges["selected"] = value(line),
            None => {
                bridges.remove("selected");
            }
        }
        bridges["auto_update"] = value(settings.bridges_auto_update);
        bridges["monitor"] = value(settings.bridges_monitor);
        bridges["fetch_relays"] = value(settings.bridges_fetch_relays);
        bridges["update_interval_s"] = value(
            settings.bridges_update_interval_s.clamp(300, 7 * 86_400) as i64,
        );
        bridges["monitor_interval_s"] =
            value(settings.bridges_monitor_interval_s.clamp(60, 86_400) as i64);
        bridges["max_fresh"] = value(settings.bridges_max_fresh.clamp(4, 64) as i64);
        bridges["top_n"] = value(settings.bridges_top_n.clamp(1, 6) as i64);
        bridges["startup_probe_limit"] =
            value(settings.bridges_startup_probe_limit.clamp(0, 12) as i64);
        let country = settings
            .bridges_fetch_country
            .as_deref()
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .map(str::to_ascii_uppercase);
        match country {
            Some(code) => bridges["fetch_country"] = value(code),
            None => {
                bridges.remove("fetch_country");
            }
        }
    }

    let serialized = document.to_string();
    let mut config: duru_vpn::config::Config = toml::from_str(&serialized)
        .map_err(|err| format!("invalid configuration: {err}"))?;
    config.validate_settings().map_err(|err| err.to_string())?;
    #[cfg(target_os = "android")]
    mobile::validate_proxy(&config)?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
    }

    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    let temporary = path.with_extension(format!("tmp.{}.{}", std::process::id(), SystemTime::now()
        .duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()));
    let mut file = duru_vpn::private_file().write(true).create_new(true)
        .open(&temporary)
        .map_err(|err| format!("failed to open {}: {err}", temporary.display()))?;

    let result = (|| -> std::io::Result<()> {
        file.write_all(serialized.as_bytes())?;
        // The configuration can hold the SOCKS password, so never keep a
        // permissive mode inherited from an older file.
        #[cfg(unix)]
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&temporary);
        return Err(format!("failed to replace {}: {err}", path.display()));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Exit check through the local Tor SOCKS port
// ---------------------------------------------------------------------------

fn socks_password(root: Option<&toml::Value>) -> Result<Option<String>, String> {
    let Some(socks) = root.and_then(|value| value.get("socks")) else {
        return Ok(None);
    };

    if let Some(file) = socks
        .get("password_file")
        .and_then(toml::Value::as_str)
    {
        let raw = fs::read_to_string(file)
            .map_err(|err| format!("cannot read password file {file}: {err}"))?;
        let password = raw.trim();
        if password.is_empty() {
            return Err(format!("password file {file} is empty"));
        }
        return Ok(Some(password.to_owned()));
    }

    Ok(socks
        .get("password")
        .and_then(toml::Value::as_str)
        .map(str::to_owned))
}

fn url_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(*byte, b'-' | b'.' | b'_' | b'~');
        if keep {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn probe_address(raw: &str) -> Result<String, String> {
    // A wildcard bind is reachable through loopback, which is more reliable
    // than connecting to 0.0.0.0 or [::] directly.
    let declared = parse_listen(raw)?;
    if declared.ip().is_unspecified() {
        let loopback = match declared.ip() {
            IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
        };
        return Ok(SocketAddr::new(loopback, declared.port()).to_string());
    }
    Ok(declared.to_string())
}

fn proxy_client() -> Result<(reqwest::Client,String), String> {
    let config = load_config_info();
    let settings = settings_from(config.value.as_ref());
    let listen = probe_address(&settings.socks_listen)?;

    let username = config
        .value
        .as_ref()
        .and_then(|value| value.get("socks"))
        .and_then(|socks| socks.get("username"))
        .and_then(toml::Value::as_str)
        .unwrap_or("duru-vpn");

    let proxy_url = if matches!(settings.backend.as_str(), "aether" | "psiphon" | "subscription" | "lantern" | "xray" | "sing-box" | "proton" | "dns-tunnel" | "chain") {
        // Both sidecars expose unauthenticated loopback SOCKS.
        format!("socks5h://{listen}")
    } else {
        match socks_password(config.value.as_ref())? {
            Some(password) => format!(
                "socks5h://{}:{}@{}",
                url_encode(username),
                url_encode(&password),
                listen
            ),
            None => format!("socks5h://{listen}"),
        }
    };

    let proxy = reqwest::Proxy::all(proxy_url.as_str())
        .map_err(|err| format!("invalid SOCKS proxy {listen}: {err}"))?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .proxy(proxy)
        .timeout(Duration::from_secs(35))
        .build()
        .map_err(|err| format!("failed to create the HTTP client: {err}"))?;

    Ok((client,listen))
}

#[tauri::command]
async fn speed_check() -> Result<f64,String> {
    let (client,_) = proxy_client()?;
    let started = Instant::now();
    let response = client.get("https://speed.cloudflare.com/__down?bytes=1000000")
        .send().await.map_err(|_| "Download test failed")?;
    if !response.status().is_success() {return Err("Speed test unavailable".into());}
    let bytes = response.bytes().await.map_err(|_| "Download interrupted")?;
    if bytes.len()!=1_000_000 {return Err("Incomplete download".into());}
    Ok(8.0 / started.elapsed().as_secs_f64().max(0.001))
}

async fn run_exit_check() -> Result<ExitCheck,String> {
    let (client,listen)=proxy_client()?;
    let started = Instant::now();
    let response = client
        .get(CHECK_URL)
        .send()
        .await
        .map_err(|err| {
            format!(
                "could not reach Tor through {listen}: {}",
                err.without_url()
            )
        })?;

    if !response.status().is_success() {
        return Err(format!(
            "check.torproject.org answered with HTTP {}",
            response.status().as_u16()
        ));
    }

    let answer: TorProjectAnswer = response
        .json()
        .await
        .map_err(|err| format!("unexpected answer from check.torproject.org: {err}"))?;

    Ok(ExitCheck {
        ip: answer.ip,
        is_tor: answer.is_tor,
        latency_ms: started.elapsed().as_millis() as u64,
    })
}

// ---------------------------------------------------------------------------
// Timestamps for UI log lines (compact ISO-8601, UTC)
// ---------------------------------------------------------------------------

fn iso_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let (hour, minute, second) = (rest / 3_600, (rest % 3_600) / 60, rest % 60);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    // Howard Hinnant's days → civil date algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

// ---------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------

#[tauri::command]
async fn get_state(state: State<'_, AppState>, include_logs: Option<bool>) -> Result<UiState, String> {
    let inner = state.inner.clone();
    let data = tauri::async_runtime::spawn_blocking(move || build_state(&inner, include_logs.unwrap_or(false)))
        .await
        .map_err(|err| format!("state task failed: {err}"))??;
    if matches!(data.engine.as_str(), "stopped" | "error") {
        share::stop(&state).await;
    }
    Ok(data)
}

#[tauri::command]
async fn start_engine(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    #[cfg(target_os = "android")]
    let result = {
        let inner = state.inner.clone();
        tauri::async_runtime::spawn_blocking(move || mobile::start_engine(&inner))
            .await
            .map_err(|err| format!("start task failed: {err}"))?
    };
    #[cfg(not(target_os = "android"))]
    let result = {
        let inner = state.inner.clone();
        let lifecycle = state.lifecycle.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _operation = lock(&lifecycle);
            start_impl(&app, &inner)
        })
        .await
        .map_err(|err| format!("start task failed: {err}"))?
    };
    if result.is_ok() {
        share::start_from_config(&state).await;
    }
    result
}

#[tauri::command]
async fn stop_engine(state: State<'_, AppState>) -> Result<(), String> {
    share::stop(&state).await;
    #[cfg(target_os = "android")]
    {
        mobile::stop_engine(&state.inner).await
    }
    #[cfg(not(target_os = "android"))]
    {
        let inner = state.inner.clone();
        let lifecycle = state.lifecycle.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _operation = lock(&lifecycle);
            stop_impl(&inner)
        })
        .await
        .map_err(|err| format!("stop task failed: {err}"))?
    }
}

#[tauri::command]
async fn save_settings(state: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    {
        let _write = lock(&state.writes);
        let path = resolve_config()?;
        write_settings(&path, &settings)?;
        log_line(
            &state.inner,
            format!("settings saved to {}", path.display()),
        );
    }
    share::sync_after_settings(&state).await;
    Ok(())
}

#[tauri::command]
async fn exit_check() -> Result<ExitCheck, String> {
    run_exit_check().await
}

#[tauri::command(async)]
fn clear_logs(state: State<'_, AppState>) -> Result<(), String> {
    lock(&state.inner).log.clear();
    Ok(())
}

#[tauri::command(async)]
fn open_config() -> Result<(), String> {
    let path = resolve_config()?;
    #[cfg(target_os = "android")]
    {
        let _ = path;
        return Err(
            "the configuration file is not exposed by Android; edit settings in the app".to_owned(),
        );
    }
    #[cfg(not(target_os = "android"))]
    {
        Command::new(if cfg!(windows) { "notepad.exe" } else { "xdg-open" })
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("failed to open {}: {err}", path.display()))?;
        Ok(())
    }
}

#[tauri::command]
async fn bridges_report() -> Result<serde_json::Value, String> {
    bridges_json(false, false).await
}

#[tauri::command]
async fn bridges_probe() -> Result<serde_json::Value, String> {
    bridges_json(true, false).await
}

#[tauri::command]
async fn bridges_update() -> Result<serde_json::Value, String> {
    bridges_json(false, true).await
}

async fn bridges_json(probe: bool, update: bool) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        let path = resolve_config()?;
        let cfg = duru_vpn::config::Config::load(&path)
            .map_err(|err| format!("invalid configuration: {err:#}"))?;
        let report = duru_vpn::engine::bridges::report_with(&cfg, probe, update)
            .await
            .map_err(|err| format!("bridge ranking failed: {err:#}"))?;
        serde_json::to_value(report)
            .map_err(|err| format!("cannot serialize the bridge report: {err}"))
    }
    #[cfg(not(target_os = "android"))]
    {
        tauri::async_runtime::spawn_blocking(move || run_bridges_command(probe, update, false))
            .await
            .map_err(|err| format!("bridges task failed: {err}"))?
    }
}

#[tauri::command]
async fn vpn_start(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        let status = mobile::vpn::start(&app).await?;
        serde_json::to_value(status).map_err(|err| err.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err("the Android VPN is not available on this platform".to_owned())
    }
}

#[tauri::command]
async fn vpn_stop(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        let status = mobile::vpn::stop(&app).await?;
        serde_json::to_value(status).map_err(|err| err.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err("the Android VPN is not available on this platform".to_owned())
    }
}

#[tauri::command]
async fn vpn_control(app: tauri::AppHandle, action: String) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        let status = mobile::vpn::control(&app, &action).await?;
        serde_json::to_value(status).map_err(|err| err.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        // Desktop pause/resume: write/remove the pause flag the engine
        // polls. Pause goes direct and unprotected with the engine
        // warm; "pause5" also arms the auto-resume timer.
        let result = tauri::async_runtime::spawn_blocking({
            let app = app.clone();
            move || match action.as_str() {
                "pause" => set_paused(true)
                    .map(|()| serde_json::json!({"paused": true, "pauseResumeAt": null})),
                "pause5" => pause_for(Some(app), PAUSE_FOR_DURATION).map(|deadline| {
                    serde_json::json!({"paused": true, "pauseResumeAt": deadline})
                }),
                "resume" => set_paused(false)
                    .map(|()| serde_json::json!({"paused": false, "pauseResumeAt": null})),
                // Sound preferences are stored by the webview on desktop.
                "mute" | "unmute" => Ok(serde_json::json!({
                    "paused": pause_flag_present(),
                    "pauseResumeAt": pause_resume_at(),
                })),
                other => Err(format!("unknown VPN control action: {other}")),
            }
        })
        .await
        .map_err(|err| format!("vpn control task failed: {err}"))?;
        if result.is_ok() {
            update_tray_tooltip(&app);
        }
        result
    }
}

#[tauri::command]
async fn vpn_privacy(app: tauri::AppHandle, action: String) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        mobile::vpn::privacy(&app, &action).await
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, action);
        Err("Only available on Android".to_owned())
    }
}

#[tauri::command]
async fn vpn_status(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        let status = mobile::vpn::status(&app).await?;
        serde_json::to_value(status).map_err(|err| err.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err("the Android VPN is not available on this platform".to_owned())
    }
}

#[tauri::command]
async fn share_status(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<share::ShareStatusView, String> {
    Ok(share::status(&app, &state).await)
}

#[tauri::command]
async fn paste_subscription(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        mobile::vpn::paste_subscription(&app).await
    }
    #[cfg(not(target_os = "android"))]
    {
        use tauri_plugin_clipboard_manager::ClipboardExt;
        let text = app
            .clipboard()
            .read_text()
            .map_err(|_| "Clipboard unavailable".to_owned())?;
        ensure_clipboard_size(&text)?;
        Ok(serde_json::json!({ "text": text }))
    }
}

/// Clear the system clipboard after a subscription import, at the user's
/// explicit request (the subscription link is a secret).
#[tauri::command]
async fn clear_clipboard(app: tauri::AppHandle) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let _ = app;
        Err("Clipboard unavailable".into())
    }
    #[cfg(not(target_os = "android"))]
    {
        use tauri_plugin_clipboard_manager::ClipboardExt;
        app.clipboard()
            .clear()
            .map_err(|_| "Could not clear the clipboard".to_owned())
    }
}

fn ensure_clipboard_size(text: &str) -> Result<(), String> {
    if text.len() > 2 << 20 {
        Err("Clipboard input exceeds 2 MiB".into())
    } else {
        Ok(())
    }
}

/// Parse `tasklist /FO CSV /NH` output into process names.
#[cfg(any(windows, test))]
fn parse_tasklist_csv(raw: &str) -> Vec<String> {
    raw.lines()
        .filter_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix('"')?;
            let end = rest.find('"')?;
            Some(rest[..end].to_owned())
        })
        .collect()
}

/// Running process names for the desktop bypass picker.
#[cfg(not(target_os = "android"))]
fn running_processes() -> Vec<String> {
    #[cfg(windows)]
    let names = {
        use std::os::windows::process::CommandExt;
        output_with_timeout(
            {
                let mut cmd = Command::new("tasklist");
                cmd.args(["/FO", "CSV", "/NH"])
                    .creation_flags(0x08000000); // CREATE_NO_WINDOW
                cmd
            },
            Duration::from_secs(10),
        )
            .map(|output| parse_tasklist_csv(&String::from_utf8_lossy(&output.stdout)))
            .unwrap_or_default()
    };
    #[cfg(unix)]
    let names = {
        let mut names = Vec::new();
        if let Ok(entries) = fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let file_name = entry.file_name();
                if !file_name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                if let Ok(comm) = fs::read_to_string(entry.path().join("comm")) {
                    names.push(comm.trim().to_owned());
                }
            }
        }
        if names.is_empty() {
            // Non-Linux unix fallback.
            if let Ok(output) = Command::new("ps").args(["-eo", "comm="]).output() {
                names = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(|line| line.trim().to_owned())
                    .collect();
            }
        }
        names
    };
    let mut names = normalize_processes(names);
    names.sort_by_key(|name| name.to_ascii_lowercase());
    names.truncate(1024);
    names
}

#[tauri::command]
async fn list_installed_apps(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        mobile::vpn::installed_apps(&app).await
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        let apps = tauri::async_runtime::spawn_blocking(running_processes)
            .await
            .map_err(|err| format!("process list task failed: {err}"))?
            .into_iter()
            .map(|name| {
                serde_json::json!({"package": name, "label": name, "system": false, "icon": ""})
            })
            .collect::<Vec<_>>();
        Ok(serde_json::json!({"apps": apps, "supported": true}))
    }
}

/// Run a command capturing stdout/stderr, killing it after `timeout`.
/// A hung helper must never stall the UI or leak a child forever.
fn output_with_timeout(
    mut command: Command,
    timeout: Duration,
) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = out_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = err_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Ok(std::process::Output {
        status,
        stdout: out_thread.join().unwrap_or_default(),
        stderr: err_thread.join().unwrap_or_default(),
    })
}

/// Run `duru-vpn bridges [--probe] --json --config <path>` and return its JSON.
fn run_bridges_command(probe: bool, update: bool, daily: bool) -> Result<serde_json::Value, String> {
    let binary = find_binary().ok_or_else(|| "the duru-vpn binary was not found".to_owned())?;
    let path = resolve_config()?;
    let mut command = Command::new(&binary);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
        .arg("bridges")
        .arg("--json")
        .arg("--config")
        .arg(&path);
    if probe {
        command.arg("--probe");
    }
    if update {
        command.arg("--update");
    }
    if daily {
        command.arg("--daily");
    }
    // Probe/update can legitimately take minutes on filtered networks;
    // a plain report cannot. Either way the child is bounded.
    let timeout = if probe || update || daily {
        Duration::from_secs(600)
    } else {
        Duration::from_secs(60)
    };
    let output = output_with_timeout(command, timeout)
        .map_err(|err| format!("failed to run {}: {err}", binary.display()))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if detail.is_empty() {
            "duru-vpn bridges failed".to_owned()
        } else {
            detail
        });
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("unexpected output from duru-vpn bridges: {err}"))
}

fn load_engine_config() -> Result<duru_vpn::config::Config, String> {
    let path = resolve_config()?;
    duru_vpn::config::Config::load(&path).map_err(|error| format!("invalid configuration: {error:#}"))
}

#[tauri::command(async)]
fn proton_profile_ready() -> Result<bool, String> {
    Ok(duru_vpn::engine::proton::check_profile(&load_engine_config()?).is_ok())
}

#[tauri::command(async)]
fn import_proton_profile(profile: String) -> Result<(), String> {
    duru_vpn::engine::proton::install_profile(&load_engine_config()?, &profile)
        .map_err(|error| error.to_string())
}

/// Verified public resolver list refreshed every two hours by the
/// `Refresh verified resolvers` workflow and published to the `resolvers`
/// branch. Used as the fallback when neither cache nor network is available.
const VERIFIED_RESOLVERS_URL: &str =
    "https://raw.githubusercontent.com/arsalan-codes/duru-vpn/resolvers/verified.json";
const BUNDLED_RESOLVERS: &str = include_str!("../../../resolvers/verified.json");

fn valid_resolver_document(bytes: &[u8]) -> Option<serde_json::Value> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    value.get("verified")?.as_array()?;
    Some(value)
}

/// Verified public resolvers, refreshed every two hours by the
/// Refresh verified resolvers workflow. Uses a fresh cache when available,
/// fetches the published list, and falls back to the bundled snapshot.
#[tauri::command]
async fn verified_resolvers(force: Option<bool>) -> Result<serde_json::Value, String> {
    let cache = resolve_config()
        .ok()
        .and_then(|path| path.parent().map(|dir| dir.join("verified-resolvers.json")));
    let fresh_window = Duration::from_secs(30 * 60);
    if force != Some(true) {
        if let Some(path) = &cache {
            if let Ok(meta) = fs::metadata(path) {
                if meta
                    .modified()
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|age| age < fresh_window)
                {
                    if let Ok(bytes) = fs::read(path) {
                        if let Some(value) = valid_resolver_document(&bytes) {
                            return Ok(value);
                        }
                    }
                }
            }
        }
    }
    let fetched = async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .user_agent("DuruVPN")
            .build()
            .ok()?;
        let response = client.get(VERIFIED_RESOLVERS_URL).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let bytes = response.bytes().await.ok()?;
        if bytes.len() > 1_000_000 {
            return None;
        }
        valid_resolver_document(&bytes)
    }
    .await;
    if let Some(value) = fetched {
        if let Some(path) = &cache {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(path, serde_json::to_vec_pretty(&value).unwrap_or_default());
        }
        return Ok(value);
    }
    if let Some(path) = &cache {
        if let Ok(bytes) = fs::read(path) {
            if let Some(value) = valid_resolver_document(&bytes) {
                return Ok(value);
            }
        }
    }
    valid_resolver_document(BUNDLED_RESOLVERS.as_bytes())
        .ok_or_else(|| "verified resolver list is unavailable".to_owned())
}

/// Countries Lantern offered on the last connection, cached by the
/// sidecar in `<data_dir>/lantern/locations.json` (country and city
/// only, no server tags). Empty until Lantern has connected once.
#[tauri::command(async)]
fn lantern_locations() -> Result<serde_json::Value, String> {
    let cfg = load_engine_config()?;
    let path = cfg.paths.data_dir.join("lantern").join("locations.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Ok(serde_json::json!([]));
    };
    // A torn or stale cache must never break the picker: only
    // well-formed two-letter entries reach the UI.
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::json!([]));
    let entries: Vec<serde_json::Value> = parsed
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|item| {
                    item.get("country_code")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|code| {
                            code.len() == 2 && code.bytes().all(|c| c.is_ascii_uppercase())
                        })
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    Ok(serde_json::Value::Array(entries))
}

#[tauri::command(async)]
fn psiphon_profile_ready() -> Result<bool, String> {
    let config = load_engine_config()?;
    Ok(duru_vpn::engine::psiphon::profile_exists(&config))
}

#[tauri::command(async)]
fn import_psiphon_profile(profile: String, server_list: String) -> Result<(), String> {
    let config = load_engine_config()?;
    duru_vpn::engine::psiphon::install_profile(&config, &profile, server_list)
        .map_err(|err| err.to_string())
}

async fn maintain_bridge_cache() {
    // Catch up at launch (also while disconnected) and let the core's
    // persistent deadlines and lease deduplicate work across the app/CLI.
    loop {
        #[cfg(not(target_os = "android"))]
        let result = tauri::async_runtime::spawn_blocking(|| run_bridges_command(false, false, true))
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result.map(|_| ()));
        #[cfg(target_os = "android")]
        let result = match load_engine_config() {
            Ok(config) => duru_vpn::engine::bridge_monitor::run_daily(&config)
                .await
                .map_err(|error| error.to_string()),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            eprintln!("bridge maintenance: {error}");
        }
        duru_vpn::engine::bridge_monitor::wait_for_scheduler().await;
    }
}

// ---------------------------------------------------------------------------
// Desktop tray (Linux + Windows): close hides to tray, Quit stops the engine
// ---------------------------------------------------------------------------

#[cfg(not(target_os = "android"))]
static TRAY_AVAILABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(not(target_os = "android"))]
fn show_main_window(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg(not(target_os = "android"))]
fn tray_stop_engine(app: tauri::AppHandle, quit: bool) {
    use tauri::Manager;
    tauri::async_runtime::spawn(async move {
        let (inner, lifecycle) = {
            let state = app.state::<AppState>();
            (state.inner.clone(), state.lifecycle.clone())
        };
        share::manager().stop().await;
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let _operation = lock(&lifecycle);
            stop_impl(&inner)
        })
        .await;
        // Disconnect cancels any timed pause (clear_pause_flag in
        // stop_impl); mirror that in the tooltip.
        update_tray_tooltip(&app);
        if quit {
            use tauri::Manager;
            if let Some(window) = app.get_webview_window("main") {
                window_size::save_now_webview(&window);
            }
            app.exit(0);
        }
    });
}

#[cfg(not(target_os = "android"))]
fn setup_tray(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show = MenuItem::with_id(app, "show", "Show Duru VPN", true, None::<&str>)?;
    // Pause is direct and unprotected; say so in the menu itself, not
    // only in a tooltip the user may never hover.
    let pause = MenuItem::with_id(
        app,
        "pause",
        "Pause — direct, unprotected",
        true,
        None::<&str>,
    )?;
    let pause5 = MenuItem::with_id(
        app,
        "pause5",
        "Pause 5 min — direct, unprotected",
        true,
        None::<&str>,
    )?;
    let resume = MenuItem::with_id(app, "resume", "Resume — back through VPN", true, None::<&str>)?;
    let disconnect = MenuItem::with_id(app, "disconnect", "Disconnect", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[&show, &pause, &pause5, &resume, &disconnect, &quit],
    )?;

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("Duru VPN")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main_window(app),
            "pause" => {
                let _ = set_paused(true);
                update_tray_tooltip(app);
            }
            "pause5" => {
                let _ = pause_for(Some(app.clone()), PAUSE_FOR_DURATION);
                update_tray_tooltip(app);
            }
            "resume" => {
                let _ = set_paused(false);
                update_tray_tooltip(app);
            }
            "disconnect" => tray_stop_engine(app.clone(), false),
            "quit" => tray_stop_engine(app.clone(), true),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    TRAY_AVAILABLE.store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // WebKitGTK's DMA-BUF renderer can leave uninitialized GPU memory on
    // screen (colored horizontal stripes across cards) on some drivers, e.g.
    // Intel Haswell with Mesa on Wayland. The UI is lightweight, so default
    // to the shared-memory renderer; users can still override the variable.
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    // Elevated relaunch handoff: restore the original profile paths
    // before anything reads them, then wait for the parent to exit.
    #[cfg(not(target_os = "android"))]
    let handoff_parent = elevation::apply_handoff();
    // One desktop UI instance: a second launch brings the existing
    // window forward instead of fighting over the engine/config.
    #[cfg(not(target_os = "android"))]
    if !single_instance::acquire(handoff_parent) {
        return;
    }

    let inner = Arc::new(Mutex::new(Inner::default()));

    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();
    #[cfg(target_os = "android")]
    {
        builder = builder.plugin(mobile::vpn::plugin());
    }
    #[cfg(not(target_os = "android"))]
    {
        builder = builder.plugin(tauri_plugin_clipboard_manager::init());
    }
    let setup_inner = inner.clone();

    builder
        .manage(AppState {
            inner,
            writes: Mutex::new(()),
            share: share::manager().clone(),
            #[cfg(not(target_os = "android"))]
            lifecycle: Arc::new(Mutex::new(())),
        })
        .setup(move |app| {
            #[cfg(target_os = "android")]
            {
                mobile::setup(app, setup_inner.clone())?;
                // The window starts hidden so desktop can restore the
                // remembered size without a flash; Android has no such
                // restore step, so show it right away.
                use tauri::Manager;
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                }
            }
            #[cfg(not(target_os = "android"))]
            {
                let _ = &setup_inner;
                single_instance::watch_show_requests(app.handle().clone());
                window_size::restore(app);
                if let Err(err) = setup_tray(app) {
                    eprintln!("tray unavailable, close will exit normally: {err}");
                }
            }
            tauri::async_runtime::spawn(maintain_bridge_cache());
            Ok(())
        })
        .on_window_event(|window, event| {
            #[cfg(not(target_os = "android"))]
            match event {
                tauri::WindowEvent::Resized(_) => window_size::save_debounced(window),
                tauri::WindowEvent::CloseRequested { .. } => window_size::save_now(window),
                _ => {}
            }
            #[cfg(not(target_os = "android"))]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // Only hide when a tray icon exists to bring the window
                // back; otherwise closing exits as before. Quit (tray)
                // stops the engine and exits.
                // While the update installer runs, Restart Manager's
                // close must really close us so Setup can replace our
                // files; hiding to tray would lock them.
                if TRAY_AVAILABLE.load(std::sync::atomic::Ordering::SeqCst)
                    && !win_update::update_installing()
                {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            #[cfg(target_os = "android")]
            let _ = (window, event);
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            start_engine,
            stop_engine,
            save_settings,
            exit_check,
            loss_check,
            speed_check,
            clear_logs,
            open_config,
            bridges_report,
            bridges_probe,
            bridges_update,
            proton_profile_ready,
            paste_subscription,
            clear_clipboard,
            tools::server_library,
            tools::feedback,
            tools::default_psiphon,
            tools::open_page,
            tools::proton_account,
            tools::check_update,
            tools::install_update,
            tools::pause_update,
            tools::cancel_update,
            tools::update_download_state,
            tools::service_access,
            tools::exit_location,
            import_proton_profile,
            psiphon_profile_ready,
            verified_resolvers,
            lantern_locations,
            import_psiphon_profile,
            vpn_start,
            vpn_stop,
            vpn_status,
            vpn_control,
            vpn_privacy,
            share_status,
            list_installed_apps
        ])
        .run(tauri::generate_context!())
        .expect("error while running Duru VPN");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasklist_csv_names_are_parsed() {
        let raw = "\"firefox.exe\",\"1234\",\"Console\",\"1\",\"10,000 K\"\r\n\"Telegram.exe\",\"99\",\"Console\",\"1\",\"5,000 K\"\r\n";
        assert_eq!(parse_tasklist_csv(raw), vec!["firefox.exe", "Telegram.exe"]);
        assert!(parse_tasklist_csv("").is_empty());
    }

    #[test]
    fn civil_dates_are_correct() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
    }

    #[test]
    fn listen_parsing_accepts_ip_and_localhost() {
        assert_eq!(
            parse_listen("127.0.0.1:19050").unwrap().to_string(),
            "127.0.0.1:19050"
        );
        assert_eq!(
            parse_listen("localhost:9050").unwrap().to_string(),
            "127.0.0.1:9050"
        );
        assert!(parse_listen("example.com:9050").is_err());
        assert!(parse_listen("127.0.0.1:0").is_err());
    }

    #[test]
    fn probe_address_maps_wildcards_to_loopback() {
        assert_eq!(probe_address("0.0.0.0:19050").unwrap(), "127.0.0.1:19050");
        assert_eq!(probe_address("[::]:19050").unwrap(), "[::1]:19050");
        assert_eq!(
            probe_address("192.168.1.5:9050").unwrap(),
            "192.168.1.5:9050"
        );
        assert_eq!(
            probe_address("localhost:9050").unwrap(),
            "127.0.0.1:9050"
        );
    }

    #[test]
    #[ignore = "requires a running duru-vpn core on the configured SOCKS port"]
    fn live_exit_check_reaches_tor() {
        let result = tauri::async_runtime::block_on(run_exit_check()).expect("exit check");
        assert!(!result.ip.is_empty(), "exit IP should not be empty");
    }

    #[test]
    fn settings_round_trip_preserves_comments() {
        let dir = std::env::temp_dir().join(format!("duru-vpn-ui-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &path,
            "# keep me\n[tor]\nlanes = 1\n\n[socks]\nlisten = \"127.0.0.1:19050\"\n",
        )
        .unwrap();

        let settings = Settings {
            lanes: 4,
            connect_mode: "strict".to_owned(),
            connect_timeout_s: 25,
            connect_attempts: 3,
            prewarm: false,
            exit_country: Some("nl".to_owned()),
            socks_listen: "127.0.0.1:19050".to_owned(),
            share_enabled: true,
            share_port: 19055,
            share_username: "pair".to_owned(),
            share_password: "ABCD-EFGH-JKLM-NPQR".to_owned(),
            log_targets: true,
            tun_enabled: true,
            tun_kill_switch: false,
            ip_leak_protection: false,
            bypass_enabled: false,
            tun_dns: "over-tcp".into(),
            tun_dns_addr: "9.9.9.9".into(),
            bypass: Vec::new(),
            bypass_processes: vec!["firefox.exe".to_owned(), "C:\\Apps\\Telegram.exe".to_owned(), "FIREFOX.EXE".to_owned()],
            bypass_apps: vec!["com.example.app".to_owned()],
            bypass_services: vec!["ChatGPT".to_owned()],
            bypass_mode: "only".to_owned(),
            bypass_lan: true,
            bridges_enabled: true,
            bridges_mode: "manual".to_owned(),
            bridges_selected: Some(
                "Bridge 192.0.2.10:443 1111111111111111111111111111111111111111".to_owned(),
            ),
            bridges_include_builtin: true,
            bridge_lines: vec![
                "Bridge obfs4 192.0.2.1:443 FINGERPRINT cert=abc iat-mode=0".to_owned(),
            ],
            bridges_auto_update: true,
            bridges_monitor: false,
            bridges_fetch_relays: true,
            bridges_update_interval_s: 3600,
            bridges_monitor_interval_s: 600,
            bridges_max_fresh: 16,
            bridges_top_n: 4,
            bridges_startup_probe_limit: 2,
            bridges_fetch_country: Some("ir".to_owned()),
            backend: "aether".to_owned(),
            chain: Vec::new(),
            psiphon_region: "DE".into(),
            psiphon_protocol: "cdn-https".into(),
            psiphon_aggressive: true,
            aether_mode: "aether-tor".to_owned(),
            aether_protocol: "wg".to_owned(),
            aether_scan: "thorough".to_owned(),
            aether_ip: "dual".to_owned(),
            aether_noize: "gfw".to_owned(),
            aether_h2: true,
            aether_fragment: true,
            aether_quick_reconnect: false,
            aether_peer: Some("162.159.192.1:2408".to_owned()),
            aether_exit_loc: Some("!IR,RU".to_owned()),
            lantern_country: Some("de".to_owned()),
            dns_provider: "dnstt".to_owned(),
            dns_domain: "t.example.com".to_owned(),
            dns_pubkey: "a".repeat(64),
            dns_resolvers: "udp://8.8.8.8".to_owned(),
            dns_encryption: "aes-256-gcm".to_owned(),
            dns_key: "secret-key".to_owned(),
            dns_transport: "only".to_owned(),
            dns_discovery: true,
            dns_country: Some("ir".to_owned()),
        };

        write_settings(&path, &settings).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("# keep me"));

        let parsed: toml::Value = toml::from_str(&raw).unwrap();
        let read = settings_from(Some(&parsed));
        assert_eq!(read.lanes, 4);
        assert_eq!(read.connect_mode, "strict");
        assert_eq!(read.connect_timeout_s, 25);
        assert_eq!(read.connect_attempts, 3);
        assert!(!read.prewarm);
        assert_eq!(read.exit_country.as_deref(), Some("NL"));
        assert_eq!(parsed["tor"]["exit_country"].as_str(), Some("NL"));
        assert_eq!(read.bypass_apps, vec!["com.example.app".to_owned()]);
        assert_eq!(read.bypass_processes, vec!["firefox.exe".to_owned(), "Telegram.exe".to_owned()]);
        assert_eq!(parsed["tun"]["bypass_processes"].as_array().map(|a| a.len()), Some(2));
        assert_eq!(read.bypass_mode, "only");
        assert_eq!(parsed["tun"]["bypass_mode"].as_str(), Some("only"));
        assert_eq!(read.socks_listen, "127.0.0.1:19050");
        assert!(read.share_enabled);
        assert_eq!(read.share_port, 19055);
        assert_eq!(read.share_username, "pair");
        assert_eq!(read.share_password, "ABCD-EFGH-JKLM-NPQR");
        assert_eq!(parsed["share"]["enabled"].as_bool(), Some(true));
        assert_eq!(parsed["share"]["port"].as_integer(), Some(19055));
        assert_eq!(parsed["share"]["username"].as_str(), Some("pair"));
        assert_eq!(parsed["share"]["password"].as_str(), Some("ABCD-EFGH-JKLM-NPQR"));
        assert!(read.log_targets);
        assert!(read.tun_enabled);
        assert!(!read.tun_kill_switch);
        assert!(!read.ip_leak_protection);
        assert!(!read.bypass_enabled);
        assert_eq!(read.bypass_services, ["ChatGPT"]);
        assert_eq!(read.tun_dns, "over-tcp");
        assert_eq!(read.tun_dns_addr, "9.9.9.9");
        assert_eq!(parsed["socks"]["allow_non_loopback"].as_bool(), Some(false));
        assert_eq!(parsed["tun"]["enabled"].as_bool(), Some(true));
        assert_eq!(parsed["tun"]["kill_switch"].as_bool(), Some(false));
        assert!(read.bridges_enabled);
        assert_eq!(read.bridges_mode, "manual");
        assert_eq!(
            read.bridges_selected.as_deref(),
            Some("Bridge 192.0.2.10:443 1111111111111111111111111111111111111111")
        );
        assert_eq!(
            read.bridge_lines,
            vec!["Bridge obfs4 192.0.2.1:443 FINGERPRINT cert=abc iat-mode=0".to_owned()]
        );
        assert_eq!(read.backend, "aether");
        assert_eq!(read.aether_mode, "aether-tor");
        assert_eq!(read.aether_protocol, "wg");
        assert_eq!(read.aether_scan, "thorough");
        assert_eq!(read.aether_ip, "dual");
        assert_eq!(read.aether_noize, "gfw");
        assert_eq!(read.psiphon_region, "DE");
        assert_eq!(read.psiphon_protocol, "cdn-https");
        assert!(read.psiphon_aggressive);
        assert!(read.aether_h2);
        assert!(read.aether_fragment);
        assert!(!read.aether_quick_reconnect);
        assert_eq!(read.aether_peer.as_deref(), Some("162.159.192.1:2408"));
        assert_eq!(read.aether_exit_loc.as_deref(), Some("!IR,RU"));
        // Stored normalized; clearing it removes the key (Smart).
        assert_eq!(read.lantern_country.as_deref(), Some("DE"));
        assert_eq!(parsed["engine"]["lantern_country"].as_str(), Some("DE"));
        assert_eq!(read.dns_provider, "dnstt");
        assert_eq!(read.dns_domain, "t.example.com");
        assert_eq!(read.dns_encryption, "aes-256-gcm");
        assert_eq!(read.dns_key, "secret-key");
        assert_eq!(read.dns_transport, "only");
        assert!(read.dns_discovery);
        assert_eq!(read.dns_country.as_deref(), Some("IR"));
        assert_eq!(parsed["engine"]["dns_provider"].as_str(), Some("dnstt"));

        // Saving with no custom lines or selection removes those keys.
        let mut cleared = read.clone();
        cleared.bridge_lines.clear();
        cleared.bridges_selected = None;
        cleared.lantern_country = None;
        write_settings(&path, &cleared).unwrap();
        let parsed: toml::Value =
            toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(parsed["tor"].get("bridges").is_none());
        assert!(parsed["bridges"].get("selected").is_none());
        assert!(parsed["engine"].get("lantern_country").is_none());

        let valid = fs::read_to_string(&path).unwrap();
        cleared.socks_listen = "0.0.0.0:19050".to_owned();
        assert!(write_settings(&path, &cleared).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), valid);

        // Non-loopback upstream is allowed only after Pair & Share is off.
        cleared.backend = "auto".to_owned();
        assert!(write_settings(&path, &cleared).is_err());
        cleared.share_enabled = false;
        write_settings(&path, &cleared).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        let config: toml::Value = toml::from_str(&raw).unwrap();
        assert_eq!(settings_from(Some(&config)).backend, "auto");
        assert_eq!(config["socks"]["allow_non_loopback"].as_bool(), Some(true));
        assert_eq!(config["share"]["enabled"].as_bool(), Some(false));

        let _ = fs::remove_dir_all(&dir);
    }
}
