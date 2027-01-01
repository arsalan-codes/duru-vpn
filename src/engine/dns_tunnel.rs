//! DNS tunnel engines for networks where only DNS still answers.
//!
//! Each provider is a supervised sidecar that exposes a loopback SOCKS5
//! listener (or a transparent TCP listener to a server-side SOCKS service).
//! Duru VPN owns the public SOCKS port with the Pause-aware front relay and
//! the same PausableTun front-end as every other sidecar engine.
//!
//! Supported clients:
//! * MasterDNS  — MasterDnsVPN client (multi-resolver ARQ DNS tunnel)
//! * StormDNS   — StormDNS client (MasterDnsVPN-lineage fork)
//! * DNSTT      — dnstt-client (DoH / DoT / UDP)
//! * VayDNS     — vaydns-client (multi-resolver DoH / DoT / UDP / TCP)
//! * Soar       — our loopback SOCKS5 wrapper around getlantern/soar

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use tokio::process::Command;
use tracing::{info, warn};

use super::sidecar::ChildProcess;
use super::status::{self, Snapshot, TunStatus};
use super::{AbortOnDrop, pause, psiphon, route_health, smart, status as engine_status, tun, unix_now};
use crate::config::{Config, DnsProvider, dns_encryption_method, dns_resolver_lines};

/// Environment variable that pins one DNS tunnel client binary.
pub const DNS_BIN_ENV: &str = "DURU_VPN_DNS_BIN";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(180);
const STALL_TIMEOUT: Duration = Duration::from_secs(120);
const VERIFY_TIMEOUT: Duration = Duration::from_secs(20);
const PROBE_URL: &str = "https://speed.cloudflare.com/__down?bytes=1";
const HEALTH_TIMEOUT: Duration = Duration::from_secs(25);

pub(crate) fn binary_name(provider: DnsProvider) -> &'static str {
    match provider {
        DnsProvider::MasterDns => "masterdns-client",
        DnsProvider::StormDns => "stormdns-client",
        DnsProvider::Dnstt => "dnstt-client",
        DnsProvider::VayDns => "vaydns-client",
        DnsProvider::Soar => "soar-client",
    }
}

pub(crate) fn find_binary(cfg: &Config, provider: DnsProvider) -> Result<PathBuf> {
    let name = binary_name(provider);
    if let Some(path) = cfg.engine.dns_binary.clone() {
        if super::aether::is_executable(&path) {
            return Ok(path);
        }
        bail!(
            "engine.dns_binary points to {}, which is missing or not executable",
            path.display()
        );
    }
    if let Some(raw) = std::env::var_os(DNS_BIN_ENV) {
        let path = PathBuf::from(raw);
        if super::aether::is_executable(&path) {
            return Ok(path);
        }
        bail!(
            "{DNS_BIN_ENV} points to {}, which is missing or not executable",
            path.display()
        );
    }
    let mut candidates = Vec::new();
    #[cfg(target_os = "android")]
    if let Some(dir) = super::bridges::android_native_lib_dir() {
        candidates.push(dir.join(format!("lib{}.so", name.replace('-', "_"))));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(format!("{name}.exe")));
            candidates.push(dir.join(name));
            candidates.push(dir.join("../lib/duru-vpn").join(name));
        }
    }
    for fixed in [
        format!("/usr/lib/duru-vpn/{name}"),
        format!("/usr/local/lib/duru-vpn/{name}"),
    ] {
        candidates.push(PathBuf::from(fixed));
    }
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            for relative in [
                format!("target/dns-tunnels/{name}.exe"),
                format!("target/dns-tunnels/{name}"),
            ] {
                candidates.push(ancestor.join(relative));
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            candidates.push(dir.join(format!("{name}.exe")));
            candidates.push(dir.join(name));
        }
    }
    candidates
        .into_iter()
        .find(|path| super::aether::is_executable(path))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "the {name} DNS tunnel client was not found; reinstall Duru VPN, put it in /usr/lib/duru-vpn/{name}, or set engine.dns_binary / {DNS_BIN_ENV}"
            )
        })
}

struct LaunchPlan {
    args: Vec<String>,
    files: Vec<(PathBuf, Vec<u8>)>,
    workdir: PathBuf,
}

fn dns_dir(cfg: &Config, provider: DnsProvider) -> PathBuf {
    cfg.paths
        .data_dir
        .join("dns-tunnels")
        .join(provider.as_str())
}

