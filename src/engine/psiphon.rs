//! Supervise the standalone Psiphon client without exposing provider credentials.
use std::future::Future;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tracing::info;

use crate::config::Config;

use super::sidecar::ChildProcess;
use super::status::{self, Snapshot, TunStatus};
use super::{AbortOnDrop, runtime, tun, unix_now};

const MAX_PROFILE_BYTES: usize = 2 << 20;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(200);
/// Lantern's first run creates an anonymous user and fetches its Smart
/// Location config through kindling transports before opening SOCKS.
/// Upstream allows a single request up to 360s and retries the fetch with
/// backoff, so the generic 200s deadline killed the core mid-bootstrap on
/// filtered networks and looked like a startup crash. Fifteen minutes
/// covers several upstream attempts; shutdown still cancels immediately,
/// and later runs reuse the cached config and connect in seconds.
const LANTERN_STARTUP_TIMEOUT: Duration = Duration::from_secs(900);
/// Once Lantern's SOCKS port is open, Smart Location can still be slow to
/// carry traffic; keep probing instead of failing a healthy startup.
const LANTERN_TUNNEL_CHECK_TIMEOUT: Duration = Duration::from_secs(180);
/// Cap captured core output so a chatty or hostile sidecar cannot flood
/// the log or memory. Only the last meaningful line is retained.
const MAX_CORE_LOG_LINES: usize = 200;
const MAX_CORE_LINE_CHARS: usize = 300;

fn startup_timeout(name: &str) -> Duration {
    match name {
        "lantern" => LANTERN_STARTUP_TIMEOUT,
        "xray" | "sing-box" | "subscription" => Duration::from_secs(20),
        _ => STARTUP_TIMEOUT,
    }
}

/// No core output (and no SOCKS greeting) for this long during startup
/// means the attempt is stalled, not slow: fail it with a clear reason
/// so the connectivity/Auto layer can fall back instead of burning the
/// whole startup budget. Lantern gets a longer leash because a single
/// kindling request may legitimately run silent for up to 360s (see
/// [`LANTERN_STARTUP_TIMEOUT`]); 420s still cuts a truly stuck first
/// run well before the 900s budget.
fn stall_timeout(name: &str) -> Duration {
    match name {
        "lantern" => Duration::from_secs(420),
        _ => Duration::from_secs(120),
    }
}

/// Last sign of life from a starting core: any stdout/stderr line, or
/// the first successful SOCKS greeting.
pub(super) type Progress = Arc<std::sync::Mutex<std::time::Instant>>;

fn bump(progress: &Progress) {
    *progress.lock().unwrap() = std::time::Instant::now();
}

/// Resolves when no progress has been recorded for `stall`. Re-arms
/// whenever the core shows a sign of life.
async fn stall_watchdog(progress: Progress, stall: Duration) {
    loop {
        let last = *progress.lock().unwrap();
        let remaining = stall.saturating_sub(last.elapsed());
        if remaining.is_zero() {
            return;
        }
        tokio::time::sleep(remaining).await;
        if *progress.lock().unwrap() <= last {
            return;
        }
    }
}

/// One SOCKS5 greeting attempt against a core's private port.
/// `pub(super)` so Aether's wait (aether.rs, still gated on its
/// "socks5 listening on …" stdout line via sidecar::wait_for_socks)
/// can adopt the same greeting-OR-flag readiness.
pub(super) async fn socks_greeting(target: std::net::SocketAddr) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let check = async {
        let mut stream = tokio::net::TcpStream::connect(target).await?;
        stream.write_all(&[5, 1, 0]).await?;
        let mut response = [0; 2];
        stream.read_exact(&mut response).await?;
        Ok::<_, std::io::Error>(response == [5, 0])
    };
    matches!(
        tokio::time::timeout(Duration::from_millis(500), check).await,
        Ok(Ok(true))
    )
}

/// Make one line of core output safe to log and show: strip control
/// characters, cap the length, and redact anything that looks like a
/// credential. Returns None for empty lines.
fn sanitize_core_line(line: &str) -> Option<String> {
    let cleaned: String = line
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_CORE_LINE_CHARS)
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    let lower = cleaned.to_ascii_lowercase();
    if ["token", "password", "secret", "authorization", "cookie"]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return Some("[redacted core log line]".to_owned());
    }
    Some(cleaned)
}

/// Drain a core output stream into the Duru log (bounded) and remember the
/// last meaningful line so startup errors can quote the real cause.
/// Progress-free variant for the TUN front-end's own core output
/// (tun.rs, Windows); supervise uses the progress variant below.
#[allow(dead_code)]
pub(super) async fn capture_core_output(
    stream: impl tokio::io::AsyncRead + Unpin,
    name: &'static str,
    last_line: Arc<std::sync::Mutex<Option<String>>>,
) {
    capture_core_output_progress(stream, name, last_line, None).await
}

