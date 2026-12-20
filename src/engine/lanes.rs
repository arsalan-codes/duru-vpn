use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use arti_client::{CountryCode, DataStream, StreamPrefs, TorClient};
use tracing::{debug, info, warn};

use super::runtime::EngineRuntime;
use crate::config::split_target;

/// A set of isolated circuit pools ("lanes").
///
/// With one lane, all streams share the default pool and Arti's preemptive
/// circuits are fully usable. With more lanes, each lane gets its own
/// [`arti_client::IsolationToken`] and is warmed by a canary stream.
pub struct LaneSet {
    prefs: Vec<StreamPrefs>,
}

impl LaneSet {
    pub fn new(count: usize) -> Self {
        Self::with_exit_country(count, None)
    }

    pub fn with_exit_country(count: usize, exit_country: Option<CountryCode>) -> Self {
        let count = count.clamp(1, 16);
        let mut prefs = Vec::with_capacity(count);
        for _ in 0..count {
            let mut lane = StreamPrefs::default();
            if count > 1 {
                lane.new_isolation_group();
            }
            if let Some(country) = exit_country {
                lane.exit_country(country);
            }
            prefs.push(lane);
        }
        Self { prefs }
    }

    pub fn len(&self) -> usize {
        self.prefs.len()
    }

    pub fn prefs(&self, lane: usize) -> &StreamPrefs {
        &self.prefs[lane % self.prefs.len()]
    }

    /// Pick the lane for a destination, using eTLD+1 so that a site's
    /// subdomains stay on the same circuit.
    pub fn lane_for(&self, host: &str) -> usize {
        let host = host.to_ascii_lowercase();
        let key = psl::domain_str(&host).unwrap_or(host.as_str());
        (fnv1a(key) % self.prefs.len() as u64) as usize
    }

    /// Connect with staggered failover across lanes.
    ///
    /// The first attempt uses the destination's preferred lane; if it has not
    /// completed within a short grace period, another lane starts in parallel
    /// (up to `attempts`). The first stream that connects wins and the other
    /// pending attempts are cancelled, so one slow/dead circuit does not add
    /// its full timeout to every user connection.
    pub async fn connect(
        &self,
        client: &Arc<TorClient<EngineRuntime>>,
        host: &str,
        port: u16,
        attempts: usize,
        timeout: Duration,
    ) -> Result<(usize, DataStream)> {
        use tokio::task::JoinSet;

        let base = self.lane_for(host);
        let attempts = attempts.max(1);
        let stagger = Duration::from_millis(1200);
        let mut pending: JoinSet<(usize, Result<DataStream>)> = JoinSet::new();
        let mut launched = 0usize;
        let mut last_error: Option<anyhow::Error> = None;

        let spawn_attempt = |pending: &mut JoinSet<(usize, Result<DataStream>)>,
                             launched: &mut usize| {
            let lane = (base + *launched) % self.prefs.len();
            *launched += 1;
            let prefs = self.prefs(lane).clone();
            let client = client.clone();
            let host = host.to_owned();
            pending.spawn(async move {
                let outcome = match tokio::time::timeout(
                    timeout,
                    client.connect_with_prefs((host.as_str(), port), &prefs),
                )
                .await
                {
                    Ok(Ok(stream)) => Ok(stream),
                    Ok(Err(err)) => Err(err.into()),
                    Err(_) => Err(anyhow!("connect timed out after {}s", timeout.as_secs())),
                };
                (lane, outcome)
            });
        };

        loop {
            if launched < attempts && (launched == 0 || pending.is_empty()) {
                spawn_attempt(&mut pending, &mut launched);
            }
            if pending.is_empty() {
                if launched >= attempts {
                    break;
                }
                continue;
            }

            let joined = if launched < attempts {
                tokio::select! {
                    joined = pending.join_next() => Some(joined),
                    _ = tokio::time::sleep(stagger) => None,
                }
            } else {
                Some(pending.join_next().await)
            };

            match joined {
                None => {
                    // Stagger elapsed: start the next lane in parallel.
                    if launched < attempts {
                        spawn_attempt(&mut pending, &mut launched);
                    }
                }
                Some(Some(Ok((lane, Ok(stream))))) => {
                    debug!(lane, port, "stream connected");
                    return Ok((lane, stream));
                }
                Some(Some(Ok((lane, Err(err))))) => {
                    warn!(lane, port, error = %err, "stream connect failed");
                    last_error = Some(err);
                }
                Some(Some(Err(err))) => {
                    warn!(port, error = %err, "stream connect task failed");
                    last_error = Some(anyhow!("connect task failed: {err}"));
                }
                Some(None) => {}
            }
        }

        Err(last_error.unwrap_or_else(|| anyhow!("no lanes available")))
    }
}

