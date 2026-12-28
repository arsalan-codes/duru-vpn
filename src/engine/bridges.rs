//! Bridge candidates, probing and ranking.
//! Bridges are not in the public consensus. Duru VPN knows three sources:
//! the built-in Tor Browser bridges below, lines the user pastes, and
//! lines it probes itself. Probing measures bootstrap time and stream
//! latency through each candidate with an isolated Arti client; the
//! resulting records are scored (fast + reliable wins) and persisted.
//! `auto` mode configures the best-scoring available bridges, `manual`
//! uses exactly the line the user picked.
//!
//! Built-in lines are copied from Tor Browser's `pt_config.json`
//! (tor-expert-bundle 16.0.4). Pluggable transports run through Arti's
//! PT manager using external binaries (Lyrebird covers obfs4, WebTunnel,
//! Snowflake and meek_lite; system `obfs4proxy`/`snowflake-client`/
//! `webtunnel-client` also work).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use arti_client::config::{
    BoolOrAuto, BridgeConfigBuilder, CfgPath, TorClientConfig, TorClientConfigBuilder,
};
use arti_client::{BootstrapBehavior, TorClient};
use serde::{Deserialize, Serialize};

use super::runtime;
use crate::config::{BridgeMode, Config};
use crate::engine::unix_now;

/// Built-in Tor Browser bridges (pt_config.json, tor-expert-bundle 16.0.4).
pub const BUILTIN_LINES: &[&str] = &[
    "Bridge obfs4 37.218.245.14:38224 D9A82D2F9C2F65A18407B1D2B764F130847F8B5D cert=bjRaMrr1BRiAW8IE9U5z27fQaYgOhX1UCmOpg2pFpoMvo6ZgQMzLsaTzzQNTlm7hNcb+Sg iat-mode=0",
    "Bridge obfs4 209.148.46.65:443 74FAD13168806246602538555B5521A0383A1875 cert=ssH+9rP8dG2NLDN2XuFw63hIO/9MNNinLmxQDpVa+7kTOa9/m+tGWT1SmSYpQ9uTBGa6Hw iat-mode=0",
    "Bridge obfs4 146.57.248.225:22 10A6CD36A537FCE513A322361547444B393989F0 cert=K1gDtDAIcUfeLqbstggjIw2rtgIKqdIhUlHp82XRqNSq/mtAjp1BIC9vHKJ2FAEpGssTPw iat-mode=0",
    "Bridge obfs4 45.145.95.6:27015 C5B7CD6946FF10C5B3E89691A7D3F2C122D2117C cert=TD7PbUO0/0k6xYHMPW3vJxICfkMZNdkRrb63Zhl5j9dW3iRGiCx0A7mPhe5T2EDzQ35+Zw iat-mode=0",
    "Bridge obfs4 51.222.13.177:80 5EDAC3B810E12B01F6FD8050D2FD3E277B289A08 cert=2uplIpLQ0q9+0qMFrK5pkaYRDOe460LL9WHBvatgkuRr/SL31wBOEupaMMJ6koRE6Ld0ew iat-mode=0",
    "Bridge obfs4 212.83.43.95:443 BFE712113A72899AD685764B211FACD30FF52C31 cert=ayq0XzCwhpdysn5o0EyDUbmSOx3X/oTEbzDMvczHOdBJKlvIdHHLJGkZARtT4dcBFArPPg iat-mode=1",
    "Bridge obfs4 212.83.43.74:443 39562501228A4D5E27FCA4C0C81A01EE23AE3EE4 cert=PBwr+S8JTVZo6MPdHnkTwXJPILWADLqfMGoVvhZClMq/Urndyd42BwX9YFJHZnBB3H0XCw iat-mode=1",
    "Bridge snowflake 192.0.2.3:80 2B280B23E1107BB62ABFC40DDCC8824814F80A72 fingerprint=2B280B23E1107BB62ABFC40DDCC8824814F80A72 url=https://1098762253.rsc.cdn77.org/ fronts=app.datapacket.com,www.datapacket.com ice=stun:stun.epygi.com:3478,stun:stun.uls.co.za:3478,stun:stun.voipgate.com:3478,stun:stun.mixvoip.com:3478,stun:stun.telnyx.com:3478,stun:stun.hot-chilli.net:3478,stun:stun.fitauto.ru:3478,stun:stun.m-online.net:3478 utls-imitate=hellorandomizedalpn",
    "Bridge snowflake 192.0.2.4:80 8838024498816A039FCBBAB14E6F40A0843051FA fingerprint=8838024498816A039FCBBAB14E6F40A0843051FA url=https://1098762253.rsc.cdn77.org/ fronts=app.datapacket.com,www.datapacket.com ice=stun:stun.epygi.com:3478,stun:stun.uls.co.za:3478,stun:stun.voipgate.com:3478,stun:stun.mixvoip.com:3478,stun:stun.telnyx.com:3478,stun:stun.hot-chilli.net:3478,stun:stun.fitauto.ru:3478,stun:stun.m-online.net:3478 utls-imitate=hellorandomizedalpn",
    // Tor Browser's meek_lite line has no fingerprint, which Arti rejects;
    // users can still add their own meek lines with one.
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Builtin,
    User,
    Fresh,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::User => "user",
            Self::Fresh => "fresh",
        }
    }

    fn rank(self) -> u8 {
        match self {
            // Newly fetched lines get first shot at unprobed slots; probes
            // still decide the final order.
            Self::Fresh => 0,
            Self::User => 1,
            Self::Builtin => 2,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub line: String,
    pub transport: String,
    pub source: Source,
}

/// Normalize a bridge line from Moat/BridgeDB/Onionoo into Duru VPN's canonical
/// `Bridge ...` form and verify that Arti can parse it.
pub fn normalize_line(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.is_empty() {
        return None;
    }
    let line = if words[0].eq_ignore_ascii_case("bridge") {
        format!("Bridge {}", words[1..].join(" "))
    } else {
        format!("Bridge {}", words.join(" "))
    };
    line.parse::<BridgeConfigBuilder>().ok()?;
    Some(line)
}

/// Transport name from a bridge line ("" for a direct/vanilla bridge).
pub fn transport_of(line: &str) -> String {
    let mut tokens = line.split_whitespace();
    let first = match tokens.next() {
        Some(token) => token,
        None => return String::new(),
    };
    let transport = if first.eq_ignore_ascii_case("bridge") {
        tokens.next().unwrap_or("")
    } else {
        first
    };
    let transport = transport.to_ascii_lowercase();
    // A bare address means a direct bridge: "Bridge 1.2.3.4:443 <fp>".
    if transport.contains(':') || transport.parse::<std::net::IpAddr>().is_ok() {
        String::new()
    } else {
        transport
    }
}

/// Display address (host:port) from a bridge line, for lists/status.
pub fn address_of(line: &str) -> String {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    for (index, token) in tokens.iter().enumerate() {
        if token.contains(':') && token.parse::<std::net::SocketAddr>().is_ok() {
            return (*token).to_owned();
        }
        let _ = index;
    }
    // Hostname addresses (webtunnel) end in :443 etc. but may not parse as
    // SocketAddr before DNS; fall back to the first token with a colon.
    tokens
        .iter()
        .find(|token| token.contains(':'))
        .map(|token| (*token).to_owned())
        .unwrap_or_default()
}

/// All candidates: user lines, freshly fetched lines (newest first) and
/// built-ins, deduped.
pub fn candidates(cfg: &Config, state: &ProbeState) -> Vec<Candidate> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut push = |line: &str, source: Source, out: &mut Vec<Candidate>| {
        let line = line.trim().to_owned();
        if line.is_empty() || !seen.insert(line.clone()) {
            return;
        }
        let transport = transport_of(&line);
        out.push(Candidate {
            line,
            transport,
            source,
        });
    };
    for line in &cfg.tor.bridges {
        push(line, Source::User, &mut out);
    }
    for fresh in &state.fresh {
        if fresh.source != "onionoo" || cfg.bridges.fetch_relays {
            push(&fresh.line, Source::Fresh, &mut out);
        }
    }
    if cfg.bridges.include_builtin {
        for line in BUILTIN_LINES {
            push(line, Source::Builtin, &mut out);
        }
    }
    out
}

