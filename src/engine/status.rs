use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use arti_client::TorClient;
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::config::{Config, ConnectMode};

use super::route_health::RouteHealth;
use super::runtime::EngineRuntime;

/// Arti can report a blockage while it is still making progress. Surface it
/// only when it persists, so a normal startup never looks like censorship.
const BLOCKED_GRACE: Duration = Duration::from_secs(20);

fn sustained_blockage(
    blocked_now: bool,
    since: &mut Option<Instant>,
    now: Instant,
    grace: Duration,
) -> bool {
    if !blocked_now {
        *since = None;
        return false;
    }
    let start = *since.get_or_insert(now);
    now.saturating_duration_since(start) >= grace
}

/// Fine-grained startup phase for the UI's connecting view. `state`
/// stays the coarse ready/bootstrapping/blocked signal; `phase` says
/// *where* startup currently is (notably the Windows TUN stages, where
/// "Connecting" used to hide adapter/route waits for tens of seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Installing the TUN front-end (sing-box/Wintun on Windows,
    /// tun2proxy on Linux).
    InstallingTun = 1,
    /// Tunnel backend bootstrapping (Tor/Aether/Psiphon/...).
    Bootstrapping = 2,
    /// SOCKS listener is up; traffic path not verified yet.
    SocksReady = 3,
    /// Adapter exists; routes / strict-route rules still settling.
    InstallingRoutes = 4,
    /// Verifying the installed tunnel actually carries traffic/DNS.
    Verifying = 5,
    Connected = 6,
    /// No usable network; waiting for connectivity to return.
    WaitingNetwork = 7,
    /// A startup attempt failed and another is being tried.
    Retrying = 8,
    /// Engine process up, nothing else settled yet. Also the fallback
    /// for a missing/unknown phase (older/newer status files), so a
    /// phase this build does not know never breaks status parsing.
    /// (`#[serde(other)]` must sit on the last variant.)
    #[default]
    #[serde(other)]
    Starting = 0,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Starting => "starting",
            Phase::InstallingTun => "installing_tun",
            Phase::Bootstrapping => "bootstrapping",
            Phase::SocksReady => "socks_ready",
            Phase::InstallingRoutes => "installing_routes",
            Phase::Verifying => "verifying",
            Phase::Connected => "connected",
            Phase::WaitingNetwork => "waiting_network",
            Phase::Retrying => "retrying",
        }
    }
}

/// Process-wide current phase, set at startup-stage transitions
/// (see `tun::start_windows`, and other engines as they adopt it) and
/// read by every status writer, so writers that do not own a stage
/// still publish the phase that stage announced.
static CURRENT_PHASE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_phase(phase: Phase) {
    CURRENT_PHASE.store(phase as u8, Ordering::Release);
}

/// Explicit TUN state published in every status snapshot, so the UI
/// never has to guess failure from log lines (a healthy Windows TUN
/// start logs "sing-box"/"wintun"/"administrator" routinely, and the
/// old log-regex warning fired mid-bootstrap on an already-elevated
/// process). Wire shape, injected by [`Publisher::write`] into every
/// snapshot regardless of which engine wrote it:
///
/// ```json
/// "tun_state": "disabled|pending|installing|active|failed|paused",
/// "tun_error": "exact failure string" | null,
/// "tun": { ..., "state": <same as tun_state>,
///          "error": <same as tun_error>,
///          "last_error": "most recent TUN error" | null }
/// ```
///
/// `tun_error` is non-null **only** when `tun_state` is `"failed"` —
/// a settled failure (engine ready/retrying/waiting with TUN down).
/// While a connect is still in progress (`pending`/`installing`) the
/// most recent error is diagnostics-only in `tun.last_error`, because
/// e.g. a failed parked pre-install is retried after bootstrap and
/// must not warn yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunState {
    Disabled,
    /// TUN enabled, front-end not installed yet (bootstrapping, or a
    /// failed pre-install whose retry is still coming).
    Pending,
    Installing,
    Active,
    Failed,
    Paused,
}

