//! Maintains a local bridge ranking without delaying tunnels that can use the cache.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use tokio::task::JoinHandle;
use tracing::{info, warn};

use super::bridge_feed;
use super::bridges::{self, Candidate, ProbeState, Source};
use super::status::BridgesStatus;
use super::unix_now;
use crate::config::Config;

pub const DAY: u64 = 86_400;
const DAILY_PROBES: usize = 8;
const NEW_PROBES: usize = 3;

pub struct MonitorHandle(JoinHandle<()>);

impl MonitorHandle {
    pub async fn stop(mut self) {
        self.0.abort();
        let _ = (&mut self.0).await;
    }
}

impl Drop for MonitorHandle {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn daily_batch(cfg: &Config, state: &ProbeState, now: u64) -> Vec<Candidate> {
    let ranked = bridges::rank(cfg, state, &bridges::candidates(cfg, state));
    let usable = ranked.iter().filter(|entry| entry.pt_available);
    let mut batch = Vec::new();
    let mut seen = BTreeSet::new();
    // Explore a mix of providers and transports before filling with the
    // strongest due candidates. Give an overdue failure a recovery slot.
    let providers: std::collections::BTreeMap<_, _> = state
        .fresh
        .iter()
        .map(|entry| (&entry.line, &entry.source))
        .collect();
    let mut groups = BTreeSet::new();
    let fresh = usable
        .clone()
        .filter(|entry| entry.last.is_none() && entry.candidate.source == Source::Fresh);
    let diverse = fresh.clone().filter(|entry| {
        groups.insert((
            providers.get(&entry.candidate.line),
            &entry.candidate.transport,
        ))
    });
    for entry in diverse.chain(fresh) {
        if seen.insert(entry.candidate.line.clone()) {
            batch.push(entry.candidate.clone());
        }
        if batch.len() >= NEW_PROBES {
            break;
        }
    }
    if let Some(retry) = usable
        .clone()
        .filter_map(|entry| {
            let last = entry.last.as_ref()?;
            (!last.ok && now.saturating_sub(last.at) >= bridges::FAILED_RETRY_S)
                .then_some((last.at, &entry.candidate))
        })
        .min_by_key(|(at, _)| *at)
    {
        seen.insert(retry.1.line.clone());
        batch.push(retry.1.clone());
    }
    for entry in usable.filter(|entry| {
        entry.last.as_ref().is_none_or(|last| {
            let age = now.saturating_sub(last.at);
            age >= if last.ok {
                DAY
            } else {
                bridges::FAILED_RETRY_S
            }
        })
    }) {
        if seen.insert(entry.candidate.line.clone()) {
            batch.push(entry.candidate.clone());
        }
        if batch.len() >= DAILY_PROBES {
            break;
        }
    }
    batch
}

/// Refresh due feed data and run one bounded probe round per 24 hours.
/// The lease is shared by the GUI, CLI and engine across processes.
pub async fn run_daily(cfg: &Config) -> Result<()> {
    if !cfg.bridges.auto_update && !cfg.bridges.monitor {
        return Ok(());
    }
    let Some(_lease) = ProbeState::try_lease(cfg)? else {
        return Ok(());
    };
    let mut state = ProbeState::load(cfg);
    if let Err(error) = bridge_feed::update(cfg, &mut state, false).await {
        warn!(%error, "bridge refresh failed; keeping the cached candidates");
    }

    let now = unix_now();
    if bridges::linux_tun_running(cfg) {
        return Ok(());
    }
    if !cfg.bridges.monitor || (state.daily_at != 0 && now.saturating_sub(state.daily_at) < DAY) {
        return Ok(());
    }
    let batch = daily_batch(cfg, &state, now);
    if batch.is_empty() {
        return Ok(());
    }

    info!(
        candidates = batch.len(),
        "checking the daily Tor bridge candidates"
    );
    let completed = bridges::probe_many(cfg, &batch, &mut state, |_, _, _, _| {}).await;
    if !completed.is_empty() && !bridges::linux_tun_running(cfg) {
        state.daily_at = unix_now();
        state.records.retain(|_, history| {
            history
                .last()
                .is_some_and(|last| state.daily_at.saturating_sub(last.at) <= 14 * DAY)
        });
        state.monitor_at = state.daily_at;
        state.monitor_rounds = state.monitor_rounds.saturating_add(1);
        state.save(cfg)?;
        let working = completed.iter().filter(|(_, probe)| probe.ok).count();
        info!(
            tested = completed.len(),
            working, "saved the daily Tor bridge ranking"
        );
    }
    Ok(())
}

/// Poll cadence for an open app, including while its engine is stopped.
pub async fn wait_for_scheduler() {
    tokio::time::sleep(Duration::from_secs(900)).await;
}

pub fn spawn(cfg: Config, status: Arc<Mutex<BridgesStatus>>) -> MonitorHandle {
    MonitorHandle(tokio::spawn(async move {
        // Use the monitoring interval to check due work, not to repeatedly
        // build circuits for bridges that were already tested today.
        let interval = Duration::from_secs(cfg.bridges.monitor_interval_s.clamp(60, 1800));
        let mut timer = tokio::time::interval(interval);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            // While desktop Pause is engaged the system is direct by the
            // user's choice; bridge probes/fetches must not run then —
            // they would measure (and expose) the direct network.
            if super::pause::is_paused() {
                continue;
            }
            if let Err(error) = run_daily(&cfg).await {
                warn!(%error, "could not maintain the bridge ranking");
            }
            let state = ProbeState::load(&cfg);
            if let Ok(mut snapshot) = status.lock() {
                bridges::sync_status_from_state(&cfg, &state, &mut snapshot);
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridges::{FreshBridge, ProbeRecord};

    #[test]
    fn large_feeds_do_not_starve_alternate_sources_or_recovery() {
        let mut cfg = Config::default();
        cfg.bridges.include_builtin = false;
        let mut state = ProbeState::default();
        for i in 10..30 {
            let line = format!("Bridge 192.0.2.{i}:443 1111111111111111111111111111111111111111");
            state.fresh.push(FreshBridge {
                line: line.clone(),
                added_at: DAY,
                source: if i == 29 { "onionoo" } else { "bridgedb" }.into(),
            });
            if i == 28 {
                state.record(
                    &line,
                    ProbeRecord {
                        ok: false,
                        bootstrap_ms: None,
                        latency_ms: None,
                        error: None,
                        at: DAY,
                    },
                );
            }
        }
        let batch = daily_batch(&cfg, &state, 2 * DAY);
        assert_eq!(batch.len(), DAILY_PROBES);
        for address in [".28:", ".29:"] {
            assert!(batch.iter().any(|entry| entry.line.contains(address)));
        }
    }

    #[test]
    fn daily_batch_admits_new_bridges_and_skips_recent_checks() {
        let mut cfg = Config::default();
        cfg.bridges.include_builtin = false;
        let mut state = ProbeState::default();
        let now = 2 * DAY;
        for i in 1..=16 {
            let line = format!("Bridge 192.0.2.{i}:443 1111111111111111111111111111111111111111");
            state.fresh.push(FreshBridge {
                line: line.clone(),
                source: "bridgedb".into(),
                added_at: now,
            });
            if i == 1 {
                state.record(
                    &line,
                    ProbeRecord {
                        ok: true,
                        bootstrap_ms: Some(2000),
                        latency_ms: Some(90),
                        error: None,
                        at: now - 60,
                    },
                );
            }
        }
        let batch = daily_batch(&cfg, &state, now);
        assert_eq!(batch.len(), DAILY_PROBES);
        assert!(
            batch
                .iter()
                .all(|candidate| !candidate.line.contains("192.0.2.1:"))
        );
    }
}
