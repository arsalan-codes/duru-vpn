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

use super::sidecar::{ChildProcess, wait_for_socks};
use super::status::{self, Snapshot, TunStatus};
use super::{AbortOnDrop, runtime, tun, unix_now, wait_tun_exit};

const MAX_PROFILE_BYTES: usize = 2 << 20;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(200);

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

fn find_binary(cfg: &Config) -> Result<PathBuf> {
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
            candidates.push(dir.join("../lib/duru-vpn/duru-vpn-psiphon"));
        }
        candidates.extend(
            executable
                .ancestors()
                .map(|dir| dir.join("target/psiphon/duru-vpn-psiphon")),
        );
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

async fn read_tunnels(stdout: impl tokio::io::AsyncRead + Unpin, online: Arc<AtomicBool>) {
    let mut notices = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = notices.next_line().await {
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
    let mut command = Command::new(executable);
    command
        .arg("-port")
        .arg(listen.port().to_string())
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

    supervise(cfg, command, profile, shutdown, None).await
}

pub(super) enum Monitor {
    Proxy(super::proxy::Attempt),
    Proton(String),
}

pub(super) async fn supervise(
    cfg: Config,
    mut command: Command,
    profile: Vec<u8>,
    shutdown: impl Future<Output = ()>,
    monitor: Option<Monitor>,
) -> Result<()> {
    let started = std::time::Instant::now();
    let name = cfg.engine.backend.as_str();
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
    let reader_online = online.clone();
    let _reader = AbortOnDrop(tokio::spawn(async move {
        if proxy {
            let _ = tokio::io::copy(&mut {stdout}, &mut tokio::io::sink()).await;
        } else {
            read_tunnels(stdout, reader_online).await;
        }
    }));
    let _errors = AbortOnDrop(tokio::spawn(async move {
        if proxy {
            let _ = tokio::io::copy(&mut {stderr}, &mut tokio::io::sink()).await;
            return;
        }
        // The adapter writes only fixed, credential-free messages.
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if line.len() <= 160 && line.chars().all(|c| !c.is_control()) {
                tracing::warn!(target: "duru_vpn::engine::provider", "{name}: {line}");
            }
        }
    }));
    let _status = status::WriterGuard::spawn(&cfg.status.path, |publisher| {
        publish(
            publisher,
            cfg.clone(),
            online.clone(),
            ready.clone(),
            tun_active.clone(),
        )
    });

    tokio::pin!(shutdown);
    let mut tunnel = None;
    let outcome = async {
        // Keep profile transfer and the readiness wait covered by shutdown,
        // including a sidecar that exits before reading stdin.
        let startup = async {
            stdin
                .write_all(&profile)
                .await
                .context("could not send the provider profile to provider")?;
            drop(stdin);
            wait_for_socks(listen, &online).await;
            if proxy { super::proxy::check_tunnel(listen).await?; }
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! {
            biased;
            _ = &mut shutdown => return Ok(()),
            status = child.wait() => bail!("{name} stopped during startup ({})", status?),
            result = tokio::time::timeout(if proxy && name != "lantern" {Duration::from_secs(20)} else {STARTUP_TIMEOUT}, startup) => {
                result.with_context(|| format!("{name} did not establish a tunnel before the startup deadline"))??;
            }
        }
        if cfg.tun.enabled {
            let handle = tokio::select! {
                biased;
                _ = &mut shutdown => return Ok(()),
                status = child.wait() => bail!("{name} stopped during TUN setup ({})", status?),
                handle = tun::start(&cfg, listen, None) => handle?,
            };
            tunnel = Some(handle);
            tun_active.store(true, Ordering::Release);
        }
        if let Some(Monitor::Proton(peer)) = &monitor {
            super::proton::observe(&cfg, peer, Some(started.elapsed()));
        }
        ready.store(true, Ordering::Release);
        info!("{name} SOCKS proxy ready on {listen}");
        tokio::select! {
            biased;
            _ = &mut shutdown => Ok(()),
            status = child.wait() => bail!("{name} stopped unexpectedly ({})", status?),
            _ = async {
                match &monitor {
                    Some(Monitor::Proxy(attempt)) => attempt.monitor(listen).await,
                    Some(Monitor::Proton(peer)) => super::proton::monitor(&cfg,peer,listen).await,
                    None => std::future::pending::<()>().await,
                }
            } => bail!("Repeated server health checks failed"),
            exit = wait_tun_exit(&mut tunnel) => bail!("{name} TUN forwarding stopped: {exit:?}"),
        }
    }
    .await;

    if outcome.is_err() && !cfg.tun.enabled {
        if let Some(Monitor::Proton(peer)) = &monitor {
            super::proton::observe(&cfg, peer, None);
        }
    }
    ready.store(false, Ordering::Release);
    tokio::join!(child.stop(), async {
        if let Some(tunnel) = tunnel.take() {
            tun::release(&cfg, tunnel).await;
        }
    });
    outcome
}

async fn publish(
    publisher: status::Publisher,
    cfg: Config,
    online: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    tun_active: Arc<AtomicBool>,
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
            started_at,
            updated_at: unix_now(),
            bootstrap_fraction: if connected { 1.0 } else { 0.0 },
            bootstrap_ready: ready,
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
        let consumer = tokio::spawn(read_tunnels(reader, online.clone()));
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
