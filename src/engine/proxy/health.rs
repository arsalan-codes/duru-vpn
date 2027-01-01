//! Server health lifecycle: stable identity, status, cheap pre-checks,
//! suspension with exponential backoff, and the single persisted store
//! that also carries latency samples (absorbing the old `.latency` file).
use super::*;
use crate::engine::{psiphon::write_private, quality::Record};
use ring::digest::{Context as Hash, SHA256};
use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    time::Duration,
};

pub(super) type Id = [usize; 2];
/// TCP pre-check timeout; DNS gets the same budget.
pub(super) const PRECHECK_TIMEOUT: Duration = Duration::from_secs(2);
/// Cheap pre-checks may run wider than full core tests.
pub(super) const PRECHECK_CONCURRENCY: usize = 8;
/// A sample older than this is stale and due for a refresh round.
pub(super) const STALE_SECS: u64 = 300;
/// Periodic light testing only revisits top servers this often.
pub(super) const PERIODIC_SECS: u64 = 900;
const FULL_FAILURES_TO_SUSPEND: u32 = 3;
const PRECHECK_ROUNDS_TO_SUSPEND: u32 = 2;
/// 5m, 15m, 45m, 2h, then capped at 6h.
const BACKOFF_SECS: [u64; 5] = [300, 900, 2700, 7200, 21600];

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub(super) enum Status {
    #[default]
    Unknown,
    Checking,
    Healthy,
    Slow,
    Unstable,
    Suspended,
}
impl Status {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Status::Unknown => "unknown",
            Status::Checking => "checking",
            Status::Healthy => "healthy",
            Status::Slow => "slow",
            Status::Unstable => "unstable",
            Status::Suspended => "suspended",
        }
    }
    /// Lower sorts earlier in test queues and automatic selection.
    pub(super) fn rank(self) -> u8 {
        match self {
            Status::Healthy | Status::Slow => 0,
            Status::Unknown | Status::Checking => 1,
            Status::Unstable => 2,
            Status::Suspended => 3,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub(super) enum Reason {
    Dns,
    Tcp,
    Tls,
    Handshake,
    Http,
    Timeout,
}
impl Reason {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Reason::Dns => "dns",
            Reason::Tcp => "tcp",
            Reason::Tls => "tls",
            Reason::Handshake => "handshake",
            Reason::Http => "http",
            Reason::Timeout => "timeout",
        }
    }
}