impl TunState {
    pub fn as_str(self) -> &'static str {
        match self {
            TunState::Disabled => "disabled",
            TunState::Pending => "pending",
            TunState::Installing => "installing",
            TunState::Active => "active",
            TunState::Failed => "failed",
            TunState::Paused => "paused",
        }
    }
}

/// Derive the published TUN state from what a status writer knows
/// locally plus the process-wide last TUN error. Local facts win:
/// an active front-end is `active` even if an earlier attempt left
/// an error behind, and Pause is the user's choice, never a failure.
pub(crate) fn derive_tun_state(
    enabled: bool,
    active: bool,
    paused: bool,
    phase: Phase,
    has_error: bool,
) -> TunState {
    if !enabled {
        return TunState::Disabled;
    }
    if active {
        return TunState::Active;
    }
    if paused {
        return TunState::Paused;
    }
    if has_error
        && matches!(
            phase,
            Phase::Retrying | Phase::WaitingNetwork | Phase::Connected | Phase::SocksReady
        )
    {
        // The attempt that owned the TUN install has ended (or the
        // engine is up without its tunnel): the failure is settled
        // enough to show the exact error.
        return TunState::Failed;
    }
    match phase {
        Phase::InstallingTun | Phase::InstallingRoutes | Phase::Verifying => {
            TunState::Installing
        }
        _ => TunState::Pending,
    }
}

/// Process-wide last TUN failure (exact sing-box/tun2proxy error),
/// set by `tun::start` and the Pause/Resume loop, cleared on a
/// successful start and at each new connect session. Writers do not
/// own this fact, so it lives beside `CURRENT_PHASE`.
static TUN_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// Actual adapter name of the running front-end, which can differ
/// from `cfg.tun.name` when a stale adapter forced an alternate
/// name on Windows (`duru0` taken -> `duru1`).
static TUN_NAME: Mutex<Option<String>> = Mutex::new(None);

/// Record the exact TUN failure for status publication. Collapsed
/// to one bounded line: status is a UI contract, not a log dump.
pub fn set_tun_error(error: impl Into<String>) {
    let error = error.into();
    let collapsed: String = error
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(600)
        .collect();
    if let Ok(mut guard) = TUN_ERROR.lock() {
        *guard = (!collapsed.is_empty()).then_some(collapsed);
    }
}

pub fn clear_tun_error() {
    if let Ok(mut guard) = TUN_ERROR.lock() {
        *guard = None;
    }
}

pub fn tun_error() -> Option<String> {
    TUN_ERROR.lock().ok().and_then(|guard| guard.clone())
}

pub fn set_tun_name(name: Option<String>) {
    if let Ok(mut guard) = TUN_NAME.lock() {
        *guard = name;
    }
}

pub fn tun_name() -> Option<String> {
    TUN_NAME.lock().ok().and_then(|guard| guard.clone())
}

/// Serialize a snapshot with the explicit TUN contract injected.
/// Pure given the process-wide facts, so the wire shape is testable
/// without touching the globals.
fn snapshot_document(
    snapshot: &Snapshot,
    last_error: Option<&str>,
    actual_name: Option<&str>,
) -> serde_json::Value {
    let mut value = serde_json::to_value(snapshot).unwrap_or_else(|_| serde_json::json!({}));
    let state = derive_tun_state(
        snapshot.tun.enabled,
        snapshot.tun.active,
        snapshot.paused,
        snapshot.phase,
        last_error.is_some(),
    );
    // Exact error only for a settled failure; see TunState docs.
    let error = (state == TunState::Failed).then_some(last_error).flatten();
    if let Some(object) = value.as_object_mut() {
        object.insert("tun_state".into(), state.as_str().into());
        object.insert(
            "tun_error".into(),
            error.map_or(serde_json::Value::Null, Into::into),
        );
        if let Some(tun) = object
            .get_mut("tun")
            .and_then(serde_json::Value::as_object_mut)
        {
            tun.insert("state".into(), state.as_str().into());
            tun.insert(
                "error".into(),
                error.map_or(serde_json::Value::Null, Into::into),
            );
            tun.insert(
                "last_error".into(),
                last_error.map_or(serde_json::Value::Null, Into::into),
            );
            if snapshot.tun.enabled {
                if let Some(name) = actual_name {
                    tun.insert("name".into(), name.into());
                }
            }
        }
        // Engines whose writers do not own a watchdog (Tor, Aether,
        // Psiphon) publish the process-wide route health recorded by
        // their monitor. An explicit snapshot value always wins.
        if snapshot.route_health.is_none() {
            if let Some(health) = super::route_health::current() {
                object.insert(
                    "route_health".into(),
                    serde_json::to_value(health).unwrap_or(serde_json::Value::Null),
                );
            }
        }
    }
    value
}

