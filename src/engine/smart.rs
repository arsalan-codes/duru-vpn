//! Race isolated local SOCKS listeners. Only the winner receives application traffic.
use super::quality::{self, Record};
use super::{
    aether, auto, proton, proxy, psiphon,
    route_health::{self, RouteHealth, RouteState, Watchdog},
    status::{Phase, Snapshot, WriterGuard},
    tun, unix_now,
};
use crate::config::{AetherMode, AetherProtocol, AetherScan, BackendKind, Config};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    future::Future,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, watch},
    task::JoinSet,
    time::{Instant, sleep, timeout},
};

type History = BTreeMap<String, Record>;
fn record(h: &mut History, name: &str, score: Option<f64>) {
    h.entry(name.into()).or_default().observe(score, unix_now());
}
fn save(path: &Path, history: &History) {
    if let Ok(data) = serde_json::to_vec(history) {
        let _ = psiphon::write_private(path, &data);
    }
}
/// Hard cap on one Auto race. Was 208s; with the winner kept warm
/// under TUN (no second bootstrap) a longer race only delays the
/// honest "no verified route" error.
const RACE_DEADLINE: Duration = Duration::from_secs(150);
/// Cap on the legacy Linux fallback that re-bootstraps the winner
/// under TUN (see `keep_winner_under_tun`); previously unbounded.
const REBOOTSTRAP_DEADLINE: Duration = Duration::from_secs(240);

/// Race deadline after a candidate verifies: a short tie-break window,
/// never past the hard cap.
fn verified_until(started: Instant, now: Instant, window: Duration) -> Instant {
    (started + RACE_DEADLINE).min(now + window)
}

/// Whether the race winner can stay warm while TUN is installed
/// around it, relaying public SOCKS -> winner like the local-proxy
/// path. The winner ran with `tun.enabled = false`, so its own
/// outbound sockets must bypass the tunnel by some other means:
/// Windows bypasses every engine process by name in the sing-box
/// front-end (in-process Tor, PT helpers and all sidecars), and on
/// Linux a front-end parked before the race made every candidate
/// configure its SO_MARK bypass (`tun::parked` checks at engine
/// start). Linux with no parked front-end (first connect, kill
/// switch off) has neither: installing TUN around the warm winner
/// would capture its new outbound connections and loop them into
/// itself, so that case keeps the capped re-bootstrap fallback.
fn keep_winner_under_tun(tun_enabled: bool, windows: bool, parked_during_race: bool) -> bool {
    !tun_enabled || windows || parked_during_race
}

/// Human-readable race progress for the status file's `auto_route`
/// and the log: who is still trying, who already verified.
fn progress_text(still_trying: &[String], verified: &[String]) -> String {
    let mut text = format!("trying: {}", still_trying.join(", "));
    if !verified.is_empty() {
        text.push_str(&format!("; verified: {}", verified.join(", ")));
    }
    text
}

#[derive(Debug)]
struct Checks {
    samples: Vec<f64>,
    missed: usize,
}
impl Checks {
    fn window(&self, raw: f64) -> Duration {
        // A fast, consistent first result needs less tie-breaking time.
        Duration::from_millis(if self.missed > 0 {
            6000
        } else {
            (350. + raw * 2.).clamp(650., 5000.) as u64
        })
    }
}
#[cfg(test)]
fn cost(samples: &[f64], startup: f64, prior: Option<&Record>) -> f64 {
    let raw = quality::live(samples, startup, 0);
    prior.map_or(raw, |r| r.estimate(raw, unix_now()))
}

struct Route {
    name: String,
    cfg: Config,
}
fn candidates(cfg: &Config) -> Vec<Route> {
    use BackendKind::*;
    let mut routes = vec![Route {
        name: "tor".into(),
        cfg: cfg.clone(),
    }];
    let mut add = |kind: BackendKind, name: &str| {
        let mut c = cfg.clone();
        c.engine.backend = kind;
        c.auto_select_servers = matches!(kind, Subscription | Xray | SingBox);
        routes.push(Route {
            name: name.into(),
            cfg: c,
        });
    };
    // Gate every sidecar candidate on its binary actually existing, so
    // Auto never spawns a missing core (e.g. Psiphon/Proton/Aether or a
    // proxy core that this platform's bundle does not ship).
    if psiphon::profile_exists(cfg) && psiphon::find_binary(cfg).is_ok() {
        add(Psiphon, "psiphon");
    }
    if proton::check_profile(cfg).is_ok() && aether::find_binary(cfg).is_ok() {
        add(Proton, "proton");
    }
    // Lantern is a full Auto candidate too (it was standalone/chain
    // only): gate on its binary, TUN support for this platform, and a
    // cached Smart Location profile. A cold Lantern first run can spend
    // minutes fetching its config and slows/overshadows every other
    // candidate in the race; standalone or chain Lantern warms it.
    if proxy::binary(BackendKind::Lantern).is_ok()
        && proxy::lantern_tun_supported(cfg.tun.enabled, cfg!(windows))
        && proxy::lantern_warm(cfg)
    {
        add(Lantern, "lantern");
    }
    for &kind in proxy::catalog_kinds(cfg) {
        if proxy::configured(cfg, kind) && proxy::binary(kind).is_ok() {
            add(kind, kind.as_str());
        }
    }
    if aether::find_binary(cfg).is_ok() {
        let mut modes = vec![
            (AetherProtocol::Masque, false),
            (AetherProtocol::Masque, true),
            (AetherProtocol::Wg, false),
        ];
        if !matches!(
            cfg.engine.aether_protocol,
            AetherProtocol::Masque | AetherProtocol::Wg
        ) {
            modes.push((cfg.engine.aether_protocol, false));
        }
        for (protocol, h2) in modes {
            let mut c = cfg.clone();
            let name = format!(
                "aether-{}",
                match protocol {
                    AetherProtocol::Masque if h2 => "h2",
                    AetherProtocol::Masque => "h3",
                    other => other.as_str(),
                }
            );
            c.paths.data_dir = cfg.paths.data_dir.join("auto").join(&name);
            c.engine.backend = Aether;
            c.engine.aether_mode = AetherMode::Aether;
            c.engine.aether_protocol = protocol;
            c.engine.aether_h2 = h2;
            c.engine.aether_fragment = h2 && cfg.engine.aether_fragment;
            c.engine.aether_scan = if h2 {
                AetherScan::Balanced
            } else if protocol == AetherProtocol::Wg {
                AetherScan::Verified
            } else {
                AetherScan::Turbo
            };
            c.engine.aether_quick_reconnect = true;
            routes.push(Route { name, cfg: c });
        }
    }
    routes
}