fn toml_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn normalize_resolver_addr(addr: &str, default_port: u16) -> String {
    let addr = addr.trim();
    if addr.parse::<SocketAddr>().is_ok() {
        return addr.to_owned();
    }
    if let Some(inner) = addr.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
        if inner.parse::<Ipv6Addr>().is_ok() {
            return format!("[{inner}]:{default_port}");
        }
    }
    if let Ok(ip) = addr.parse::<Ipv4Addr>() {
        return format!("{ip}:{default_port}");
    }
    if addr.parse::<Ipv6Addr>().is_ok() {
        return format!("[{addr}]:{default_port}");
    }
    if addr.contains(':') {
        addr.to_owned()
    } else {
        format!("{addr}:{default_port}")
    }
}

/// Convert one DNSTT/VayDNS resolver entry into the client flag and value.
fn resolver_flag(line: &str, allow_tcp: bool) -> Result<(&'static str, String)> {
    let text = line.trim();
    if let Some(url) = text.strip_prefix("doh://") {
        ensure!(
            url.starts_with("https://"),
            "DoH resolver must contain an https:// URL"
        );
        return Ok(("-doh", url.to_owned()));
    }
    if text.starts_with("https://") {
        return Ok(("-doh", text.to_owned()));
    }
    if let Some(addr) = text.strip_prefix("udp://") {
        return Ok(("-udp", normalize_resolver_addr(addr, 53)));
    }
    if let Some(addr) = text.strip_prefix("tcp://") {
        if !allow_tcp {
            bail!("DNSTT does not support TCP DNS; use VayDNS for tcp:// resolvers");
        }
        return Ok(("-tcp", normalize_resolver_addr(addr, 53)));
    }
    if let Some(addr) = text.strip_prefix("dot://") {
        return Ok(("-dot", normalize_resolver_addr(addr, 853)));
    }
    if text.contains("://") {
        bail!("Unsupported DNS resolver scheme in `{text}`");
    }
    Ok(("-udp", normalize_resolver_addr(text, 53)))
}

fn masterdns_config(cfg: &Config, provider: DnsProvider, internal: SocketAddr) -> Result<String> {
    let (_, method) = dns_encryption_method(&cfg.engine.dns_encryption)?;
    let mut config = format!(
        "# Generated by Duru VPN. Changes are overwritten on connect.\n\
         PROTOCOL_TYPE = \"SOCKS5\"\n\
         DOMAINS = [{}]\n\
         DATA_ENCRYPTION_METHOD = {}\n\
         ENCRYPTION_KEY = {}\n\
         LISTEN_IP = \"127.0.0.1\"\n\
         LISTEN_PORT = {}\n\
         SOCKS5_AUTH = false\n\
         LOCAL_DNS_ENABLED = false\n\
         LOCAL_DNS_CACHE_PERSIST_TO_FILE = false\n\
         AUTO_SAVE_RANKED_RESOLVERS = false\n",
        toml_string(&cfg.engine.dns_domain),
        method,
        toml_string(&cfg.engine.dns_key),
        internal.port(),
    );
    if provider == DnsProvider::StormDns {
        config.push_str("STARTUP_MODE = \"resolvers\"\nLOG_TO_FILE = false\n");
    }
    Ok(config)
}

