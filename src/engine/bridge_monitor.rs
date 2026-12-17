//! Background bridge monitor.
//!
//! Runs alongside the engine while bridges are enabled. It periodically:
//!  * refreshes the fresh bridge feed (Tor Moat/BridgeDB + Onionoo relays),
//!  * health-checks the selected `auto` bridges and re-scores them,
//!  * probes newly fetched / unprobed candidates in small discovery bursts,
//!  * re-validates stale bridges and retries failures with backoff.
//! Every result is persisted to the shared probe state, so the next start in
//! `auto` mode (and the UI ranking) automatically uses the fastest, most
//! reliable bridges.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::{info, warn};

use super::bridges::{self, Candidate, ProbeRecord, ProbeState, Source};
use super::bridge_feed;
use super::status::BridgesStatus;
use super::unix_now;
use crate::config::Config;

pub struct MonitorHandle {
    cancel: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl MonitorHandle {
    pub async fn stop(mut self) {
        let _ = self.cancel.send(true);
        if tokio::time::timeout(Duration::from_secs(2), &mut self.task)
            .await
            .is_err()
        {
            self.task.abort();
        }
    }
}

impl Drop for MonitorHandle {
    fn drop(&mut self) {
        // The engine holds this handle in a local, so dropping or aborting the
        // engine future must not leave the monitor probing in the background.
        let _ = self.cancel.send(true);
        self.task.abort();
    }
}

fn lock(status: &Arc<Mutex<BridgesStatus>>) -> MutexGuard<'_, BridgesStatus> {
    match status.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Pick the next candidates the monitor should probe.
///
/// Priority:
///  1. the currently selected auto/manual bridges that are due for a health
///     check or failed recently,
///  2. newly fetched fresh bridges that were never probed (discovery burst),
///  3. unprobed/stale candidates in their current ranking order.
/// Returns the batch and whether this is a discovery burst (so the next round
/// can run sooner than the steady-state interval).
pub fn pick_due(cfg: &Config, state: &ProbeState, now: u64) -> (Vec<Candidate>, bool) {
    let candidates = bridges::candidates(cfg, state);
    let ranked = bridges::rank(cfg, state, &candidates);
    let selected = bridges::selection(cfg, state).unwrap_or_default();
    let interval = cfg.bridges.monitor_interval_s.clamp(60, 86_400);

    let fresh_pending = candidates.iter().any(|candidate| {
        candidate.source == Source::Fresh
            && bridges::pt_available(cfg, candidate)
            && !state
                .records
                .get(&candidate.line)
                .is_some_and(|history| !history.is_empty())
    });
    let limit = if fresh_pending { 6 } else { 2 };

    let mut ordered: Vec<&bridges::Ranked> = Vec::new();
    let mut pushed = BTreeSet::new();
    for line in &selected {
        if let Some(found) = ranked.iter().find(|r| &r.candidate.line == line) {
            if pushed.insert(found.candidate.line.clone()) {
                ordered.push(found);
            }
        }
    }
    for found in ranked
        .iter()
        .filter(|r| r.candidate.source == Source::Fresh)
    {
        if pushed.insert(found.candidate.line.clone()) {
            ordered.push(found);
        }
    }
    for found in &ranked {
        if pushed.insert(found.candidate.line.clone()) {
            ordered.push(found);
        }
    }

    let mut out = Vec::new();
    for found in ordered {
        if out.len() >= limit {
            break;
        }
        if !found.pt_available {
            continue;
        }
        let line = &found.candidate.line;
        let last = state.records.get(line).and_then(|history| history.last());
        let is_selected = selected.iter().any(|item| item == line);
        let due = match last {
            None => true,
            Some(record) if record.ok => {
                let age = now.saturating_sub(record.at);
                if is_selected {
                    age >= interval
                } else {
                    age >= bridges::PROBE_TTL_S
                }
            }
            Some(record) => {
                let age = now.saturating_sub(record.at);
                if is_selected {
                    age >= interval.min(900)
                } else {
                    age >= bridges::FAILED_RETRY_S
                }
            }
        };
        if due {
            out.push(found.candidate.clone());
        }
    }
    (out, fresh_pending)
}

pub fn spawn(cfg: Config, status: Arc<Mutex<BridgesStatus>>) -> MonitorHandle {
    let (cancel, cancel_rx) = watch::channel(false);
    let task = tokio::spawn(run(cfg, status, cancel_rx));
    MonitorHandle { cancel, task }
}

async fn run(
    cfg: Config,
    status: Arc<Mutex<BridgesStatus>>,
    mut cancel: watch::Receiver<bool>,
) {
    let interval = Duration::from_secs(cfg.bridges.monitor_interval_s.clamp(60, 86_400));
    let state = ProbeState::load(&cfg);
    let feed_remaining = if state.feed_at == 0 {
        0
    } else {
        cfg.bridges
            .update_interval_s
            .saturating_sub(unix_now().saturating_sub(state.feed_at))
    };
    let mut next_feed_at = if cfg.bridges.auto_update {
        Instant::now() + Duration::from_secs(feed_remaining.max(20))
    } else {
        Instant::now() + Duration::from_secs(10 * 365 * 86_400)
    };
    let mut next_probe_at = if cfg.bridges.monitor {
        Instant::now() + Duration::from_secs(5)
    } else {
        Instant::now() + Duration::from_secs(10 * 365 * 86_400)
    };

    let mut ticker = tokio::time::interval(Duration::from_secs(10));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await;

    loop {
        tokio::select! {
            _ = cancel.changed() => {
                if *cancel.borrow() {
                    break;
                }
            }
            _ = ticker.tick() => {}
        }

        let mut changed = false;
        let mut current = ProbeState::load(&cfg);

        if cfg.bridges.auto_update && Instant::now() >= next_feed_at {
            let mut feed_state = current.clone();
            match bridge_feed::update(&cfg, &mut feed_state, false).await {
                Ok(summary) => {
                    if summary.changed {
                        info!(
                            target: "torbor::engine::bridges",
                            fresh = summary.fresh,
                            country = ?summary.country,
                            source = %summary.source,
                            "background bridge feed refreshed"
                        );
                        current = feed_state;
                        changed = true;
                        if cfg.bridges.monitor {
                            // Probe new lines soon instead of waiting a full interval.
                            next_probe_at = Instant::now();
                        }
                    }
                    next_feed_at = Instant::now()
                        + Duration::from_secs(cfg.bridges.update_interval_s.max(60));
                }
                Err(err) => {
                    warn!(
                        target: "torbor::engine::bridges",
                        error = %err,
                        "background bridge feed update failed; retrying later"
                    );
                    current.feed_error = Some(format!("{err:#}"));
                    changed = true;
                    next_feed_at = Instant::now()
                        + Duration::from_secs(300.min(cfg.bridges.update_interval_s.max(60)));
                }
            }
        }

        if cfg.bridges.monitor && Instant::now() >= next_probe_at {
            let now = unix_now();
            let (batch, burst) = pick_due(&cfg, &current, now);
            if batch.is_empty() {
                current.monitor_at = now;
                let _ = current.save(&cfg);
                changed = true;
            } else {
                info!(
                    target: "torbor::engine::bridges",
                    count = batch.len(),
                    burst,
                    "background bridge monitor probing candidates"
                );
                let mut progress = |done: usize, total: usize, line: &str, record: &ProbeRecord| {
                    let transport = {
                        let value = bridges::transport_of(line);
                        if value.is_empty() { "direct".to_owned() } else { value }
                    };
                    let address = bridges::address_of(line);
                    if record.ok {
                        info!(
                            target: "torbor::engine::bridges",
                            done,
                            total,
                            transport = %transport,
                            address = %address,
                            score = bridges::score(std::slice::from_ref(record)),
                            bootstrap_ms = record.bootstrap_ms,
                            latency_ms = record.latency_ms,
                            "background bridge check ok"
                        );
                    } else {
                        warn!(
                            target: "torbor::engine::bridges",
                            done,
                            total,
                            transport = %transport,
                            address = %address,
                            error = ?record.error,
                            "background bridge check failed"
                        );
                    }
                };
                bridges::probe_many(&cfg, &batch, &mut current, &mut progress).await;
                current.monitor_at = unix_now();
                current.monitor_rounds = current.monitor_rounds.saturating_add(1);
                if let Err(err) = current.save(&cfg) {
                    warn!(
                        target: "torbor::engine::bridges",
                        error = %err,
                        "failed to save bridge monitor state"
                    );
                }
                changed = true;
            }
            let delay = if burst {
                Duration::from_secs(120)
            } else {
                interval
            };
            next_probe_at = Instant::now() + delay;
        }

        if changed {
            let mut guard = lock(&status);
            bridges::sync_status_from_state(&cfg, &current, &mut guard);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_pick_includes_unprobed_fresh_bridges() {
        let mut cfg = Config::default();
        cfg.bridges.enabled = true;
        cfg.bridges.include_builtin = false;
        cfg.bridges.monitor_interval_s = 60;
        // Make the test independent of whether a PT client is installed.
        cfg.bridges
            .pt_paths
            .insert("obfs4".to_owned(), "/nonexistent/torbor-test-lyrebird".into());
        let raw = bridges::BUILTIN_LINES[0]
            .strip_prefix("Bridge ")
            .unwrap();
        let line = bridges::normalize_line(raw).unwrap();
        let mut state = ProbeState::default();
        state.fresh.push(bridges::FreshBridge {
            line,
            source: "bridgedb".to_owned(),
            added_at: 1,
        });
        let (batch, burst) = pick_due(&cfg, &state, 1_000);
        assert!(burst);
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].source, Source::Fresh);
    }
}
