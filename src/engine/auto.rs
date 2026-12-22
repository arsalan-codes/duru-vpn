use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use arti_client::TorClient;
use tokio::task::JoinSet;
use tracing::{info, warn};

use crate::config::{BridgeMode, Config};

use super::{bridges, create_client, quality, runtime::EngineRuntime, status::BridgesStatus};

const ROUTE_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_BRIDGES: usize = 3;

type Route = (
    Arc<TorClient<EngineRuntime>>,
    Arc<Mutex<BridgesStatus>>,
    Vec<String>,
);

pub(super) fn bridge_routes(ranked: &[bridges::Ranked]) -> Vec<String> {
    let mut transports = BTreeSet::new();
    let mut routes = Vec::new();
    let now = super::unix_now();
    let usable = |entry: &&bridges::Ranked| {
        entry.pt_available
            && !entry.last.as_ref().is_some_and(|last| {
                !last.ok && now.saturating_sub(last.at) < bridges::FAILED_RETRY_S
            })
    };
    // Give the strongest measured routes priority, then use the remaining
    // slot to diversify the race when another transport is available.
    for entry in ranked
        .iter()
        .filter(|entry| {
            entry.pt_available
                && entry.last.as_ref().is_some_and(|last| {
                    last.ok && now.saturating_sub(last.at) <= bridges::PROBE_TTL_S
                })
        })
        .take(MAX_BRIDGES - 1)
    {
        transports.insert(&entry.candidate.transport);
        routes.push(entry.candidate.line.clone());
    }
    for entry in ranked.iter().filter(usable) {
        if routes.len() == MAX_BRIDGES {
            break;
        }
        if transports.insert(&entry.candidate.transport) {
            routes.push(entry.candidate.line.clone());
        }
    }
    // Use spare slots for other candidates when few transports are installed.
    for entry in ranked.iter().filter(|entry| entry.pt_available) {
        if routes.len() >= MAX_BRIDGES {
            break;
        }
        if !routes.contains(&entry.candidate.line) {
            routes.push(entry.candidate.line.clone());
        }
    }
    routes.truncate(MAX_BRIDGES);
    routes
}

pub(super) fn pinned_bridge(cfg: &Config) -> bool {
    cfg.bridges.enabled
        && cfg.bridges.mode == BridgeMode::Manual
        && cfg
            .bridges
            .selected
            .as_deref()
            .is_some_and(|line| !line.trim().is_empty())
}