pub fn current_phase() -> Phase {
    match CURRENT_PHASE.load(Ordering::Acquire) {
        1 => Phase::InstallingTun,
        2 => Phase::Bootstrapping,
        3 => Phase::SocksReady,
        4 => Phase::InstallingRoutes,
        5 => Phase::Verifying,
        6 => Phase::Connected,
        7 => Phase::WaitingNetwork,
        8 => Phase::Retrying,
        _ => Phase::Starting,
    }
}

/// Phase a status writer should publish, given what it knows locally.
/// Local facts (ready / TUN active) win over the announced stage, so a
/// stale announcement can never claim "installing" after connect, and
/// ready-with-TUN-still-installing never claims "connected".
pub(crate) fn derive_phase(
    is_ready: bool,
    tun_enabled: bool,
    tun_active: bool,
    announced: Phase,
) -> Phase {
    if is_ready {
        if tun_enabled && !tun_active {
            return match announced {
                Phase::InstallingTun | Phase::InstallingRoutes | Phase::Verifying => announced,
                _ => Phase::InstallingRoutes,
            };
        }
        return Phase::Connected;
    }
    match announced {
        // A previous session's terminal announcement must not leak
        // into a fresh bootstrap.
        Phase::Connected => Phase::Bootstrapping,
        other => other,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: String,
    pub pid: u32,
    pub running: bool,
    pub state: String,
    /// Startup phase; absent in status files from older engines.
    #[serde(default)]
    pub phase: Phase,
    pub started_at: u64,
    pub updated_at: u64,
    pub bootstrap_fraction: f32,
    pub bootstrap_ready: bool,
    /// Desktop Pause is engaged: engine stays warm, SOCKS sessions are
    /// refused fail-closed (see `engine::pause`). `state` stays "ready"
    /// while paused; this flag is the pause signal for the UI.
    #[serde(default)]
    pub paused: bool,
    pub blocked: bool,
    #[serde(default)]
    pub blocked_reason: Option<String>,
    pub mode: ConnectMode,
    /// Tunnel engine: `tor` (built-in Arti), `aether`, or `psiphon`.
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub auto_route: Option<String>,
    /// Aether route (`aether`, `aether-tor`, `tor-aether`) when `backend` is `aether`.
    #[serde(default)]
    pub aether_mode: Option<String>,
    pub lanes: usize,
    pub socks: String,
    #[serde(default)]
    pub tun: TunStatus,
    #[serde(default)]
    pub bridges: BridgesStatus,
    /// Honest route health from the active engine's quality watchdog;
    /// absent before a route is ready or on older engines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_health: Option<RouteHealth>,
}

/// Bridge state as published in the status file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BridgesStatus {
    /// Bridges are enabled in the configuration.
    pub enabled: bool,
    /// `auto`, `manual`, or empty when bridges are off.
    pub mode: String,
    /// The engine is running through bridges.
    pub active: bool,
    /// Number of bridge lines handed to Arti.
    pub count: usize,
    /// Transport names in use (e.g. `obfs4`, `webtunnel`, `snowflake`).
    pub transports: Vec<String>,
    /// Short human-readable description, e.g. `auto (obfs4, 3 bridge(s))`.
    pub summary: String,
    /// Number of freshly fetched bridge lines currently in the candidate list.
    #[serde(default)]
    pub fresh: usize,
    /// Unix time of the last successful feed fetch (0 = never).
    #[serde(default)]
    pub feed_at: u64,
    /// Source(s) of the fresh list (`bridgedb`, `onionoo`, ...).
    #[serde(default)]
    pub feed_source: String,
    /// Country distribution used for the last fetch, when known.
    #[serde(default)]
    pub feed_country: Option<String>,
    /// Last feed error, if any.
    #[serde(default)]
    pub feed_error: Option<String>,
    /// Unix time of the last background monitoring round (0 = none yet).
    #[serde(default)]
    pub monitor_at: u64,
    /// Background monitoring interval in seconds.
    #[serde(default)]
    pub monitor_interval_s: u64,
}

