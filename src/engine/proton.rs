//! Single-peer Proton VPN WireGuard exports. Keys only travel over stdin.
use crate::config::Config;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::BTreeMap,
    future::Future,
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::PathBuf,
};
use tokio::process::Command;

const LIMIT: usize = 32768;

// A private, bounded history of authenticated starts. Never send a probe to
// every VPN peer or request new certificates just to estimate availability.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Peer {
    // Older versions wrote the record directly.
    #[serde(flatten)]
    history: super::quality::Record,
    latency_ms: Option<u64>,
    kbps: Option<u64>,
    sampled_at: u64,
}

pub(super) struct Rank {
    pub index: usize,
    pub latency_ms: Option<u64>,
    pub kbps: Option<u64>,
    pub measured_at: Option<u64>,
    pub failures: u32,
    cost: f64,
}

type Peers = BTreeMap<String, Peer>;
fn measurements(cfg: &Config) -> PathBuf {
    cfg.profile_root
        .as_ref()
        .unwrap_or(&cfg.paths.data_dir)
        .join("proton-quality.json")
}
fn records(cfg: &Config) -> Peers {
    std::fs::read(measurements(cfg))
        .ok()
        .and_then(|b| serde_json::from_slice::<Peers>(&b).ok())
        .unwrap_or_default()
}
pub(super) fn ranking<'a>(
    cfg: &Config,
    choices: impl Iterator<Item = (&'a str, u64)>,
) -> Vec<Rank> {
    let peers = records(cfg);
    let now = super::unix_now();
    let mut ranked: Vec<_> = choices
        .enumerate()
        .map(|(index, (key, load))| {
            let baseline = 120. + load.min(170) as f64 * 8.;
            let peer = peers
                .get(&super::bridges::fnv1a_hex(key))
                .filter(|p| now.checked_sub(p.history.at).is_some_and(|age| age < 86400));
            let sample = peer.filter(|p| {
                p.sampled_at > 0 && now.checked_sub(p.sampled_at).is_some_and(|age| age < 86400)
            });
            let mut cost = peer.map_or(baseline, |p| p.history.estimate(baseline, now));
            if let Some(p) = sample {
                // Compare measured request completion with the load-based prior.
                // Keep recent failures in full and fade old measurements.
                if let (Some(ms), Some(kbps)) = (p.latency_ms, p.kbps) {
                    let weight = 0.65 * 0.5_f64.powf((now - p.sampled_at) as f64 / 3600.);
                    let transfer = 262144. / kbps.max(1) as f64;
                    let measured = (ms as f64 * 0.5 + transfer).min(5000.);
                    cost += weight * (measured - baseline);
                }
            }
            Rank {
                index,
                cost,
                measured_at: sample.map(|p| p.sampled_at),
                latency_ms: sample.and_then(|p| p.latency_ms),
                kbps: sample.and_then(|p| p.kbps),
                failures: peer.map_or(0, |p| p.history.failures),
            }
        })
        .collect();
    ranked.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    ranked
}

#[cfg(test)]
fn pick<'a>(cfg: &Config, choices: impl Iterator<Item = (&'a str, u64)>) -> usize {
    ranking(cfg, choices).first().map_or(0, |rank| rank.index)
}

fn update(cfg: &Config, peer: &str, change: impl FnOnce(&mut Peer, u64)) {
    let now = super::unix_now();
    let mut peers = records(cfg);
    peers.retain(|_, r| now.checked_sub(r.history.at).is_some_and(|age| age < 86400));
    change(peers.entry(peer.to_owned()).or_default(), now);
    if peers.len() > 128 {
        if let Some(key) = peers
            .iter()
            .filter(|(k, _)| k.as_str() != peer)
            .min_by_key(|(_, r)| r.history.at)
            .map(|(k, _)| k.clone())
        {
            peers.remove(&key);
        }
    }
    if let Ok(bytes) = serde_json::to_vec(&peers) {
        let _ = super::psiphon::write_private(&measurements(cfg), &bytes);
    }
}

pub(super) fn observe(cfg: &Config, peer: &str, startup: Option<std::time::Duration>) {
    update(cfg, peer, |entry, now| {
        if let Some(duration) = startup {
            entry
                .history
                .observe(Some(duration.as_secs_f64() * 100.), now);
        } else {
            entry.history.lost(now);
        }
    });
}