/// Unprobed candidates are tried in this order first. WebTunnel looks
/// like ordinary HTTPS and is the most robust in censored regions,
/// followed by obfs4, then Snowflake (Tor Project guidance for Iran).
pub fn transport_priority(transport: &str) -> u32 {
    match transport {
        "webtunnel" => 0,
        "obfs4" => 1,
        "snowflake" => 2,
        "conjure" => 3,
        "meek" | "meek_lite" => 4,
        "" => 5,
        _ => 6,
    }
}

/// Binary names tried for each transport, in order. Lyrebird is a
/// multi-transport binary (obfs4/WebTunnel/Snowflake/meek).
const PT_BINARIES: &[(&str, &[&str])] = &[
    ("obfs4", &["lyrebird", "obfs4proxy"]),
    ("webtunnel", &["lyrebird", "webtunnel-client", "webtunnel"]),
    ("snowflake", &["lyrebird", "snowflake-client", "snowflake"]),
    ("meek", &["lyrebird", "meek-client", "meek"]),
    ("meek_lite", &["lyrebird", "meek-client", "meek"]),
    ("conjure", &["conjure-client", "conjure"]),
    ("obfs2", &["lyrebird", "obfs4proxy"]),
    ("obfs3", &["lyrebird", "obfs4proxy"]),
    ("scramblesuit", &["lyrebird", "obfs4proxy"]),
];

/// On Android the PT binaries are shipped as `lib<name>.so` inside the APK's
/// native library directory (that is the only place the system lets us
/// execute files from). Find that directory from the loaded app library.
#[cfg(target_os = "android")]
pub(crate) fn android_native_lib_dir() -> Option<PathBuf> {
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    for line in maps.lines() {
        let path = line.split_whitespace().last()?;
        if !path.ends_with(".so") || !path.contains("dev.torbor.app") || !path.contains("/lib/") {
            continue;
        }
        return std::path::Path::new(path)
            .parent()
            .map(std::path::Path::to_path_buf);
    }
    None
}

fn pt_search_dirs(cfg: &Config) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = cfg.bridges.pt_paths.get("__dir__") {
        dirs.push(dir.clone());
    }
    if let Ok(dir) = std::env::var("DURU_VPN_PT_DIR").or_else(|_| std::env::var("TORBOR_PT_DIR")) {
        dirs.push(PathBuf::from(dir));
    }
    #[cfg(target_os = "android")]
    if let Some(dir) = android_native_lib_dir() {
        dirs.push(dir);
    }
    dirs.push(PathBuf::from("/usr/lib/duru-vpn/pt"));
    dirs.push(PathBuf::from("/usr/libexec/duru-vpn/pt"));
    dirs.push(PathBuf::from("/usr/local/lib/duru-vpn/pt"));
    if let Ok(exe) = std::env::current_exe()
        && let Some(bin_dir) = exe.parent()
    {
        // Windows bundles lyrebird.exe/conjure.exe next to duru-vpn.exe.
        dirs.push(bin_dir.to_path_buf());
        dirs.push(bin_dir.join("pt"));
        dirs.push(bin_dir.join("../lib/duru-vpn/pt"));
    }
    dirs
}

fn in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for candidate in [dir.join(format!("{name}.exe")), dir.join(name)] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Locate the PT binary for a transport: config override, bundled
/// directory, then PATH. Direct bridges ("") need none.
pub fn pt_for(cfg: &Config, transport: &str) -> Option<PathBuf> {
    if transport.is_empty() {
        return None;
    }
    if let Some(path) = cfg.bridges.pt_paths.get(transport) {
        return Some(path.clone());
    }
    let names: &[&str] = PT_BINARIES
        .iter()
        .find(|(name, _)| *name == transport)
        .map(|(_, names)| *names)
        .unwrap_or(&[]);
    for dir in pt_search_dirs(cfg) {
        for name in names {
            for candidate in [
                dir.join(format!("{name}.exe")),
                dir.join(name),
                dir.join(format!("lib{name}.so")),
            ] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        // Android ships PT executables as native libraries. Their names are
        // not consistently cased (`libLyrebird.so`, `libConjure.so`), so match
        // case-insensitively.
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let file = entry.file_name().to_string_lossy().to_lowercase();
                for name in names {
                    if file == format!("lib{}.so", name.to_lowercase()) && entry.path().is_file()
                    {
                        return Some(entry.path());
                    }
                }
            }
        }
    }
    names.iter().find_map(|name| in_path(name))
}