/// TUN mode state as published in the status file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TunStatus {
    /// `[tun] enabled` in the configuration.
    pub enabled: bool,
    /// The TUN device exists and the routing/kill switch rules are installed.
    pub active: bool,
    /// Interface name; empty when TUN mode is disabled.
    pub name: String,
    /// The nftables kill switch is installed.
    pub kill_switch: bool,
    /// DNS strategy in effect; empty when TUN mode is disabled.
    pub dns: String,
}

/// Stops publishing before removing the file, even if a writer is in the
/// middle of an atomic rename on another runtime thread.
pub(crate) struct WriterGuard {
    task: tokio::task::JoinHandle<()>,
    writer: Publisher,
}

#[derive(Clone)]
pub(crate) struct Publisher {
    path: std::path::PathBuf,
    closed: Arc<Mutex<bool>>,
}

impl WriterGuard {
    pub(crate) fn spawn<F, Fut>(path: impl Into<std::path::PathBuf>, writer: F) -> Self
    where
        F: FnOnce(Publisher) -> Fut,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let publisher = Publisher { path: path.into(), closed: Arc::default() };
        let task = tokio::spawn(writer(publisher.clone()));
        Self { task, writer: publisher }
    }
}

impl Drop for WriterGuard {
    fn drop(&mut self) {
        self.task.abort();
        let mut closed = self.writer.closed.lock().unwrap_or_else(|err| err.into_inner());
        *closed = true;
        let _ = std::fs::remove_file(&self.writer.path);
    }
}

impl Publisher {
    pub(crate) fn write(&self, snapshot: &Snapshot) -> Result<()> {
        let closed = self.closed.lock().unwrap_or_else(|err| err.into_inner());
        if *closed {
            return Ok(());
        }
        // Every writer (Tor/Aether/Psiphon/Smart/connectivity) goes
        // through here, so the explicit tun_state/tun_error contract
        // is published uniformly without each writer owning it.
        let value = snapshot_document(snapshot, tun_error().as_deref(), tun_name().as_deref());
        write_atomic_value(&self.path, &value)
    }
}

pub(super) type ActiveRoute = (Arc<TorClient<EngineRuntime>>, Arc<Mutex<BridgesStatus>>);