pub(super) async fn select(cfg: &Config, state: &bridges::ProbeState) -> Result<Route> {
    let mut routes = vec![Vec::new()];
    if pinned_bridge(cfg) {
        // An explicitly pinned bridge is a routing constraint.
        routes = vec![bridges::selection(cfg, state)?];
    } else {
        let ranked = bridges::rank(cfg, state, &bridges::candidates(cfg, state));
        routes.extend(bridge_routes(&ranked).into_iter().map(|line| vec![line]));
    }

    info!(candidates = routes.len(), "checking available Tor routes");
    let mut attempts = JoinSet::new();
    for lines in routes {
        let mut candidate = cfg.clone();
        let kind = match lines.first() {
            None => "Tor direct".to_owned(),
            Some(line) => {
                let key = bridges::fnv1a_hex(line);
                candidate.paths.data_dir = candidate.paths.data_dir.join("auto").join(&key);
                candidate.paths.cache_dir = candidate.paths.cache_dir.join("auto").join(&key);
                let transport = bridges::transport_of(line);
                if transport.is_empty() {
                    "Tor bridge".to_owned()
                } else {
                    transport
                }
            }
        };
        attempts.spawn(async move {
            let started = Instant::now();
            let result = tokio::time::timeout(ROUTE_TIMEOUT, async {
                let client = create_client(&candidate, &lines).await?;
                client.bootstrap().await.context("bootstrap failed")?;
                let bootstrap = started.elapsed().as_secs_f64() * 1000.;
                // Measure real exit streams separately from bootstrap. One
                // unreachable origin must not eliminate a working Tor client.
                let check = |host: &'static str| {
                    let client = client.clone();
                    async move {
                        let before = Instant::now();
                        let result = tokio::time::timeout(
                            Duration::from_secs(10),
                            client.connect((host, 443)),
                        )
                        .await;
                        matches!(result, Ok(Ok(_))).then(|| before.elapsed().as_secs_f64() * 1000.)
                    }
                };
                let a = check("example.com");
                let b = check("speed.cloudflare.com");
                tokio::pin!(a, b);
                let (first, other) = tokio::select! {
                    r = &mut a => (r, b),
                    r = &mut b => (r, a),
                };
                let second = if first.is_some() {
                    tokio::time::timeout(Duration::from_secs(3), other)
                        .await
                        .ok()
                        .flatten()
                } else {
                    other.await
                };
                let samples: Vec<_> = [first, second].into_iter().flatten().collect();
                if samples.is_empty() {
                    bail!("exit streams failed");
                }
                let score = quality::live(&samples, bootstrap, 2 - samples.len());
                Ok::<_, anyhow::Error>((client, score))
            })
            .await
            .context("route timed out")
            .and_then(|result| result);
            (kind, lines, started.elapsed(), result)
        });
    }

    let mut best = None;
    let mut deadline = tokio::time::Instant::now() + ROUTE_TIMEOUT + Duration::from_secs(1);
    while let Ok(Some(attempt)) = tokio::time::timeout_at(deadline, attempts.join_next()).await {
        match attempt {
            Ok((kind, lines, elapsed, Ok((client, live)))) => {
                let penalty = lines
                    .first()
                    .and_then(|line| state.records.get(line))
                    .filter(|records| {
                        records.last().is_some_and(|last| {
                            super::unix_now().saturating_sub(last.at) <= bridges::PROBE_TTL_S
                        })
                    })
                    .and_then(|records| bridges::score(records))
                    .map_or(0., |score| f64::from(100 - score.clamp(0, 100)) * 3.);
                let score = live + penalty;
                if best.is_none() {
                    deadline =
                        deadline.min(tokio::time::Instant::now() + Duration::from_millis(1250));
                }
                if best
                    .as_ref()
                    .is_none_or(|(current, _, _, _, _)| score < *current)
                {
                    best = Some((score, kind, lines, elapsed, client));
                }
            }
            Ok((kind, _, _, Err(error))) => warn!(route = %kind, %error, "Tor route failed"),
            Err(error) => warn!(%error, "Tor route check stopped unexpectedly"),
        }
    }
    attempts.shutdown().await;
    if let Some((score, kind, lines, elapsed, client)) = best {
        info!(route=%kind,elapsed_ms=elapsed.as_millis(),cost_ms=score as u64,"selected verified Tor route");
        let active = !lines.is_empty();
        let mut status = BridgesStatus {
            enabled: active,
            active,
            mode: "auto".to_owned(),
            count: lines.len(),
            transports: if active {
                vec![kind.clone()]
            } else {
                Vec::new()
            },
            summary: kind,
            ..BridgesStatus::default()
        };
        bridges::sync_status_from_state(cfg, state, &mut status);
        return Ok((client, Arc::new(Mutex::new(status)), lines));
    }
    bail!(
        "Auto could not establish an exit stream through any available Tor route. Check the network or configure a bridge."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_candidates_are_bounded_and_do_not_require_builtin_bridges() {
        let mut cfg = Config::default();
        cfg.bridges.include_builtin = false;
        for i in 1..8 {
            cfg.tor.bridges.push(format!(
                "Bridge 192.0.2.{i}:443 1111111111111111111111111111111111111111"
            ));
        }
        let state = bridges::ProbeState::default();
        let routes = bridge_routes(&bridges::rank(
            &cfg,
            &state,
            &bridges::candidates(&cfg, &state),
        ));
        assert_eq!(routes.len(), MAX_BRIDGES);
        assert!(routes.iter().all(|route| cfg.tor.bridges.contains(route)));
    }
}