fn default_score() -> u64 {
    30_000
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Entry {
    pub identity: String,
    #[serde(default)]
    pub status: Status,
    #[serde(default)]
    pub last_ok: u64,
    #[serde(default)]
    pub last_fail: u64,
    #[serde(default)]
    pub reason: Option<Reason>,
    /// Consecutive full-test (or real connection) failures.
    #[serde(default)]
    pub full_failures: u32,
    /// Separate rounds whose cheap pre-check failed.
    #[serde(default)]
    pub precheck_rounds: u32,
    #[serde(default)]
    pub last_precheck_round: u64,
    #[serde(default)]
    pub backoff_step: u32,
    #[serde(default)]
    pub next_test_at: u64,
    // Absorbed latency sample: one source of truth for health + samples.
    #[serde(default)]
    pub time: u64,
    #[serde(default)]
    pub ping: Option<u64>,
    #[serde(default)]
    pub latency: Option<u64>,
    #[serde(default = "default_score")]
    pub score: u64,
    #[serde(default)]
    pub trend: Record,
}
impl Entry {
    pub(super) fn new(identity: String) -> Self {
        Self {
            identity,
            status: Status::Unknown,
            last_ok: 0,
            last_fail: 0,
            reason: None,
            full_failures: 0,
            precheck_rounds: 0,
            last_precheck_round: 0,
            backoff_step: 0,
            next_test_at: 0,
            time: 0,
            ping: None,
            latency: None,
            score: default_score(),
            trend: Record::default(),
        }
    }
    pub(super) fn last_attempt(&self) -> u64 {
        self.time.max(self.last_fail)
    }
    pub(super) fn due_round(&self, now: u64, round: u64) -> bool {
        match self.status {
            Status::Suspended => now >= self.next_test_at,
            Status::Unknown | Status::Checking => self.last_precheck_round != round,
            Status::Healthy | Status::Slow | Status::Unstable => {
                now.saturating_sub(self.time) >= STALE_SECS && self.last_precheck_round != round
            }
        }
    }
    fn suspend(&mut self, now: u64) {
        self.status = Status::Suspended;
        self.next_test_at = now + backoff_delay(self.backoff_step, &self.identity);
        self.backoff_step = self.backoff_step.saturating_add(1).min(16);
    }
    pub(super) fn reset_backoff(&mut self) {
        self.backoff_step = 0;
        self.next_test_at = 0;
    }
    fn fail_sample(&mut self, now: u64, dropped: bool) {
        if dropped {
            self.trend.lost(now);
        } else {
            self.trend.observe(None, now);
        }
        self.time = now;
        self.ping = None;
        self.latency = None;
        self.score = 60_000;
        self.last_fail = now;
    }
    /// Full core test succeeded. `median` is the healthy latency median of
    /// the same catalog, when known; slow is relative, with an 800 ms floor.
    pub(super) fn record_success(
        &mut self,
        ping: u64,
        latency: u64,
        now: u64,
        median: Option<u64>,
    ) {
        let value = (ping as f64 + 2. * latency as f64) / 3.;
        let score = self.trend.estimate(value, now);
        self.trend.observe(Some(value), now);
        self.score = score.min(29_999.) as u64;
        self.time = now;
        self.ping = Some(ping);
        self.latency = Some(latency);
        self.last_ok = now;
        self.reason = None;
        self.full_failures = 0;
        self.precheck_rounds = 0;
        self.reset_backoff();
        let slow_at = median.map_or(800, |m| (2 * m).max(800));
        self.status = if latency > slow_at {
            Status::Slow
        } else {
            Status::Healthy
        };
    }
    /// Full core test (or a real connection attempt) failed.
    pub(super) fn record_full_failure(&mut self, reason: Reason, now: u64, dropped: bool) {
        let was_suspended = self.status == Status::Suspended;
        self.fail_sample(now, dropped);
        self.reason = Some(reason);
        self.full_failures = self.full_failures.saturating_add(1);
        if was_suspended || self.full_failures >= FULL_FAILURES_TO_SUSPEND {
            self.suspend(now);
        } else {
            self.status = Status::Unstable;
        }
    }
    /// Real connection or route quality degraded (repeated slow probes).
    pub(super) fn record_degraded(&mut self, now: u64) {
        let was_suspended = self.status == Status::Suspended;
        self.fail_sample(now, true);
        self.reason = Some(Reason::Timeout);
        self.full_failures = self.full_failures.saturating_add(1);
        if was_suspended || self.full_failures >= FULL_FAILURES_TO_SUSPEND {
            self.suspend(now);
        } else {
            self.status = Status::Unstable;
        }
    }
    /// Cheap DNS/TCP pre-check failed in testing round `round`. Only one
    /// failure per round counts toward suspension.
    pub(super) fn record_precheck_failure(&mut self, reason: Reason, now: u64, round: u64) {
        let was_suspended = self.status == Status::Suspended;
        self.fail_sample(now, false);
        self.reason = Some(reason);
        if self.last_precheck_round != round {
            self.last_precheck_round = round;
            self.precheck_rounds = self.precheck_rounds.saturating_add(1);
        }
        if was_suspended || self.precheck_rounds >= PRECHECK_ROUNDS_TO_SUSPEND {
            self.suspend(now);
        } else {
            self.status = Status::Unstable;
        }
    }
}

/// Exponential backoff with deterministic ±20% jitter derived from the
/// server identity, so a fleet of dead servers does not retry in lockstep.
pub(super) fn backoff_delay(step: u32, identity: &str) -> u64 {
    let base = BACKOFF_SECS[(step as usize).min(BACKOFF_SECS.len() - 1)];
    let seed = u64::from_str_radix(identity.get(..8).unwrap_or("0"), 16).unwrap_or(0)
        ^ u64::from(step).wrapping_mul(0x9e37_79b9);
    // Map the seed to -20%..=+20%.
    let pct = (seed % 41) as i64 - 20;
    (base as i64 + base as i64 * pct / 100).max(60) as u64
}

fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (n, key) in keys.into_iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap_or_default());
                out.push(':');
                canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// Stable identity: SHA-256 of the normalized outbound specification.