pub(super) fn eligible(cfg: &Config) -> bool {
    // Never relax explicit Tor or SOCKS authentication requirements.
    !auto::pinned_bridge(cfg)
        && cfg.socks.listen.ip() == Ipv4Addr::LOCALHOST
        && cfg.socks.listen.port() != 0
        && !cfg.socks.allow_non_loopback
        && cfg.socks.password.is_none()
        && cfg.socks.password_file.is_none()
}

fn snapshot(path: &Path, addr: SocketAddr) -> Option<Snapshot> {
    let s: Snapshot = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (s.pid == std::process::id()
        && s.socks == addr.to_string()
        && unix_now().saturating_sub(s.updated_at) < 6)
        .then_some(s)
}

pub(super) fn client(addr: SocketAddr) -> Result<reqwest::Client> {
    client_with_timeout(addr, Duration::from_secs(6))
}

pub(super) fn client_with_timeout(
    addr: SocketAddr,
    timeout: Duration,
) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .proxy(reqwest::Proxy::all(format!("socks5h://{addr}"))?)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .pool_max_idle_per_host(0)
        .build()?)
}
pub(super) async fn transfer(c: &reqwest::Client, url: &str) -> Result<(f64, f64, usize)> {
    let start = Instant::now();
    let mut r = c.get(url).send().await?;
    ensure!(r.status().is_success(), "Unsuccessful route check");
    let first = start.elapsed().as_secs_f64() * 1000.;
    let mut bytes = 0;
    while let Some(chunk) = r.chunk().await? {
        bytes += chunk.len();
        if bytes >= 32768 {
            break;
        }
    }
    ensure!(bytes > 0, "Empty check response");
    Ok((
        first,
        start.elapsed().as_secs_f64() * 1000.,
        bytes.min(32768),
    ))
}

pub(super) async fn sample(c: &reqwest::Client, url: &str) -> Result<f64> {
    let (_, total, bytes) = transfer(c, url).await?;
    Ok(total + if bytes < 32768 { 90. } else { 0. })
}
pub(super) const TEST: &str = "https://speed.cloudflare.com/__down?bytes=32768";
pub(super) const BACKUP: &str = "https://example.com/";
async fn measure(path: &Path, addr: SocketAddr) -> Result<Checks> {
    loop {
        if let Some(state) = snapshot(path, addr) {
            if state.bootstrap_ready {
                break;
            }
            // The status writer already applies a sustained-blockage grace
            // period. Do not spend the rest of the race on a blocked exit.
            if state.blocked && !state.paused {
                bail!("Route blocked: {}", state.blocked_reason.as_deref().unwrap_or("bootstrap stalled"));
            }
        }
        sleep(Duration::from_millis(120)).await;
    }
    // During desktop Pause the candidate SOCKS ports relay direct, so a
    // measurement would score the direct path, not the route. Refuse
    // to measure rather than record a false success.
    if super::pause::is_paused() {
        bail!("desktop Pause is engaged; route measurement would be direct");
    }
    let c = client(addr)?;
    let checks = verify_samples(|url| sample(&c, url)).await?;
    if super::pause::is_paused() {
        bail!("desktop Pause engaged during route measurement");
    }
    Ok(checks)
}

