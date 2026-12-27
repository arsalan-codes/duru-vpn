//! Race isolated local SOCKS listeners. Only the winner receives application traffic.
use super::quality::{self, Record};
use super::{
    aether, auto, proton, proxy, psiphon,
    status::{Snapshot, WriterGuard},
    unix_now,
};
use crate::config::{AetherMode, AetherProtocol, AetherScan, BackendKind, Config};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    future::Future,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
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
            (1600. + raw * 3.).clamp(2000., 5000.) as u64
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
    // only): gate on its binary and on TUN support for this platform.
    if proxy::binary(BackendKind::Lantern).is_ok()
        && proxy::lantern_tun_supported(cfg.tun.enabled, cfg!(windows))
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
    Ok(reqwest::Client::builder()
        .no_proxy()
        .proxy(reqwest::Proxy::all(format!("socks5h://{addr}"))?)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(6))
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
    while !snapshot(path, addr).is_some_and(|s| s.bootstrap_ready) {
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
}
impl Race {
    async fn launch(cfg: &Config) -> Result<Self> {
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
        Ok(Self { entries, tasks, rx })
    }

    async fn choose(&mut self, history: &mut History) -> Result<usize> {
        let started = Instant::now();
        let mut until = started + Duration::from_secs(208);
        let mut scores = BTreeMap::new();
        let mut done = 0;
        let mut dead = vec![false; self.entries.len()];
        loop {
            if done >= self.entries.len() || self.tasks.is_empty() || Instant::now() >= until {
                break;
            }
            tokio::select! {
                _ = tokio::time::sleep_until(until) => break,
                Some(result) = self.tasks.join_next(), if !self.tasks.is_empty() => {
                    let Ok(i) = result else {
                        done += 1;
                        continue;
                    };
                    dead[i] = true;
                    if scores.remove(&i).is_none() {
                        done += 1;
                    }
                    record(history, &self.entries[i].route.name, None);
                    if scores.is_empty() {
                        until = started + Duration::from_secs(208);
                    }
                }
                Some((i, values)) = self.rx.recv() => {
                    if dead[i] { continue; }
                    let name = &self.entries[i].route.name;
                    let startup = started.elapsed().as_secs_f64() * 1000.;
                    let raw=quality::live(&values.samples,startup,values.missed);
                    let score=history.get(name).map_or(raw,|r|r.estimate(raw,unix_now()));
                    record(history,name,Some(raw));
                    tracing::info!(route = %name, score_ms = score as u64, "Auto verified route");
                    // Prefer a stable route over the first listener to open,
                    // without making fast networks wait for blocked transports.
                    until = until.min(Instant::now() + values.window(score));
                    scores.insert(i, score);
                    done += 1;
                }
                else => break,
            }
        }
        scores
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
            .context("No verified route. Check connectivity or choose a specific engine.")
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
        interval = health.interval(reading)?;
        let value = reading.map(|(origin, ms)| ms + if origin == first { 0. } else { 250. });
        record(history, name, value);
        if value.is_none() || count.is_multiple_of(4) {
            save(path, history);
        }
    }
}

async fn keep(
    race: &mut Race,
    i: usize,
    cfg: &Config,
    listener: &TcpListener,
    history: &mut History,
    history_path: &Path,
) -> Result<()> {
    race.cancel_except(Some(i));
    let entry = &race.entries[i];
    let addr = entry.addr;
    let path = entry.path.clone();
    let public = cfg.socks.listen;
    let name = entry.route.name.clone();
    let _guard = WriterGuard::spawn(&cfg.status.path, |publisher| async move {
        loop {
            if let Some(mut s) = snapshot(&path, addr) {
                s.socks = public.to_string();
                s.auto_route = Some(name.clone());
                let _ = publisher.write(&s);
            }
            sleep(Duration::from_millis(500)).await;
        }
    });
    tokio::select! {
        result = relay(listener, addr) => result,
        result = health(addr,&entry.route.name,history,history_path) => result,
        _ = async {
            while let Some(done) = race.tasks.join_next().await {
                if done.is_ok_and(|id| id == i) { break; }
            }
        } => bail!("Selected route stopped"),
    }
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
    let mut retries = 0;
    loop {
        if listener.is_none() {
            listener = Some(
                TcpListener::bind(cfg.socks.listen)
                    .await
                    .context("Auto proxy port is in use")?,
            );
        }
        let mut race = Race::launch(&cfg).await?;
        let decision = tokio::select! {
            biased;
            _ = &mut shutdown => {
                race.close().await;
                return Ok(());
            }
            r = race.choose(&mut history) => r,
        };
        save(&history_path, &history);
        let i = match decision {
            Ok(i) => i,
            Err(e) => {
                race.close().await;
                return Err(e);
            }
        };
        let name = race.entries[i].route.name.clone();
        tracing::info!(route=%name,"Auto selected route");
        let selected_at = Instant::now();
        let outcome = if cfg.tun.enabled {
            // Only the winner installs routes. Continue monitoring its new
            // listener and keep system routes in place across re-selection.
            race.close().await;
            drop(listener.take());
            let mut winner = race.entries[i].route.cfg.clone();
            winner.auto_route = Some(name.clone());
            let (stop, cancelled) = tokio::sync::oneshot::channel::<()>();
            let run = super::run_engine(winner, async move {
                let _ = cancelled.await;
            });
            tokio::pin!(run);
            let monitor = async {
                while !snapshot(&cfg.status.path, cfg.socks.listen)
                    .is_some_and(|s| s.bootstrap_ready)
                {
                    sleep(Duration::from_millis(500)).await;
                }
                health(cfg.socks.listen, &name, &mut history, &history_path).await
            };
            tokio::select! {
                biased;
                _ = &mut shutdown => {
                    let _ = stop.send(());
                    return run.await;
                }
                r = &mut run => r,
                error = monitor => {
                    let _ = stop.send(());
                    let _ = run.await;
                    error
                }
            }
        } else {
            let public = listener.as_ref().context("Auto listener closed")?;
            let result = tokio::select! {
                biased;
                _ = &mut shutdown => Ok(()),
                r = keep(&mut race, i, &cfg, public, &mut history, &history_path) => r,
            };
            race.close().await;
            result
        };
        if outcome.is_err() {
            history.entry(name.clone()).or_default().lost(unix_now());
        }
        save(&history_path, &history);
        // A brief outage hours ago must not consume today's recovery budget.
        // Keep a hard cap on repeated failures during startup or flapping.
        if selected_at.elapsed() >= Duration::from_secs(600) {
            retries = 0;
        }
        if outcome.is_ok() || retries >= 2 {
            return outcome;
        }
        retries += 1;
        tracing::warn!(route=%name,"Auto route lost, checking alternatives");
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