/// The display name (and the outbound `tag`, which mirrors it) is excluded,
/// so a subscription refresh that only renames a server keeps its history.
pub(super) fn identity(node: &Node) -> String {
    let mut spec = node.out.clone();
    if let Value::Object(map) = &mut spec {
        map.remove("tag");
    }
    let mut text = String::new();
    canonical(&spec, &mut text);
    let mut hash = Hash::new(&SHA256);
    hash.update(text.as_bytes());
    hash.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) struct Endpoint {
    pub host: String,
    pub port: u16,
    pub udp: bool,
}

/// Dial target of a node, for the cheap pre-check. UDP transports
/// (hysteria2, tuic) have no TCP listener to probe.
pub(super) fn endpoint(node: &Node) -> Option<Endpoint> {
    if let Some(protocol) = node.out["protocol"].as_str() {
        let settings = &node.out["settings"];
        let remote = settings["vnext"]
            .get(0)
            .or_else(|| settings["servers"].get(0))?;
        Some(Endpoint {
            host: remote["address"].as_str()?.to_owned(),
            port: u16::try_from(remote["port"].as_u64()?).ok()?,
            udp: matches!(protocol, "hysteria2" | "tuic"),
        })
    } else if node.out["type"] == "wireguard" {
        let peer = node.out["peers"].get(0)?;
        Some(Endpoint {
            host: peer["address"].as_str()?.to_owned(),
            port: u16::try_from(peer["port"].as_u64()?).ok()?,
            udp: true,
        })
    } else {
        let kind = node.out["type"].as_str()?;
        Some(Endpoint {
            host: node.out["server"].as_str()?.to_owned(),
            port: u16::try_from(node.out["server_port"].as_u64()?).ok()?,
            udp: matches!(kind, "hysteria2" | "tuic"),
        })
    }
}

#[derive(PartialEq, Eq, Debug)]
pub(super) enum Precheck {
    Passed,
    /// UDP transport or unknown endpoint shape: go straight to full test.
    Skipped,
    Failed(Reason),
}

#[cfg(target_os = "linux")]
fn mark_socket(socket: &tokio::net::TcpSocket) {
    use std::os::fd::AsRawFd;
    let value = crate::engine::runtime::ENGINE_MARK as libc::c_int;
    // Best effort, mirroring the mark put on core outbounds under TUN;
    // without privilege the connect simply follows the normal route.
    unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_MARK,
            (&value as *const libc::c_int).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

async fn tcp_connect(cfg: &Config, addr: SocketAddr) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    if cfg.tun.enabled || super::super::tun::parked(cfg) {
        let socket = if addr.is_ipv6() {
            tokio::net::TcpSocket::new_v6()?
        } else {
            tokio::net::TcpSocket::new_v4()?
        };
        mark_socket(&socket);
        socket.connect(addr).await?;
        return Ok(());
    }
    let _ = cfg;
    tokio::net::TcpStream::connect(addr).await?;
    Ok(())
}

/// Cheap reachability check before spawning a core: DNS + TCP with a
/// 2-second budget each. Never logs the endpoint.
pub(super) async fn precheck(cfg: &Config, node: &Node) -> Precheck {
    let Some(target) = endpoint(node) else {
        return Precheck::Skipped;
    };
    if target.udp || target.port == 0 {
        return Precheck::Skipped;
    }
    let addrs: Vec<SocketAddr> = if let Ok(ip) = target.host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, target.port)]
    } else {
        match tokio::time::timeout(
            PRECHECK_TIMEOUT,
            tokio::net::lookup_host((target.host.as_str(), target.port)),
        )
        .await
        {
            Ok(Ok(found)) => found.collect(),
            Ok(Err(_)) => return Precheck::Failed(Reason::Dns),
            Err(_) => return Precheck::Failed(Reason::Timeout),
        }
    };
    if addrs.is_empty() {
        return Precheck::Failed(Reason::Dns);
    }
    let deadline = tokio::time::Instant::now() + PRECHECK_TIMEOUT;
    let mut last = Reason::Tcp;
    for addr in addrs.into_iter().take(4) {
        match tokio::time::timeout_at(deadline, tcp_connect(cfg, addr)).await {
            Ok(Ok(())) => return Precheck::Passed,
            Ok(Err(_)) => last = Reason::Tcp,
            Err(_) => return Precheck::Failed(Reason::Timeout),
        }
    }
    Precheck::Failed(last)
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Store {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<Entry>,
    /// Fingerprint of the default route when backoffs were last trusted.
    #[serde(default)]
    pub network: String,
}