// Repeat the first successful origin immediately while the other socket is
// still in flight. Once two responses are verified, give a slow peer a
// bounded grace period and count a missing result as loss.
async fn verify_samples<F: Future<Output = Result<f64>>>(
    check: impl Fn(&'static str) -> F,
) -> Result<Checks> {
    let a = check(TEST);
    let b = check(BACKUP);
    tokio::pin!(a, b);
    let (first, origin, mut other, fallback) = tokio::select! {
        r = &mut a => (r, TEST, b, BACKUP),
        r = &mut b => (r, BACKUP, a, TEST),
    };
    let mut samples = Vec::with_capacity(3);
    if let Ok(ms) = first {
        samples.push(ms);
        let repeat = check(origin);
        tokio::pin!(repeat);
        let (second, remaining) = tokio::select! {
            r = &mut repeat => (r, other),
            r = &mut other => (r, repeat),
        };
        if let Ok(value) = second {
            samples.push(value);
            let budget = Duration::from_millis((ms.max(value) * 2.).clamp(600., 2000.) as u64);
            if let Ok(Ok(value)) = timeout(budget, remaining).await {
                samples.push(value);
            }
        } else {
            samples.extend(remaining.await);
        }
    } else {
        samples.push(other.await.context("Neither exit check succeeded")?);
        samples.extend(check(fallback).await);
    }
    ensure!(samples.len() >= 2, "Unable to verify two exit responses");
    Ok(Checks {
        missed: 3 - samples.len(),
        samples,
    })
}
struct Candidate {
    route: Route,
    addr: SocketAddr,
    path: std::path::PathBuf,
    cancel: watch::Sender<bool>,
}
struct Race {
    entries: Vec<Candidate>,
    tasks: JoinSet<usize>,
    rx: mpsc::Receiver<(usize, Checks)>,
    /// Shared with the status writer in `run`: names still trying /
    /// already verified, so "connecting" is never a black box.
    progress: Arc<Mutex<String>>,
}
impl Race {
    async fn launch(cfg: &Config, progress: Arc<Mutex<String>>) -> Result<Self> {
        let dir = cfg.paths.data_dir.join("auto");
        std::fs::create_dir_all(&dir)?;
        let (tx, rx) = mpsc::channel(16);
        let mut tasks = JoinSet::new();
        let mut entries = Vec::new();
        let mut ports = Vec::new();
        for route in candidates(cfg) {
            let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
            let addr = listener.local_addr()?;
            ports.push(listener);
            let path = dir.join(format!("{}.status.json", route.name));
            if path.try_exists()? {
                std::fs::remove_file(&path)?;
            }
            let (cancel, _) = watch::channel(false);
            entries.push(Candidate {
                route,
                addr,
                path,
                cancel,
            });
        }
        drop(ports);
        tracing::info!(
            stage = "race_start",
            candidates = entries
                .iter()
                .map(|entry| entry.route.name.as_str())
                .collect::<Vec<_>>()
                .join(","),
            tun_enabled = cfg.tun.enabled,
            parked_tun = tun::parked(cfg),
            deadline_ms = RACE_DEADLINE.as_millis() as u64,
            "connect stage"
        );
        for (id, entry) in entries.iter().enumerate() {
            let mut trial = entry.route.cfg.clone();
            trial.tun.enabled = false;
            trial.socks.listen = entry.addr;
            trial.status.path = entry.path.clone();
            trial.status.interval_s = 1;
            let mut stop = entry.cancel.subscribe();
            let failed = entry.cancel.clone();
            let tx = tx.clone();
            tasks.spawn(async move {
                let run = super::run_engine(trial.clone(), async move {
                    let _ = stop.wait_for(|b| *b).await;
                });
                tokio::pin!(run);
                tokio::select! {
                    _ = &mut run => {}
                    result = measure(&trial.status.path, trial.socks.listen) => {
                        if let Ok(values) = result {
                            let _ = tx.send((id, values)).await;
                        } else {
                            failed.send_replace(true);
                        }
                        let _ = run.await;
                    }
                }
                id
            });
        }
        Ok(Self {
            entries,
            tasks,
            rx,
            progress,
        })
    }

    fn publish_progress(&self, dead: &[bool], verified: &[String]) {
        let still: Vec<String> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(i, entry)| !dead[*i] && !verified.contains(&entry.route.name))
            .map(|(_, entry)| entry.route.name.clone())
            .collect();
        if let Ok(mut progress) = self.progress.lock() {
            *progress = progress_text(&still, verified);
        }
    }

    async fn choose(&mut self, history: &mut History) -> Result<usize> {
        let started = Instant::now();
        let mut until = started + RACE_DEADLINE;
        let mut scores = BTreeMap::new();
        let mut done = 0;
        let mut dead = vec![false; self.entries.len()];
        let mut verified: Vec<String> = Vec::new();
        self.publish_progress(&dead, &verified);
        loop {
            if done >= self.entries.len() || self.tasks.is_empty() || Instant::now() >= until {
                break;
            }
            tokio::select! {
                _ = tokio::time::sleep_until(until) => break,
                // Periodic progress so a long race names who it is
                // still waiting on, in the log and the status file.
                _ = sleep(Duration::from_secs(5)) => {
                    self.publish_progress(&dead, &verified);
                    tracing::info!(
                        stage = "race_progress",
                        progress = %self.progress.lock().map(|p| p.clone()).unwrap_or_default(),
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "connect stage"
                    );
                }
                Some(result) = self.tasks.join_next(), if !self.tasks.is_empty() => {
                    let Ok(i) = result else {
                        done += 1;
                        continue;
                    };
                    dead[i] = true;
                    verified.retain(|name| name != &self.entries[i].route.name);
                    if scores.remove(&i).is_none() {
                        done += 1;
                    }
                    record(history, &self.entries[i].route.name, None);
                    if scores.is_empty() {
                        // Back to the full cap, never past it.
                        until = started + RACE_DEADLINE;
                    }
                    self.publish_progress(&dead, &verified);
                    tracing::info!(
                        stage = "candidate_failed",
                        route = %self.entries[i].route.name,
                        progress = %self.progress.lock().map(|p| p.clone()).unwrap_or_default(),
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "connect stage"
                    );
                }
                Some((i, values)) = self.rx.recv() => {
                    if dead[i] { continue; }
                    let name = self.entries[i].route.name.clone();
                    let startup = started.elapsed().as_secs_f64() * 1000.;
                    let raw = quality::live(&values.samples, startup, values.missed);
                    let score = history.get(&name).map_or(raw, |r| r.estimate(raw, unix_now()));
                    record(history, &name, Some(raw));
                    let first = verified.is_empty();
                    verified.push(name.clone());
                    self.publish_progress(&dead, &verified);
                    tracing::info!(
                        stage = if first { "first_verified" } else { "verified" },
                        route = %name,
                        score_ms = score as u64,
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "connect stage"
                    );
                    // Prefer a stable route over the first listener to open,
                    // without making fast networks wait for blocked transports.
                    until = until.min(verified_until(started, Instant::now(), values.window(score)));
                    scores.insert(i, score);
                    done += 1;
                }
                else => break,
            }
        }
        let winner = scores
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        match winner {
            Some(i) => {
                tracing::info!(
                    stage = "winner",
                    route = %self.entries[i].route.name,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "connect stage"
                );
                Ok(i)
            }
            None => {
                tracing::warn!(
                    stage = "race_failed",
                    progress = %self.progress.lock().map(|p| p.clone()).unwrap_or_default(),
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "connect stage"
                );
                Err(anyhow::anyhow!(
                    "No verified route within {}s. Check connectivity or choose a specific engine.",
                    RACE_DEADLINE.as_secs()
                ))
            }
        }
    }
    fn cancel_except(&self, keep: Option<usize>) {
        for (i, c) in self.entries.iter().enumerate() {
            if Some(i) != keep {
                c.cancel.send_replace(true);
            }
        }
    }
    async fn close(&mut self) {
        self.cancel_except(None);
        if timeout(Duration::from_secs(3), async {
            while self.tasks.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            self.tasks.shutdown().await;
        }
    }
}

async fn relay(listener: &TcpListener, target: SocketAddr) -> Result<()> {
    // The Auto winner relay is a SOCKS entry point, so desktop Pause
    // switches it to direct relaying like every other front relay.
    super::pause::serve_front_ref(listener, target, super::pause::receiver()).await
}
// Request durations differ by origin and response size. Keep separate
// baselines to avoid treating every transfer check as a latency spike.
#[derive(Default)]
struct Timing {
    mean: f64,
    variation: f64,
}
impl Timing {
    fn slow(&mut self, ms: f64) -> bool {
        if self.mean == 0. {
            self.mean = ms;
            self.variation = ms / 2.;
            return ms > 1500.;
        }
        let spike = ms > self.mean + (4. * self.variation).max(200.);
        let deviation = (ms - self.mean).abs();
        self.variation += (deviation - self.variation) / 4.;
        self.mean += (ms - self.mean) / 8.;
        spike || ms > 1500. || self.variation > self.mean.max(400.) * 0.6
    }
}

#[derive(Default)]
struct Health {
    timing: [Timing; 2],
    stable: u8,
    failures: u8,
}

impl Health {
    // Only a miss at both independent origins counts as a route failure.
    fn interval(&mut self, reading: Option<(usize, f64)>) -> Result<u64> {
        let Some((origin, ms)) = reading else {
            self.stable = 0;
            self.failures += 1;
            return match self.failures {
                1 => Ok(10),
                2 => Ok(6),
                _ => bail!("Repeated failure of both exit checks"),
            };
        };
        self.failures = 0;
        if self.timing[origin].slow(ms) {
            self.stable = 0;
            return Ok(20);
        }
        self.stable = (self.stable + 1).min(3);
        Ok(30 + u64::from(self.stable) * 15)
    }
}

async fn health(addr: SocketAddr, name: &str, history: &mut History, path: &Path) -> Result<()> {
    let c = client(addr)?;
    let mut health = Health::default();
    let mut watchdog = Watchdog::new(unix_now());
    let mut interval = 30;
    let origins = [BACKUP, TEST];
    let mut count = 0u64;
    loop {
        count += 1;
        sleep(Duration::from_secs(interval)).await;
        // Desktop Pause relays direct on purpose; probing then would
        // score the direct path (or a cut session) as the route. Skip
        // without recording a failure or a sample.
        if super::pause::is_paused() {
            continue;
        }
        let first = usize::from(count.is_multiple_of(4));
        let reading = match sample(&c, origins[first]).await {
            Ok(ms) => Some((first, ms)),
            Err(_) => sample(&c, origins[1 - first])
                .await
                .ok()
                .map(|ms| (1 - first, ms)),
        };
        if super::pause::is_paused() {
            continue;
        }
        let route = match reading {
            Some((_, ms)) => Ok(ms.round().max(1.0) as u64),
            None => Err(()),
        };
        let route = watchdog.observe(unix_now(), route);
        route_health::set(route.clone());
        interval = health.interval(reading)?;
        let value = reading.map(|(origin, ms)| ms + if origin == first { 0. } else { 250. });
        record(history, name, value);
        if value.is_none() || count.is_multiple_of(4) {
            save(path, history);
        }
        if matches!(route.state, RouteState::Degraded | RouteState::Down) {
            bail!(
                "Route {} on {name}; checking a faster alternative",
                route.state.as_str()
            );
        }
    }
}

/// Status published while the race runs: coarse state stays
/// "bootstrapping", `auto_route` names the candidates still trying,
/// and the TUN fields reflect the parked front-end honestly.
fn race_snapshot(cfg: &Config, progress: &str, started_at: u64) -> Snapshot {
    let tun_active = cfg.tun.enabled && tun::parked(cfg) && !super::pause::is_paused();
    Snapshot {
        version: env!("CARGO_PKG_VERSION").into(),
        pid: std::process::id(),
        running: true,
        state: "bootstrapping".into(),
        phase: Phase::Bootstrapping,
        started_at,
        updated_at: unix_now(),
        bootstrap_fraction: 0.,
        bootstrap_ready: false,
        paused: super::pause::is_paused(),
        blocked: false,
        blocked_reason: None,
        mode: cfg.tor.connect_mode,
        backend: cfg.engine.backend.as_str().into(),
        auto_route: Some(progress.to_owned()),
        aether_mode: None,
        lanes: cfg.tor.lanes,
        socks: cfg.socks.listen.to_string(),
        bridges: Default::default(),
        tun: super::status::TunStatus {
            enabled: cfg.tun.enabled,
            active: tun_active,
            name: if cfg.tun.enabled {
                cfg.tun.name.clone()
            } else {
                String::new()
            },
            kill_switch: tun_active && cfg.tun.kill_switch,
            dns: if cfg.tun.enabled {
                cfg.tun.dns.as_str().to_owned()
            } else {
                String::new()
            },
        },
        route_health: None,
    }
}

/// Keep the verified winner warm and relay the public SOCKS port to
/// it — the Android/local-proxy behaviour, now also under desktop
/// TUN when `keep_winner_under_tun` allows it. The TUN front-end is
/// installed (or the parked one reused) against the *public* port,
/// so system traffic flows TUN -> public relay -> warm winner with
/// no second bootstrap. Pause stops/restarts the front-end via
/// `PausableTun` and switches the relay direct, exactly as in
/// local-proxy mode; the health monitor probes the winner directly.
#[allow(clippy::too_many_arguments)]
async fn keep(
    race: &mut Race,
    i: usize,
    cfg: &Config,
    listener: &TcpListener,
    history: &mut History,
    history_path: &Path,
    install_tun: bool,
    run_started: Instant,
    ready_flag: &AtomicBool,
    shutdown: impl Future<Output = ()> + Unpin,
) -> Result<()> {
    race.cancel_except(Some(i));
    let entry = &race.entries[i];
    let addr = entry.addr;
    let path = entry.path.clone();
    let public = cfg.socks.listen;
    let name = entry.route.name.clone();
    let tun_active = Arc::new(AtomicBool::new(false));
    let writer_tun_active = tun_active.clone();
    let tun_cfg = cfg.clone();
    let _guard = WriterGuard::spawn(&cfg.status.path, |publisher| async move {
        loop {
            if let Some(mut s) = snapshot(&path, addr) {
                s.socks = public.to_string();
                s.auto_route = Some(name.clone());
                let active = writer_tun_active.load(Ordering::Acquire);
                let paused = super::pause::is_paused();
                s.paused = paused;
                // In TUN mode "ready" means the front-end is up too,
                // not just the winner; while paused the system is
                // direct on purpose and ready stays latched.
                let ready = s.bootstrap_ready && (!install_tun || active || paused);
                s.bootstrap_ready = ready;
                s.state = if ready { "ready" } else { "bootstrapping" }.into();
                s.phase = if ready {
                    Phase::Connected
                } else if install_tun {
                    Phase::InstallingTun
                } else {
                    Phase::Bootstrapping
                };
                s.tun.enabled = tun_cfg.tun.enabled;
                s.tun.active = active && !paused;
                s.tun.name = if tun_cfg.tun.enabled {
                    tun_cfg.tun.name.clone()
                } else {
                    String::new()
                };
                s.tun.kill_switch = s.tun.active && tun_cfg.tun.kill_switch;
                s.tun.dns = if tun_cfg.tun.enabled {
                    tun_cfg.tun.dns.as_str().to_owned()
                } else {
                    String::new()
                };
                // Winner health comes from the process-wide watchdog the
                // active route's monitor updates, never from a stale
                // per-candidate status file.
                s.route_health = route_health::current();
                let _ = publisher.write(&s);
            }
            sleep(Duration::from_millis(500)).await;
        }
    });
    tokio::pin!(shutdown);
    // Eligible Smart configs carry no SOCKS password, so the
    // front-end forwards to the public relay unauthenticated, like
    // the parked pre-install in connectivity.
    let mut pausable_tun =
        install_tun.then(|| tun::PausableTun::new(cfg.clone(), public, None, tun_active.clone()));
    if let Some(front_end) = pausable_tun.as_mut() {
        let stage_started = Instant::now();
        super::status::set_phase(Phase::InstallingTun);
        tracing::info!(
            stage = "tun_install_start",
            route = %entry.route.name,
            parked_tun = tun::parked(cfg),
            elapsed_ms = run_started.elapsed().as_millis() as u64,
            "connect stage"
        );
        let started = tokio::select! {
            biased;
            _ = &mut shutdown => None,
            started = front_end.start_initial() => Some(started),
        };
        let Some(started) = started else {
            if let Some(front_end) = pausable_tun.take() {
                front_end.release().await;
            }
            return Ok(());
        };
        if let Err(error) = started {
            tracing::warn!(
                %error,
                stage = "tun_install_failed",
                route = %entry.route.name,
                elapsed_ms = stage_started.elapsed().as_millis() as u64,
                "connect stage"
            );
            // tun::start recorded the exact tun_error; retrying
            // phase publishes it as settled tun_state=failed.
            super::status::set_phase(Phase::Retrying);
            if let Some(front_end) = pausable_tun.take() {
                front_end.release().await;
            }
            return Err(
                error.context("the Auto winner verified but the TUN front-end could not start")
            );
        }
        tracing::info!(
            stage = "tun_ready",
            route = %entry.route.name,
            tun_active = tun_active.load(Ordering::Acquire),
            paused = super::pause::is_paused(),
            elapsed_ms = stage_started.elapsed().as_millis() as u64,
            total_elapsed_ms = run_started.elapsed().as_millis() as u64,
            "connect stage"
        );
    }
    ready_flag.store(true, Ordering::Release);
    route_health::set(RouteHealth::healthy(unix_now()));
    super::status::set_phase(Phase::Connected);
    tracing::info!(
        stage = "ready",
        route = %entry.route.name,
        tun_enabled = cfg.tun.enabled,
        elapsed_ms = run_started.elapsed().as_millis() as u64,
        "connect stage"
    );
    let outcome = tokio::select! {
        biased;
        _ = &mut shutdown => Ok(()),
        result = relay(listener, addr) => result,
        result = health(addr, &entry.route.name, history, history_path) => result,
        exit = async {
            match pausable_tun.as_mut() {
                Some(front_end) => front_end.run().await,
                None => std::future::pending().await,
            }
        } => match exit {
            Ok(()) => Err(anyhow::anyhow!("the TUN forwarder stopped unexpectedly")),
            Err(error) => Err(error),
        },
        _ = async {
            while let Some(done) = race.tasks.join_next().await {
                if done.is_ok_and(|id| id == i) { break; }
            }
        } => bail!("Selected route stopped"),
    };
    if let Some(front_end) = pausable_tun.take() {
        // Park for the next attempt/reselection; connectivity stops
        // it at session end and the Pause guard stops it while
        // paused, so routes never outlive the connect intent.
        front_end.release().await;
        tracing::info!(
            stage = "tun_released",
            route = %entry.route.name,
            parked_tun = tun::parked(cfg),
            elapsed_ms = run_started.elapsed().as_millis() as u64,
            "connect stage"
        );
    }
    outcome
}

pub(super) async fn run(
    cfg: Config,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    super::install_crypto_provider();
    if cfg.tun.enabled && !super::tun::has_net_admin() {
        bail!("{}", super::tun::admin_required_message());
    }
    let mut listener = None;
    let _lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(cfg.paths.data_dir.join("auto.lock"))?;
    _lock
        .try_lock()
        .context("Automatic routing is already running")?;
    let history_path = cfg.paths.data_dir.join("auto-scores.json");
    let mut history: History = std::fs::read(&history_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut shutdown = Box::pin(shutdown);
    let run_started = Instant::now();
    let started_at = unix_now();
    let mut retries = 0;
    loop {
        route_health::clear();
        if listener.is_none() {
            listener = Some(
                TcpListener::bind(cfg.socks.listen)
                    .await
                    .context("Auto proxy port is in use")?,
            );
        }
        // Sampled before launch: candidates configure their TUN
        // bypass from the parked front-end at engine start, so this
        // decides whether the winner may stay warm under TUN.
        let parked_during_race = tun::parked(&cfg);
        let progress = Arc::new(Mutex::new("trying: ".to_owned()));
        let writer_progress = progress.clone();
        let writer_cfg = cfg.clone();
        let race_writer = WriterGuard::spawn(&cfg.status.path, |publisher| async move {
            loop {
                let text = writer_progress
                    .lock()
                    .map(|progress| progress.clone())
                    .unwrap_or_default();
                let _ = publisher.write(&race_snapshot(&writer_cfg, &text, started_at));
                sleep(Duration::from_millis(500)).await;
            }
        });
        let mut race = Race::launch(&cfg, progress).await?;
        let decision = tokio::select! {
            biased;
            _ = &mut shutdown => {
                drop(race_writer);
                race.close().await;
                return Ok(());
            }
            r = race.choose(&mut history) => r,
        };
        save(&history_path, &history);
        // The winner's own status writer takes over from here.
        drop(race_writer);
        let i = match decision {
            Ok(i) => i,
            Err(e) => {
                race.close().await;
                return Err(e);
            }
        };
        let name = race.entries[i].route.name.clone();
        tracing::info!(
            stage = "selected",
            route = %name,
            retry = retries,
            tun_enabled = cfg.tun.enabled,
            parked_tun = parked_during_race,
            elapsed_ms = run_started.elapsed().as_millis() as u64,
            "connect stage"
        );
        let selected_at = Instant::now();
        let ready_flag = AtomicBool::new(false);
        let outcome = if cfg.tun.enabled
            && !keep_winner_under_tun(true, cfg!(windows), parked_during_race)
        {
            // Linux, first connect, kill switch off: the warm winner
            // has no SO_MARK bypass, so TUN cannot be installed
            // around it without looping its outbound traffic into
            // itself. Re-bootstrap the winner with TUN enabled (the
            // old path), but capped and phase-surfaced instead of
            // hanging in "connecting" while it redoes the work.
            tracing::warn!(
                stage = "tun_fallback_rebootstrap",
                route = %name,
                deadline_ms = REBOOTSTRAP_DEADLINE.as_millis() as u64,
                elapsed_ms = run_started.elapsed().as_millis() as u64,
                "no parked TUN during the race; winner must re-bootstrap under TUN"
            );
            race.close().await;
            drop(listener.take());
            let mut winner = race.entries[i].route.cfg.clone();
            winner.auto_route = Some(name.clone());
            let (stop, cancelled) = tokio::sync::oneshot::channel::<()>();
            let mut stop = Some(stop);
            let run = super::run_engine(winner, async move {
                let _ = cancelled.await;
            });
            tokio::pin!(run);
            let ready_wait = async {
                while !snapshot(&cfg.status.path, cfg.socks.listen)
                    .is_some_and(|s| s.bootstrap_ready)
                {
                    sleep(Duration::from_millis(500)).await;
                }
            };
            let phase = tokio::select! {
                biased;
                _ = &mut shutdown => {
                    if let Some(stop) = stop.take() { let _ = stop.send(()); }
                    return run.await;
                }
                r = &mut run => Some(r),
                waited = timeout(REBOOTSTRAP_DEADLINE, ready_wait) => match waited {
                    Ok(()) => None,
                    Err(_) => {
                        if let Some(stop) = stop.take() { let _ = stop.send(()); }
                        let _ = run.as_mut().await;
                        Some(Err(anyhow::anyhow!(
                            "Auto winner {} did not become ready under TUN within {}s",
                            name.clone(),
                            REBOOTSTRAP_DEADLINE.as_secs()
                        )))
                    }
                },
            };
            match phase {
                Some(result) => result,
                None => {
                    ready_flag.store(true, Ordering::Release);
                    route_health::set(RouteHealth::healthy(unix_now()));
                    tracing::info!(
                        stage = "tun_ready",
                        route = %name,
                        elapsed_ms = run_started.elapsed().as_millis() as u64,
                        "connect stage"
                    );
                    tokio::select! {
                        biased;
                        _ = &mut shutdown => {
                            if let Some(stop) = stop.take() { let _ = stop.send(()); }
                            return run.await;
                        }
                        r = &mut run => r,
                        error = health(cfg.socks.listen, &name, &mut history, &history_path) => {
                            if let Some(stop) = stop.take() { let _ = stop.send(()); }
                            let _ = run.await;
                            error
                        }
                    }
                }
            }
        } else {
            // Local proxy, Windows TUN, or TUN with a parked
            // front-end during the race: keep the winner warm and
            // relay public -> winner, installing/reusing TUN against
            // the public port when TUN is on. No second bootstrap.
            let public = listener.as_ref().context("Auto listener closed")?;
            let result = keep(
                &mut race,
                i,
                &cfg,
                public,
                &mut history,
                &history_path,
                cfg.tun.enabled,
                run_started,
                &ready_flag,
                &mut shutdown,
            )
            .await;
            race.close().await;
            result
        };
        if outcome.is_err() {
            history.entry(name.clone()).or_default().lost(unix_now());
        }
        save(&history_path, &history);
        // A brief outage hours ago must not consume today's recovery
        // budget — but only a selection that actually reached ready
        // earns the reset; a long never-ready re-bootstrap must not.
        if ready_flag.load(Ordering::Acquire) && selected_at.elapsed() >= Duration::from_secs(600) {
            retries = 0;
        }
        if outcome.is_ok() || retries >= 2 {
            return outcome;
        }
        retries += 1;
        tracing::warn!(
            stage = "smart_retry",
            route = %name,
            retry = retries,
            reached_ready = ready_flag.load(Ordering::Acquire),
            elapsed_ms = run_started.elapsed().as_millis() as u64,
            "Auto route lost, checking alternatives"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpStream;
    #[test]
    fn health_tracks_origins_independently_and_checks_spikes_sooner() {
        let mut h = Health::default();
        for _ in 0..10 {
            h.interval(Some((0, 100.))).unwrap();
        }
        assert_eq!(h.interval(Some((1, 900.))).unwrap(), 75);
        assert_eq!(h.interval(Some((0, 100.))).unwrap(), 75);
        assert_eq!(h.interval(Some((0, 900.))).unwrap(), 20);
        assert!(h.interval(Some((0, 100.))).is_ok());
    }
    #[test]
    fn a_single_working_origin_breaks_the_failure_streak() {
        let mut h = Health::default();
        assert_eq!(h.interval(None).unwrap(), 10);
        assert_eq!(h.interval(None).unwrap(), 6);
        assert!(h.interval(Some((1, 2500.))).is_ok());
        assert_eq!(h.interval(None).unwrap(), 10);
        assert_eq!(h.interval(None).unwrap(), 6);
        assert!(h.interval(None).is_err());
    }
    #[tokio::test]
    async fn only_configured_engines_and_independent_aether_profiles() {
        let mut cfg = Config::default();
        cfg.paths.data_dir =
            std::env::temp_dir().join(format!("duru-vpn-routes-{}", std::process::id()));
        cfg.engine.aether_binary = Some(std::env::current_exe().unwrap());
        // Candidates are gated on their sidecar binary existing; point
        // Psiphon at a real executable so it is included deterministically.
        cfg.engine.psiphon_binary = Some(std::env::current_exe().unwrap());
        let names = |cfg: &Config| {
            candidates(cfg)
                .into_iter()
                .map(|r| r.name)
                .collect::<Vec<_>>()
        };
        let before = names(&cfg);
        for route in ["tor", "psiphon", "aether-h2", "aether-h3", "aether-wg"] {
            assert!(before.contains(&route.to_string()));
        }
        for kind in ["sing-box", "xray"] {
            assert!(!before.contains(&kind.to_string()));
            proxy::manage(
                cfg.clone(),
                kind,
                "add",
                "trojan://demo@example.org:443".into(),
                [0, 0],
            )
            .await
            .unwrap();
            // Included only when the core binary exists on this machine;
            // Auto must never spawn a missing core.
            let core = if kind == "xray" {
                BackendKind::Xray
            } else {
                BackendKind::SingBox
            };
            assert_eq!(
                names(&cfg).contains(&kind.to_string()),
                proxy::binary(core).is_ok(),
                "{kind} candidate must track core binary presence"
            );
        }
        assert!(!before.contains(&"proton".to_string()));
        let mut dirs = std::collections::BTreeSet::new();
        for r in candidates(&cfg)
            .into_iter()
            .filter(|r| r.cfg.engine.backend == BackendKind::Aether)
        {
            assert!(dirs.insert(r.cfg.paths.data_dir));
        }
        std::fs::remove_dir_all(cfg.paths.data_dir).unwrap();
    }
    #[test]
    fn auto_never_candidates_a_missing_sidecar_binary() {
        let mut cfg = Config::default();
        cfg.paths.data_dir =
            std::env::temp_dir().join(format!("duru-vpn-nobin-{}", std::process::id()));
        cfg.engine.psiphon_binary = Some("/nonexistent/duru-vpn-psiphon.exe".into());
        cfg.engine.aether_binary = Some("/nonexistent/aether.exe".into());
        let names: Vec<String> = candidates(&cfg).into_iter().map(|r| r.name).collect();
        assert!(names.contains(&"tor".to_string()));
        assert!(!names.contains(&"psiphon".to_string()));
        assert!(!names.iter().any(|name| name.starts_with("aether")));
        assert!(!names.contains(&"proton".to_string()));
    }
    #[tokio::test]
    async fn sample_uses_socks_remote_dns_and_reads_payload() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mock = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let c = client(mock.local_addr().unwrap()).unwrap();
        let server = tokio::spawn(async move {
            let (mut s, _) = mock.accept().await.unwrap();
            let mut buf = [0; 512];
            s.read_exact(&mut buf[..3]).await.unwrap();
            s.write_all(&[5, 0]).await.unwrap();
            s.read_exact(&mut buf[..5]).await.unwrap();
            assert_eq!(buf[3], 3);
            let len = buf[4] as usize;
            s.read_exact(&mut buf[..len + 2]).await.unwrap();
            assert_eq!(&buf[..len], b"sample.invalid");
            s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80])
                .await
                .unwrap();
            let _ = s.read(&mut buf).await.unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 32768\r\n\r\n")
                .await
                .unwrap();
            s.write_all(&vec![0; 32768]).await.unwrap();
        });
        assert!(sample(&c, "http://sample.invalid/").await.unwrap() > 0.);
        server.await.unwrap();
    }

    #[test]
    fn ranking_rewards_consistency_and_forgets_stale_failures() {
        let mut h = History::new();
        assert!(cost(&[110., 120.], 500., None) < cost(&[20., 190.], 500., None));
        record(&mut h, "a", None);
        assert!(cost(&[30., 35.], 100., h.get("a")) > cost(&[100., 105.], 100., None));
        h.get_mut("a").unwrap().at = unix_now() - 86401;
        assert_eq!(
            cost(&[30., 35.], 100., h.get("a")),
            cost(&[30., 35.], 100., None)
        );
    }
    #[test]
    fn pin_and_password_never_enable_other_engines() {
        let mut cfg = Config::default();
        cfg.socks.listen = "127.0.0.1:19050".parse().unwrap();
        assert!(eligible(&cfg));
        cfg.socks.password = Some("test".into());
        assert!(!eligible(&cfg));
        cfg.socks.password = None;
        cfg.bridges.enabled = true;
        cfg.bridges.mode = crate::config::BridgeMode::Manual;
        cfg.bridges.selected = Some("pinned".into());
        assert!(!eligible(&cfg));
    }
    #[tokio::test]
    async fn chooses_consistent_exit_over_faster_but_lossy_or_recently_dropped_routes() {
        let (tx, rx) = mpsc::channel(4);
        let mut race = Race {
            entries: vec![],
            tasks: JoinSet::new(),
            rx,
            progress: Arc::new(Mutex::new(String::new())),
        };
        let mut history = History::new();
        for (i, (name, ms, missed)) in
            [("lossy", 35., 1), ("unstable", 20., 0), ("steady", 120., 0)]
                .into_iter()
                .enumerate()
        {
            let (cancel, _) = watch::channel(false);
            race.entries.push(Candidate {
                route: Route {
                    name: name.into(),
                    cfg: Config::default(),
                },
                addr: "127.0.0.1:19050".parse().unwrap(),
                path: "unused".into(),
                cancel,
            });
            race.tasks.spawn(std::future::pending());
            tx.send((
                i,
                Checks {
                    samples: vec![ms, ms],
                    missed,
                },
            ))
            .await
            .unwrap();
        }
        history
            .entry("unstable".into())
            .or_default()
            .lost(unix_now());
        assert_eq!(race.choose(&mut history).await.unwrap(), 2);
        race.tasks.shutdown().await;
    }

    #[tokio::test]
    async fn sustained_blockage_retires_candidate_before_race_deadline() {
        let cfg = Config::default();
        let mut state = race_snapshot(&cfg, "trying", unix_now());
        state.blocked = true;
        state.paused = false;
        state.blocked_reason = Some("offline".into());
        let path = std::env::temp_dir().join(format!("duru-blocked-{}.json", std::process::id()));
        psiphon::write_private(&path, &serde_json::to_vec(&state).unwrap()).unwrap();
        let result = timeout(Duration::from_secs(1), measure(&path, cfg.socks.listen)).await;
        let _ = std::fs::remove_file(path);
        assert!(result.unwrap().unwrap_err().to_string().contains("offline"));
    }

    #[tokio::test]
    async fn blackholed_origin_cannot_hold_up_two_verified_responses() {
        let start = Instant::now();
        let checks = timeout(
            Duration::from_secs(2),
            verify_samples(|url| async move {
                if url == TEST {
                    std::future::pending::<()>().await;
                }
                Ok(80.)
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(checks.samples, [80., 80.]);
        assert_eq!(checks.missed, 1);
        eprintln!(
            "Verified backup with stalled primary in {:?}",
            start.elapsed()
        );
    }

    #[tokio::test]
    async fn never_accept_one_success_or_ignore_two_failures() {
        assert!(
            verify_samples(|_| async { bail!("offline") })
                .await
                .is_err()
        );
        let attempts = std::cell::Cell::new(0);
        let result = verify_samples(|_| {
            let n = attempts.get();
            attempts.set(n + 1);
            async move {
                ensure!(n == 0, "offline");
                Ok(50.)
            }
        })
        .await;
        assert!(result.is_err());
    }

    #[test]
    fn fast_verified_routes_have_a_short_grace_period_but_loss_keeps_the_full_window() {
        let mut checks = Checks { samples: vec![80., 100., 110.], missed: 0 };
        assert_eq!(checks.window(120.), Duration::from_millis(650));
        assert_eq!(checks.window(3000.), Duration::from_secs(5));
        checks.missed = 1;
        assert_eq!(checks.window(120.), Duration::from_secs(6));
    }

    #[test]
    fn race_deadline_is_150s_and_verified_window_never_extends_it() {
        assert_eq!(RACE_DEADLINE, Duration::from_secs(150));
        let started = Instant::now();
        // Fast verification: tie-break window from now.
        assert_eq!(
            verified_until(
                started,
                started + Duration::from_secs(10),
                Duration::from_secs(5)
            ),
            started + Duration::from_secs(15)
        );
        // Late verification: hard cap wins over the window.
        assert_eq!(
            verified_until(
                started,
                started + Duration::from_secs(149),
                Duration::from_secs(6)
            ),
            started + RACE_DEADLINE
        );
    }

    #[test]
    fn winner_stays_warm_under_tun_only_with_a_bypass() {
        // Local proxy: always keep (Android baseline).
        assert!(keep_winner_under_tun(false, false, false));
        // Windows TUN: process-name bypass covers every engine.
        assert!(keep_winner_under_tun(true, true, false));
        // Linux TUN with a parked front-end during the race:
        // candidates configured SO_MARK, keep is safe.
        assert!(keep_winner_under_tun(true, false, true));
        // Linux TUN, nothing parked: winner would loop into itself.
        assert!(!keep_winner_under_tun(true, false, false));
    }

    #[test]
    fn progress_names_still_trying_and_verified_candidates() {
        assert_eq!(
            progress_text(&["tor".into(), "psiphon".into()], &[]),
            "trying: tor, psiphon"
        );
        assert_eq!(
            progress_text(&["tor".into()], &["lantern".into()]),
            "trying: tor; verified: lantern"
        );
    }

    #[tokio::test]
    async fn relay_forwards_data_and_releases_sessions() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = upstream.local_addr().unwrap();
        let front = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = front.local_addr().unwrap();
        let task = tokio::spawn(async move { relay(&front, target).await });
        let mut c = TcpStream::connect(local).await.unwrap();
        c.write_all(b"hello").await.unwrap();
        let (mut r, _) = upstream.accept().await.unwrap();
        let mut buf = [0; 5];
        r.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"hello");
        task.abort();
        let _ = task.await;
        assert_eq!(
            timeout(Duration::from_secs(1), r.read(&mut buf))
                .await
                .unwrap()
                .unwrap(),
            0
        );
    }
}