/// Build one circuit per lane with a throwaway stream, in parallel, so the
/// first real connection does not pay the circuit-build cost. Each lane tries
/// the configured target and then a couple of well-known fallbacks in case an
/// exit policy blocks the first one.
pub async fn prewarm(
    client: Arc<TorClient<EngineRuntime>>,
    lanes: Arc<LaneSet>,
    target: String,
) {
    use tokio::task::JoinSet;

    let mut targets: Vec<String> = Vec::new();
    for candidate in [target, "www.torproject.org:443".to_owned(), "cloudflare.com:443".to_owned()] {
        if !candidate.trim().is_empty() && !targets.contains(&candidate) {
            targets.push(candidate);
        }
    }
    let targets = Arc::new(targets);
    let mut set: JoinSet<(usize, Option<(String, String)>)> = JoinSet::new();
    for lane in 0..lanes.len() {
        let client = client.clone();
        let prefs = lanes.prefs(lane).clone();
        let targets = targets.clone();
        set.spawn(async move {
            let mut last_error: Option<(String, String)> = None;
            for target in targets.iter() {
                let Some((host, port)) = split_target(target) else {
                    last_error = Some((target.clone(), "invalid target".to_owned()));
                    continue;
                };
                let connect = client.connect_with_prefs((host.as_str(), port), &prefs);
                match tokio::time::timeout(Duration::from_secs(30), connect).await {
                    Ok(Ok(_stream)) => return (lane, None),
                    Ok(Err(err)) => last_error = Some((target.clone(), err.to_string())),
                    Err(_) => last_error = Some((target.clone(), "timed out".to_owned())),
                }
            }
            (lane, last_error)
        });
    }

    while let Some(joined) = set.join_next().await {
        match joined {
            Ok((lane, None)) => info!(lane, "lane prewarmed"),
            Ok((lane, Some((target, error)))) => {
                warn!(lane, target = %target, error = %error, "lane prewarm failed");
            }
            Err(err) => warn!(error = %err, "lane prewarm task failed"),
        }
    }
}

fn fnv1a(value: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subdomains_share_a_lane() {
        let lanes = LaneSet::new(4);
        assert_eq!(
            lanes.lane_for("www.example.com"),
            lanes.lane_for("static.example.com")
        );
        assert_eq!(
            lanes.lane_for("a.example.co.uk"),
            lanes.lane_for("b.example.co.uk")
        );
    }

    #[test]
    fn single_lane_always_wins() {
        let lanes = LaneSet::new(1);
        assert_eq!(lanes.lane_for("example.com"), 0);
        assert_eq!(lanes.len(), 1);
        assert_eq!(LaneSet::new(0).len(), 1);
    }

    #[test]
    fn lane_selection_is_stable() {
        let lanes = LaneSet::new(8);
        assert_eq!(lanes.lane_for("example.com"), lanes.lane_for("EXAMPLE.com"));
    }

    #[test]
    fn exit_country_applies_to_every_lane_preference() {
        let country: CountryCode = "NL".parse().unwrap();
        let lanes = LaneSet::with_exit_country(3, Some(country));
        assert_eq!(lanes.len(), 3);
        // Every lane pref must carry the country; building the set must not panic.
        for lane in 0..lanes.len() {
            assert!(format!("{:?}", lanes.prefs(lane)).contains("NL"));
        }
    }
}