pub(super) fn file(cfg: &Config) -> PathBuf {
    if cfg.upstream.is_some() {
        // Chain detours have different costs and transport constraints.
        let hops = cfg
            .engine
            .chain
            .iter()
            .map(|k| k.as_str())
            .collect::<Vec<_>>()
            .join("-");
        path(cfg).with_extension(format!("via-{hops}.health"))
    } else {
        path(cfg).with_extension("health")
    }
}
fn legacy_file(cfg: &Config) -> PathBuf {
    if cfg.upstream.is_some() {
        let hops = cfg
            .engine
            .chain
            .iter()
            .map(|k| k.as_str())
            .collect::<Vec<_>>()
            .join("-");
        path(cfg).with_extension(format!("via-{hops}.latency"))
    } else {
        path(cfg).with_extension("latency")
    }
}

#[derive(Deserialize)]
struct LegacySample {
    id: Id,
    time: u64,
    ping: Option<u64>,
    latency: Option<u64>,
    score: u64,
    #[serde(default)]
    trend: Record,
}
#[derive(Deserialize)]
struct LegacyHistory {
    revision: u64,
    samples: Vec<LegacySample>,
}

/// Load the health store, migrating the old latency file on first use.
/// Entries for servers no longer in the catalog are pruned in memory.
pub(super) fn load_store(cfg: &Config, c: &Catalog) -> Store {
    let mut store = std::fs::read(file(cfg))
        .ok()
        .and_then(|b| serde_json::from_slice::<Store>(&b).ok())
        .unwrap_or_else(|| migrate(cfg, c));
    let wanted: HashSet<String> = c
        .feeds
        .iter()
        .flat_map(|f| f.nodes.iter().map(identity))
        .collect();
    let mut seen = HashSet::new();
    store
        .entries
        .retain(|e| wanted.contains(&e.identity) && seen.insert(e.identity.clone()));
    store
}

fn migrate(cfg: &Config, c: &Catalog) -> Store {
    let mut store = Store {
        version: 1,
        ..Store::default()
    };
    let Some(history) = std::fs::read(legacy_file(cfg))
        .ok()
        .and_then(|b| serde_json::from_slice::<LegacyHistory>(&b).ok())
        .filter(|h| h.revision == c.revision)
    else {
        return store;
    };
    for sample in history.samples {
        let Some(node) = c
            .feeds
            .get(sample.id[0])
            .and_then(|f| f.nodes.get(sample.id[1]))
        else {
            continue;
        };
        let mut entry = Entry::new(identity(node));
        entry.time = sample.time;
        entry.ping = sample.ping;
        entry.latency = sample.latency;
        entry.score = sample.score;
        entry.trend = sample.trend;
        if sample.latency.is_some() {
            entry.status = Status::Healthy;
            entry.last_ok = sample.time;
        }
        store.entries.push(entry);
    }
    store
}

pub(super) fn save_store(cfg: &Config, store: &Store) -> Result<()> {
    if let Some(parent) = file(cfg).parent() {
        std::fs::create_dir_all(parent)?;
    }
    write_private(&file(cfg), &serde_json::to_vec(store)?)
}

/// Entries keyed by catalog position; unknown servers get a fresh entry.
pub(super) fn by_id(cfg: &Config, c: &Catalog) -> HashMap<Id, Entry> {
    let store = load_store(cfg, c);
    let known: HashMap<&str, &Entry> = store
        .entries
        .iter()
        .map(|e| (e.identity.as_str(), e))
        .collect();
    let mut out = HashMap::new();
    for (i, feed) in c.feeds.iter().enumerate() {
        for (j, node) in feed.nodes.iter().enumerate() {
            let id = identity(node);
            out.insert(
                [i, j],
                known
                    .get(id.as_str())
                    .map(|e| (*e).clone())
                    .unwrap_or_else(|| Entry::new(id)),
            );
        }
    }
    out
}

