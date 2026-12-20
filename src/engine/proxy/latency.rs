//! Bounded end-to-end checks through isolated instances of the actual cores.
use super::*;
use crate::engine::{
    psiphon::write_private,
    quality::Record,
    sidecar::{ChildProcess, wait_for_socks},
    unix_now,
};
use std::{process::Stdio, sync::atomic::AtomicBool, time::Instant};
use tokio::{sync::Semaphore, task::JoinSet, time::timeout};

type Id = [usize; 2];
const BATCH: usize = 3;
static SLOTS: Semaphore = Semaphore::const_new(BATCH);
static CACHE: Mutex<()> = Mutex::const_new(());
#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Sample {
    id: Id,
    time: u64,
    ping: Option<u64>,
    latency: Option<u64>,
    score: u64,
    #[serde(default)]
    trend: Record,
}
#[derive(Default, Serialize, Deserialize)]
struct History {
    revision: u64,
    samples: Vec<Sample>,
}
fn file(cfg: &Config) -> PathBuf {
    if cfg.upstream.is_some() {
        // Chain detours have different costs and transport constraints.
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
pub(super) fn read(cfg: &Config, c: &Catalog) -> Vec<Sample> {
    std::fs::read(file(cfg))
        .ok()
        .and_then(|b| serde_json::from_slice::<History>(&b).ok())
        .filter(|h| h.revision == c.revision)
        .map(|h| {
            h.samples
                .into_iter()
                .filter(|s| unix_now().checked_sub(s.time).is_some_and(|age| age < 300))
                .collect()
        })
        .unwrap_or_default()
}
fn ids(c: &Catalog) -> Vec<Id> {
    c.feeds
        .iter()
        .enumerate()
        .flat_map(|(i, f)| (0..f.nodes.len()).map(move |j| [i, j]))
        .collect()
}
fn elapsed(start: Instant) -> u64 {
    (start.elapsed().as_millis() as u64).max(1)
}
async fn measure(mut cfg: Config, node: Node) -> Result<(u64, u64)> {
    let _slot = SLOTS.acquire().await?;
    let socket = std::net::TcpListener::bind("127.0.0.1:0")?;
    let addr = socket.local_addr()?;
    ensure!(cfg.socks.listen != addr, "Port busy");
    cfg.socks.listen = addr;
    cfg.tun.enabled = false;
    let bytes = serde_json::to_vec(&config(&cfg, &node)?)?;
    let mut cmd = command(cfg.engine.backend)?;
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    drop(socket);
    let mut child = ChildProcess::new(cmd.spawn()?);
    let mut stdin = child.take_stdin().context("No input")?;
    let test = async move {
        stdin.write_all(&bytes).await?;
        drop(stdin);
        wait_for_socks(addr, &AtomicBool::new(true)).await;
        let start = Instant::now();
        check_tunnel(addr).await?;
        let ping = elapsed(start);
        crate::engine::install_crypto_provider();
        let client = reqwest::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all(format!("socks5h://{addr}"))?)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let start = Instant::now();
        let status = client.head("https://example.com/").send().await?.status();
        ensure!(status.is_success(), "HTTPS test failed");
        Ok((ping, elapsed(start)))
    };
    let result = tokio::select! {
        _=child.wait()=>Err(anyhow::anyhow!("Core stopped")),
        r=timeout(Duration::from_secs(7),test)=>r.context("Probe timeout")?,
    };
    child.stop().await;
    result
}
fn observed(id: Id, times: Option<(u64, u64)>, old: Option<&Sample>, dropped: bool) -> Sample {
    let time = unix_now();
    let mut trend = old.map(|s| s.trend.clone()).unwrap_or_default();
    let score = if let Some((ping, latency)) = times {
        let value = (ping as f64 + 2. * latency as f64) / 3.;
        let score = trend.estimate(value, time);
        trend.observe(Some(value), time);
        score.min(29_999.) as u64
    } else {
        if dropped {
            trend.lost(time)
        } else {
            trend.observe(None, time)
        }
        60_000
    };
    Sample {
        id,
        time,
        ping: times.map(|t| t.0),
        latency: times.map(|t| t.1),
        trend,
        score,
    }
}

async fn merge(
    cfg: &Config,
    c: &Catalog,
    results: Vec<(Id, Option<(u64, u64)>)>,
    dropped: bool,
) -> Result<Vec<Sample>> {
    let _guard = CACHE.lock().await;
    ensure!(load(cfg)?.revision == c.revision, "Server list changed");
    let mut samples = read(cfg, c);
    let mut fresh = Vec::new();
    for (id, times) in results {
        let old = samples
            .iter()
            .position(|v| v.id == id)
            .map(|pos| samples.swap_remove(pos));
        fresh.push(observed(id, times, old.as_ref(), dropped));
    }
    samples.extend_from_slice(&fresh);
    write_private(
        &file(cfg),
        &serde_json::to_vec(&History {
            revision: c.revision,
            samples,
        })?,
    )?;
    Ok(fresh)
}
pub(super) async fn failed(cfg: &Config, c: &Catalog, id: Id) {
    let _ = merge(cfg, c, vec![(id, None)], true).await;
}

async fn batch(cfg: &Config, c: &Catalog, keys: &[Id], startup: bool) -> Result<Vec<Sample>> {
    binary(cfg.engine.backend)?;
    let mut jobs = JoinSet::new();
    let mut pending = keys.iter().copied();
    let mut results = vec![];
    let mut until =
        tokio::time::Instant::now() + Duration::from_secs(if startup { 10 } else { 30 });
    loop {
        while jobs.len() < BATCH {
            let Some([i, j]) = pending.next() else { break };
            let cfg = cfg.clone();
            let node = c.feeds[i].nodes[j].clone();
            jobs.spawn(async move { ([i, j], measure(cfg, node).await.ok()) });
        }
        let Ok(Some(r)) = tokio::time::timeout_at(until, jobs.join_next()).await else {
            break;
        };
        let (id, times) = r?;
        if startup && times.is_some() {
            // Don't discard a fast result while another server stalls.
            until = until.min(tokio::time::Instant::now() + Duration::from_millis(1100));
        }
        results.push((id, times));
    }
    jobs.shutdown().await;
    merge(cfg, c, results, false).await
}
pub(super) async fn probe(
    cfg: &Config,
    c: &Catalog,
    revision: u64,
    offset: usize,
) -> Result<Value> {
    let all = ids(c);
    ensure!(
        c.revision == revision && offset < all.len(),
        "Server list changed"
    );
    let end = (offset + BATCH).min(all.len());
    let samples = batch(cfg, c, &all[offset..end], false).await?;
    Ok(json!({"samples":samples,"next":end%all.len()}))
}
fn rank(mut all: Vec<Id>, samples: &[Sample]) -> Vec<Id> {
    let scores: std::collections::HashMap<_, _> = samples.iter().map(|s| (s.id, s.score)).collect();
    all.sort_by_key(|id| scores.get(id).copied().unwrap_or(30_000));
    all
}
// Interleave subscriptions so a single long or broken feed cannot monopolize
// the startup budget. Keep the highest ranked candidate first.
fn spread(order: &[Id]) -> Vec<Id> {
    let mut seen = std::collections::HashMap::<usize, usize>::new();
    let mut indexed = Vec::with_capacity(order.len());
    for id in order {
        let n = seen.entry(id[0]).or_default();
        indexed.push((*n, *id));
        *n += 1;
    }
    indexed.sort_by_key(|(n, _)| *n);
    indexed.into_iter().map(|(_, id)| id).collect()
}
pub(super) async fn best(cfg: &Config, c: &Catalog) -> Vec<Id> {
    let history = read(cfg, c);
    let mut order = rank(ids(c), &history);
    let now = unix_now();
    if !history
        .iter()
        .any(|s| s.latency.is_some() && now.saturating_sub(s.time) < 60)
    {
        let candidates = spread(&order);
        let _ = batch(cfg, c, &candidates[..candidates.len().min(12)], true).await;
        order = rank(candidates, &read(cfg, c));
    }
    order.truncate(4);
    order
}
#[test]
fn startup_diversifies_feeds_and_remembers_drops() {
    assert_eq!(
        spread(&[[0, 0], [0, 2], [0, 1], [1, 0], [1, 1], [2, 1]]),
        [[0, 0], [1, 0], [2, 1], [0, 2], [1, 1], [0, 1]]
    );
    let failed = observed([0, 0], None, None, true);
    let recovered = observed([0, 0], Some((20, 40)), Some(&failed), false);
    let steady = observed([1, 1], Some((80, 100)), None, false);
    assert!(recovered.score > steady.score);
}
#[test]
fn ranks_across_feeds_and_puts_failures_last() {
    let ids = vec![[0, 0], [0, 1], [1, 0], [1, 1]];
    let samples = vec![
        Sample {
            id: [0, 0],
            time: 1,
            trend: Record::default(),
            ping: None,
            latency: None,
            score: 60000,
        },
        Sample {
            id: [0, 1],
            time: 1,
            trend: Record::default(),
            ping: Some(95),
            latency: Some(102),
            score: 100,
        },
        Sample {
            id: [1, 1],
            time: 1,
            trend: Record::default(),
            ping: Some(30),
            latency: Some(45),
            score: 40,
        },
    ];
    assert_eq!(rank(ids, &samples), vec![[1, 1], [0, 1], [1, 0], [0, 0]]);
}