fn build_launch(cfg: &Config, provider: DnsProvider, internal: SocketAddr) -> Result<LaunchPlan> {
    let workdir = dns_dir(cfg, provider);
    let listen = internal.to_string();
    let domain = cfg.engine.dns_domain.trim();
    let pubkey = cfg.engine.dns_pubkey.trim();
    let resolvers = dns_resolver_lines(&cfg.engine.dns_resolvers);
    match provider {
        DnsProvider::MasterDns | DnsProvider::StormDns => {
            ensure!(
                internal.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST),
                "the DNS tunnel SOCKS listener must be on 127.0.0.1"
            );
            let config_path = workdir.join("client_config.toml");
            let resolvers_path = workdir.join("client_resolvers.txt");
            let config = masterdns_config(cfg, provider, internal)?;
            let mut resolver_file = String::new();
            for resolver in &resolvers {
                resolver_file.push_str(resolver);
                resolver_file.push('\n');
            }
            ensure!(!resolver_file.is_empty(), "Add at least one DNS resolver");
            Ok(LaunchPlan {
                args: vec![
                    "-config".into(),
                    config_path.to_string_lossy().into_owned(),
                    "-resolvers".into(),
                    resolvers_path.to_string_lossy().into_owned(),
                ],
                files: vec![
                    (config_path, config.into_bytes()),
                    (resolvers_path, resolver_file.into_bytes()),
                ],
                workdir,
            })
        }
        DnsProvider::Dnstt => {
            ensure!(
                !resolvers.is_empty(),
                "DNSTT needs one resolver (udp://, dot:// or doh://)"
            );
            let (flag, value) = resolver_flag(&resolvers[0], false)?;
            Ok(LaunchPlan {
                args: vec![
                    flag.into(),
                    value,
                    "-pubkey".into(),
                    pubkey.to_owned(),
                    domain.to_owned(),
                    listen,
                ],
                files: Vec::new(),
                workdir,
            })
        }
        DnsProvider::VayDns => {
            ensure!(
                !resolvers.is_empty(),
                "VayDNS needs at least one resolver (udp://, tcp://, dot:// or doh://)"
            );
            let mut args = Vec::new();
            for resolver in &resolvers {
                let (flag, value) = resolver_flag(resolver, true)?;
                args.push(flag.into());
                args.push(value);
            }
            args.extend([
                "-pubkey".into(),
                pubkey.to_owned(),
                "-domain".into(),
                domain.to_owned(),
                "-listen".into(),
                listen,
            ]);
            Ok(LaunchPlan {
                args,
                files: Vec::new(),
                workdir,
            })
        }
        DnsProvider::Soar => {
            let mut args = vec![
                "-zone".into(),
                domain.to_owned(),
                "-pubkey".into(),
                pubkey.to_owned(),
                "-listen".into(),
                listen,
            ];
            for resolver in &resolvers {
                args.push("-resolver".into());
                args.push(resolver.clone());
            }
            if cfg.engine.dns_discovery {
                args.push("-discover".into());
            }
            if let Some(country) = cfg.engine.dns_country.as_deref() {
                args.push("-country".into());
                args.push(country.to_owned());
            }
            let transport = cfg.engine.dns_transport.trim();
            if !transport.is_empty() && transport != "auto" {
                args.push("-tcp".into());
                args.push(transport.to_owned());
            }
            Ok(LaunchPlan {
                args,
                files: Vec::new(),
                workdir,
            })
        }
    }
}

/// Timed HTTPS GET through a SOCKS listener. DNS tunnels are slow, so the
/// timeout is per request and deliberately generous compared with proxy cores.
async fn timed_get(client: &reqwest::Client, url: &str, limit: Duration) -> Result<u64> {
    let started = std::time::Instant::now();
    let response = tokio::time::timeout(limit, client.get(url).send())
        .await
        .context("DNS tunnel exit check timed out")??;
    ensure!(response.status().is_success(), "DNS tunnel exit check failed");
    Ok(started.elapsed().as_millis().max(1) as u64)
}

async fn verify_exit(addr: SocketAddr, limit: Duration) -> Result<u64> {
    super::install_crypto_provider();
    let client = smart::client_with_timeout(addr, limit)?;
    match timed_get(&client, PROBE_URL, limit).await {
        Ok(ms) => Ok(ms),
        Err(_) => timed_get(&client, smart::BACKUP, limit).await,
    }
}

async fn health_monitor(addr: SocketAddr) {
    let mut failed = 0u32;
    let mut first = true;
    loop {
        let delay = if first {
            60
        } else if failed == 0 {
            90
        } else {
            30
        };
        first = false;
        tokio::time::sleep(Duration::from_secs(delay)).await;
        if pause::is_paused() {
            continue;
        }
        let result = verify_exit(addr, HEALTH_TIMEOUT).await;
        if pause::is_paused() {
            continue;
        }
        match result {
            Ok(_) => failed = 0,
            Err(_) => {
                failed += 1;
                warn!(failed, "DNS tunnel exit health check failed");
                if failed >= 3 {
                    return;
                }
            }
        }
    }
}