/// Median latency of currently healthy/slow entries, for the slow threshold.
pub(super) fn median_latency(entries: &HashMap<Id, Entry>) -> Option<u64> {
    let mut values: Vec<u64> = entries
        .values()
        .filter(|e| matches!(e.status, Status::Healthy | Status::Slow))
        .filter_map(|e| e.latency)
        .collect();
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    Some(values[values.len() / 2])
}

/// Best-effort fingerprint of the current default route (source address
/// the OS would use). A change means failures may belong to the old
/// network, so backoffs reset. Sends no traffic.
fn network_fingerprint() -> String {
    let socket = match std::net::UdpSocket::bind("0.0.0.0:0") {
        Ok(s) => s,
        Err(_) => return String::new(),
    };
    if socket.connect("8.8.8.8:80").is_err() {
        return String::new();
    }
    socket
        .local_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_default()
}

/// If the network changed since the store was written, reset backoffs.
/// Returns true when the store was modified.
pub(super) fn note_network(store: &mut Store) -> bool {
    let now = network_fingerprint();
    if now.is_empty() {
        return false;
    }
    if store.network.is_empty() {
        store.network = now;
        return true;
    }
    if store.network != now {
        store.network = now;
        for entry in &mut store.entries {
            entry.reset_backoff();
        }
        return true;
    }
    false
}