async fn capture_core_output_progress(
    stream: impl tokio::io::AsyncRead + Unpin,
    name: &'static str,
    last_line: Arc<std::sync::Mutex<Option<String>>>,
    progress: Option<Progress>,
) {
    let mut lines = BufReader::new(stream).lines();
    let mut logged = 0usize;
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(progress) = &progress {
            bump(progress);
        }
        let Some(line) = sanitize_core_line(&line) else {
            continue;
        };
        if logged < MAX_CORE_LOG_LINES {
            tracing::warn!(target: "duru_vpn::engine::provider", "{name}: {line}");
            logged += 1;
            if logged == MAX_CORE_LOG_LINES {
                tracing::warn!(
                    target: "duru_vpn::engine::provider",
                    "{name}: further core output suppressed"
                );
            }
        }
        *last_line.lock().unwrap() = Some(line);
    }
}

pub(super) fn core_detail(last_line: &std::sync::Mutex<Option<String>>) -> String {
    match last_line.lock().unwrap().as_deref() {
        Some(line) => format!(" — core said: {line}"),
        None => String::new(),
    }
}

#[derive(Serialize)]
struct Profile {
    config: Value,
    server_list: String,
}

impl Profile {
    fn new(raw_config: &str, server_list: String) -> Result<Self> {
        let config: Value = serde_json::from_str(raw_config)
            .map_err(|_| anyhow::anyhow!("the provider configuration must be valid JSON"))?;
        let field = |key| {
            config
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
        };
        if !field("PropagationChannelId") || !field("SponsorId") {
            bail!("the Psiphon profile is missing PropagationChannelId or SponsorId");
        }
        let remote_list = field("RemoteServerListUrl")
            || config
                .get("RemoteServerListURLs")
                .and_then(Value::as_array)
                .is_some_and(|list| !list.is_empty());
        if remote_list && !field("RemoteServerListSignaturePublicKey") {
            bail!("the Psiphon profile needs a signature key for its remote server list");
        }
        if !remote_list && server_list.trim().is_empty() && !field("TargetServerEntry") {
            bail!(
                "import a Psiphon provider profile with a target or signed server list, or supply an embedded server list"
            );
        }
        Ok(Self {
            config,
            server_list,
        })
    }

    fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() > MAX_PROFILE_BYTES {
            bail!("the configuration and server list together must fit within 2 MiB");
        }
        Ok(bytes)
    }
}

pub(super) fn profile_path(cfg: &Config) -> PathBuf {
    cfg.engine
        .psiphon_profile
        .clone()
        .unwrap_or_else(|| cfg.paths.data_dir.join("psiphon-profile.json"))
}

/// Used by the app's local profile importer. Credentials stay out of shared TOML.
pub fn install_profile(cfg: &Config, raw_config: &str, server_list: String) -> Result<()> {
    if raw_config.len().saturating_add(server_list.len()) > MAX_PROFILE_BYTES {
        bail!("the configuration and server list together must fit within 2 MiB");
    }
    let bytes = Profile::new(raw_config, server_list)?.encode()?;
    write_private(&profile_path(cfg), &bytes)
}