pub(super) async fn writer(
    publisher: Publisher,
    route: tokio::sync::watch::Receiver<Option<ActiveRoute>>,
    cfg: Arc<Config>,
    ready: Arc<AtomicBool>,
    tun_active: Arc<AtomicBool>,
    started_at: u64,
) {
    let interval = Duration::from_secs(cfg.status.interval_s.clamp(1, 60));
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut blocked_since: Option<Instant> = None;

    loop {
        ticker.tick().await;

        let active = route.borrow().clone();
        let bootstrap = active.as_ref().map(|(client, _)| client.bootstrap_status());
        let is_ready = ready.load(Ordering::Acquire);
        let blockage = bootstrap.as_ref().and_then(|progress| progress.blocked());
        let blocked = sustained_blockage(
            !is_ready && blockage.is_some(),
            &mut blocked_since,
            Instant::now(),
            BLOCKED_GRACE,
        );
        let blocked_reason = if blocked {
            blockage.as_ref().map(|blockage| blockage.message().to_string())
        } else {
            None
        };
        let state = if is_ready {
            "ready"
        } else if blocked {
            "blocked"
        } else {
            "bootstrapping"
        };

        let tun_enabled = cfg.tun.enabled;
        let tun_is_active = tun_enabled && tun_active.load(Ordering::Relaxed);
        let bridges_now = active
            .as_ref()
            .and_then(|(_, bridges)| bridges.lock().ok().map(|guard| guard.clone()))
            .unwrap_or_default();
        let snapshot = Snapshot {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            running: true,
            state: state.to_owned(),
            phase: derive_phase(is_ready, tun_enabled, tun_is_active, current_phase()),
            started_at,
            updated_at: super::unix_now(),
            bootstrap_fraction: bootstrap.as_ref().map_or(0.0, |progress| progress.as_frac()),
            bootstrap_ready: is_ready,
            paused: super::pause::is_paused(),
            blocked,
            blocked_reason,
            mode: cfg.tor.connect_mode,
            backend: "tor".to_owned(),
            auto_route: cfg.auto_route.clone(),
            aether_mode: None,
            lanes: cfg.tor.lanes,
            socks: cfg.socks.listen.to_string(),
            tun: TunStatus {
                enabled: tun_enabled,
                active: tun_is_active,
                name: if tun_enabled {
                    cfg.tun.name.clone()
                } else {
                    String::new()
                },
                kill_switch: tun_is_active && cfg.tun.kill_switch,
                dns: if tun_enabled {
                    cfg.tun.dns.as_str().to_owned()
                } else {
                    String::new()
                },
            },
            bridges: bridges_now,
            route_health: None,
        };

        if let Err(err) = publisher.write(&snapshot) {
            warn!(error = %err, "failed to write the status file");
        }
    }
}

pub fn print(cfg: &Config, json: bool) -> Result<()> {
    let path = &cfg.status.path;
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            println!("Duru VPN is not running (no status at {})", path.display());
            return Ok(());
        }
        Err(err) => {
            return Err(err).with_context(|| format!("failed to read {}", path.display()));
        }
    };

    let mut snapshot: Snapshot = serde_json::from_slice(&raw)
        .with_context(|| format!("invalid status file {}", path.display()))?;
    #[cfg(unix)]
    { snapshot.running = Path::new(&format!("/proc/{}", snapshot.pid)).exists(); }
    #[cfg(windows)]
    { snapshot.running = super::unix_now().saturating_sub(snapshot.updated_at) < 8; }

    if json {
        println!("{}", serde_json::to_string_pretty(&snapshot)?);
        return Ok(());
    }

    println!("Duru VPN {}", snapshot.version);
    println!("state:      {}", snapshot.state);
    println!("phase:      {}", snapshot.phase.as_str());
    if snapshot.paused {
        println!("paused:     yes (desktop Pause, fail-closed)");
    }
    if let Some(reason) = &snapshot.blocked_reason {
        println!("blockage:   {reason}");
    }
    println!("bootstrap:  {:.1}%", snapshot.bootstrap_fraction * 100.0);
    if snapshot.backend == "aether" {
        println!(
            "engine:     aether ({})",
            snapshot.aether_mode.as_deref().unwrap_or("aether")
        );
    } else {
        let backend = if snapshot.backend.is_empty() { "tor" } else { &snapshot.backend };
        println!("engine:     {backend}");
    }
    println!("mode:       {}", snapshot.mode.as_str());
    println!("lanes:      {}", snapshot.lanes);
    println!("socks:      {}", snapshot.socks);
    if !snapshot.tun.enabled {
        println!("tun:        disabled");
    } else if snapshot.tun.active {
        println!(
            "tun:        {} (active, kill switch {}, dns {})",
            snapshot.tun.name,
            if snapshot.tun.kill_switch { "on" } else { "off" },
            snapshot.tun.dns
        );
    } else {
        println!("tun:        {} (inactive)", snapshot.tun.name);
    }
    // tun_state/tun_error are injected at write time and are not
    // Snapshot fields; read them from the raw document.
    if let Ok(document) = serde_json::from_slice::<serde_json::Value>(&raw) {
        if let Some(state) = document.get("tun_state").and_then(|v| v.as_str()) {
            println!("tun state:  {state}");
        }
        if let Some(error) = document.get("tun_error").and_then(|v| v.as_str()) {
            println!("tun error:  {error}");
        }
    }
    if !snapshot.bridges.enabled {
        println!("bridges:    off");
    } else if snapshot.bridges.active {
        println!("bridges:    {}", snapshot.bridges.summary);
    } else {
        println!("bridges:    {} (inactive)", snapshot.bridges.mode);
    }
    if snapshot.running {
        println!("pid:        {} (running)", snapshot.pid);
    } else {
        println!("pid:        {} (not running, stale status)", snapshot.pid);
    }
    println!("updated:    {}", snapshot.updated_at);
    Ok(())
}