fn measured(cfg: &Config, peer: &str, first_ms: f64, total_ms: f64) {
    update(cfg, peer, |entry, now| {
        entry.latency_ms = Some(first_ms.round().max(1.) as u64);
        entry.kbps = Some((262144. / total_ms.max(1.)).round() as u64);
        entry.sampled_at = now;
        entry.history.observe(Some(total_ms), now);
    });
}

// One bounded transfer through the selected, authenticated tunnel. Failed
// test origins alone never invalidate a user's WireGuard configuration.
pub(super) async fn monitor(cfg: &Config, peer: &str, addr: SocketAddr) {
    use super::smart;
    let Ok(client) = smart::client(addr) else {
        return std::future::pending().await;
    };
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    loop {
        // Desktop Pause relays direct on purpose; probing then would
        // score the direct path (or a cut session) as the tunnel. Skip
        // without recording a failure or a sample.
        if super::pause::is_paused() {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            continue;
        }
        let result = smart::transfer(&client, smart::TEST).await;
        if super::pause::is_paused() {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            continue;
        }
        match result {
            Ok((first, total, 32768)) => measured(cfg, peer, first, total),
            Err(_) if smart::sample(&client, smart::BACKUP).await.is_err() => {
                if !super::pause::is_paused() {
                    update(cfg, peer, |entry, now| entry.history.observe(None, now));
                }
            }
            _ => {}
        }
        tokio::time::sleep(std::time::Duration::from_secs(180)).await;
    }
}

#[derive(serde::Serialize)]
struct Profile {
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<serde_json::Value>,
    private: [u8; 32],
    public: [u8; 32],
    endpoint: SocketAddr,
    ipv4: Ipv4Addr,
    ipv6: Option<Ipv6Addr>,
    dns: Ipv4Addr,
    keepalive: u16,
    mtu: usize,
}

fn key(raw: &str) -> Result<[u8; 32]> {
    STANDARD
        .decode(raw)
        .ok()
        .and_then(|b| b.try_into().ok())
        .filter(|k| *k != [0; 32])
        .context("Invalid WireGuard key")
}