pub(super) fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<()> {

    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temp = path.with_extension(format!(
        "tmp.{}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Relaxed)
    ));
    let mut file = crate::private_file()
        .write(true)
        .create_new(true)

        .open(&temp)
        .context("could not create the private provider profile")?;
    let result = (|| -> std::io::Result<()> {
        file.write_all(&bytes)?;
        file.sync_all()?;
        std::fs::rename(&temp, &path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.context("could not save the private provider profile")
}

pub fn profile_exists(cfg: &Config) -> bool {
    (cfg.engine.psiphon_profile.is_none() && !profile_path(cfg).exists()) || read_profile(cfg).is_ok()
}

pub fn use_builtin(cfg: &Config) -> Result<()> {
    if cfg.engine.psiphon_profile.is_some() {
        bail!("Remove the psiphon_profile override in your configuration first");
    }
    let path = profile_path(cfg);
    if path.try_exists()? {
        let backup = path.with_extension(format!("json.{}.bak", unix_now()));
        if backup.try_exists()? {
            bail!("A backup already exists. Try again in a moment");
        }
        std::fs::rename(path, backup)?;
    }
    Ok(())
}

fn read_profile(cfg: &Config) -> Result<Vec<u8>> {
    let mut profile = load_profile(cfg)?;
    let settings = &cfg.engine;
    let config = &mut profile.config;
    if !settings.psiphon_region.is_empty() {
        config["EgressRegion"] = Value::String(settings.psiphon_region.clone());
    }
    const CDN: [&str; 3] = ["FRONTED-MEEK-OSSH", "FRONTED-MEEK-HTTP-OSSH", "FRONTED-MEEK-QUIC-OSSH"];
    let protocols: &[&str] = match settings.psiphon_protocol.as_str() {
        "normal" => &["SSH","OSSH","TLS-OSSH","QUIC-OSSH","SHADOWSOCKS-OSSH"],
        "conduit" => &["INPROXY-WEBRTC-OSSH","INPROXY-WEBRTC-UNFRONTED-MEEK-HTTPS-OSSH",
            "INPROXY-WEBRTC-UNFRONTED-MEEK-SESSION-TICKET-OSSH","INPROXY-WEBRTC-FRONTED-MEEK-OSSH",
            "INPROXY-WEBRTC-FRONTED-MEEK-HTTP-OSSH","INPROXY-WEBRTC-QUIC-OSSH"],
        "cdn" => &CDN,
        "cdn-https" => &CDN[0..1],
        "cdn-http" => &CDN[1..2],
        "cdn-quic" => &CDN[2..],
        "auto" => &[],
        _ => bail!("Unknown Psiphon protocol"),
    };
    if !protocols.is_empty() {
        config["LimitTunnelProtocols"] = serde_json::json!(protocols);
        config["InitialLimitTunnelProtocolsCandidateCount"] = 0.into();
    }
    // Official v2.0.44 exposes worker controls, not Mahsa's fork-specific flag.
    if settings.psiphon_aggressive {
        config["ConnectionWorkerPoolSize"] = 16.into();
        config["StaggerConnectionWorkersMilliseconds"] = 50.into();
    }
    profile.encode()
}

fn load_profile(cfg: &Config) -> Result<Profile> {
    let path = profile_path(cfg);
    if cfg.engine.psiphon_profile.is_none() && !path.try_exists()? {
        let bytes = include_bytes!("../../packaging/psiphon/servers.zlib");
        let payload: Value = serde_json::from_reader(
            flate2::read::ZlibDecoder::new(&bytes[..]).take((MAX_PROFILE_BYTES + 1) as u64),
        )?;
        let list = payload["data"].as_str().context("Missing signed Psiphon server list")?;
        return Profile::new(include_str!("psiphon-default.json"), list.to_owned());
    }
    let file = std::fs::File::open(&path).with_context(|| {
        format!(
            "could not open {}. Import a Psiphon provider profile in Settings",
            path.display()
        )
    })?;
    let mut raw = Vec::new();
    file.take((MAX_PROFILE_BYTES + 1) as u64)
        .read_to_end(&mut raw)?;
    if raw.len() > MAX_PROFILE_BYTES {
        bail!("the Psiphon profile exceeds 2 MiB");
    }
    let mut value: Value = serde_json::from_slice(&raw)
        .map_err(|_| anyhow::anyhow!("invalid Psiphon profile JSON"))?;
    let server_list = value
        .get("server_list")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let config = match value.get_mut("config") {
        Some(config) => config.take(),
        None => value,
    };
    Profile::new(&config.to_string(), server_list)
}

pub(super) fn find_binary(cfg: &Config) -> Result<PathBuf> {
    let explicit = cfg
        .engine
        .psiphon_binary
        .clone()
        .or_else(|| std::env::var_os("DURU_VPN_PSIPHON_BIN").or_else(|| std::env::var_os("TORBOR_PSIPHON_BIN")).map(PathBuf::from));
    if let Some(path) = explicit {
        if super::aether::is_executable(&path) {
            return Ok(path);
        }
        bail!(
            "Psiphon sidecar is missing or not executable at {}",
            path.display()
        );
    }
    let mut candidates = Vec::new();
    #[cfg(target_os = "android")]
    if let Some(dir) = super::bridges::android_native_lib_dir() {
        candidates.push(dir.join("libduru_vpn_psiphon.so"));
    }
    if let Ok(executable) = std::env::current_exe() {
        if let Some(dir) = executable.parent() {
            // Windows bundles the sidecar next to duru-vpn.exe.
            candidates.push(dir.join("duru-vpn-psiphon.exe"));
            candidates.push(dir.join("duru-vpn-psiphon"));
            candidates.push(dir.join("../lib/duru-vpn/duru-vpn-psiphon"));
        }
        candidates.extend(executable.ancestors().flat_map(|dir| {
            [
                dir.join("target/psiphon/duru-vpn-psiphon.exe"),
                dir.join("target/psiphon/duru-vpn-psiphon"),
            ]
        }));
    }
    for path in [
        "/usr/lib/duru-vpn/duru-vpn-psiphon",
        "/usr/local/lib/duru-vpn/duru-vpn-psiphon",
    ] {
        candidates.push(PathBuf::from(path));
    }
    candidates.into_iter().find(|path| super::aether::is_executable(path))
        .context("Psiphon sidecar not found. Run packaging/psiphon/build-engine.sh host or use the bundled app")
}

async fn read_tunnels(
    stdout: impl tokio::io::AsyncRead + Unpin,
    online: Arc<AtomicBool>,
    progress: Progress,
) {
    let mut notices = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = notices.next_line().await {
        bump(&progress);
        if let Some(count) = line
            .strip_prefix("tunnels ")
            .and_then(|line| line.parse::<u32>().ok())
        {
            online.store(count > 0, Ordering::Release);
        }
    }
    online.store(false, Ordering::Release);
}

pub(super) async fn run_until(cfg: Config, shutdown: impl Future<Output = ()>) -> Result<()> {
    let profile = read_profile(&cfg)?;
    let executable = find_binary(&cfg)?;
    let listen = cfg.socks.listen;
    std::net::TcpListener::bind(listen).context("the Psiphon SOCKS port is already in use")?;
    // Sidecar on a private port; the public port is the Pause front relay.
    let internal = super::pause::internal_addr(listen)?;
    let mut command = Command::new(executable);
    command
        .arg("-port")
        .arg(internal.port().to_string())
        .arg("-data")
        .arg(cfg.paths.data_dir.join("psiphon"));
    if let Some(proxy) = cfg.upstream {
        command.arg("-upstream-port").arg(proxy.port().to_string());
    }
    #[cfg(target_os = "linux")]
    if cfg.tun.enabled || tun::parked(&cfg) {
        command.arg("-mark").arg(runtime::ENGINE_MARK.to_string());
        tun::inherit_net_admin(&mut command);
    }

    supervise(cfg, command, profile, shutdown, None, internal).await
}

pub(super) enum Monitor {
    Proxy(super::proxy::Attempt),
    Proton(String),
}

/// Startup readiness for a supervised core. Readiness used to be gated
/// solely on stdout strings ("tunnels N" for Psiphon/Proton), so a core
/// whose SOCKS port already worked was ignored until the startup budget
/// burned. Now the stdout flag is OR-ed with live SOCKS probes:
///
/// * proxy cores (xray/sing-box/subscription): greeting, then the exit
///   check (with one retry) as before;
/// * Lantern: greeting, then the exit check retried for up to
///   [`LANTERN_TUNNEL_CHECK_TIMEOUT`] as before;
/// * Psiphon/Proton: flag + greeting (the old fast path), OR greeting +
///   a successful exit check through the tunnel — the greeting alone is
///   not enough there, because their SOCKS listener can accept before
///   any tunnel is up.
///
/// All probes go through the core's private SOCKS port, never direct
/// and never through the TUN front-end, so readiness stays honest in
/// TUN mode. The first successful greeting counts as progress for the
/// stall watchdog.
async fn wait_ready(
    name: &str,
    internal: std::net::SocketAddr,
    online: &AtomicBool,
    progress: &Progress,
) -> Result<()> {
    let mut greeted = false;
    let greeting = async |greeted: &mut bool| {
        if socks_greeting(internal).await {
            if !*greeted {
                *greeted = true;
                bump(progress);
            }
            true
        } else {
            false
        }
    };
    if name == "lantern" || matches!(name, "xray" | "sing-box" | "subscription") {
        while !greeting(&mut greeted).await {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if name == "lantern" {
            // SOCKS is open but Smart Location may need a while to
            // carry traffic; retry the probe instead of discarding a
            // healthy core. Use the longer pre-0.9.15 per-origin
            // timeout: a fresh Lantern circuit can take more than the
            // generic 6s health-check budget, and failing such a probe
            // made a working core look stuck in bootstrap.
            let deadline = tokio::time::Instant::now() + LANTERN_TUNNEL_CHECK_TIMEOUT;
            loop {
                match super::proxy::check_tunnel_with_timeout(
                    internal,
                    Duration::from_secs(12),
                )
                .await
                {
                    Ok(()) => break,
                    Err(err) if tokio::time::Instant::now() >= deadline => return Err(err),
                    Err(_) => tokio::time::sleep(Duration::from_secs(2)).await,
                }
            }
        } else {
            super::proxy::check_tunnel_retry(internal).await?;
        }
        return Ok(());
    }
    // Psiphon/Proton.
    let mut last_tunnel_check: Option<std::time::Instant> = None;
    loop {
        if greeting(&mut greeted).await {
            if online.load(Ordering::Acquire) {
                return Ok(());
            }
            let due = last_tunnel_check
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(5));
            if due {
                last_tunnel_check = Some(std::time::Instant::now());
                // Don't let a slow exit check delay readiness when the
                // core's own tunnel notice arrives meanwhile: that notice
                // is the fast path and used to be checked every 100ms.
                let mut check = Box::pin(super::proxy::check_tunnel(internal));
                let verified = loop {
                    tokio::select! {
                        result = check.as_mut() => break result.is_ok(),
                        _ = tokio::time::sleep(Duration::from_millis(100)) => {
                            if online.load(Ordering::Acquire) {
                                return Ok(());
                            }
                        }
                    }
                };
                if verified {
                    online.store(true, Ordering::Release);
                    info!("{name} tunnel verified through SOCKS before its stdout notice");
                    return Ok(());
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Supervise a sidecar core. The core itself listens on `internal`
/// (private loopback); once it is verified, this binds the public SOCKS
/// port with the Pause-aware front relay ([`super::pause::serve_front`])
/// so desktop Pause switches every sidecar engine to direct relaying,
/// and the TUN front-end (stopped while paused, restarted on Resume)
/// forwards into that same port.
pub(super) async fn supervise(
    cfg: Config,
    mut command: Command,
    profile: Vec<u8>,
    shutdown: impl Future<Output = ()>,
    monitor: Option<Monitor>,
    internal: std::net::SocketAddr,
) -> Result<()> {
    let started = std::time::Instant::now();
    let name = cfg.engine.backend.as_str();
    status::set_phase(status::Phase::Bootstrapping);
    let listen = cfg.socks.listen;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = ChildProcess::new(
        command
            .spawn()
            .with_context(|| format!("could not launch {name}"))?,
    );
    let mut stdin = child
        .take_stdin()
        .context("Provider profile pipe is unavailable")?;
    let stdout = child
        .take_stdout()
        .context("Provider status pipe is unavailable")?;
    let stderr = child
        .take_stderr()
        .context("Provider error pipe is unavailable")?;
    let proxy = matches!(name, "xray" | "sing-box" | "subscription" | "lantern");
    let online = Arc::new(AtomicBool::new(proxy));
    let ready = Arc::new(AtomicBool::new(false));
    let tun_active = Arc::new(AtomicBool::new(false));
    // Core stdout/stderr used to be discarded for proxy cores, so a Lantern
    // bootstrap failure surfaced as a bare exit code. Capture it (bounded
    // and redacted) and keep the last line for the final error message.
    let last_core_line = Arc::new(std::sync::Mutex::new(None));
    let progress: Progress = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
    let reader_online = online.clone();
    let stdout_line = last_core_line.clone();
    let stdout_progress = progress.clone();
    let _reader = AbortOnDrop(tokio::spawn(async move {
        if proxy {
            capture_core_output_progress(stdout, name, stdout_line, Some(stdout_progress)).await;
        } else {
            read_tunnels(stdout, reader_online, stdout_progress).await;
        }
    }));
    let stderr_line = last_core_line.clone();
    let stderr_progress = progress.clone();
    let _errors = AbortOnDrop(tokio::spawn(async move {
        capture_core_output_progress(stderr, name, stderr_line, Some(stderr_progress)).await;
    }));
    let _status = status::WriterGuard::spawn(&cfg.status.path, |publisher| {
        publish(
            publisher,
            cfg.clone(),
            online.clone(),
            ready.clone(),
            tun_active.clone(),
            started,
        )
    });

    tokio::pin!(shutdown);
    let mut pausable_tun =
        tun::PausableTun::new(cfg.clone(), listen, None, tun_active.clone());
    let mut front: Option<tokio::task::JoinHandle<Result<()>>> = None;
    let outcome = async {
        // Keep profile transfer and the readiness wait covered by shutdown,
        // including a sidecar that exits before reading stdin.
        let startup = async {
            stdin
                .write_all(&profile)
                .await
                .context("could not send the provider profile to provider")?;
            drop(stdin);
            wait_ready(name, internal, &online, &progress).await
        };
        tokio::select! {
            biased;
            _ = &mut shutdown => return Ok(()),
            status = child.wait() => bail!(
                "{name} stopped during startup ({}){}",
                status?,
                core_detail(&last_core_line)
            ),
            _ = stall_watchdog(progress.clone(), stall_timeout(name)) => bail!(
                "{name} made no progress for {}s during startup (no core output and no SOCKS greeting); giving up this attempt{}",
                stall_timeout(name).as_secs(),
                core_detail(&last_core_line)
            ),
            result = tokio::time::timeout(startup_timeout(name), startup) => {
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        return Err(err.context(format!(
                            "{name} startup failed{}",
                            core_detail(&last_core_line)
                        )));
                    }
                    Err(_) => bail!(
                        "{name} did not establish a tunnel before the startup deadline ({}s){}. \
                         On a filtered network Lantern's first run can take several minutes; \
                         check the core log lines above or try again",
                        startup_timeout(name).as_secs(),
                        core_detail(&last_core_line)
                    ),
                }
            }
        }
        info!(
            stage = "core_ready",
            backend = name,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "connect stage"
        );
        // Core verified on its private port; now own the public SOCKS
        // port with the Pause front relay (direct while paused, engine
        // while resumed), before TUN forwards into it.
        let listener = tokio::net::TcpListener::bind(listen)
            .await
            .with_context(|| format!("the {name} SOCKS port {listen} is already in use"))?;
        front = Some(tokio::spawn(super::pause::serve_front(
            listener,
            internal,
            super::pause::receiver(),
        )));
        if cfg.tun.enabled {
            status::set_phase(status::Phase::InstallingTun);
            let tun_started = std::time::Instant::now();
            tokio::select! {
                biased;
                _ = &mut shutdown => return Ok(()),
                status = child.wait() => bail!(
                    "{name} stopped during TUN setup ({}){}",
                    status?,
                    core_detail(&last_core_line)
                ),
                started = pausable_tun.start_initial() => started?,
            }
            info!(
                stage = "tun_start",
                backend = name,
                elapsed_ms = tun_started.elapsed().as_millis() as u64,
                "connect stage"
            );
        }
        if let Some(Monitor::Proton(peer)) = &monitor {
            super::proton::observe(&cfg, peer, Some(started.elapsed()));
        }
        ready.store(true, Ordering::Release);
        info!(
            stage = "ready",
            backend = name,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "connect stage"
        );
        info!("{name} SOCKS proxy ready on {listen}");
        tokio::select! {
            biased;
            _ = &mut shutdown => Ok(()),
            status = child.wait() => bail!(
                "{name} stopped unexpectedly ({}){}",
                status?,
                core_detail(&last_core_line)
            ),
            _ = async {
                match &monitor {
                    Some(Monitor::Proxy(attempt)) => attempt.monitor(listen).await,
                    Some(Monitor::Proton(peer)) => super::proton::monitor(&cfg,peer,listen).await,
                    None => super::proxy::health_monitor(internal).await,
                }
            } => bail!("Repeated server health checks failed"),
            exit = pausable_tun.run() => bail!("{name} TUN forwarding stopped: {exit:?}"),
            result = async {
                match &mut front {
                    Some(task) => task.await,
                    None => std::future::pending().await,
                }
            } => bail!("{name} SOCKS front relay stopped: {result:?}"),
        }
    }
    .await;
    if let Some(front) = front.take() {
        front.abort();
    }

    if outcome.is_err() && !cfg.tun.enabled {
        if let Some(Monitor::Proton(peer)) = &monitor {
            super::proton::observe(&cfg, peer, None);
        }
    }
    ready.store(false, Ordering::Release);
    tokio::join!(child.stop(), async {
        pausable_tun.release().await;
    });
    outcome
}

async fn publish(
    publisher: status::Publisher,
    cfg: Config,
    online: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    tun_active: Arc<AtomicBool>,
    started: std::time::Instant,
) {
    let started_at = unix_now();
    let mut ticker = tokio::time::interval(Duration::from_secs(cfg.status.interval_s.clamp(1, 60)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let connected = online.load(Ordering::Acquire);
        let ready = connected && ready.load(Ordering::Acquire);
        let active = tun_active.load(Ordering::Acquire);
        let snapshot = Snapshot {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            running: true,
            state: if ready { "ready" } else { "bootstrapping" }.to_owned(),
            phase: status::derive_phase(
                ready,
                cfg.tun.enabled,
                active,
                status::current_phase(),
            ),
            started_at,
            updated_at: unix_now(),
            // Lantern's first run can bootstrap for minutes with no SOCKS
            // port yet; show elapsed progress against its startup budget
            // (capped below ready) instead of a frozen 0%.
            bootstrap_fraction: if ready {
                1.0
            } else if cfg.engine.backend.as_str() == "lantern" {
                (started.elapsed().as_secs_f32() / LANTERN_STARTUP_TIMEOUT.as_secs_f32())
                    .clamp(0.0, 0.95)
            } else if connected {
                1.0
            } else {
                0.0
            },
            bootstrap_ready: ready,
            paused: super::pause::is_paused(),
            blocked: false,
            blocked_reason: None,
            mode: cfg.tor.connect_mode,
            backend: cfg.engine.backend.as_str().to_owned(),
            auto_route: cfg.auto_route.clone(),
            aether_mode: None,
            lanes: 1,
            socks: cfg.socks.listen.to_string(),
            bridges: status::BridgesStatus::default(),
            tun: TunStatus {
                enabled: cfg.tun.enabled,
                active,
                name: if active {
                    cfg.tun.name.clone()
                } else {
                    String::new()
                },
                kill_switch: active && cfg.tun.kill_switch,
                dns: if active {
                    cfg.tun.dns.as_str().to_owned()
                } else {
                    String::new()
                },
            },
        };
        if let Err(err) = publisher.write(&snapshot) {
            tracing::warn!(error = %err, "could not publish provider status");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lantern_gets_a_first_run_startup_budget() {
        // Upstream allows one kindling request up to 360s plus retries;
        // the Lantern budget must exceed that, others stay tight.
        assert!(startup_timeout("lantern") > Duration::from_secs(360));
        assert_eq!(startup_timeout("lantern"), LANTERN_STARTUP_TIMEOUT);
        assert_eq!(startup_timeout("xray"), Duration::from_secs(20));
        assert_eq!(startup_timeout("sing-box"), Duration::from_secs(20));
        assert_eq!(startup_timeout("psiphon"), STARTUP_TIMEOUT);
    }

    #[test]
    fn stall_watchdog_leashes_are_bounded() {
        assert_eq!(stall_timeout("psiphon"), Duration::from_secs(120));
        assert_eq!(stall_timeout("proton"), Duration::from_secs(120));
        // Above one silent kindling request (360s), below the budget.
        assert!(stall_timeout("lantern") > Duration::from_secs(360));
        assert!(stall_timeout("lantern") < startup_timeout("lantern"));
        assert!(stall_timeout("psiphon") < startup_timeout("psiphon"));
    }

    #[tokio::test]
    async fn stall_watchdog_fires_only_without_progress() {
        let stale: Progress = Arc::new(std::sync::Mutex::new(
            std::time::Instant::now() - Duration::from_secs(10),
        ));
        tokio::time::timeout(
            Duration::from_secs(1),
            stall_watchdog(stale, Duration::from_millis(50)),
        )
        .await
        .expect("watchdog must fire when progress is stale");
        let live: Progress = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let bumper = {
            let live = live.clone();
            tokio::spawn(async move {
                for _ in 0..10 {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    bump(&live);
                }
            })
        };
        assert!(
            tokio::time::timeout(
                Duration::from_millis(200),
                stall_watchdog(live, Duration::from_millis(80)),
            )
            .await
            .is_err(),
            "watchdog must re-arm while the core shows progress"
        );
        bumper.abort();
    }

    /// Fake core SOCKS port: answers the greeting and, when `tunnel`
    /// is set, a CONNECT to example.com with an HTTP reply (what
    /// check_tunnel needs). With `tunnel` unset it only greets.
    async fn fake_socks(tunnel: bool) -> std::net::SocketAddr {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut hello = [0u8; 3];
                    if stream.read_exact(&mut hello).await.is_err() {
                        return;
                    }
                    if stream.write_all(&[5, 0]).await.is_err() || !tunnel {
                        return;
                    }
                    // CONNECT example.com:80 (domain form).
                    let mut request = [0u8; 18];
                    if stream.read_exact(&mut request).await.is_err() {
                        return;
                    }
                    if stream
                        .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80])
                        .await
                        .is_err()
                    {
                        return;
                    }
                    let mut buffer = [0u8; 256];
                    let _ = stream.read(&mut buffer).await;
                    let _ = stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                        .await;
                });
            }
        });
        addr
    }

    #[tokio::test]
    async fn psiphon_ready_via_greeting_and_tunnel_without_stdout_notice() {
        let addr = fake_socks(true).await;
        let online = AtomicBool::new(false);
        let progress: Progress = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        tokio::time::timeout(
            Duration::from_secs(10),
            wait_ready("psiphon", addr, &online, &progress),
        )
        .await
        .expect("working SOCKS must not wait for the stdout notice")
        .unwrap();
        assert!(online.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn psiphon_greeting_alone_is_not_ready_without_flag_or_tunnel() {
        let addr = fake_socks(false).await;
        let online = AtomicBool::new(false);
        let progress: Progress = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        assert!(
            tokio::time::timeout(
                Duration::from_millis(800),
                wait_ready("psiphon", addr, &online, &progress),
            )
            .await
            .is_err(),
            "greeting without flag or tunnel must keep waiting"
        );
        // The stdout flag plus greeting is the old fast path.
        online.store(true, Ordering::Release);
        tokio::time::timeout(
            Duration::from_secs(5),
            wait_ready("psiphon", addr, &online, &progress),
        )
        .await
        .unwrap()
        .unwrap();
    }

    #[tokio::test]
    async fn psiphon_stdout_notice_is_not_blocked_by_a_slow_tunnel_check() {
        let addr = fake_socks(false).await;
        let online = Arc::new(AtomicBool::new(false));
        let progress: Progress = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let notice = online.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            notice.store(true, Ordering::Release);
        });
        tokio::time::timeout(
            Duration::from_secs(2),
            wait_ready("psiphon", addr, &online, &progress),
        )
        .await
        .expect("the stdout notice must end readiness even while an exit check hangs")
        .unwrap();
    }

    #[test]
    fn core_lines_are_sanitized_capped_and_redacted() {
        assert_eq!(
            sanitize_core_line("  \u{1b}[31mhello\u{7}  ").as_deref(),
            Some("[31mhello")
        );
        assert_eq!(sanitize_core_line("   "), None);
        assert_eq!(
            sanitize_core_line("auth token=abc123").as_deref(),
            Some("[redacted core log line]")
        );
        let long = "x".repeat(1000);
        assert_eq!(
            sanitize_core_line(&long).unwrap().chars().count(),
            MAX_CORE_LINE_CHARS
        );
    }

    #[tokio::test]
    async fn capture_keeps_the_last_meaningful_core_line() {
        let (mut writer, reader) = tokio::io::duplex(256);
        let last = Arc::new(std::sync::Mutex::new(None));
        let consumer = tokio::spawn(capture_core_output(reader, "lantern", last.clone()));
        writer
            .write_all(b"lantern: connecting\n\nlantern: connect failed: all transports failed\n")
            .await
            .unwrap();
        drop(writer);
        consumer.await.unwrap();
        assert_eq!(
            core_detail(&last),
            " — core said: lantern: connect failed: all transports failed"
        );
    }

    #[test]
    fn rejects_unsigned_or_missing_discovery_configuration() {
        let basic = r#"{"PropagationChannelId":"channel","SponsorId":"sponsor"}"#;
        assert!(Profile::new(basic, String::new()).is_err());
        assert!(Profile::new(basic, "entry".to_owned()).is_ok());
        let unsigned = r#"{"PropagationChannelId":"channel","SponsorId":"sponsor","RemoteServerListUrl":"https://example.com"}"#;
        assert!(Profile::new(unsigned, String::new()).is_err());
    }

    #[tokio::test]
    async fn ignores_unrecognized_notices_and_clears_state_on_eof() {
        let (reader, mut writer) = tokio::io::duplex(64);
        let online = Arc::new(AtomicBool::new(false));
        let progress: Progress = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let consumer = tokio::spawn(read_tunnels(reader, online.clone(), progress));
        writer.write_all(b"tunnels 1\n").await.unwrap();
        tokio::time::timeout(Duration::from_secs(1), async {
            while !online.load(Ordering::Acquire) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        writer.write_all(b"unknown notice\n").await.unwrap();
        drop(writer);
        consumer.await.unwrap();
        assert!(!online.load(Ordering::Acquire));
    }
}

#[test]
fn signed_default_is_available_without_an_import() {
    let mut cfg = Config::default();
    cfg.paths.data_dir = std::env::temp_dir().join(format!("duru-vpn-default-{}",std::process::id()));
    let profile: Value = serde_json::from_slice(&read_profile(&cfg).unwrap()).unwrap();
    assert!(profile["server_list"].as_str().unwrap().lines().count() > 400);
    cfg.engine.psiphon_profile = Some(cfg.paths.data_dir.join("missing.json"));
    assert!(!profile_exists(&cfg));
}

#[test]
fn psiphon_overrides_are_ephemeral_and_checked() {
    let mut cfg = Config::default();
    cfg.paths.data_dir = std::env::temp_dir().join(format!("duru-vpn-region-{}",std::process::id()));
    cfg.engine.psiphon_region = "de".into();
    cfg.engine.psiphon_protocol = "cdn-https".into();
    cfg.engine.psiphon_aggressive = true;
    cfg.validate_settings().unwrap();
    let value: Value = serde_json::from_slice(&read_profile(&cfg).unwrap()).unwrap();
    assert_eq!(value["config"]["EgressRegion"], "DE");
    assert_eq!(value["config"]["LimitTunnelProtocols"],serde_json::json!(["FRONTED-MEEK-OSSH"]));
    assert_eq!(value["config"]["ConnectionWorkerPoolSize"],16);
    assert!(!profile_path(&cfg).exists());
    cfg.engine.psiphon_region = "bad".into();
    assert!(cfg.validate_settings().is_err());
}
