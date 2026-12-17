//! Aether tunnel backend.
//!
//! Instead of running Arti, Torbor can supervise the Aether engine
//! (<https://github.com/QW-AI-Code/Aether>, AGPL-3.0): a Rust client that
//! connects to Cloudflare WARP over MASQUE (HTTP/3 or HTTP/2) or WireGuard,
//! and can carry Tor inside that tunnel (`aether -> warp -> tor`) or dial WARP
//! through Tor (`tor -> warp`). Aether exposes its own authenticated-less
//! local SOCKS5 proxy; tun2proxy (Linux TUN and Android `VpnService`) points at
//! that listener and Torbor mirrors the engine state into its status file.
//!
//! The engine ships as a sidecar executable (`aether`) on Linux and as
//! `libaether.so` in the APK's native library directory on Android, exactly
//! as Torbor already ships `lyrebird` for pluggable transports.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use tokio::process::{Child, ChildStderr, ChildStdout, Command};
use tracing::{info, warn};

use super::bridges;
use super::status::{self, BridgesStatus, Snapshot, TunStatus};
use super::{tun, unix_now, wait_tun_exit};
use crate::config::{AetherIp, AetherMode, AetherNoize, AetherProtocol, AetherScan, Config};

/// Environment variable that pins the Aether engine binary.
pub const AETHER_BIN_ENV: &str = "TORBOR_AETHER_BIN";

