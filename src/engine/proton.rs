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
type Peers = BTreeMap<String, super::quality::Record>;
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
pub(super) fn pick<'a>(cfg: &Config, choices: impl Iterator<Item = (&'a str, u64)>) -> usize {
    let peers = records(cfg);
    let now = super::unix_now();
    choices
        .enumerate()
        .map(|(i, (key, load))| {
            let live = 120. + load.min(100) as f64 * 8.;
            let score = peers
                .get(&super::bridges::fnv1a_hex(key))
                .map_or(live, |r| r.estimate(live, now));
            (i, score)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |(i, _)| i)
}
pub(super) fn observe(cfg: &Config, peer: &str, startup: Option<std::time::Duration>) {
    let now = super::unix_now();
    let mut peers = records(cfg);
    peers.retain(|_, r| now.checked_sub(r.at).is_some_and(|age| age < 86400));
    let entry = peers.entry(peer.to_owned()).or_default();
    if let Some(duration) = startup {
        entry.observe(Some(duration.as_secs_f64() * 100.), now);
    } else {
        entry.lost(now);
    }
    if peers.len() > 128 {
        if let Some(key) = peers
            .iter()
            .filter(|(k, _)| k.as_str() != peer)
            .min_by_key(|(_, r)| r.at)
            .map(|(k, _)| k.clone())
        {
            peers.remove(&key);
        }
    }
    if let Ok(bytes) = serde_json::to_vec(&peers) {
        let _ = super::psiphon::write_private(&measurements(cfg), &bytes);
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
    if let Some(expiry) = raw
        .lines()
        .next()
        .and_then(|v| v.strip_prefix("# Duru VPN session expires ").or_else(|| v.strip_prefix("# Torbor session expires ")))
    {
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
        .find_map(|s| s.strip_prefix("# Duru VPN agent ").or_else(|| s.strip_prefix("# Torbor agent ")))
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
    let mut cmd = Command::new(super::aether::find_binary(&cfg)?);
    cmd.arg("--duru-vpn-proton").arg(cfg.socks.listen.to_string());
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
    super::psiphon::supervise(cfg, cmd, serde_json::to_vec(&profile)?, shutdown, monitor).await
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