#[cfg(test)]
pub(crate) fn write_atomic(path: &Path, snapshot: &Snapshot) -> Result<()> {
    write_atomic_value(
        path,
        &snapshot_document(snapshot, tun_error().as_deref(), tun_name().as_deref()),
    )
}

fn write_atomic_value(path: &Path, value: &serde_json::Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(value)?;
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let stem = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("status.json");
    let tmp = path.with_file_name(format!(".{stem}.tmp.{}.{unique}", std::process::id()));

    use std::io::Write;

    let mut file = crate::private_file()
        .write(true)
        .create_new(true)

        .open(&tmp)
        .with_context(|| format!("failed to create {}", tmp.display()))?;
    let write_result = file.write_all(&bytes);
    drop(file);
    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err).with_context(|| format!("failed to write {}", tmp.display()));
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err).with_context(|| format!("failed to replace {}", path.display()));
    }
    Ok(())
}

/// Create the status directory with private permissions, or verify that an
/// existing one is a real directory owned by this user. This keeps other local
/// users from pre-creating `/tmp/duru-vpn-<uid>` as a symlink or shared folder.
#[cfg(windows)]
fn ensure_private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    anyhow::ensure!(std::fs::symlink_metadata(dir)?.is_dir(), "Invalid status directory");
    Ok(())
}