fn parse(raw: &str) -> Result<Profile> {
    if let Some(expiry) = raw.lines().next().and_then(|v| {
        v.strip_prefix("# Duru VPN session expires ")
            .or_else(|| v.strip_prefix("# Torbor session expires "))
    }) {
        ensure!(
            expiry.parse::<u64>()? > super::unix_now(),
            "Proton session expired. Select a server again."
        );
    }
    ensure!(raw.len() <= LIMIT, "Proton profile exceeds 32 KiB");
    let mut fields = BTreeMap::new();
    let mut section = "";
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if matches!(
            (section, line),
            ("", "[Interface]") | ("[Interface]", "[Peer]")
        ) {
            section = line;
            continue;
        }
        let (name, value) = line
            .split_once('=')
            .context("Expected one WireGuard interface and peer")?;
        let name = name.trim();
        ensure!(
            matches!(
                (section, name),
                ("[Interface]", "PrivateKey" | "Address" | "DNS" | "MTU")
                    | (
                        "[Peer]",
                        "PublicKey" | "Endpoint" | "AllowedIPs" | "PersistentKeepalive"
                    )
            ),
            "Unsupported directive in Proton profile"
        );
        ensure!(
            fields.insert(name, value.trim()).is_none(),
            "Duplicate WireGuard field"
        );
    }
    let field = |name| {
        fields
            .get(name)
            .copied()
            .with_context(|| format!("Missing {name}"))
    };
    let endpoint: SocketAddr = field("Endpoint")?
        .parse()
        .context("Expected a numeric endpoint and port")?;
    let ip = endpoint.ip().to_canonical();
    ensure!(
        endpoint.port() > 0 && !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast(),
        "Invalid Proton endpoint"
    );
    let mut ipv4 = None;
    let mut ipv6 = None;
    for item in field("Address")?.split(',') {
        let (ip, prefix) = item
            .trim()
            .split_once('/')
            .context("Missing address prefix")?;
        match (ip.parse::<IpAddr>()?, prefix) {
            (IpAddr::V4(v), "32")
                if ipv4.is_none()
                    && !v.is_unspecified()
                    && !v.is_loopback()
                    && !v.is_multicast() =>
            {
                ipv4 = Some(v)
            }
            (IpAddr::V6(v), "128") if ipv6.is_none() => ipv6 = Some(v),
            _ => bail!("Expected IPv4 /32 with optional IPv6 /128"),
        }
    }
    let routes: Vec<_> = field("AllowedIPs")?.split(',').map(str::trim).collect();
    ensure!(
        routes.contains(&"0.0.0.0/0") && routes.iter().all(|r| matches!(*r, "0.0.0.0/0" | "::/0")),
        "Use a full-tunnel profile"
    );
    if !routes.contains(&"::/0") {
        ipv6 = None;
    }
    let servers = field("DNS")?
        .split(',')
        .map(|v| v.trim().parse::<IpAddr>())
        .collect::<Result<Vec<_>, _>>()?;
    let dns = servers
        .into_iter()
        .find_map(|ip| match ip {
            IpAddr::V4(v) if !v.is_loopback() && !v.is_unspecified() && !v.is_multicast() => {
                Some(v)
            }
            _ => None,
        })
        .context("Expected IPv4 DNS")?;
    let mtu = fields.get("MTU").unwrap_or(&"1280").parse()?;
    ensure!((576..=1500).contains(&mtu), "Invalid MTU");
    let agent = raw
        .lines()
        .find_map(|s| {
            s.strip_prefix("# Duru VPN agent ")
                .or_else(|| s.strip_prefix("# Torbor agent "))
        })
        .map(|s| -> Result<serde_json::Value> {
            let v: serde_json::Value = serde_json::from_slice(&STANDARD.decode(s)?)?;
            ensure!(
                v.is_object()
                    && v["certificate"].is_string()
                    && v["key"].is_string()
                    && v["domain"].is_string(),
                "Invalid Proton agent profile"
            );
            Ok(v)
        })
        .transpose()?;
    Ok(Profile {
        agent,
        private: key(field("PrivateKey")?)?,
        public: key(field("PublicKey")?)?,
        endpoint,
        ipv4: ipv4.context("Missing IPv4 address")?,
        ipv6,
        dns,
        mtu,
        keepalive: fields.get("PersistentKeepalive").unwrap_or(&"25").parse()?,
    })
}

pub(super) fn profile_path(cfg: &Config) -> PathBuf {
    cfg.engine
        .proton_profile
        .clone()
        .unwrap_or_else(|| cfg.paths.data_dir.join("proton.conf"))
}

pub fn install_profile(cfg: &Config, raw: &str) -> Result<()> {
    parse(raw)?;
    super::psiphon::write_private(&profile_path(cfg), raw.as_bytes())
}

fn read_profile(cfg: &Config) -> Result<Profile> {
    let file = std::fs::File::open(profile_path(cfg))
        .context("Import a Proton WireGuard profile in Settings")?;
    let mut raw = String::new();
    file.take((LIMIT + 1) as u64).read_to_string(&mut raw)?;
    parse(&raw)
}

pub fn check_profile(cfg: &Config) -> Result<()> {
    read_profile(cfg).map(|_| ())
}