pub async fn run_until<F>(mut cfg: Config, shutdown: F) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    if !cfg.socks.listen.ip().is_loopback() {
        bail!("the Aether engine's SOCKS proxy must listen on a loopback address");
    }
    // Pinned from the top so long pre-start prep can be cancelled promptly.
    let mut shutdown = Box::pin(shutdown);

    let mode = cfg.engine.aether_mode;
    let mut bridge_status = BridgesStatus::default();
    if cfg.bridges.enabled {
        bridge_status.enabled = true;
        bridge_status.mode = cfg.bridges.mode.as_str().to_owned();
    }

    // Bridge selection only applies when Tor faces the local network
    // (`--tor-reverse`). With `--tor` Tor is dialled inside the WARP tunnel and
    // needs no bridges. We hand Aether the same ranked/selected lines Torbor
    // uses, so the Bridges screen stays meaningful in this mode.
    let mut bridge_lines: Vec<String> = Vec::new();
    if mode == AetherMode::TorAether && cfg.bridges.enabled {
        let prep = async {
            if cfg.bridges.auto_update {
                let mut state = bridges::ProbeState::load(&cfg);
                if let Err(err) = super::bridge_feed::update(&cfg, &mut state, false).await {
                    warn!(
                        target: "torbor::engine::aether",
                        error = %err,
                        "could not refresh the fresh bridge feed; continuing with cached/built-in bridges"
                    );
                }
            }
            let report = bridges::report(&cfg, false).await.ok();
            let mut chosen: Vec<String> = report
                .as_ref()
                .map(|report| {
                    report
                        .entries
                        .iter()
                        .filter(|entry| entry.chosen)
                        .map(|entry| entry.line.clone())
                        .collect()
                })
                .unwrap_or_default();
            if chosen.is_empty() {
                if let Some(selected) = cfg.bridges.selected.clone() {
                    chosen.push(selected);
                } else {
                    let state = bridges::ProbeState::load(&cfg);
                    chosen.extend(
                        bridges::candidates(&cfg, &state)
                            .into_iter()
                            .take(6)
                            .map(|candidate| candidate.line),
                    );
                }
            }
            if !chosen.is_empty() {
                let transports: BTreeSet<String> = chosen
                    .iter()
                    .map(|line| bridges::transport_of(line))
                    .filter(|transport| !transport.is_empty())
                    .collect();
                bridge_status.active = true;
                bridge_status.count = chosen.len();
                bridge_status.transports = transports.into_iter().collect();
                bridge_status.summary = format!(
                    "{} ({}, {} bridge(s))",
                    cfg.bridges.mode.as_str(),
                    if bridge_status.transports.is_empty() {
                        "direct".to_owned()
                    } else {
                        bridge_status.transports.join(", ")
                    },
                    chosen.len()
                );
            }
            let state = bridges::ProbeState::load(&cfg);
            bridges::sync_status_from_state(&cfg, &state, &mut bridge_status);
            chosen
        };
        bridge_lines = tokio::select! {
            biased;
            _ = &mut shutdown => {
                info!(target: "torbor::engine::aether", "shutdown requested while preparing bridges");
                return Ok(());
            }
            chosen = prep => chosen,
        };
    } else if cfg.bridges.enabled {
        let state = bridges::ProbeState::load(&cfg);
        bridges::sync_status_from_state(&cfg, &state, &mut bridge_status);
    }
    let bridge_status = Arc::new(Mutex::new(bridge_status));

    // Pluggable transports sit outside the Aether tunnel; let their bridge
    // endpoints bypass the Linux TUN kill switch, just like Arti mode.
    if cfg.tun.enabled && !bridge_lines.is_empty() {
        for cidr in bridges::bypass_cidrs(&bridge_lines) {
            if !cfg.tun.bypass.contains(&cidr) {
                cfg.tun.bypass.push(cidr);
            }
        }
    }

    let binary = find_binary(&cfg)?;
    let workdir = cfg.paths.data_dir.join("aether");
    std::fs::create_dir_all(workdir.join("tor"))
        .with_context(|| format!("failed to create {}", workdir.display()))?;

    let target = cfg.socks.listen;
    // Fail before launching the sidecar if another proxy owns our port.
    std::net::TcpListener::bind(target)
        .with_context(|| format!("could not reserve the Aether SOCKS address {target}"))?;
    let mut args: Vec<String> = Vec::new();

    // Listeners. `--tor` exposes the final Tor exit on --tor-bind; `--bind` is
    // then only the internal WARP exit. `--tor-reverse` exposes WARP (reached
    // through Tor) on --bind, so --tor-bind only needs a free local port.
    let bind_addr = match mode {
        AetherMode::AetherTor => {
            SocketAddr::new(target.ip(), free_other_port(target.ip(), target.port())?)
        }
        AetherMode::Aether | AetherMode::TorAether => target,
    };
    args.push("--bind".to_owned());
    args.push(bind_addr.to_string());
    match mode {
        AetherMode::AetherTor => {
            args.push("--tor".to_owned());
            args.push("--tor-bind".to_owned());
            args.push(target.to_string());
        }
        AetherMode::TorAether => {
            args.push("--tor-reverse".to_owned());
            args.push("--tor-bind".to_owned());
            args.push(
                SocketAddr::new(
                    target.ip(),
                    free_other_port(target.ip(), target.port())?,
                )
                .to_string(),
            );
        }
        AetherMode::Aether => {}
    }

    match cfg.engine.aether_protocol {
        AetherProtocol::Masque => args.push("--masque".to_owned()),
        AetherProtocol::Wg => args.push("--wg".to_owned()),
        AetherProtocol::Gool => args.push("--gool".to_owned()),
        AetherProtocol::Mim => args.push("--mim".to_owned()),
    }

    if let Some(peer) = cfg.engine.aether_peer.as_deref() {
        args.push("--peer".to_owned());
        args.push(peer.to_owned());
    } else {
        args.push(
            match cfg.engine.aether_scan {
                AetherScan::Turbo => "--turbo",
                AetherScan::Balanced => "--balanced",
                AetherScan::Thorough => "--thorough",
                AetherScan::Verified => "--verified",
                AetherScan::Ironclad => "--ironclad",
            }
            .to_owned(),
        );
    }

    args.push(
        match cfg.engine.aether_ip {
            AetherIp::V4 => "-4",
            AetherIp::V6 => "-6",
            AetherIp::Dual => "--dual",
        }
        .to_owned(),
    );

    args.push(
        if cfg.engine.aether_quick_reconnect {
            "--quick-reconnect"
        } else {
            "--no-quick-reconnect"
        }
        .to_owned(),
    );

    if cfg.engine.aether_noize != AetherNoize::Default {
        args.push("--noize".to_owned());
        args.push(cfg.engine.aether_noize.as_str().to_owned());
    }
    if cfg.engine.aether_fragment {
        args.push("--fragment".to_owned());
    }
    if cfg.engine.aether_h2 {
        args.push("--h2".to_owned());
    }
    if let Some(exit_loc) = cfg.engine.aether_exit_loc.as_deref() {
        args.push("--exit-loc".to_owned());
        args.push(exit_loc.to_owned());
    }
    if cfg.tun.enabled && cfg!(target_os = "linux") {
        // Let Aether's own sockets bypass the nftables kill switch.
        args.push("--mark".to_owned());
        args.push(format!("0x{:x}", super::runtime::ENGINE_MARK));
    }

    let config_path = workdir.join("aether.toml");
    args.push("--config".to_owned());
    args.push(config_path.to_string_lossy().into_owned());
    args.push("--log-level".to_owned());
    args.push("info".to_owned());

    let mut command = Command::new(&binary);
    command
        .args(&args)
        .current_dir(&workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", &workdir)
        .env("TMPDIR", &workdir)
        .env("AETHER_LOG_LEVEL", "info")
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        // Own process group so graceful/forced stops also reap pluggable
        // transport helpers spawned by Aether.
        command.process_group(0);
    }

    #[cfg(unix)]
    {
        // Keep any Android system LD_LIBRARY_PATH entries, then the directory
        // that holds libaether.so and libc++_shared.so.
        if let Some(dir) = binary.parent() {
            let mut paths = vec![dir.to_path_buf()];
            if let Some(existing) = std::env::var_os("LD_LIBRARY_PATH") {
                paths.extend(std::env::split_paths(&existing));
            }
            if let Ok(joined) = std::env::join_paths(paths) {
                command.env("LD_LIBRARY_PATH", joined);
            }
        }
    }

    if mode == AetherMode::TorAether {
        command.env("AETHER_TOR_DIR", workdir.join("tor"));
        // Fail over between transport waves quickly instead of waiting for
        // Aether's long default bridge/stall budgets.
        command.env("AETHER_TOR_STALL_SECS", "30");
        command.env("AETHER_TOR_BRIDGE_SECS", "120");
        if bridge_lines.is_empty() {
            command.env("AETHER_TOR_BRIDGES", "off");
        } else {
            let bridge_file = workdir.join("bridges.txt");
            std::fs::write(&bridge_file, bridge_lines.join("\n") + "\n")
                .with_context(|| format!("failed to write {}", bridge_file.display()))?;
            command.env("AETHER_TOR_BRIDGE_FILE", &bridge_file);
            command.env("AETHER_TOR_BRIDGES", "off");
            command.env("AETHER_TOR_DIRECT_SECS", "0");
        }

        // Point Aether's Tor at the pluggable transports Torbor knows about
        // (bundled lyrebird, optional conjure-client, user overrides).
        let mut pt_paths: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        for transport in [
            "obfs4",
            "snowflake",
            "webtunnel",
            "meek_lite",
            "meek",
            "obfs3",
            "scramblesuit",
            "conjure",
        ] {
            if let Some(path) = bridges::pt_for(&cfg, transport) {
                pt_paths
                    .entry(path)
                    .or_default()
                    .push(transport.to_owned());
            }
        }
        if !pt_paths.is_empty() {
            let entries: Vec<String> = pt_paths
                .iter()
                .flat_map(|(path, protocols)| {
                    let path = path.to_string_lossy().into_owned();
                    protocols
                        .iter()
                        .map(move |protocol| format!("{protocol}={path}"))
                        .collect::<Vec<_>>()
                })
                .collect();
            command.env("AETHER_TOR_PT", entries.join(";"));
            let dirs: BTreeSet<PathBuf> = pt_paths
                .keys()
                .filter_map(|path| path.parent().map(Path::to_path_buf))
                .collect();
            if let Ok(joined) = std::env::join_paths(dirs) {
                command.env("AETHER_TOR_PT_DIR", joined);
            }
        }
    }

    if cfg.engine.aether_h2 || mode == AetherMode::TorAether {
        command.env("AETHER_MASQUE_HTTP2", "1");
    } else {
        command.env("AETHER_MASQUE_HTTP2", "0");
    }

    #[cfg(target_os = "linux")]
    if cfg.tun.enabled {
        // Aether needs CAP_NET_ADMIN to set SO_MARK on its sockets.
        tun::inherit_net_admin(&mut command);
    }

    info!(
        target: "torbor::engine::aether",
        "starting Aether engine mode={} protocol={} binary={}",
        mode.as_str(),
        cfg.engine.aether_protocol.as_str(),
        binary.display()
    );
    let child = command
        .spawn()
        .map_err(|err| anyhow!("failed to start the Aether engine {}: {err}", binary.display()))?;
    let mut child = AetherChild::new(child);

    let ready = Arc::new(AtomicBool::new(false));
    let listening = Arc::new(AtomicBool::new(false));
    let tun_active = Arc::new(AtomicBool::new(false));
    let fatal: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let target_text = target.to_string();
    if let Some(stdout) = child.take_stdout() {
        spawn_reader(stdout, listening.clone(), fatal.clone(), target_text.clone());
    }
    if let Some(stderr) = child.take_stderr() {
        spawn_reader(stderr, listening.clone(), fatal.clone(), target_text);
    }

    let started_at = unix_now();
    let status_cfg = Arc::new(cfg.clone());
    let _status_guard = status::WriterGuard::spawn(&cfg.status.path, |publisher| {
        status_writer(
            publisher,
            status_cfg,
            started_at,
            ready.clone(),
            tun_active.clone(),
            bridge_status.clone(),
        )
    });

    let mut tun_handle: Option<tun::TunHandle> = None;
    let mut monitor: Option<super::bridge_monitor::MonitorHandle> = None;
    let outcome = async {
        let deadline = tokio::time::sleep(Duration::from_secs(180));
        tokio::pin!(deadline);
        // Wait until the proxy on the configured port is really serving. For
        // `aether-tor` that is the --tor-bind listener, which only starts
        // serving once Tor is bootstrapped inside the WARP tunnel.
        tokio::select! {
            biased;
            status = child.wait() => {
                let status = status.context("failed to wait for the Aether engine")?;
                tokio::time::sleep(Duration::from_millis(150)).await;
                let detail = fatal.lock().ok().and_then(|guard| guard.clone());
                return Err(anyhow!(
                    "the Aether engine exited before becoming ready ({status}){}",
                    detail.map(|line| format!(": {line}")).unwrap_or_default()
                ));
            }
            _ = &mut shutdown => {
                return Ok(());
            }
            _ = &mut deadline => bail!("Aether timed out waiting for the SOCKS proxy on {target}"),
            _ = wait_for_socks(target, &listening) => {}
        }
        info!(
            target: "torbor::engine::aether",
            "Aether is ready on {}",
            target
        );

        if cfg.tun.enabled {
            let started = tokio::select! {
                biased;
                _ = &mut shutdown => {
                    return Ok(());
                }
                started = tun::start(&cfg, cfg.socks.listen, None) => started,
            };
            match started {
                Ok(handle) => {
                    tun_active.store(true, Ordering::Relaxed);
                    tun_handle = Some(handle);
                }
                Err(err) => {
                    return Err(err);
                }
            }
        }

        ready.store(true, Ordering::Release);
        if mode == AetherMode::TorAether
            && cfg.bridges.enabled
            && (cfg.bridges.monitor || cfg.bridges.auto_update)
        {
            monitor = Some(super::bridge_monitor::spawn(
                cfg.clone(),
                bridge_status.clone(),
            ));
        }

        loop {
            tokio::select! {
                biased;
                status = child.wait() => {
                    let status = status.context("failed to wait for the Aether engine")?;
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    let detail = fatal.lock().ok().and_then(|guard| guard.clone());
                    return Err(anyhow!(
                        "the Aether engine stopped unexpectedly ({status}){}",
                        detail.map(|line| format!(": {line}")).unwrap_or_default()
                    ));
                }
                exit = wait_tun_exit(&mut tun_handle), if tun_handle.is_some() => {
                    let message = match exit {
                        Ok(sessions) => format!(
                            "the Aether TUN forwarder stopped unexpectedly after {sessions} session(s)"
                        ),
                        Err(err) => format!("the Aether TUN forwarder failed: {err}"),
                    };
                    return Err(anyhow!(message));
                }
                _ = &mut shutdown => {
                    info!(target: "torbor::engine::aether", "shutdown requested");
                    return Ok(());
                }
            }
        }
    }
    .await;

    ready.store(false, Ordering::Release);
    tun_active.store(false, Ordering::Relaxed);
    tokio::join!(
        child.stop(),
        async {
            if let Some(monitor) = monitor {
                monitor.stop().await;
            }
        },
        async {
            if let Some(handle) = tun_handle.take() {
                tun::stop(handle).await;
            }
        },
    );
    outcome
}