/// A candidate can be used when it is direct or its PT binary exists.
pub fn pt_available(cfg: &Config, candidate: &Candidate) -> bool {
    candidate.transport.is_empty() || pt_for(cfg, &candidate.transport).is_some()
}

/// Group needed transports by binary path for Arti's PT config:
/// binary -> sorted transport names.
pub fn pt_groups(cfg: &Config, lines: &[String]) -> BTreeMap<PathBuf, Vec<String>> {
    let mut groups: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for line in lines {
        let transport = transport_of(line);
        if transport.is_empty() {
            continue;
        }
        if let Some(binary) = pt_for(cfg, &transport) {
            groups.entry(binary).or_default().insert(transport);
        }
    }
    groups
        .into_iter()
        .map(|(path, names)| (path, names.into_iter().collect()))
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeRecord {
    pub ok: bool,
    pub bootstrap_ms: Option<u64>,
    pub latency_ms: Option<u64>,
    pub error: Option<String>,
    pub at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FreshBridge {
    pub line: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub added_at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProbeState {
    /// Full bridge line -> probe history (most recent last, capped).
    pub records: BTreeMap<String, Vec<ProbeRecord>>,
    /// Fresh bridge lines fetched from Tor Project Moat/BridgeDB and Onionoo.
    pub fresh: Vec<FreshBridge>,
    /// Unix time of the last successful feed fetch (0 = never).
    pub feed_at: u64,
    /// Time of the last failed network refresh, for retry backoff.
    pub feed_failed_at: u64,
    /// Time of the last completed daily probe batch.
    pub daily_at: u64,
    /// Country used for the last Moat request, when known.
    pub feed_country: Option<String>,
    /// Source(s) that produced the current fresh list.
    pub feed_source: String,
    /// Last feed error, cleared after a successful fetch.
    pub feed_error: Option<String>,
    /// Unix time of the last completed background monitoring round.
    pub monitor_at: u64,
    /// Number of background monitoring rounds completed.
    pub monitor_rounds: u64,
}

impl ProbeState {
    pub fn path(cfg: &Config) -> PathBuf {
        cfg.paths.data_dir.join("bridge-probes.json")
    }

    /// Avoid overlapping refreshes and stale writes by other processes.
    pub(crate) fn try_lease(cfg: &Config) -> Result<Option<std::fs::File>> {
        use std::fs::TryLockError;


        let path = Self::path(cfg).with_extension("lock");
        std::fs::create_dir_all(&cfg.paths.data_dir)?;
        let file = crate::private_file().read(true).write(true).create(true).truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    pub fn load(cfg: &Config) -> Self {
        match std::fs::read_to_string(Self::path(cfg)) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, cfg: &Config) -> Result<()> {
        let path = Self::path(cfg);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let raw = serde_json::to_string_pretty(self).context("failed to serialize probes")?;
        let temporary = path.with_extension(format!("tmp.{}", std::process::id()));
        use std::io::Write;

        crate::private_file().write(true).create(true).truncate(true)
            .open(&temporary)?.write_all(raw.as_bytes())
            .with_context(|| format!("failed to write {}", temporary.display()))?;
        std::fs::rename(&temporary, &path)
            .with_context(|| format!("failed to replace {}", path.display()))?;
        Ok(())
    }

    pub fn record(&mut self, line: &str, record: ProbeRecord) {
        let history = self.records.entry(line.to_owned()).or_default();
        history.push(record);
        if history.len() > 10 {
            let drop = history.len() - 10;
            history.drain(..drop);
        }
    }
}

/// Score 0..=100 from probe history: fast bootstrap and low latency win,
/// recent failures and instability sink the score. `None` = never probed.
pub fn score(records: &[ProbeRecord]) -> Option<i32> {
    let last = records.last()?;
    // Recency-weighted measurements prevent a single fast result from
    // masking loss or a highly variable route. Forget obsolete networks.
    let mut total = 0.;
    let mut successes = 0.;
    let mut cost = 0.;
    let mut jitter = 0.;
    let mut previous: Option<f64> = None;
    for (index, r) in records.iter().rev().take(6).enumerate() {
        if last.at.saturating_sub(r.at) > 7 * PROBE_TTL_S {
            continue;
        }
        let weight = 0.75f64.powi(index as i32);
        total += weight;
        if r.ok {
            successes += weight;
            let latency = r.latency_ms.unwrap_or(3000) as f64;
            let bootstrap = r.bootstrap_ms.unwrap_or(60_000) as f64;
            cost += weight * ((bootstrap / 1000.).min(45.) + (latency / 40.).min(30.));
            if let Some(newer) = previous {
                jitter += weight * ((newer - latency).abs() / 30.).min(25.);
            }
            previous = Some(latency);
        }
    }
    let reliability = successes / total;
    if !last.ok {
        return Some((reliability * 20.).round() as i32);
    }
    let value = 100. - (cost + jitter) / successes - 50. * (1. - reliability);
    Some((value.round() as i32).clamp(1, 100))
}

#[derive(Debug, Clone)]
pub struct Ranked {
    pub candidate: Candidate,
    pub score: Option<i32>,
    pub last: Option<ProbeRecord>,
    pub pt_available: bool,
}

/// Rank candidates: available PT first; probed-ok by score; unprobed by
/// transport priority; failures last.
pub fn rank(cfg: &Config, state: &ProbeState, cands: &[Candidate]) -> Vec<Ranked> {
    let now = unix_now();
    let mut available = BTreeMap::new();
    let mut ranked: Vec<Ranked> = cands
        .iter()
        .map(|candidate| {
            let history = state.records.get(&candidate.line);
            Ranked {
                candidate: candidate.clone(),
                score: history.and_then(|h| score(h)),
                last: history.and_then(|h| h.last().cloned()),
                pt_available: *available.entry(&candidate.transport)
                    .or_insert_with(|| pt_available(cfg, candidate)),
            }
        })
        .collect();
    let tier = |entry: &Ranked| {
        if !entry.pt_available {
            return 4;
        }
        match entry.last.as_ref() {
            Some(last) if last.ok && now.saturating_sub(last.at) <= PROBE_TTL_S => 0,
            Some(last) if last.ok => 1,
            None => 2,
            Some(_) => 3,
        }
    };
    ranked.sort_by(|a, b| {
        tier(a)
            .cmp(&tier(b))
            .then_with(|| b.score.cmp(&a.score))
            .then_with(|| {
                transport_priority(&a.candidate.transport)
                    .cmp(&transport_priority(&b.candidate.transport))
            })
            .then_with(|| a.candidate.source.rank().cmp(&b.candidate.source.rank()))
            .then_with(|| a.candidate.line.cmp(&b.candidate.line))
    });
    ranked
}

/// Lines to configure on the Tor client for this run.
/// Empty when bridges are disabled.
pub fn selection(cfg: &Config, state: &ProbeState) -> Result<Vec<String>> {
    if !cfg.bridges.enabled {
        return Ok(Vec::new());
    }
    match cfg.bridges.mode {
        // Manual mode without a pick behaves like auto, so the engine never
        // refuses to start while the app has not chosen a bridge yet.
        BridgeMode::Manual
            if cfg
                .bridges
                .selected
                .as_deref()
                .map(str::trim)
                .is_some_and(|l| !l.is_empty()) =>
        {
            let line = cfg.bridges.selected.as_deref().unwrap().trim();
            let transport = transport_of(line);
            if !transport.is_empty() && pt_for(cfg, &transport).is_none() {
                bail!(
                    "bridge transport {transport:?} selected, but no PT binary was found \
                     (tried lyrebird/obfs4proxy/snowflake-client/webtunnel-client); \
                     install the transport or remove the bridge"
                );
            }
            Ok(vec![line.to_owned()])
        }
        BridgeMode::Auto | BridgeMode::Manual => {
            let cands = candidates(cfg, state);
            let ranked = rank(cfg, state, &cands);
            let take = cfg.bridges.top_n.clamp(1, 6);
            let lines: Vec<String> = ranked
                .iter()
                .filter(|r| r.pt_available)
                .take(take)
                .map(|r| r.candidate.line.clone())
                .collect();
            if lines.is_empty() {
                bail!(
                    "bridges are enabled but no usable bridge was found; \
                     install a pluggable transport client (lyrebird or obfs4proxy) \
                     or paste a bridge line"
                );
            }
            Ok(lines)
        }
    }
}

/// Copy feed/monitor metadata from the probe state into the live status block.
pub fn sync_status_from_state(
    cfg: &Config,
    state: &ProbeState,
    status: &mut super::status::BridgesStatus,
) {
    status.fresh = state.fresh.len();
    status.feed_at = state.feed_at;
    status.feed_source = state.feed_source.clone();
    status.feed_country = state.feed_country.clone();
    status.feed_error = state.feed_error.clone();
    status.monitor_at = state.monitor_at;
    status.monitor_interval_s = cfg.bridges.monitor_interval_s;
}

/// Human-readable summary for logs/status: transports in use.
pub fn selection_summary(cfg: &Config, state: &ProbeState) -> String {
    if !cfg.bridges.enabled {
        return "off".to_owned();
    }
    match selection(cfg, state) {
        Ok(lines) => {
            let mut transports: Vec<String> = lines.iter().map(|l| transport_of(l)).collect();
            transports.sort();
            transports.dedup();
            let names: Vec<&str> = transports
                .iter()
                .map(|t| if t.is_empty() { "direct" } else { t.as_str() })
                .collect();
            format!(
                "{} ({}, {} bridge(s))",
                cfg.bridges.mode.as_str(),
                names.join(", "),
                lines.len()
            )
        }
        Err(_) => format!("{} (unavailable)", cfg.bridges.mode.as_str()),
    }
}

/// CIDR strings for the literal IP endpoints of the selected bridges.
/// In TUN mode the PT helper (e.g. lyrebird) opens its own sockets, which
/// carry no firewall mark; bypassing the bridge endpoint keeps them out of
/// the tunnel and allowed by the kill switch. Domain-based bridges
/// (WebTunnel/Snowflake fronting) cannot be resolved this way.
pub fn bypass_cidrs(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        let address = address_of(line);
        let host = if let Some(rest) = address.strip_prefix('[') {
            rest.split(']').next().unwrap_or("")
        } else {
            address.rsplit_once(':').map(|(host, _)| host).unwrap_or("")
        };
        let Ok(ip) = host.parse::<std::net::IpAddr>() else {
            continue;
        };
        let cidr = match ip {
            std::net::IpAddr::V4(v4) => format!("{v4}/32"),
            std::net::IpAddr::V6(v6) => format!("{v6}/128"),
        };
        if !out.contains(&cidr) {
            out.push(cidr);
        }
    }
    out
}

/// Serializable view of a ranked candidate for the CLI and desktop app.
#[derive(Debug, Clone, Serialize)]
pub struct BridgeEntry {
    pub line: String,
    pub transport: String,
    pub address: String,
    pub source: &'static str,
    pub available: bool,
    pub score: Option<i32>,
    pub last_ok: Option<bool>,
    pub bootstrap_ms: Option<u64>,
    pub latency_ms: Option<u64>,
    pub error: Option<String>,
    pub probed_at: Option<u64>,
    /// The bridge the engine would actually use for this configuration.
    pub chosen: bool,
    pub provider: Option<String>,
    pub attempts: usize,
    pub successes: usize,
}

/// Ranked candidates with their latest probe results.
pub fn entries(cfg: &Config, state: &ProbeState) -> Vec<BridgeEntry> {
    let cands = candidates(cfg, state);
    let ranked = rank(cfg, state, &cands);
    let providers: BTreeMap<_, _> = state.fresh.iter()
        .map(|entry| (&entry.line, &entry.source)).collect();
    let chosen = if cfg.engine.backend == crate::config::BackendKind::Auto
        && !super::auto::pinned_bridge(cfg)
    {
        super::auto::bridge_routes(&ranked)
    } else {
        selection(cfg, state).unwrap_or_default()
    };
    ranked
        .into_iter()
        .map(|r| BridgeEntry {
            transport: if r.candidate.transport.is_empty() {
                "direct".to_owned()
            } else {
                r.candidate.transport.clone()
            },
            address: address_of(&r.candidate.line),
            source: r.candidate.source.as_str(),
            available: r.pt_available,
            score: r.score,
            last_ok: r.last.as_ref().map(|l| l.ok),
            bootstrap_ms: r.last.as_ref().and_then(|l| l.bootstrap_ms),
            latency_ms: r.last.as_ref().and_then(|l| l.latency_ms),
            error: r.last.as_ref().and_then(|l| l.error.clone()),
            probed_at: r.last.as_ref().map(|l| l.at),
            chosen: chosen.contains(&r.candidate.line),
            provider: providers.get(&r.candidate.line).map(|name| name.to_string()),
            attempts: state.records.get(&r.candidate.line).map_or(0, Vec::len),
            successes: state.records.get(&r.candidate.line)
                .map_or(0, |history| history.iter().filter(|probe| probe.ok).count()),
            line: r.candidate.line,
        })
        .collect()
}

/// JSON/text report of `duru-vpn bridges [--probe] [--update]`.
#[derive(Debug, Serialize)]
pub struct BridgeReport {
    pub enabled: bool,
    pub mode: &'static str,
    pub selected: Option<String>,
    pub include_builtin: bool,
    pub fresh: usize,
    pub feed_at: u64,
    pub feed_source: String,
    pub feed_country: Option<String>,
    pub feed_error: Option<String>,
    pub monitor_at: u64,
    pub monitor_rounds: u64,
    pub auto_update: bool,
    pub monitor: bool,
    pub fetch_relays: bool,
    pub update_interval_s: u64,
    pub monitor_interval_s: u64,
    pub max_fresh: usize,
    pub top_n: usize,
    pub startup_probe_limit: usize,
    pub entries: Vec<BridgeEntry>,
}

pub fn report_from(cfg: &Config, state: &ProbeState) -> BridgeReport {
    BridgeReport {
        enabled: cfg.bridges.enabled,
        mode: cfg.bridges.mode.as_str(),
        selected: cfg.bridges.selected.clone(),
        include_builtin: cfg.bridges.include_builtin,
        fresh: state.fresh.len(),
        feed_at: state.feed_at,
        feed_source: state.feed_source.clone(),
        feed_country: state.feed_country.clone(),
        feed_error: state.feed_error.clone(),
        monitor_at: state.monitor_at,
        monitor_rounds: state.monitor_rounds,
        auto_update: cfg.bridges.auto_update,
        monitor: cfg.bridges.monitor,
        fetch_relays: cfg.bridges.fetch_relays,
        update_interval_s: cfg.bridges.update_interval_s,
        monitor_interval_s: cfg.bridges.monitor_interval_s,
        max_fresh: cfg.bridges.max_fresh,
        top_n: cfg.bridges.top_n,
        startup_probe_limit: cfg.bridges.startup_probe_limit,
        entries: entries(cfg, state),
    }
}

/// Build the ranking report used by the Android app and other embedders.
/// With `probe` set, every candidate is tested first and the results saved.
pub async fn report(cfg: &Config, probe: bool) -> Result<BridgeReport> {
    report_with(cfg, probe, false).await
}

/// Like [`report`], optionally refreshing the fresh bridge feed first.
pub async fn report_with(cfg: &Config, probe: bool, update: bool) -> Result<BridgeReport> {
    let _lease = if probe || update {
        Some(ProbeState::try_lease(cfg)?.context("a bridge refresh is already running")?)
    } else {
        None
    };
    let mut state = ProbeState::load(cfg);
    if update {
        super::bridge_feed::update(cfg, &mut state, true).await?;
    }
    if probe {
        if tun_running(cfg) {
            bail!("stop the system tunnel connection before measuring bridge routes");
        }
        let cands = candidates(cfg, &state);
        if !cands.is_empty() {
            let mut progress =
                |_: usize, _: usize, _: &str, _: &ProbeRecord| {};
            probe_many(cfg, &cands, &mut state, &mut progress).await;
            if tun_running(cfg) {
                bail!("discarded the bridge measurements because the system tunnel started during the test");
            }
            state.monitor_at = unix_now();
            state.save(cfg)?;
        }
    }
    Ok(report_from(cfg, &state))
}

/// `duru-vpn bridges`: optionally probe all candidates, then print ranking.
pub async fn run_cli(cfg: &Config, probe: bool, update: bool, json: bool) -> Result<()> {
    let report = report_with(cfg, probe, update).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!("bridges: {}", if report.enabled { report.mode } else { "off" });
    if report.fresh > 0 {
        println!(
            "fresh:   {} fetched bridge(s) from {}{}",
            report.fresh,
            if report.feed_source.is_empty() {
                "network"
            } else {
                report.feed_source.as_str()
            },
            report
                .feed_country
                .as_deref()
                .map(|country| format!(" (country {country})"))
                .unwrap_or_default()
        );
    }
    if let Some(selected) = &report.selected {
        println!("selected: {}", address_of(selected));
    }
    println!(
        "{:<2} {:<10} {:<22} {:<6} {:<6} {:<9} {:<8} {:<7}",
        "", "transport", "address", "score", "chosen", "bootstrap", "latency", "source"
    );
    for entry in &report.entries {
        let bootstrap = entry
            .bootstrap_ms
            .map(|v| format!("{}ms", v))
            .unwrap_or_else(|| "-".to_owned());
        let latency = entry
            .latency_ms
            .map(|v| format!("{}ms", v))
            .unwrap_or_else(|| "-".to_owned());
        let score = entry
            .score
            .map(|s| s.to_string())
            .unwrap_or_else(|| "-".to_owned());
        let mut note = String::new();
        if !entry.available {
            note.push_str(" (no PT binary)");
        } else if entry.last_ok == Some(false) {
            note.push_str(" (failed)");
        }
        println!(
            "{:<2} {:<10} {:<22} {:<6} {:<6} {:<9} {:<8} {:<7}{}",
            if entry.last_ok == Some(true) { "*" } else { "" },
            entry.transport,
            entry.address,
            score,
            if entry.chosen { "yes" } else { "" },
            bootstrap,
            latency,
            entry.source,
            note
        );
    }
    Ok(())
}

/// How Arti should launch a managed transport binary. On Windows the
/// transport (lyrebird.exe, conjure.exe, a user override…) is a
/// console-subsystem program and Arti spawns it with no
/// CREATE_NO_WINDOW, so it would allocate a visible cmd window per
/// probe/reconnect. Route it through the GUI-subsystem engine's hidden
/// `pt-launch` subcommand instead, which starts the real binary with
/// CREATE_NO_WINDOW and proxies the PT protocol pipes. Other platforms
/// have no console-window problem and launch the binary directly.
fn transport_launch(binary: &Path) -> (PathBuf, Vec<String>) {
    #[cfg(windows)]
    {
        if let Ok(engine) = std::env::current_exe() {
            return (engine, crate::pt_launch::launcher_arguments(binary));
        }
    }
    (binary.to_path_buf(), Vec::new())
}

/// Apply bridge lines + transports to an Arti config builder.
pub fn apply_to_builder(
    builder: &mut TorClientConfigBuilder,
    cfg: &Config,
    lines: &[String],
) -> Result<()> {
    if lines.is_empty() {
        return Ok(());
    }
    for line in lines {
        let parsed: BridgeConfigBuilder = line
            .parse()
            .with_context(|| format!("invalid bridge line: {line}"))?;
        builder.bridges().bridges().push(parsed);
    }
    for (binary, transports) in pt_groups(cfg, lines) {
        let mut transport = arti_client::config::pt::TransportConfigBuilder::default();
        let protocols: Vec<_> = transports
            .iter()
            .map(|name| name.parse::<arti_client::config::PtTransportName>())
            .collect::<std::result::Result<_, _>>()
            .context("invalid transport name in bridge configuration")?;
        let (path, arguments) = transport_launch(&binary);
        transport
            .protocols(protocols)
            .path(CfgPath::new(path.to_string_lossy().into_owned()))
            .arguments(arguments)
            .run_on_startup(true);
        builder.bridges().transports().push(transport);
    }
    builder.bridges().enabled(BoolOrAuto::Explicit(true));
    Ok(())
}

pub(super) fn fnv1a_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn failed(error: String) -> ProbeRecord {
    ProbeRecord {
        ok: false,
        bootstrap_ms: None,
        latency_ms: None,
        error: Some(error.chars().take(300).collect()),
        at: unix_now(),
    }
}

/// Managed transports need access to the candidate bridge's actual network
/// path. A running system tunnel (Linux TUN or the Windows sing-box
/// front-end) can route a test through the current tunnel or block the
/// helper entirely, neither of which measures the candidate's real route.
/// Detection reads the engine status snapshot: TUN active, the snapshot
/// fresh (the writer republishes at least every 60s, so a stale file is
/// a dead engine whose pid may have been reused), and the engine pid
/// still alive.
pub(crate) fn tun_running(cfg: &Config) -> bool {
    std::fs::read(&cfg.status.path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<super::status::Snapshot>(&bytes).ok())
        .is_some_and(|snapshot| snapshot_tun_running(&snapshot, unix_now(), pid_alive))
}

/// Backwards-compatible name for existing callers (bridge monitor);
/// the guard now covers the Windows system tunnel as well.
pub(crate) fn linux_tun_running(cfg: &Config) -> bool {
    tun_running(cfg)
}

fn snapshot_tun_running(
    snapshot: &super::status::Snapshot,
    now: u64,
    pid_alive: impl Fn(u32) -> bool,
) -> bool {
    snapshot.running
        && snapshot.tun.active
        && snapshot.pid > 0
        && now.saturating_sub(snapshot.updated_at) <= 180
        && pid_alive(snapshot.pid)
}

#[cfg(target_os = "linux")]
fn pid_alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).is_dir()
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use std::ffi::c_void;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const STILL_ACTIVE: u32 = 259;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(process: *mut c_void, exit_code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            // The TUN engine runs elevated; a non-elevated probe may be
            // denied a handle to a live engine. Denied means it exists.
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut exit_code = 0u32;
        let alive = GetExitCodeProcess(process, &mut exit_code) != 0 && exit_code == STILL_ACTIVE;
        CloseHandle(process);
        alive
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn pid_alive(_pid: u32) -> bool {
    false
}

/// Probe one candidate with an isolated Tor client: measure bootstrap
/// time, then median stream-connect latency across independent origins.
pub async fn probe_one(cfg: &Config, candidate: &Candidate) -> ProbeRecord {
    super::install_crypto_provider();
    if !candidate.transport.is_empty() && pt_for(cfg, &candidate.transport).is_none() {
        return failed(format!(
            "no PT binary found for transport {:?}",
            candidate.transport
        ));
    }
    let dir = cfg
        .paths
        .data_dir
        .join("probe")
        .join(fnv1a_hex(&candidate.line));
    let state_dir = dir.join("state");
    let cache_dir = dir.join("cache");
    if let Err(err) = std::fs::create_dir_all(&state_dir).and_then(|()| {
        std::fs::create_dir_all(&cache_dir)
    }) {
        return failed(format!("probe dir: {err}"));
    }
    let mut builder = TorClientConfig::builder();
    builder
        .storage()
        .state_dir(CfgPath::new(state_dir.to_string_lossy().into_owned()))
        .cache_dir(CfgPath::new(cache_dir.to_string_lossy().into_owned()));
    builder
        .circuit_timing()
        .request_timeout(Duration::from_secs(30));
    if let Err(err) =
        apply_to_builder(&mut builder, cfg, std::slice::from_ref(&candidate.line))
    {
        return failed(format!("{err:#}"));
    }
    let config = match builder.build() {
        Ok(config) => config,
        Err(err) => return failed(format!("{err}")),
    };
    // Tag probe sockets like the engine's when TUN is active, so the kill
    // switch does not force probe traffic through the tunnel it measures.
    // Without CAP_NET_ADMIN, SO_MARK fails, so only mark when it can work.
    let mark = (cfg.tun.enabled && super::tun::has_net_admin()).then_some(runtime::ENGINE_MARK);
    let runtime = match runtime::create(mark) {
        Ok(runtime) => runtime,
        Err(err) => return failed(format!("{err:#}")),
    };
    // Bound client creation too: a wedged PT spawn must not hang the
    // daily bridge monitor forever.
    let create = async move {
        TorClient::with_runtime(runtime)
            .config(config)
            .bootstrap_behavior(BootstrapBehavior::Manual)
            .create_unbootstrapped_async()
            .await
    };
    let client = match tokio::time::timeout(Duration::from_secs(30), create).await {
        Ok(Ok(client)) => client,
        Ok(Err(err)) => return failed(format!("{err}")),
        Err(_) => return failed("bridge probe client creation timed out after 30s".into()),
    };
    let deadline = Duration::from_secs(cfg.bridges.probe_timeout_s);
    let started = Instant::now();
    match tokio::time::timeout(deadline, client.bootstrap()).await {
        Err(_) => {
            return failed(format!(
                "bootstrap timed out after {}s",
                deadline.as_secs()
            ))
        }
        Ok(Err(err)) => return failed(format!("{err}")),
        Ok(Ok(())) => {}
    }
    let bootstrap_ms = started.elapsed().as_millis() as u64;
    // One blocked origin cannot invalidate an otherwise healthy bridge.
    // Bound the entire stream phase to eight seconds rather than 3 x 8s.
    let check = |host: &'static str| {
        let client = &client;
        async move {
            let start = Instant::now();
            let stream = tokio::time::timeout(
                Duration::from_secs(8), client.connect((host, 443))
            ).await;
            matches!(stream, Ok(Ok(_))).then(|| start.elapsed().as_millis() as u64)
        }
    };
    let (a, b, c) = tokio::join!(
        check("example.com"), check("speed.cloudflare.com"), check("www.torproject.org")
    );
    let mut samples: Vec<_> = [a, b, c].into_iter().flatten().collect();
    samples.sort_unstable();
    ProbeRecord {
        ok: samples.len() >= 2,
        bootstrap_ms: Some(bootstrap_ms),
        latency_ms: samples.get(samples.len() / 2).copied(),
        error: if samples.len() < 2 {
            Some("fewer than two of three exit streams connected".to_owned())
        } else {
            None
        },
        at: unix_now(),
    }
}

/// Probe results younger than this are trusted without re-probing at startup.
pub const PROBE_TTL_S: u64 = 24 * 3600;
const PROBE_CONCURRENCY: usize = 3;

/// Failed candidates are retried after this long, or sooner when no fresh
/// working bridge exists.
pub(crate) const FAILED_RETRY_S: u64 = 3600;

/// A candidate needs probing at startup when it was never probed, its
/// result is older than the TTL, or it failed and nothing fresh works.
pub fn needs_probe(state: &ProbeState, cands: &[Candidate], now: u64) -> Vec<Candidate> {
    let last_of = |candidate: &Candidate| {
        state
            .records
            .get(&candidate.line)
            .and_then(|history| history.last())
    };
    let fresh_ok = cands.iter().any(|candidate| {
        last_of(candidate).is_some_and(|last| last.ok && now.saturating_sub(last.at) <= PROBE_TTL_S)
    });
    cands
        .iter()
        .filter(|candidate| match last_of(candidate) {
            None => true,
            Some(last) if last.ok => now.saturating_sub(last.at) > PROBE_TTL_S,
            Some(last) => {
                !fresh_ok || now.saturating_sub(last.at) >= FAILED_RETRY_S
            }
        })
        .cloned()
        .collect()
}

/// Probe a set of candidates with bounded concurrency and record every
/// outcome in `state`. `progress` receives (done, total, line, record).
pub async fn probe_many(
    cfg: &Config,
    cands: &[Candidate],
    state: &mut ProbeState,
    mut progress: impl FnMut(usize, usize, &str, &ProbeRecord),
) -> Vec<(String, ProbeRecord)> {
    // Do not spawn a task or duplicate a potentially large configuration
    // for every imported line. Keep only the active probes in memory.
    let cfg = std::sync::Arc::new(cfg.clone());
    let total = cands.len();
    let mut pending = cands.iter().cloned().enumerate();
    let mut set = tokio::task::JoinSet::new();
    let mut results: Vec<Option<(Candidate, ProbeRecord)>> = (0..total).map(|_| None).collect();
    let mut done = 0;
    loop {
        while set.len() < PROBE_CONCURRENCY {
            let Some((index, candidate)) = pending.next() else { break };
            let cfg = cfg.clone();
            set.spawn(async move {
                let record = probe_one(&cfg, &candidate).await;
                (index, candidate, record)
            });
        }
        let Some(joined) = set.join_next().await else { break };
        if let Ok((index, candidate, record)) = joined {
            state.record(&candidate.line, record.clone());
            done += 1;
            progress(done, total, &candidate.line, &record);
            results[index] = Some((candidate, record));
        }
    }
    results
        .into_iter()
        .flatten()
        .map(|(candidate, record)| (candidate.line, record))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct_cfg(lines: &[&str]) -> Config {
        let mut cfg = Config::default();
        cfg.tor.bridges = lines.iter().map(|l| (*l).to_owned()).collect();
        cfg.bridges.include_builtin = false;
        cfg.bridges.enabled = true;
        cfg
    }

    const VANILLA_A: &str =
        "Bridge 192.0.2.10:443 1111111111111111111111111111111111111111";
    const VANILLA_B: &str =
        "Bridge 192.0.2.20:443 2222222222222222222222222222222222222222";

    #[test]
    fn disabling_relay_feed_also_excludes_cached_relays() {
        let mut cfg = direct_cfg(&[VANILLA_A]);
        cfg.bridges.fetch_relays = false;
        let mut state = ProbeState::default();
        state.fresh.push(FreshBridge {
            line: VANILLA_B.into(), source: "onionoo".into(), added_at: 1,
        });
        assert_eq!(candidates(&cfg, &state).len(), 1);
        cfg.bridges.fetch_relays = true;
        assert_eq!(candidates(&cfg, &state).len(), 2);
    }

    #[test]
    fn transport_parsing() {
        assert_eq!(transport_of(VANILLA_A), "");
        assert_eq!(
            transport_of("Bridge obfs4 192.0.2.1:443 ABC cert=x iat-mode=0"),
            "obfs4"
        );
        assert_eq!(transport_of("obfs4 192.0.2.1:443 ABC cert=x"), "obfs4");
        assert_eq!(
            transport_of("Bridge webtunnel example.com:443 ABC url=https://x/"),
            "webtunnel"
        );
        assert_eq!(address_of(VANILLA_A), "192.0.2.10:443");
        for line in BUILTIN_LINES {
            assert!(
                line.parse::<BridgeConfigBuilder>().is_ok(),
                "builtin line does not parse: {line}"
            );
        }
    }

    #[test]
    fn score_prefers_fast_and_stable() {
        let fast = vec![ProbeRecord {
            ok: true,
            bootstrap_ms: Some(4_000),
            latency_ms: Some(300),
            error: None,
            at: 1,
        }];
        let slow = vec![ProbeRecord {
            ok: true,
            bootstrap_ms: Some(45_000),
            latency_ms: Some(2_000),
            error: None,
            at: 1,
        }];
        let dead = vec![ProbeRecord {
            ok: false,
            bootstrap_ms: None,
            latency_ms: None,
            error: Some("nope".into()),
            at: 1,
        }];
        assert!(score(&fast).unwrap() > score(&slow).unwrap());
        assert!(score(&slow).unwrap() > score(&dead).unwrap());
        assert_eq!(score(&[]), None);
    }

    #[test]
    fn ranking_penalizes_jitter_and_loss_but_forgets_old_failures() {
        let sample = |ok, ms, at| ProbeRecord {
            ok, latency_ms: Some(ms), bootstrap_ms: Some(2000), at, error: None,
        };
        let latest = sample(true, 70, 10 * PROBE_TTL_S);
        let recent = latest.at - 1;
        let stable = score(&[sample(true, 70, recent), latest.clone()]);
        assert!(stable > score(&[sample(true, 1300, recent), latest.clone()]));
        assert!(stable > score(&[sample(false, 0, recent), latest.clone()]));
        assert_eq!(stable, score(&[sample(false, 0, 1), latest]));
    }

    #[test]
    fn rank_puts_scored_first_unprobed_by_priority() {
        let cfg = direct_cfg(&[VANILLA_A, VANILLA_B]);
        let mut state = ProbeState::default();
        let cands = candidates(&cfg, &state);
        state.record(
            VANILLA_B,
            ProbeRecord {
                ok: true,
                bootstrap_ms: Some(5_000),
                latency_ms: Some(400),
                error: None,
                at: 1,
            },
        );
        let ranked = rank(&cfg, &state, &cands);
        assert_eq!(ranked[0].candidate.line, VANILLA_B);
        assert!(ranked[0].score.unwrap() > 20);
    }

    #[test]
    fn bypass_cidrs_only_for_literal_ips() {
        let lines = vec![
            VANILLA_A.to_owned(),
            "Bridge obfs4 192.0.2.30:443 ABC cert=x iat-mode=0".to_owned(),
            "Bridge webtunnel bridge.example.net:443 ABC url=https://x/".to_owned(),
            "Bridge obfs4 192.0.2.30:443 ABC cert=x iat-mode=0".to_owned(),
        ];
        assert_eq!(
            bypass_cidrs(&lines),
            vec!["192.0.2.10/32".to_owned(), "192.0.2.30/32".to_owned()]
        );
    }

    #[test]
    fn tun_probe_suppression_needs_fresh_snapshot_and_live_pid() {
        let snapshot = |updated_at: u64, active: bool| {
            serde_json::from_value::<crate::engine::status::Snapshot>(serde_json::json!({
                "version": "test", "pid": 4242, "running": true, "state": "ready",
                "started_at": 0, "updated_at": updated_at, "bootstrap_fraction": 1.0,
                "bootstrap_ready": true, "blocked": false, "mode": "optimistic",
                "lanes": 1, "socks": "127.0.0.1:19050",
                "tun": {"enabled": true, "active": active, "name": "duru0",
                        "kill_switch": true, "dns": "fakeip"}
            }))
            .unwrap()
        };
        let alive = |pid: u32| pid == 4242;
        // Fresh snapshot, TUN active, engine alive: suppress probes
        // (Linux TUN and the Windows front-end alike).
        assert!(snapshot_tun_running(&snapshot(1_000, true), 1_060, alive));
        // TUN not active yet: probes measure the real path.
        assert!(!snapshot_tun_running(&snapshot(1_000, false), 1_060, alive));
        // Stale snapshot: dead engine, pid may be reused — do not
        // suppress forever.
        assert!(!snapshot_tun_running(&snapshot(1_000, true), 1_000 + 181, alive));
        // Engine process gone.
        assert!(!snapshot_tun_running(&snapshot(1_000, true), 1_060, |_| false));
    }

    #[test]
    fn needs_probe_skips_fresh_results_but_retries_failures_later() {
        let cfg = direct_cfg(&[VANILLA_A, VANILLA_B]);
        let mut state = ProbeState::default();
        let cands = candidates(&cfg, &state);
        let ok = ProbeRecord {
            ok: true,
            bootstrap_ms: Some(5_000),
            latency_ms: Some(400),
            error: None,
            at: 1_000,
        };
        let bad = failed("x".into());
        // nothing probed yet
        assert_eq!(needs_probe(&state, &cands, 1_100).len(), 2);
        state.records.insert(VANILLA_A.to_owned(), vec![ok]);
        state.records.insert(
            VANILLA_B.to_owned(),
            vec![ProbeRecord { at: 900, ..bad }],
        );
        // A fresh good bridge exists, so the recent failure is not retried.
        assert!(needs_probe(&state, &cands, 1_100).is_empty());
        assert_eq!(needs_probe(&state, &cands, 900 + FAILED_RETRY_S).len(), 1);
        // Once the good result is stale, everything is re-probed.
        assert_eq!(needs_probe(&state, &cands, 1_000 + PROBE_TTL_S + 1).len(), 2);
    }

    #[test]
    fn fresh_feed_lines_are_normalized_and_used_by_auto() {
        let raw = BUILTIN_LINES[0].strip_prefix("Bridge ").unwrap();
        let line = normalize_line(raw).expect("Moat-style line should normalize");
        assert!(line.starts_with("Bridge obfs4"));
        assert!(normalize_line("# comment").is_none());
        assert!(normalize_line("not a bridge line").is_none());

        let mut cfg = direct_cfg(&[]);
        cfg.bridges.top_n = 2;
        // Make the test independent of whether a PT client is installed.
        cfg.bridges
            .pt_paths
            .insert("obfs4".to_owned(), "/nonexistent/duru-vpn-test-lyrebird".into());
        let mut state = ProbeState::default();
        state.fresh.push(FreshBridge {
            line: line.clone(),
            source: "bridgedb".to_owned(),
            added_at: 1,
        });
        let cands = candidates(&cfg, &state);
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].source, Source::Fresh);
        assert_eq!(selection(&cfg, &state).unwrap(), vec![line]);
    }

    #[test]
    fn selection_modes() {
        let mut cfg = direct_cfg(&[VANILLA_A, VANILLA_B]);
        let state = ProbeState::default();
        assert_eq!(selection(&cfg, &state).unwrap().len(), 2);

        cfg.bridges.mode = BridgeMode::Manual;
        cfg.bridges.selected = Some(VANILLA_B.to_owned());
        assert_eq!(selection(&cfg, &state).unwrap(), vec![VANILLA_B]);

        cfg.bridges.enabled = false;
        assert!(selection(&cfg, &state).unwrap().is_empty());
    }
}