pub(super) async fn run_until(cfg: Config, shutdown: impl Future<Output = ()>) -> Result<()> {
    let profile = read_profile(&cfg)?;
    // Best-effort preflight for a clear error: the engine owns the real bind,
    // so this listener is intentionally dropped before spawning it.
    std::net::TcpListener::bind(cfg.socks.listen).context("Proton port already in use")?;
    // Engine on a private port; public port is the Pause front relay
    // (direct while paused, engine while resumed).
    let internal = super::pause::internal_addr(cfg.socks.listen)?;
    let mut cmd = Command::new(super::aether::find_binary(&cfg)?);
    cmd.arg("--duru-vpn-proton")
        .arg(internal.to_string());
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("AETHER_") {
            cmd.env_remove(name);
        }
    }
    // Session-based access is granted by the in-tunnel mTLS agent. Public DNS
    // is unavailable until it authorizes the session. Manual exports keep the DNS check.
    if profile.agent.is_some() {
        cmd.env("AETHER_WG_NO_DATA_CHECK", "1");
    }
    #[cfg(windows)]
    if let Ok(engine) = std::env::current_exe() {
        cmd.env(crate::pt_launch::LAUNCHER_ENV, engine);
    }
    if let Some(proxy) = cfg.upstream {
        cmd.arg(proxy.to_string());
    }
    #[cfg(target_os = "linux")]
    if (cfg.tun.enabled || super::tun::parked(&cfg)) && cfg.upstream.is_none() {
        cmd.env("AETHER_MARK", super::runtime::ENGINE_MARK.to_string());
        super::tun::inherit_net_admin(&mut cmd);
    }
    #[cfg(target_os = "android")]
    if let Some(dir) = super::bridges::android_native_lib_dir() {
        cmd.env("LD_LIBRARY_PATH", dir);
    }
    let monitor = profile.agent.as_ref().map(|_| {
        super::psiphon::Monitor::Proton(super::bridges::fnv1a_hex(&STANDARD.encode(profile.public)))
    });
    super::psiphon::supervise(cfg, cmd, serde_json::to_vec(&profile)?, shutdown, monitor, internal).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn auto_avoids_recently_failed_peer_without_storing_keys() {
        let mut cfg = Config::default();
        cfg.paths.data_dir = std::env::temp_dir().join(format!("duru-peer-{}", std::process::id()));
        std::fs::create_dir_all(&cfg.paths.data_dir).unwrap();
        let peers = [("first-public-key", 5), ("second-public-key", 30)];
        assert_eq!(pick(&cfg, peers.into_iter()), 0);
        observe(&cfg, &crate::engine::bridges::fnv1a_hex(peers[0].0), None);
        assert_eq!(pick(&cfg, peers.into_iter()), 1);
        assert!(
            !std::fs::read_to_string(measurements(&cfg))
                .unwrap()
                .contains(peers[0].0)
        );
        std::fs::remove_dir_all(&cfg.paths.data_dir).unwrap();
    }
    #[test]
    fn measured_performance_changes_order_only_while_recent() {
        let mut cfg = Config::default();
        cfg.paths.data_dir =
            std::env::temp_dir().join(format!("duru-speed-{}", std::process::id()));
        std::fs::create_dir_all(&cfg.paths.data_dir).unwrap();
        let peers = [("slow", 5), ("fast", 35)];
        for (i, ms) in [(0, 900.), (1, 120.)] {
            measured(
                &cfg,
                &super::super::bridges::fnv1a_hex(peers[i].0),
                ms / 2.,
                ms,
            );
        }
        let sorted = ranking(&cfg, peers.into_iter());
        assert_eq!(sorted[0].index, 1);
        assert_eq!(sorted[0].kbps, Some(2185));
        assert_eq!(sorted[0].latency_ms, Some(60));
        let mut data = records(&cfg);
        for p in data.values_mut() {
            p.history.at -= 86401;
            p.sampled_at -= 86401;
        }
        std::fs::write(measurements(&cfg), serde_json::to_vec(&data).unwrap()).unwrap();
        let sorted = ranking(&cfg, peers.into_iter());
        assert_eq!(sorted[0].index, 0);
        assert!(sorted.iter().all(|p| p.measured_at.is_none()));
        std::fs::remove_dir_all(&cfg.paths.data_dir).unwrap();
    }
    #[test]
    fn full_tunnel_only() {
        let raw = format!(
            "[Interface]\nPrivateKey = {}\nAddress = 10.2.0.2/32\nDNS = 10.2.0.1\n[Peer]\nPublicKey = {}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = 192.0.2.1:51820\n",
            STANDARD.encode([1; 32]),
            STANDARD.encode([2; 32])
        );
        assert_eq!(parse(&raw).unwrap().dns.to_string(), "10.2.0.1");
        for line in ["[Peer]", "PostUp = bad", "Endpoint = invalid"] {
            assert!(parse(&(raw.clone() + line)).is_err());
        }
        assert!(parse(&raw.replace("0.0.0.0/0", "10.0.0.0/8")).is_err());
    }
}