fn free_other_port(ip: IpAddr, exclude: u16) -> Result<u16> {
    for _ in 0..8 {
        let port = free_port(ip)?;
        if port != exclude {
            return Ok(port);
        }
    }
    bail!("could not reserve a local port different from {ip}:{exclude}")
}

fn free_port(ip: IpAddr) -> Result<u16> {
    let listener = std::net::TcpListener::bind(SocketAddr::new(ip, 0))
        .with_context(|| format!("failed to reserve a local port on {ip}"))?;
    let port = listener
        .local_addr()
        .context("failed to read the reserved local port")?
        .port();
    drop(listener);
    Ok(port)
}

async fn wait_for_socks(target: SocketAddr, listening: &AtomicBool) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    loop {
        if listening.load(Ordering::Acquire) {
            let check = async {
                let mut stream = tokio::net::TcpStream::connect(target).await?;
                stream.write_all(&[5, 1, 0]).await?;
                let mut response = [0; 2];
                stream.read_exact(&mut response).await?;
                Ok::<_, std::io::Error>(response == [5, 0])
            };
            if matches!(
                tokio::time::timeout(Duration::from_millis(500), check).await,
                Ok(Ok(true))
            ) {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn spawn_reader<R>(
    reader: R,
    listening: Arc<AtomicBool>,
    fatal: Arc<Mutex<Option<String>>>,
    target: String,
) where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    use tokio::io::{AsyncBufReadExt, BufReader};
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let cleaned = strip_ansi(&line);
            let trimmed = cleaned.trim();
            if trimmed.is_empty() {
                continue;
            }
            info!(target: "torbor::engine::aether", "{trimmed}");
            let address = trimmed.split_once("socks5 server listening on ")
                .or_else(|| trimmed.split_once("socks5 listening on "))
                .and_then(|(_, tail)| tail.split_whitespace().next());
            if address == Some(target.as_str()) {
                listening.store(true, Ordering::Release);
            }
            if trimmed.starts_with("Error:") || trimmed.starts_with("[-] fatal") {
                if let Ok(mut guard) = fatal.lock() {
                    *guard = Some(trimmed.chars().take(400).collect());
                }
            }
        }
    });
}

