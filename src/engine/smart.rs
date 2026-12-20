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
    net::{TcpListener, TcpStream},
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
        c.auto_select_servers = matches!(kind, Xray | SingBox);
        routes.push(Route {
            name: name.into(),
            cfg: c,
        });
    };
    if psiphon::profile_exists(cfg) {
        add(Psiphon, "psiphon");
    }
    if proton::check_profile(cfg).is_ok() {
        add(Proton, "proton");
    }
    for kind in [Xray, SingBox] {
        if proxy::configured(cfg, kind) {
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

fn client(addr: SocketAddr) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .proxy(reqwest::Proxy::all(format!("socks5h://{addr}"))?)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(6))
        .pool_max_idle_per_host(0)
        .build()?)
}
async fn sample(c: &reqwest::Client, url: &str) -> Result<f64> {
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
    // Measure response latency and the cost of transferring a bounded payload.
    let transfer = (start.elapsed().as_secs_f64() * 1000. - first).max(0.);
    Ok(first
        + if bytes >= 32768 {
            transfer
        } else {
            transfer + 90.
        })
}
const TEST: &str = "https://speed.cloudflare.com/__down?bytes=32768";
const BACKUP: &str = "https://example.com/";
async fn measure(path: &Path, addr: SocketAddr) -> Result<Checks> {
    while !snapshot(path, addr).is_some_and(|s| s.bootstrap_ready) {
        sleep(Duration::from_millis(120)).await;
    }
    let c = client(addr)?;
    // Two independent origins and a repeat on a new socket to reveal jitter.
    let (a, b) = tokio::join!(sample(&c, TEST), sample(&c, BACKUP));
    ensure!(a.is_ok() || b.is_ok(), "Neither exit check succeeded");
    let retry = if a.is_ok() { TEST } else { BACKUP };
    let mut samples: Vec<_> = [a, b].into_iter().flatten().collect();
    samples.extend(sample(&c, retry).await);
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
                            let _ = run.await;
                        }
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
    let mut streams = JoinSet::new();
    loop {
        tokio::select! {
            Some(_) = streams.join_next(), if !streams.is_empty() => {}
            pair = listener.accept(), if streams.len() < 1024 => {
                let (mut client, _) = pair?;
                streams.spawn(async move {
                    if let Ok(mut server) = TcpStream::connect(target).await {
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                    }
                });
            }
        }
    }
}
async fn health(addr: SocketAddr, name: &str, history: &mut History, path: &Path) -> Result<()> {
    let c = client(addr)?;
    let mut failures = 0;
    let mut interval = 45;
    let mut count = 0;
    loop {
        sleep(Duration::from_secs(interval)).await;
        count += 1;
        // Occasionally retest transfer speed. A single unreachable origin
        // must never tear down a working session.
        let (first, second) = if count % 4 == 0 {
            (TEST, BACKUP)
        } else {
            (BACKUP, TEST)
        };
        let value = match sample(&c, first).await {
            Ok(ms) => Some(ms),
            Err(_) => sample(&c, second).await.ok().map(|ms| ms + 250.),
        };
        let r = history.entry(name.to_string()).or_default();
        interval = match value {
            Some(ms) => {
                failures = 0;
                if ms > 1500. && ms > r.quality * 2. {
                    20
                } else {
                    75
                }
            }
            None => {
                failures += 1;
                10
            }
        };
        if failures >= 3 {
            bail!("Repeated failure of both exit checks");
        }
        r.observe(value, unix_now());
        if failures > 0 || count % 4 == 0 {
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
        bail!("System tunnel requires CAP_NET_ADMIN");
    }
    let listener = TcpListener::bind(cfg.socks.listen)
        .await
        .context("Auto proxy port is in use")?;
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
    for round in 0..3 {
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
        if cfg.tun.enabled {
            // Only the winner may install routes. Reopen it with socket marks and its
            // native TUN lifecycle so teardown and kill-switch rules stay atomic.
            race.close().await;
            drop(listener);
            let mut winner = race.entries[i].route.cfg.clone();
            winner.auto_route = Some(name.clone());
            let outcome = super::run_engine(winner, shutdown).await;
            if outcome.is_err() {
                history.entry(name).or_default().lost(unix_now());
                save(&history_path, &history);
            }
            return outcome;
        }
        let outcome = tokio::select! {
            biased;
            _ = &mut shutdown => Ok(()),
            r = keep(&mut race, i, &cfg, &listener,&mut history,&history_path) => r,
        };
        race.close().await;
        if outcome.is_err() {
            history.entry(name.clone()).or_default().lost(unix_now());
        }
        save(&history_path, &history);
        if outcome.is_ok() || round == 2 {
            return outcome;
        }

        tracing::warn!(route=%name,"Auto route lost, checking alternatives");
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn only_configured_engines_and_independent_aether_profiles() {
        let mut cfg = Config::default();
        cfg.paths.data_dir =
            std::env::temp_dir().join(format!("duru-vpn-routes-{}", std::process::id()));
        cfg.engine.aether_binary = Some(std::env::current_exe().unwrap());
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
            assert!(names(&cfg).contains(&kind.to_string()));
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
