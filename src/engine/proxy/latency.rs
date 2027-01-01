//! Bounded end-to-end checks through isolated instances of the actual
//! cores, gated by the cheap DNS/TCP pre-check in `health`. Results land
//! in the health store, which is the single source of truth for samples.
use super::health::{self, Entry, Id, Precheck, Reason, Status};
use super::*;
use crate::engine::{
    quality::Record,
    sidecar::{ChildProcess, wait_for_socks},
    unix_now,
};
use std::{collections::HashMap, process::Stdio, sync::atomic::AtomicBool, time::Instant};
use tokio::{sync::Semaphore, task::JoinSet, time::timeout};

/// Full core tests run at most this wide.
const BATCH: usize = 3;
/// Servers processed per probe_round chunk (pre-check 8 wide, full 3 wide).
const CHUNK: usize = 9;
static SLOTS: Semaphore = Semaphore::const_new(BATCH);
static PRECHECK_SLOTS: Semaphore = Semaphore::const_new(health::PRECHECK_CONCURRENCY);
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

fn sample_of(id: Id, e: &Entry) -> Sample {
    Sample {
        id,
        time: e.time,
        ping: e.ping,
        latency: e.latency,
        score: e.score,
        trend: e.trend.clone(),
    }
}

/// Fresh samples only, as before; status for stale servers comes from
/// the health view. Backed by the health store (old `.latency` migrated).
pub(super) fn read(cfg: &Config, c: &Catalog) -> Vec<Sample> {
    let now = unix_now();
    let mut samples: Vec<Sample> = health::by_id(cfg, c)
        .into_iter()
        .filter(|(_, e)| e.time > 0 && now.saturating_sub(e.time) < health::STALE_SECS)
        .map(|(id, e)| sample_of(id, &e))
        .collect();
    samples.sort_by_key(|s| s.id);
    samples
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

async fn measure(mut cfg: Config, node: Node) -> Result<(u64, u64), Reason> {
    let _slot = SLOTS.acquire().await.map_err(|_| Reason::Handshake)?;
    let socket = std::net::TcpListener::bind("127.0.0.1:0").map_err(|_| Reason::Handshake)?;
    let addr = socket.local_addr().map_err(|_| Reason::Handshake)?;
    if cfg.socks.listen == addr {
        return Err(Reason::Handshake);
    }
    cfg.socks.listen = addr;
    cfg.tun.enabled = false;
    let bytes =
        serde_json::to_vec(&config(&cfg, &node, addr.port()).map_err(|_| Reason::Handshake)?)
            .map_err(|_| Reason::Handshake)?;
    let mut cmd = command(core(&node)).map_err(|_| Reason::Handshake)?;
    #[cfg(target_os = "linux")]
    if crate::engine::tun::parked(&cfg) {
        crate::engine::tun::inherit_net_admin(&mut cmd);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    drop(socket);
    let mut child = ChildProcess::new(cmd.spawn().map_err(|_| Reason::Handshake)?);
    let mut stdin = child.take_stdin().ok_or(Reason::Handshake)?;
    let test = async move {
        stdin
            .write_all(&bytes)
            .await
            .map_err(|_| Reason::Handshake)?;
        drop(stdin);
        wait_for_socks(addr, &AtomicBool::new(true)).await;
        let start = Instant::now();
        // Tunnel rejected or protocol handshake broken.
        check_tunnel(addr).await.map_err(|_| Reason::Handshake)?;
        let ping = elapsed(start);
        let start = Instant::now();
        check_either(
            https_check(addr, super::super::smart::BACKUP, std::time::Duration::from_secs(6)),
            https_check(addr, ALTERNATE, std::time::Duration::from_secs(6)),
        )
        .await
        .map_err(|e| {
            let text = format!("{e:#}").to_ascii_lowercase();
            if text.contains("tls") || text.contains("certificate") || text.contains("ssl") {
                Reason::Tls
            } else {
                Reason::Http
            }
        })?;
        Ok((ping, elapsed(start)))
    };
    let result = tokio::select! {
        _ = child.wait() => Err(Reason::Handshake),
        r = timeout(Duration::from_secs(7), test) => r.unwrap_or(Err(Reason::Timeout)),
    };
    child.stop().await;
    result
}

enum Outcome {
    Success(u64, u64),
    FullFailure(Reason, bool),
    PrecheckFailure(Reason),
    Degraded,
}

/// Test one chunk: pre-check everything (8 wide), then full-test the
/// survivors (3 wide). Returns updated entries for the tested ids.
/// `deadline` bounds the full-test phase (startup budget); unfinished
/// servers are simply not recorded. When every pre-check fails at once
/// the local network is the likely culprit, so nothing is recorded.
async fn run_chunk(
    cfg: &Config,
    c: &Catalog,
    keys: &[Id],
    round: u64,
    mut deadline: Option<tokio::time::Instant>,
) -> Result<(Vec<(Id, Entry)>, bool)> {
    if cfg.engine.backend != BackendKind::Subscription {
        binary(cfg.engine.backend)?;
    }
    // Phase 1: cheap pre-checks.
    let mut jobs = JoinSet::new();
    for &[i, j] in keys {
        let cfg = cfg.clone();
        let node = c.feeds[i].nodes[j].clone();
        jobs.spawn(async move {
            let _slot = PRECHECK_SLOTS.acquire().await;
            ([i, j], health::precheck(&cfg, &node).await)
        });
    }
    let mut outcomes: HashMap<Id, Outcome> = HashMap::new();
    let mut full: Vec<Id> = Vec::new();
    let mut checked = 0usize;
    let mut precheck_failed = 0usize;
    while let Some(joined) = jobs.join_next().await {
        let (id, result) = joined?;
        match result {
            Precheck::Passed => {
                checked += 1;
                full.push(id);
            }
            Precheck::Skipped => full.push(id),
            Precheck::Failed(reason) => {
                checked += 1;
                precheck_failed += 1;
                outcomes.insert(id, Outcome::PrecheckFailure(reason));
            }
        }
    }
    if checked >= 3 && precheck_failed == checked && full.is_empty() {
        // Everything unreachable at once: blame the local network, not
        // every server. Record nothing; a later round retries.
        return Ok((Vec::new(), true));
    }
    // Phase 2: full core tests for survivors.
    let mut jobs = JoinSet::new();
    let mut pending = full.into_iter();
    let mut first_success = false;
    loop {
        while jobs.len() < BATCH {
            let Some([i, j]) = pending.next() else { break };
            let cfg = cfg.clone();
            let node = c.feeds[i].nodes[j].clone();
            jobs.spawn(async move { ([i, j], measure(cfg, node).await) });
        }
        if jobs.is_empty() {
            break;
        }
        let joined = match deadline {
            Some(until) => match tokio::time::timeout_at(until, jobs.join_next()).await {
                Ok(Some(joined)) => joined,
                _ => break,
            },
            None => match jobs.join_next().await {
                Some(joined) => joined,
                None => break,
            },
        };
        let (id, result) = joined?;
        match result {
            Ok((ping, latency)) => {
                outcomes.insert(id, Outcome::Success(ping, latency));
                if !first_success {
                    first_success = true;
                    // Startup: don't discard a fast result while another
                    // server stalls; shrink the remaining budget.
                    if let Some(until) = deadline.as_mut() {
                        *until =
                            (*until).min(tokio::time::Instant::now() + Duration::from_millis(1100));
                    }
                }
            }
            Err(reason) => {
                outcomes.insert(id, Outcome::FullFailure(reason, false));
            }
        }
    }
    jobs.shutdown().await;
    let recorded = merge(cfg, c, outcomes, round).await?;
    Ok((recorded, false))
}

async fn merge(
    cfg: &Config,
    c: &Catalog,
    outcomes: HashMap<Id, Outcome>,
    round: u64,
) -> Result<Vec<(Id, Entry)>> {
    let _guard = CACHE.lock().await;
    ensure!(load(cfg)?.revision == c.revision, "Server list changed");
    let mut store = health::load_store(cfg, c);
    health::note_network(&mut store);
    let entries = health::by_id(cfg, c);
    let median = health::median_latency(&entries);
    let now = unix_now();
    let mut updated = Vec::new();
    for (id, outcome) in outcomes {
        let node = &c.feeds[id[0]].nodes[id[1]];
        let identity = health::identity(node);
        let pos = store.entries.iter().position(|e| e.identity == identity);
        let entry = match pos {
            Some(pos) => &mut store.entries[pos],
            None => {
                store.entries.push(Entry::new(identity));
                store.entries.last_mut().unwrap()
            }
        };
        match outcome {
            Outcome::Success(ping, latency) => entry.record_success(ping, latency, now, median),
            Outcome::FullFailure(reason, dropped) => {
                entry.record_full_failure(reason, now, dropped)
            }
            Outcome::PrecheckFailure(reason) => entry.record_precheck_failure(reason, now, round),
            Outcome::Degraded => entry.record_degraded(now),
        }
        if round != 0 {
            // Mark the sweep attempt so chunk loops never retest the
            // same server within one round.
            entry.last_precheck_round = round;
        }
        updated.push((id, entry.clone()));
    }
    health::save_store(cfg, &store)?;
    updated.sort_by_key(|(id, _)| *id);
    Ok(updated)
}

/// A real connection attempt failed: counts toward suspension.
pub(super) async fn failed(cfg: &Config, c: &Catalog, id: Id) {
    let mut outcomes = HashMap::new();
    outcomes.insert(id, Outcome::FullFailure(Reason::Handshake, true));
    let _ = merge(cfg, c, outcomes, 0).await;
}

/// The active route became much slower than its learned baseline: count it
/// against that server so the next selection prefers faster alternatives.
pub(super) async fn degraded(cfg: &Config, c: &Catalog, id: Id) {
    let mut outcomes = HashMap::new();
    outcomes.insert(id, Outcome::Degraded);
    let _ = merge(cfg, c, outcomes, 0).await;
}

/// Priority queue for a testing round: active server first, then
/// healthy/slow, unknown, unstable, and due suspended last; by score
/// inside each class.
fn queue(c: &Catalog, entries: &HashMap<Id, Entry>, due: impl Fn(&Entry) -> bool) -> Vec<Id> {
    let mut keys: Vec<Id> = ids(c)
        .into_iter()
        .filter(|id| entries.get(id).is_some_and(&due))
        .collect();
    keys.sort_by_key(|id| {
        let e = &entries[id];
        (usize::from(*id != c.active), e.status.rank(), e.score, *id)
    });
    keys
}

fn chunk_reply(tested: Vec<(Id, Entry)>, remaining: usize, outage: bool) -> Value {
    json!({
        "samples": tested.iter().map(|(id, e)| sample_of(*id, e)).collect::<Vec<_>>(),
        "health": tested.iter().map(|(id, e)| health::entry_view(*id, e)).collect::<Vec<_>>(),
        "tested": tested.len(),
        "remaining": remaining,
        "outage": outage,
        "paused": false,
    })
}

fn paused_reply() -> Value {
    json!({"samples": [], "health": [], "tested": 0, "remaining": 0, "outage": false, "paused": true})
}

/// Legacy offset probe, kept for compatibility; now health-aware.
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
    if super::super::pause::is_paused() {
        return Ok(json!({"samples": [], "health": [], "next": offset, "paused": true}));
    }
    let end = (offset + BATCH).min(all.len());
    let (tested, _) = run_chunk(cfg, c, &all[offset..end], unix_now(), None).await?;
    let mut reply = chunk_reply(tested, all.len() - end, false);
    reply["next"] = json!(end % all.len());
    Ok(reply)
}

/// One chunk of a testing round. `mode` is "round" (everything due:
/// unknown, stale, suspended past backoff), "periodic" (light: top
/// healthy/slow and stale unstable, plus due suspended), or "suspended"
/// (manual group retest, ignores backoff). The UI loops until
/// `remaining` is 0 and can cancel between chunks. `round` identifies
/// the sweep so pre-check failures count once per round.
pub(super) async fn probe_round(
    cfg: &Config,
    c: &Catalog,
    revision: u64,
    mode: &str,
    round: u64,
) -> Result<Value> {
    ensure!(c.revision == revision, "Server list changed");
    if super::super::pause::is_paused() {
        return Ok(paused_reply());
    }
    // A network change resets backoffs before deciding who is due.
    {
        let _guard = CACHE.lock().await;
        let mut store = health::load_store(cfg, c);
        if health::note_network(&mut store) {
            let _ = health::save_store(cfg, &store);
        }
    }
    let now = unix_now();
    let entries = health::by_id(cfg, c);
    let keys = match mode {
        "round" => queue(c, &entries, |e| e.due_round(now, round)),
        "periodic" => {
            let mut top: Vec<Id> = ids(c)
                .into_iter()
                .filter(|id| matches!(entries[id].status, Status::Healthy | Status::Slow))
                .collect();
            top.sort_by_key(|id| entries[id].score);
            top.truncate(8);
            queue(c, &entries, |e| match e.status {
                Status::Suspended => now >= e.next_test_at,
                Status::Unstable => now.saturating_sub(e.last_attempt()) >= health::PERIODIC_SECS,
                Status::Healthy | Status::Slow => {
                    now.saturating_sub(e.last_attempt()) >= health::PERIODIC_SECS
                }
                _ => false,
            })
            .into_iter()
            .filter(|id| {
                !matches!(entries[id].status, Status::Healthy | Status::Slow) || top.contains(id)
            })
            .collect()
        }
        "suspended" => queue(c, &entries, |e| {
            e.status == Status::Suspended && e.last_precheck_round != round
        }),
        _ => bail!("Unknown probe mode"),
    };
    if keys.is_empty() {
        return Ok(chunk_reply(Vec::new(), 0, false));
    }
    let chunk: Vec<Id> = keys.iter().take(CHUNK).copied().collect();
    let (tested, outage) = run_chunk(cfg, c, &chunk, round, None).await?;
    // Recompute what is still due; tested servers drop out by freshness,
    // pre-check failures by the round token.
    let entries = health::by_id(cfg, c);
    let remaining = match mode {
        "round" => queue(c, &entries, |e| e.due_round(now, round)).len(),
        "suspended" => queue(c, &entries, |e| {
            e.status == Status::Suspended && e.last_precheck_round != round
        })
        .len(),
        _ => keys.len().saturating_sub(tested.len()),
    };
    Ok(chunk_reply(
        tested,
        if outage { 0 } else { remaining },
        outage,
    ))
}

/// Manual single-server test. Overrides suspension and backoff.
pub(super) async fn probe_one(cfg: &Config, c: &Catalog, id: Id) -> Result<Value> {
    ensure!(
        c.feeds
            .get(id[0])
            .and_then(|f| f.nodes.get(id[1]))
            .is_some(),
        "This server list changed. Reopen Settings"
    );
    ensure!(
        !super::super::pause::is_paused(),
        "Testing is paused while Pause is on"
    );
    let round = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let (tested, outage) = run_chunk(cfg, c, &[id], round, None).await?;
    Ok(chunk_reply(tested, 0, outage))
}

fn rank(mut all: Vec<Id>, entries: &HashMap<Id, Entry>) -> Vec<Id> {
    all.sort_by_key(|id| {
        let e = entries.get(id);
        (
            e.map_or(1, |e| e.status.rank()),
            e.map_or(30_000, |e| e.score),
            *id,
        )
    });
    all
}
// Interleave subscriptions so a single long or broken feed cannot monopolize
// the startup budget. Keep the highest ranked candidate first.
fn spread(order: &[Id]) -> Vec<Id> {
    let mut seen = HashMap::<usize, usize>::new();
    let mut indexed = Vec::with_capacity(order.len());
    for id in order {
        let n = seen.entry(id[0]).or_default();
        indexed.push((*n, *id));
        *n += 1;
    }
    indexed.sort_by_key(|(n, _)| *n);
    indexed.into_iter().map(|(_, id)| id).collect()
}

/// Automatic selection order. Only healthy/slow servers are chosen;
/// unstable only when nothing healthy exists, and when every server is
/// suspended the best of the bad ones is tried instead of staying dark.
/// `excluded` removes servers that just failed or are currently active, so
/// re-discovery after a degradation picks the best remaining route.
#[allow(dead_code)]
pub(super) async fn best(cfg: &Config, c: &Catalog) -> Vec<Id> {
    best_excluding(cfg, c, &[]).await
}

pub(super) async fn best_excluding(cfg: &Config, c: &Catalog, excluded: &[Id]) -> Vec<Id> {
    let now = unix_now();
    let mut entries = health::by_id(cfg, c);
    let candidates: Vec<Id> = ids(c)
        .into_iter()
        .filter(|id| !excluded.contains(id))
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let fresh_healthy = candidates.iter().any(|id| {
        let e = &entries[id];
        matches!(e.status, Status::Healthy | Status::Slow)
            && e.latency.is_some()
            && now.saturating_sub(e.time) < 60
    });
    if !fresh_healthy && !super::super::pause::is_paused() {
        let all_suspended =
            candidates.iter().all(|id| entries[id].status == Status::Suspended);
        let mut probe_candidates = spread(&rank(candidates.clone(), &entries));
        probe_candidates.retain(|id| {
            let e = &entries[id];
            all_suspended || e.status != Status::Suspended || now >= e.next_test_at
        });
        probe_candidates.truncate(12);
        if !probe_candidates.is_empty() {
            let until = tokio::time::Instant::now() + Duration::from_secs(10);
            let _ = run_chunk(cfg, c, &probe_candidates, now, Some(until)).await;
            entries = health::by_id(cfg, c);
        }
    }
    let order = rank(candidates, &entries);
    let pick = |statuses: &[Status]| -> Vec<Id> {
        order
            .iter()
            .copied()
            .filter(|id| statuses.contains(&entries[id].status))
            .take(4)
            .collect()
    };
    let healthy = pick(&[Status::Healthy, Status::Slow]);
    if !healthy.is_empty() {
        return healthy;
    }
    let unknown = pick(&[Status::Unknown, Status::Checking]);
    if !unknown.is_empty() {
        return unknown;
    }
    let unstable = pick(&[Status::Unstable]);
    if !unstable.is_empty() {
        return unstable;
    }
    if !order.is_empty() {
        tracing::warn!(
            "All servers are suspended; trying the best of them anyway. \
             Check the server list or refresh the subscription."
        );
    }
    order.into_iter().take(4).collect()
}

#[test]
fn startup_diversifies_feeds_and_remembers_drops() {
    assert_eq!(
        spread(&[[0, 0], [0, 2], [0, 1], [1, 0], [1, 1], [2, 1]]),
        [[0, 0], [1, 0], [2, 1], [0, 2], [1, 1], [0, 1]]
    );
    let mut failed = Entry::new("a".repeat(64));
    failed.record_full_failure(Reason::Handshake, 100, true);
    let mut recovered = failed.clone();
    recovered.record_success(20, 40, 110, None);
    let mut steady = Entry::new("b".repeat(64));
    steady.record_success(80, 100, 110, None);
    assert!(recovered.score > steady.score);
}
#[test]
fn ranks_healthy_first_and_suspended_last() {
    let mk = |status: Status, score: u64| {
        let mut e = Entry::new("c".repeat(64));
        e.status = status;
        e.score = score;
        e
    };
    let entries: HashMap<Id, Entry> = [
        ([0, 0], mk(Status::Suspended, 10)),
        ([0, 1], mk(Status::Healthy, 100)),
        ([1, 0], mk(Status::Unknown, 30_000)),
        ([1, 1], mk(Status::Healthy, 40)),
        ([1, 2], mk(Status::Unstable, 20)),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        rank(vec![[0, 0], [0, 1], [1, 0], [1, 1], [1, 2]], &entries),
        vec![[1, 1], [0, 1], [1, 0], [1, 2], [0, 0]]
    );
}