/// Wire view for the UI: status and timing only, never endpoint or secret.
pub(super) fn view(cfg: &Config, c: &Catalog) -> Vec<Value> {
    let entries = by_id(cfg, c);
    let mut ids: Vec<Id> = entries.keys().copied().collect();
    ids.sort_unstable();
    ids.into_iter()
        .map(|id| entry_view(id, &entries[&id]))
        .collect()
}
pub(super) fn entry_view(id: Id, e: &Entry) -> Value {
    json!({
        "id": id,
        "status": e.status.as_str(),
        "reason": e.reason.map(Reason::as_str),
        "last_ok": e.last_ok,
        "last_fail": e.last_fail,
        "next_test_at": e.next_test_at,
        "time": e.time,
        "ping": e.ping,
        "latency": e.latency,
        "score": e.score,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn node(name: &str, out: Value) -> Node {
        Node {
            name: name.into(),
            out,
        }
    }
    fn singbox(host: &str, port: u16) -> Node {
        node(
            "A",
            json!({"type":"shadowsocks","server":host,"server_port":port,"method":"aes-128-gcm","password":"x"}),
        )
    }
    #[test]
    fn identity_ignores_name_and_tag_but_not_spec() {
        let a = singbox("node.example", 443);
        let mut renamed = a.clone();
        renamed.name = "Totally different".into();
        renamed.out["tag"] = json!("Totally different");
        assert_eq!(identity(&a), identity(&renamed));
        assert_eq!(identity(&a).len(), 64);
        let other_port = singbox("node.example", 8443);
        assert_ne!(identity(&a), identity(&other_port));
        // Key order in the stored JSON must not matter.
        let reordered = node(
            "A",
            json!({"password":"x","method":"aes-128-gcm","server_port":443,"server":"node.example","type":"shadowsocks"}),
        );
        assert_eq!(identity(&a), identity(&reordered));
    }
    #[test]
    fn endpoint_reads_both_cores_and_flags_udp() {
        let udp = node(
            "H",
            json!({"type":"hysteria2","server":"h.example","server_port":443,"password":"x"}),
        );
        assert!(endpoint(&udp).unwrap().udp);
        let xray = node(
            "V",
            json!({"protocol":"vless","settings":{"vnext":[{"address":"v.example","port":8443,"users":[{"id":"u"}]}]},"streamSettings":{"network":"tcp","security":"tls"}}),
        );
        let ep = endpoint(&xray).unwrap();
        assert_eq!(
            (ep.host.as_str(), ep.port, ep.udp),
            ("v.example", 8443, false)
        );
    }
    #[test]
    fn status_transitions_and_suspension_thresholds() {
        let mut e = Entry::new("a".repeat(64));
        assert_eq!(e.status, Status::Unknown);
        e.record_success(50, 100, 1000, None);
        assert_eq!(e.status, Status::Healthy);
        e.record_success(50, 900, 1100, Some(200));
        assert_eq!(e.status, Status::Slow);
        // One and two full failures: unstable, not suspended.
        e.record_full_failure(Reason::Handshake, 1200, false);
        assert_eq!(e.status, Status::Unstable);
        e.record_full_failure(Reason::Timeout, 1300, false);
        assert_eq!(e.status, Status::Unstable);
        // Third consecutive: suspended with backoff.
        e.record_full_failure(Reason::Tcp, 1400, false);
        assert_eq!(e.status, Status::Suspended);
        assert!(e.next_test_at > 1400);
        assert_eq!(e.reason, Some(Reason::Tcp));
        // A success revives and clears counters.
        e.record_success(40, 80, 2000, None);
        assert_eq!(e.status, Status::Healthy);
        assert_eq!((e.full_failures, e.backoff_step, e.next_test_at), (0, 0, 0));
        // Pre-check failures need two separate rounds.
        e.record_precheck_failure(Reason::Dns, 3000, 7);
        assert_eq!(e.status, Status::Unstable);
        e.record_precheck_failure(Reason::Dns, 3010, 7);
        assert_eq!(e.status, Status::Unstable, "same round counts once");
        e.record_precheck_failure(Reason::Dns, 4000, 8);
        assert_eq!(e.status, Status::Suspended);
        // Failing again while suspended advances the backoff step.
        let step = e.backoff_step;
        e.record_precheck_failure(Reason::Tcp, 5000, 9);
        assert_eq!(e.status, Status::Suspended);
        assert!(e.backoff_step > step);
        // Refresh / network change resets backoff but keeps status.
        e.reset_backoff();
        assert_eq!((e.backoff_step, e.next_test_at), (0, 0));
        assert_eq!(e.status, Status::Suspended);
    }
    #[test]
    fn degraded_route_lowers_priority_and_suspends_after_repeats() {
        let mut e = Entry::new("d".repeat(64));
        e.record_success(40, 80, 1000, None);
        assert_eq!(e.status, Status::Healthy);
        e.record_degraded(1100);
        assert_eq!(e.status, Status::Unstable);
        assert_eq!(e.reason, Some(Reason::Timeout));
        assert_eq!(e.full_failures, 1);
        e.record_degraded(1200);
        assert_eq!(e.status, Status::Unstable);
        e.record_degraded(1300);
        assert_eq!(e.status, Status::Suspended);
        assert!(e.next_test_at > 1300);
    }
    #[test]
    fn backoff_grows_caps_and_jitters() {
        let id = "0123456789abcdef".repeat(4);
        let delays: Vec<u64> = (0..7).map(|s| backoff_delay(s, &id)).collect();
        for (step, base) in BACKOFF_SECS.iter().enumerate() {
            let d = delays[step];
            assert!(
                d >= base * 4 / 5 && d <= base * 6 / 5,
                "step {step}: {d} vs base {base}"
            );
        }
        assert!(delays[4] <= 21600 * 6 / 5 && delays[6] <= 21600 * 6 / 5);
        assert!(delays[1] > delays[0] && delays[2] > delays[1]);
    }
    #[tokio::test]
    async fn precheck_live_dead_udp_and_dns() {
        let cfg = Config::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_eq!(
            precheck(&cfg, &singbox("127.0.0.1", port)).await,
            Precheck::Passed
        );
        drop(listener);
        assert_eq!(
            precheck(&cfg, &singbox("127.0.0.1", port)).await,
            Precheck::Failed(Reason::Tcp)
        );
        let udp = node(
            "H",
            json!({"type":"tuic","server":"127.0.0.1","server_port":1,"uuid":"u","password":"x"}),
        );
        assert_eq!(precheck(&cfg, &udp).await, Precheck::Skipped);
        // An unresolvable host (possible via JSON import, which does not
        // validate hostnames) reports the DNS reason. A made-up TLD name
        // is not used: some resolvers wildcard-answer those.
        assert_eq!(
            precheck(&cfg, &singbox("-invalid-", 443)).await,
            Precheck::Failed(Reason::Dns)
        );
    }
}