async fn publish(
    publisher: status::Publisher,
    cfg: Config,
    ready: Arc<AtomicBool>,
    tun_active: Arc<AtomicBool>,
    provider: DnsProvider,
    started: std::time::Instant,
) {
    let started_at = unix_now();
    let mut ticker = tokio::time::interval(Duration::from_secs(cfg.status.interval_s.clamp(1, 60)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let ready_now = ready.load(Ordering::Acquire);
        let active = tun_active.load(Ordering::Acquire);
        let snapshot = Snapshot {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            running: true,
            state: if ready_now { "ready" } else { "bootstrapping" }.to_owned(),
            phase: engine_status::derive_phase(
                ready_now,
                cfg.tun.enabled,
                active,
                engine_status::current_phase(),
            ),
            started_at,
            updated_at: unix_now(),
            bootstrap_fraction: if ready_now {
                1.0
            } else {
                (started.elapsed().as_secs_f32() / STARTUP_TIMEOUT.as_secs_f32()).clamp(0.0, 0.95)
            },
            bootstrap_ready: ready_now,
            paused: pause::is_paused(),
            blocked: false,
            blocked_reason: None,
            mode: cfg.tor.connect_mode,
            backend: cfg.engine.backend.as_str().to_owned(),
            auto_route: Some(provider.as_str().to_owned()),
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
            route_health: route_health::current(),
        };
        if let Err(err) = publisher.write(&snapshot) {
            tracing::warn!(error = %err, "could not publish DNS tunnel status");
        }
    }
}

pub async fn run_until<F>(cfg: Config, shutdown: F) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    #[cfg(target_os = "linux")]
    if cfg.tun.enabled {
        bail!("DNS Tunnel needs Local proxy mode on Linux: its DNS sockets cannot bypass the System Tunnel");
    }
    let provider = cfg.engine.dns_provider;
    let name = provider.as_str();
    let binary = find_binary(&cfg, provider)?;
    let internal = pause::internal_addr(cfg.socks.listen)?;
    let plan = build_launch(&cfg, provider, internal)?;
    std::fs::create_dir_all(&plan.workdir)
        .with_context(|| format!("could not create {}", plan.workdir.display()))?;
    for (path, bytes) in &plan.files {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        psiphon::write_private(path, bytes)?;
    }
    let started = std::time::Instant::now();
    engine_status::set_phase(engine_status::Phase::Bootstrapping);
    let mut shutdown = Box::pin(shutdown);
    let mut cmd = Command::new(&binary);
    cmd.args(&plan.args)
        .current_dir(&plan.workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = ChildProcess::new(
        cmd.spawn()
            .with_context(|| format!("could not launch the {name} DNS tunnel client at {}", binary.display()))?,
    );
    let stdout = child.take_stdout().context("DNS tunnel status pipe is unavailable")?;
    let stderr = child.take_stderr().context("DNS tunnel error pipe is unavailable")?;
    let progress: psiphon::Progress = Arc::new(StdMutex::new(std::time::Instant::now()));
    let last_line: Arc<StdMutex<Option<String>>> = Arc::new(StdMutex::new(None));
    let stdout_line = last_line.clone();
    let stdout_progress = progress.clone();
    let _out_reader = AbortOnDrop(tokio::spawn(async move {
        psiphon::capture_core_output_progress(stdout, name, stdout_line, Some(stdout_progress)).await;
    }));
    let stderr_line = last_line.clone();
    let stderr_progress = progress.clone();
    let _err_reader = AbortOnDrop(tokio::spawn(async move {
        psiphon::capture_core_output_progress(stderr, name, stderr_line, Some(stderr_progress)).await;
    }));
    let ready = Arc::new(AtomicBool::new(false));
    let tun_active = Arc::new(AtomicBool::new(false));
    let _status = status::WriterGuard::spawn(&cfg.status.path, |publisher| {
        publish(
            publisher,
            cfg.clone(),
            ready.clone(),
            tun_active.clone(),
            provider,
            started,
        )
    });
    let mut pausable_tun = tun::PausableTun::new(cfg.clone(), cfg.socks.listen, None, tun_active.clone());
    let mut front: Option<tokio::task::JoinHandle<Result<()>>> = None;
    let outcome = async {
        let deadline = tokio::time::Instant::now() + STARTUP_TIMEOUT;
        let startup = async {
            loop {
                if psiphon::socks_greeting(internal).await {
                    psiphon::bump(&progress);
                    match verify_exit(internal, VERIFY_TIMEOUT).await {
                        Ok(ms) => return Ok(ms),
                        Err(_) if tokio::time::Instant::now() < deadline => {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                        Err(err) => return Err(err),
                    }
                } else {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        };
        let mut ready_probe = Box::pin(startup);
        let exit_ms = tokio::select! {
            biased;
            _ = &mut shutdown => return Ok(()),
            status = child.wait() => bail!(
                "{name} stopped during startup ({}){}",
                status?,
                psiphon::core_detail(&last_line)
            ),
            _ = psiphon::stall_watchdog(progress.clone(), STALL_TIMEOUT) => bail!(
                "{name} made no progress for {}s during startup; giving up this DNS tunnel attempt{}",
                STALL_TIMEOUT.as_secs(),
                psiphon::core_detail(&last_line)
            ),
            result = tokio::time::timeout_at(deadline, &mut ready_probe) => match result {
                Ok(Ok(ms)) => ms,
                Ok(Err(err)) => return Err(err.context(format!(
                    "{name} DNS tunnel startup failed{}",
                    psiphon::core_detail(&last_line)
                ))),
                Err(_) => bail!(
                    "{name} did not establish a DNS tunnel before the startup deadline ({}s){}",
                    STARTUP_TIMEOUT.as_secs(),
                    psiphon::core_detail(&last_line)
                ),
            },
        };
        info!(
            stage = "core_ready",
            backend = name,
            exit_ms,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "DNS tunnel established"
        );
        let listener = tokio::net::TcpListener::bind(cfg.socks.listen)
            .await
            .with_context(|| format!("the {name} DNS tunnel SOCKS port {} is already in use", cfg.socks.listen))?;
        front = Some(tokio::spawn(pause::serve_front(
            listener,
            internal,
            pause::receiver(),
        )));
        if cfg.tun.enabled {
            engine_status::set_phase(engine_status::Phase::InstallingTun);
            let tun_started = std::time::Instant::now();
            tokio::select! {
                biased;
                _ = &mut shutdown => return Ok(()),
                status = child.wait() => bail!(
                    "{name} stopped during TUN setup ({}){}",
                    status?,
                    psiphon::core_detail(&last_line)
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
        ready.store(true, Ordering::Release);
        engine_status::set_phase(engine_status::Phase::Connected);
        info!(
            stage = "ready",
            backend = name,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "connect stage"
        );
        info!("{name} DNS tunnel SOCKS proxy ready on {}", cfg.socks.listen);
        tokio::select! {
            biased;
            _ = &mut shutdown => Ok(()),
            status = child.wait() => bail!(
                "{name} stopped unexpectedly ({}){}",
                status?,
                psiphon::core_detail(&last_line)
            ),
            _ = health_monitor(internal) => bail!("Repeated DNS tunnel health checks failed"),
            exit = pausable_tun.run() => bail!("{name} TUN forwarding stopped: {exit:?}"),
            result = async {
                match &mut front {
                    Some(task) => task.await,
                    None => std::future::pending().await,
                }
            } => bail!("{name} DNS tunnel SOCKS front relay stopped: {result:?}"),
        }
    }
    .await;
    if let Some(front) = front.take() {
        front.abort();
    }
    ready.store(false, Ordering::Release);
    tokio::join!(child.stop(), pausable_tun.release());
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BackendKind;

    fn cfg(provider: DnsProvider) -> Config {
        let mut cfg = Config::default();
        cfg.engine.backend = BackendKind::DnsTunnel;
        cfg.engine.dns_provider = provider;
        cfg.engine.dns_domain = "T.Example.com".into();
        cfg.engine.dns_key = "secret-key".into();
        cfg.engine.dns_resolvers = "8.8.8.8\n1.1.1.1:5353".into();
        cfg
    }

    #[test]
    fn masterdns_plan_writes_private_config_and_resolver_file() {
        let cfg = cfg(DnsProvider::MasterDns);
        let internal: SocketAddr = "127.0.0.1:19055".parse().unwrap();
        let plan = build_launch(&cfg, DnsProvider::MasterDns, internal).unwrap();
        assert_eq!(plan.args[0], "-config");
        assert_eq!(plan.args[2], "-resolvers");
        let config = String::from_utf8(plan.files[0].1.clone()).unwrap();
        assert!(config.contains("PROTOCOL_TYPE = \"SOCKS5\""));
        assert!(config.contains("DOMAINS = [\"T.Example.com\"]"));
        assert!(config.contains("DATA_ENCRYPTION_METHOD = 2"));
        assert!(config.contains("ENCRYPTION_KEY = \"secret-key\""));
        assert!(config.contains("LISTEN_PORT = 19055"));
        assert!(!config.contains("STARTUP_MODE"));
        let resolvers = String::from_utf8(plan.files[1].1.clone()).unwrap();
        assert_eq!(resolvers, "8.8.8.8\n1.1.1.1:5353\n");
    }

    #[test]
    fn stormdns_plan_disables_prompt_and_file_logging() {
        let cfg = cfg(DnsProvider::StormDns);
        let internal: SocketAddr = "127.0.0.1:19056".parse().unwrap();
        let plan = build_launch(&cfg, DnsProvider::StormDns, internal).unwrap();
        let config = String::from_utf8(plan.files[0].1.clone()).unwrap();
        assert!(config.contains("STARTUP_MODE = \"resolvers\""));
        assert!(config.contains("LOG_TO_FILE = false"));
        assert!(config.contains("LISTEN_PORT = 19056"));
    }

    #[test]
    fn dnstt_plan_uses_one_transport_and_positional_domain() {
        let mut cfg = cfg(DnsProvider::Dnstt);
        cfg.engine.dns_pubkey = "a".repeat(64);
        cfg.engine.dns_resolvers = "dot://dns.google".into();
        let internal: SocketAddr = "127.0.0.1:19057".parse().unwrap();
        let plan = build_launch(&cfg, DnsProvider::Dnstt, internal).unwrap();
        assert_eq!(
            plan.args,
            vec![
                "-dot",
                "dns.google:853",
                "-pubkey",
                &"a".repeat(64),
                "T.Example.com",
                "127.0.0.1:19057"
            ]
        );
    }

    #[test]
    fn vaydns_plan_accepts_multiple_mixed_resolvers() {
        let mut cfg = cfg(DnsProvider::VayDns);
        cfg.engine.dns_pubkey = "B".repeat(64);
        cfg.engine.dns_resolvers = "udp://8.8.8.8\ntcp://1.1.1.1\ndoh://https://dns.google/dns-query".into();
        let internal: SocketAddr = "127.0.0.1:19058".parse().unwrap();
        let plan = build_launch(&cfg, DnsProvider::VayDns, internal).unwrap();
        assert_eq!(
            plan.args,
            vec![
                "-udp",
                "8.8.8.8:53",
                "-tcp",
                "1.1.1.1:53",
                "-doh",
                "https://dns.google/dns-query",
                "-pubkey",
                &"B".repeat(64),
                "-domain",
                "T.Example.com",
                "-listen",
                "127.0.0.1:19058"
            ]
        );
    }

    #[test]
    fn soar_plan_passes_discovery_and_tcp_mode() {
        let mut cfg = cfg(DnsProvider::Soar);
        cfg.engine.dns_resolvers = "8.8.8.8\n1.1.1.1:53".into();
        cfg.engine.dns_discovery = true;
        cfg.engine.dns_country = Some("IR".into());
        cfg.engine.dns_transport = "only".into();
        let internal: SocketAddr = "127.0.0.1:19059".parse().unwrap();
        let plan = build_launch(&cfg, DnsProvider::Soar, internal).unwrap();
        assert_eq!(plan.args[0], "-zone");
        assert!(plan.args.windows(2).any(|w| w == ["-resolver", "8.8.8.8"]));
        assert!(plan.args.windows(2).any(|w| w == ["-resolver", "1.1.1.1:53"]));
        assert!(plan.args.iter().any(|arg| arg == "-discover"));
        assert!(plan.args.windows(2).any(|w| w == ["-country", "IR"]));
        assert!(plan.args.windows(2).any(|w| w == ["-tcp", "only"]));
    }

    #[test]
    fn resolver_normalization_handles_ipv6_and_hostnames() {
        assert_eq!(normalize_resolver_addr("8.8.8.8", 53), "8.8.8.8:53");
        assert_eq!(normalize_resolver_addr("[::1]", 53), "[::1]:53");
        assert_eq!(normalize_resolver_addr("dns.google", 853), "dns.google:853");
        assert_eq!(normalize_resolver_addr("9.9.9.9:5353", 53), "9.9.9.9:5353");
        assert!(resolver_flag("tcp://1.1.1.1", false).is_err());
        assert_eq!(
            resolver_flag("tcp://1.1.1.1", true).unwrap(),
            ("-tcp", "1.1.1.1:53".to_owned())
        );
    }

    #[test]
    fn provider_binary_names_are_stable() {
        assert_eq!(binary_name(DnsProvider::MasterDns), "masterdns-client");
        assert_eq!(binary_name(DnsProvider::StormDns), "stormdns-client");
        assert_eq!(binary_name(DnsProvider::Dnstt), "dnstt-client");
        assert_eq!(binary_name(DnsProvider::VayDns), "vaydns-client");
        assert_eq!(binary_name(DnsProvider::Soar), "soar-client");
    }
}