/// Remove ANSI SGR/CSI escape sequences Aether's own Tor tracing emits even
/// when its output is a pipe, so the UI and logcat stay readable.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if ch != '\u{1b}' {
            out.push(ch);
        }
    }
    out
}

async fn status_writer(
    publisher: status::Publisher,
    cfg: Arc<Config>,
    started_at: u64,
    ready: Arc<AtomicBool>,
    tun_active: Arc<AtomicBool>,
    bridge_status: Arc<Mutex<BridgesStatus>>,
) {
    let interval = Duration::from_secs(cfg.status.interval_s.clamp(1, 60));
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let is_ready = ready.load(Ordering::Acquire);
        let tun_enabled = cfg.tun.enabled;
        let tun_is_active = tun_enabled && tun_active.load(Ordering::Relaxed);
        let bridges_now = bridge_status
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let snapshot = Snapshot {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            running: true,
            state: if is_ready { "ready" } else { "bootstrapping" }.to_owned(),
            started_at,
            updated_at: unix_now(),
            bootstrap_fraction: if is_ready { 1.0 } else { 0.0 },
            bootstrap_ready: is_ready,
            blocked: false,
            blocked_reason: None,
            mode: cfg.tor.connect_mode,
            backend: "aether".to_owned(),
            aether_mode: Some(cfg.engine.aether_mode.as_str().to_owned()),
            lanes: 1,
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
        };
        if let Err(err) = publisher.write(&snapshot) {
            warn!(target: "torbor::engine::aether", error = %err, "failed to write the status file");
        }
    }
}

