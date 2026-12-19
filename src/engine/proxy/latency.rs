//! Bounded end-to-end checks through isolated instances of the actual cores.
use super::*;
use crate::engine::{
    psiphon::write_private,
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
}
#[derive(Default, Serialize, Deserialize)]
struct History {
    revision: u64,
    samples: Vec<Sample>,
}
fn file(cfg: &Config) -> PathBuf {
    path(cfg).with_extension("latency")
}
pub(super) fn read(cfg: &Config, c: &Catalog) -> Vec<Sample> {
    std::fs::read(file(cfg))
        .ok()
        .and_then(|b| serde_json::from_slice::<History>(&b).ok())
        .filter(|h| h.revision == c.revision)
        .map(|h| {
            h.samples
                .into_iter()
                .filter(|s| unix_now().saturating_sub(s.time) < 300)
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
async fn batch(cfg: &Config, c: &Catalog, keys: &[Id]) -> Result<Vec<Sample>> {
    binary(cfg.engine.backend)?;
    let mut jobs = JoinSet::new();
    for &[i, j] in keys {
        let cfg = cfg.clone();
        let node = c.feeds[i].nodes[j].clone();
        jobs.spawn(async move { ([i, j], measure(cfg, node).await.ok()) });
    }
    let mut fresh = vec![];
    while let Some(r) = jobs.join_next().await {
        let (id, times) = r?;
        fresh.push(Sample {
            id,
            time: unix_now(),
            ping: times.map(|t| t.0),
            latency: times.map(|t| t.1),
            score: times.map(|(p, l)| (p + 2 * l) / 3).unwrap_or(60_000),
        });
    }
    let _guard = CACHE.lock().await;
    ensure!(load(cfg)?.revision == c.revision, "Server list changed");
    let mut samples = read(cfg, c);
    for s in &mut fresh {
        if let Some(pos) = samples.iter().position(|v| v.id == s.id) {
            let old = samples.swap_remove(pos);
            if s.latency.is_some() {
                // Keep some history and penalize unstable routes.
                s.score = if old.latency.is_some() {
                    (old.score + 2 * s.score + old.score.abs_diff(s.score)) / 3
                } else {
                    s.score + 400
                };
            }
        }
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
    let samples = batch(cfg, c, &all[offset..end]).await?;
    Ok(json!({"samples":samples,"next":end%all.len()}))
}
fn rank(mut all: Vec<Id>, samples: &[Sample]) -> Vec<Id> {
    let scores: std::collections::HashMap<_, _> = samples.iter().map(|s| (s.id, s.score)).collect();
    all.sort_by_key(|id| scores.get(id).copied().unwrap_or(30_000));
    all
}
pub(super) async fn best(cfg: &Config, c: &Catalog) -> Vec<Id> {
    let all = ids(c);
    let history = read(cfg, c);
    let mut order = rank(all, &history);
    if !history.iter().any(|s| s.latency.is_some()) {
        // Don't stall startup for minutes on long subscriptions. The live list
        // continues checking every server and future starts use its results.
        let _ = timeout(Duration::from_secs(10), async {
            for keys in order.chunks(BATCH).take(4) {
                match batch(cfg, c, keys).await {
                    Ok(list) if list.iter().all(|s| s.latency.is_none()) => continue,
                    _ => break,
                }
            }
        })
        .await;
        order = rank(order, &read(cfg, c));
    }
    order.truncate(4);
    order
}
#[test]
fn ranks_across_feeds_and_puts_failures_last() {
    let ids = vec![[0, 0], [0, 1], [1, 0], [1, 1]];
    let samples = vec![
        Sample {
            id: [0, 0],
            time: 1,
            ping: None,
            latency: None,
            score: 60000,
        },
        Sample {
            id: [0, 1],
            time: 1,
            ping: Some(95),
            latency: Some(102),
            score: 100,
        },
        Sample {
            id: [1, 1],
            time: 1,
            ping: Some(30),
            latency: Some(45),
            score: 40,
        },
    ];
    assert_eq!(rank(ids, &samples), vec![[1, 1], [0, 1], [1, 0], [0, 0]]);
}