#[cfg(unix)]
fn ensure_private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let verify = |dir: &Path| -> Result<()> {
        let meta = std::fs::symlink_metadata(dir)
            .with_context(|| format!("failed to inspect {}", dir.display()))?;
        if !meta.file_type().is_dir() {
            anyhow::bail!("{} exists but is not a directory", dir.display());
        }
        let uid = unsafe { libc::geteuid() };
        if meta.uid() != uid {
            anyhow::bail!("{} is owned by another user", dir.display());
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("failed to secure {}", dir.display()))?;
        Ok(())
    };

    match std::fs::symlink_metadata(dir) {
        Ok(_) => verify(dir),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .with_context(|| format!("failed to create {}", dir.display()))?;
            verify(dir)
        }
        Err(err) => Err(err).with_context(|| format!("failed to inspect {}", dir.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot_json(extra: serde_json::Value) -> Snapshot {
        let mut value = serde_json::json!({
            "version": "test", "pid": 1, "running": true, "state": "ready",
            "started_at": 0, "updated_at": 0, "bootstrap_fraction": 1.0,
            "bootstrap_ready": true, "blocked": false, "mode": "optimistic",
            "lanes": 1, "socks": "127.0.0.1:19050"
        });
        value.as_object_mut().unwrap().extend(
            extra.as_object().cloned().unwrap_or_default(),
        );
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn phase_is_backward_and_forward_compatible() {
        // Older engine: no phase field at all.
        assert_eq!(snapshot_json(serde_json::json!({})).phase, Phase::Starting);
        // Known phase round-trips as snake_case.
        let snap = snapshot_json(serde_json::json!({"phase": "installing_routes"}));
        assert_eq!(snap.phase, Phase::InstallingRoutes);
        let text = serde_json::to_string(&snap).unwrap();
        assert!(text.contains("\"phase\":\"installing_routes\""), "{text}");
        // Newer engine: unknown phase must not break parsing.
        assert_eq!(
            snapshot_json(serde_json::json!({"phase": "some_future_stage"})).phase,
            Phase::Starting
        );
        for phase in [
            Phase::Starting,
            Phase::InstallingTun,
            Phase::Bootstrapping,
            Phase::SocksReady,
            Phase::InstallingRoutes,
            Phase::Verifying,
            Phase::Connected,
            Phase::WaitingNetwork,
            Phase::Retrying,
        ] {
            let encoded = serde_json::to_string(&phase).unwrap();
            assert_eq!(encoded, format!("\"{}\"", phase.as_str()));
            assert_eq!(serde_json::from_str::<Phase>(&encoded).unwrap(), phase);
        }
    }

    #[test]
    fn derive_phase_never_claims_connected_before_tun_is_active() {
        // Ready + TUN still installing: stage announcement wins.
        assert_eq!(
            derive_phase(true, true, false, Phase::InstallingTun),
            Phase::InstallingTun
        );
        assert_eq!(
            derive_phase(true, true, false, Phase::Bootstrapping),
            Phase::InstallingRoutes
        );
        // Ready + TUN active, or ready in proxy mode: connected.
        assert_eq!(derive_phase(true, true, true, Phase::Verifying), Phase::Connected);
        assert_eq!(derive_phase(true, false, false, Phase::Starting), Phase::Connected);
        // Not ready: announced stage, except a stale Connected.
        assert_eq!(
            derive_phase(false, true, false, Phase::WaitingNetwork),
            Phase::WaitingNetwork
        );
        assert_eq!(
            derive_phase(false, false, false, Phase::Connected),
            Phase::Bootstrapping
        );
        set_phase(Phase::InstallingRoutes);
        assert_eq!(current_phase(), Phase::InstallingRoutes);
        set_phase(Phase::Starting);
    }

    #[test]
    fn tun_state_and_error_are_explicit_and_settled_only() {
        // The false-positive case: parked pre-install failed, engine
        // still bootstrapping, retry after bootstrap still coming.
        // No tun_error may be published yet.
        assert_eq!(
            derive_tun_state(true, false, false, Phase::Bootstrapping, true),
            TunState::Pending
        );
        assert_eq!(
            derive_tun_state(true, false, false, Phase::InstallingTun, true),
            TunState::Installing
        );
        // Settled failures: attempt ended (retrying/waiting) or the
        // engine is up without its tunnel.
        for phase in [
            Phase::Retrying,
            Phase::WaitingNetwork,
            Phase::Connected,
            Phase::SocksReady,
        ] {
            assert_eq!(
                derive_tun_state(true, false, false, phase, true),
                TunState::Failed,
                "{phase:?}"
            );
        }
        // Local facts win over a stale error.
        assert_eq!(
            derive_tun_state(true, true, false, Phase::Retrying, true),
            TunState::Active
        );
        assert_eq!(
            derive_tun_state(true, false, true, Phase::Retrying, true),
            TunState::Paused
        );
        assert_eq!(
            derive_tun_state(false, false, false, Phase::Retrying, true),
            TunState::Disabled
        );
        assert_eq!(
            derive_tun_state(true, false, false, Phase::Bootstrapping, false),
            TunState::Pending
        );

        let mut snap = snapshot_json_fixture(Phase::Bootstrapping, true, false);
        let value = snapshot_document(&snap, Some("sing-box: wintun boom"), Some("duru1"));
        assert_eq!(value["tun_state"], "pending");
        assert!(value["tun_error"].is_null(), "{value}");
        assert!(value["tun"]["error"].is_null());
        assert_eq!(value["tun"]["last_error"], "sing-box: wintun boom");
        assert_eq!(value["tun"]["state"], "pending");
        // Actual (alternate) adapter name wins over the configured one.
        assert_eq!(value["tun"]["name"], "duru1");

        snap.phase = Phase::Retrying;
        let value = snapshot_document(&snap, Some("sing-box: wintun boom"), None);
        assert_eq!(value["tun_state"], "failed");
        assert_eq!(value["tun_error"], "sing-box: wintun boom");
        assert_eq!(value["tun"]["error"], "sing-box: wintun boom");

        snap.tun.active = true;
        let value = snapshot_document(&snap, Some("sing-box: wintun boom"), None);
        assert_eq!(value["tun_state"], "active");
        assert!(value["tun_error"].is_null());

        // Error recording collapses and bounds the string.
        set_tun_error("  sing-box\n  FATAL  boom  ");
        assert_eq!(tun_error().as_deref(), Some("sing-box FATAL boom"));
        clear_tun_error();
        assert_eq!(tun_error(), None);
    }

    fn snapshot_json_fixture(phase: Phase, tun_enabled: bool, tun_active: bool) -> Snapshot {
        let mut snap = snapshot_json(serde_json::json!({}));
        snap.phase = phase;
        snap.tun.enabled = tun_enabled;
        snap.tun.active = tun_active;
        snap.tun.name = "duru0".into();
        snap
    }

    #[test]
    fn route_health_is_published_when_present() {
        use crate::engine::route_health::{RouteHealth, RouteState};
        let mut snap = snapshot_json(serde_json::json!({}));
        snap.route_health = Some(RouteHealth {
            state: RouteState::Degraded,
            reason: Some("slow".into()),
            latency_ms: Some(1800),
            baseline_ms: Some(200),
            failures: 0,
            switches: 1,
            since: 42,
        });
        let value = snapshot_document(&snap, None, None);
        assert_eq!(value["route_health"]["state"], "degraded");
        assert_eq!(value["route_health"]["reason"], "slow");
        assert_eq!(value["route_health"]["switches"], 1);
        assert_eq!(value["route_health"]["since"], 42);
    }

    #[test]
    fn blockages_must_persist_before_being_reported() {
        let start = Instant::now();
        let grace = Duration::from_secs(20);
        let mut since = None;

        assert!(!sustained_blockage(true, &mut since, start, grace));
        assert!(!sustained_blockage(
            true,
            &mut since,
            start + Duration::from_secs(10),
            grace
        ));
        assert!(sustained_blockage(
            true,
            &mut since,
            start + grace,
            grace
        ));
        assert!(!sustained_blockage(
            false,
            &mut since,
            start + Duration::from_secs(21),
            grace
        ));
        assert!(since.is_none());
    }

    #[tokio::test]
    async fn writer_guard_aborts_and_removes_the_status_file() {
        let dir = std::env::temp_dir().join(format!(
            "duru-vpn-status-guard-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("status.json");
        std::fs::write(&path, b"{}").unwrap();

        let guard = WriterGuard::spawn(&path, |_| std::future::pending::<()>());
        drop(guard);
        assert!(!path.exists(), "status file must disappear with its writer");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_atomic_creates_private_status_file() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!(
            "duru-vpn-status-private-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.join("run");
        let path = dir.join("status.json");
        let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
            "version": "test",
            "pid": 1,
            "running": true,
            "state": "ready",
            "started_at": 0,
            "updated_at": 0,
            "bootstrap_fraction": 1.0,
            "bootstrap_ready": true,
            "blocked": false,
            "mode": "optimistic",
            "lanes": 1,
            "socks": "127.0.0.1:19050"
        }))
        .unwrap();

        write_atomic(&path, &snapshot).unwrap();
        let file_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        assert_eq!(dir_mode, 0o700);
        assert!(std::fs::read_to_string(&path).unwrap().contains("\"ready\""));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn write_atomic_rejects_a_symlinked_status_directory() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!(
            "duru-vpn-status-symlink-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let real = base.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = base.join("run");
        symlink(&real, &link).unwrap();
        let path = link.join("status.json");
        let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
            "version": "test",
            "pid": 1,
            "running": true,
            "state": "ready",
            "started_at": 0,
            "updated_at": 0,
            "bootstrap_fraction": 1.0,
            "bootstrap_ready": true,
            "blocked": false,
            "mode": "optimistic",
            "lanes": 1,
            "socks": "127.0.0.1:19050"
        }))
        .unwrap();
        assert!(write_atomic(&path, &snapshot).is_err());
        assert!(!real.join("status.json").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