/// Owns the Aether child process and its process group. Dropping this guard
/// (for example when the engine task is aborted on Android) kills the whole
/// group, including pluggable-transport helpers.
struct AetherChild {
    child: Child,
    pid: Option<i32>,
}

impl AetherChild {
    fn new(child: Child) -> Self {
        let pid = child.id().map(|pid| pid as i32);
        Self { child, pid }
    }

    fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        let status = self.child.wait().await;
        if status.is_ok() {
            self.pid = None;
        }
        status
    }

    async fn stop(&mut self) {
        let Some(pid) = self.pid else {
            // Already reaped; make sure the Child handle is finished waiting.
            let _ = tokio::time::timeout(Duration::from_millis(500), self.child.wait()).await;
            return;
        };
        #[cfg(unix)]
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
            libc::kill(pid, libc::SIGTERM);
        }
        #[cfg(not(unix))]
        {
            let _ = self.child.start_kill();
        }
        match tokio::time::timeout(Duration::from_millis(1500), self.wait()).await {
            Ok(Ok(_)) => return,
            Ok(Err(err)) => {
                warn!(target: "torbor::engine::aether", error = %err, "failed to wait for the Aether engine");
            }
            Err(_) => {}
        }
        let _ = self.child.start_kill();
        #[cfg(unix)]
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        if tokio::time::timeout(Duration::from_millis(1000), self.wait())
            .await
            .is_err()
        {
            warn!(target: "torbor::engine::aether", pid, "the Aether engine did not exit after SIGKILL");
        }
    }
}

impl Drop for AetherChild {
    fn drop(&mut self) {
        let Some(pid) = self.pid.take() else {
            return;
        };
        #[cfg(unix)]
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
            libc::kill(pid, libc::SIGKILL);
        }
        #[cfg(not(unix))]
        {
            let _ = self.child.start_kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn readiness_retries_until_the_listener_speaks_socks5() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for response in [[0, 0], [5, 0]] {
                let (mut client, _) = listener.accept().await.unwrap();
                let mut greeting = [0; 3];
                client.read_exact(&mut greeting).await.unwrap();
                assert_eq!(greeting, [5, 1, 0]);
                client.write_all(&response).await.unwrap();
            }
        });

        let listening = AtomicBool::new(true);
        tokio::time::timeout(Duration::from_secs(2), wait_for_socks(addr, &listening))
            .await
            .expect("Aether SOCKS5 handshake");
        server.await.unwrap();
    }

    #[test]
    fn ansi_sequences_are_stripped_from_engine_lines() {
        let raw = "\u{1b}[2m2026-12-16T23:04:02Z\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m tor: ok";
        assert_eq!(strip_ansi(raw), "2026-12-16T23:04:02Z  INFO tor: ok");
        assert_eq!(strip_ansi("plain line"), "plain line");
    }
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match std::fs::metadata(path) {
            Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Locate the Aether engine executable.
pub fn find_binary(cfg: &Config) -> Result<PathBuf> {
    if let Some(path) = cfg.engine.aether_binary.clone() {
        if is_executable(&path) {
            return Ok(path);
        }
        bail!(
            "engine.aether_binary points to {}, which is missing or not executable",
            path.display()
        );
    }
    if let Some(raw) = std::env::var_os(AETHER_BIN_ENV) {
        let path = PathBuf::from(raw);
        if is_executable(&path) {
            return Ok(path);
        }
        bail!(
            "{AETHER_BIN_ENV} points to {}, which is missing or not executable",
            path.display()
        );
    }

    let mut candidates: Vec<PathBuf> = Vec::new();

    #[cfg(target_os = "android")]
    if let Some(dir) = bridges::android_native_lib_dir() {
        candidates.push(dir.join("libaether.so"));
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("aether"));
            candidates.push(dir.join("libaether.so"));
            candidates.push(dir.join("../lib/torbor/aether"));
            candidates.push(dir.join("../libexec/torbor/aether"));
            candidates.push(dir.join("../lib/aether/aether"));
        }
    }
    for fixed in [
        "/usr/lib/torbor/aether",
        "/usr/local/lib/torbor/aether",
        "/usr/libexec/torbor/aether",
        "/opt/torbor/aether",
    ] {
        candidates.push(PathBuf::from(fixed));
    }

    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            for relative in [
                "target/aether/release/aether",
                "target/aether/debug/aether",
                "target/release/aether",
                "target/debug/aether",
            ] {
                candidates.push(ancestor.join(relative));
            }
        }
    }

    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            candidates.push(dir.join("aether"));
        }
    }

    candidates
        .into_iter()
        .find(|path| is_executable(path))
        .ok_or_else(|| {
            anyhow!(
                "the Aether engine binary was not found; build it with packaging/aether/build-engine.sh, install the `aether` sidecar in /usr/lib/torbor/aether, or set engine.aether_binary / {AETHER_BIN_ENV}"
            )
        })
}
