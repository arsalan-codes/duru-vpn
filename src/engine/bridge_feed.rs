//! Fresh bridge feed: fetch up-to-date bridge lines from Tor Project's Moat /
//! BridgeDB distribution service and optional plain Tor relays from Onionoo,
//! validate them, merge them into the candidate list and persist them in the
//! probe state so `auto` mode can rank and use them.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use anyhow::{anyhow, Result};
use serde::Deserialize;
use tracing::{info, warn};

use super::bridges::{self, FreshBridge, ProbeRecord, ProbeState};
use super::unix_now;
use crate::config::Config;

const MOAT: &str = "https://bridges.torproject.org/moat/circumvention";
const ONIONOO: &str = "https://onionoo.torproject.org/details";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const FETCH_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Debug, Deserialize)]
struct MoatReply {
    #[serde(default)]
    settings: Vec<MoatSetting>,
    #[serde(default)]
    country: String,
}

#[derive(Debug, Deserialize)]
struct MoatSetting {
    #[serde(default)]
    bridges: MoatBridges,
}

#[derive(Debug, Default, Deserialize)]
struct MoatBridges {
    #[serde(default, rename = "type")]
    _kind: String,
    #[serde(default)]
    bridge_strings: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct OnionooReply {
    #[serde(default)]
    relays: Vec<OnionooRelay>,
}

#[derive(Debug, Deserialize)]
struct OnionooRelay {
    #[serde(default)]
    fingerprint: Option<String>,
    #[serde(default)]
    or_addresses: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default)]
struct Fetched {
    lines: Vec<FreshBridge>,
    country: Option<String>,
    sources: BTreeSet<String>,
    errors: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct FeedSummary {
    pub changed: bool,
    pub fetched: usize,
    pub fresh: usize,
    pub country: Option<String>,
    pub source: String,
    pub updated_at: u64,
}

fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        // Never inherit HTTP(S)_PROXY from the environment: the feed is
        // fetched before any tunnel exists, and a stale system proxy
        // (possibly our own previous local proxy) must not black-hole it.
        .no_proxy()
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(Duration::from_secs(6))
        .user_agent(format!("DuruVPN/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|err| anyhow!("http client: {err}"))
}

async fn bounded_json<T: serde::de::DeserializeOwned>(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<T> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(anyhow!("bridge feed response exceeded its size limit"));
        }
        bytes.extend(chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

async fn moat_settings(
    client: &reqwest::Client,
    base: &str,
    country: Option<&str>,
) -> std::result::Result<(Vec<String>, Option<String>), String> {
    let body = match country {
        Some(code) => serde_json::json!({ "country": code.to_ascii_lowercase() }),
        None => serde_json::json!({}),
    };
    let response = client
        .post(format!("{base}/settings"))
        .header("Content-Type", "application/vnd.api+json")
        .json(&body)
        .send()
        .await
        .map_err(|err| format!("Moat settings request failed: {err}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Moat settings answered HTTP {}",
            response.status().as_u16()
        ));
    }
    let reply: MoatReply = bounded_json(response, 1024 * 1024)
        .await
        .map_err(|err| format!("Moat settings response was invalid: {err}"))?;
    let mut lines = Vec::new();
    for setting in reply.settings {
        for line in setting.bridges.bridge_strings {
            lines.push(line);
        }
    }
    let answered_country = if reply.country.trim().is_empty() {
        None
    } else {
        Some(reply.country.trim().to_ascii_uppercase())
    };
    Ok((lines, answered_country))
}

async fn moat_builtin(client: &reqwest::Client, base: &str) -> std::result::Result<Vec<String>, String> {
    let response = client
        .get(format!("{base}/builtin"))
        .send()
        .await
        .map_err(|err| format!("Moat builtin request failed: {err}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Moat builtin answered HTTP {}",
            response.status().as_u16()
        ));
    }
    let grouped: BTreeMap<String, Vec<String>> = bounded_json(response, 1024 * 1024)
        .await
        .map_err(|err| format!("Moat builtin response was invalid: {err}"))?;
    let mut lines = Vec::new();
    for (kind, entries) in grouped {
        if kind.starts_with("meek") {
            continue;
        }
        lines.extend(entries);
    }
    Ok(lines)
}

fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

async fn onionoo_relays(
    client: &reqwest::Client,
    limit: usize,
) -> std::result::Result<Vec<String>, String> {
    let response = client
        .get(ONIONOO)
        .query(&[
            ("type", "relay"),
            ("running", "true"),
            ("fields", "fingerprint,or_addresses"),
        ])
        .send()
        .await
        .map_err(|err| format!("Onionoo request failed: {err}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Onionoo answered HTTP {}",
            response.status().as_u16()
        ));
    }
    let reply: OnionooReply = bounded_json(response, 8 * 1024 * 1024)
        .await
        .map_err(|err| format!("Onionoo response was invalid: {err}"))?;
    let mut lines: Vec<String> = Vec::new();
    for relay in reply.relays {
        let Some(fingerprint) = relay.fingerprint else {
            continue;
        };
        let fingerprint = fingerprint.trim().to_ascii_uppercase();
        if fingerprint.len() != 40 || !fingerprint.chars().all(|ch| ch.is_ascii_hexdigit()) {
            continue;
        }
        for address in relay.or_addresses.unwrap_or_default() {
            let Ok(addr) = address.parse::<std::net::SocketAddr>() else {
                continue;
            };
            if !addr.is_ipv4() || !matches!(addr.port(), 80 | 443) {
                continue;
            }
            lines.push(format!("{addr} {fingerprint}"));
        }
    }
    lines.sort();
    lines.dedup();
    // Stable per-day shuffle so the fresh list rotates without random state.
    let epoch_day = unix_now() / 86_400;
    lines.sort_by_cached_key(|line| fnv1a(&format!("{epoch_day}:{line}")));
    lines.truncate(limit);
    Ok(lines)
}

async fn fetch(cfg: &Config) -> Fetched {
    let mut fetched = Fetched::default();
    let client = match http_client() {
        Ok(client) => client,
        Err(err) => {
            fetched.errors.push(format!("{err:#}"));
            return fetched;
        }
    };

    fetch_from(cfg, &client, MOAT).await
}

async fn fetch_from(cfg: &Config, client: &reqwest::Client, moat: &str) -> Fetched {
    let mut fetched = Fetched::default();
    let mut country = cfg.bridges.fetch_country.clone();
    // Moat can infer the distribution when no country override is set.
    // Fetch independently so a slow source doesn't discard another source's data.
    let (settings, builtin, relays) = tokio::join!(
        moat_settings(client, moat, country.as_deref()),
        moat_builtin(client, moat),
        async {
            if cfg.bridges.fetch_relays {
                onionoo_relays(client, (cfg.bridges.max_fresh / 3).clamp(2, 8)).await
            } else {
                Ok(Vec::new())
            }
        },
    );
    let mut raw_lines = [Vec::new(), Vec::new(), Vec::new()];
    match settings {
        Ok((lines, answered_country)) => {
            country = answered_country.or(country);
            raw_lines[0] = lines;
        }
        Err(err) => fetched.errors.push(err),
    }
    match builtin {
        Ok(lines) => raw_lines[1] = lines,
        Err(err) => fetched.errors.push(err),
    }
    match relays {
        Ok(lines) => raw_lines[2] = lines,
        Err(err) => fetched.errors.push(err),
    }

    let now = unix_now();
    let mut seen = BTreeSet::new();
    let mut available = BTreeMap::new();
    let limit = cfg.bridges.max_fresh.clamp(1, 64);
    // Interleave independent lists so a long first source cannot consume
    // the entire cache before seeing the second source or opted-in relays.
    let longest = raw_lines.iter().map(Vec::len).max().unwrap_or(0);
    let providers = ["bridgedb", "builtin", "onionoo"];
    let rows = (0..longest).flat_map(|i| raw_lines.iter().zip(providers)
        .filter_map(move |(list, source)| list.get(i).map(|raw| (raw, source))));
    for (raw, source) in rows {
        let Some(line) = bridges::normalize_line(raw) else {
            continue;
        };
        if !seen.insert(line.clone()) {
            continue;
        }
        let transport = bridges::transport_of(&line);
        if !*available.entry(transport.clone()).or_insert_with(||
            transport.is_empty() || bridges::pt_for(cfg, &transport).is_some()
        ) {
            continue;
        }
        fetched.sources.insert(source.to_owned());
        fetched.lines.push(FreshBridge {
            line,
            source: source.to_owned(),
            added_at: now,
        });
        if fetched.lines.len() >= limit {
            break;
        }
    }
    fetched.country = country;
    fetched
}

fn recently_working(record: Option<&ProbeRecord>, now: u64) -> bool {
    record.is_some_and(|last| {
        last.ok && now.saturating_sub(last.at) <= bridges::PROBE_TTL_S
    })
}

fn merge_candidates(
    state: &ProbeState, incoming: Vec<FreshBridge>, max: usize, now: u64,
) -> Vec<FreshBridge> {
    // Reserve room for recent, proven candidates even when the new feed is
    // full. Drop duplicates and prefer today's results for identical lines.
    let mut seen = BTreeSet::new();
    let mut proven: Vec<_> = state.fresh.iter().filter_map(|entry| {
        let history = state.records.get(&entry.line)?;
        recently_working(history.last(), now).then(|| (bridges::score(history), entry))
    }).collect();
    proven.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let working = proven.into_iter().take(max / 3).map(|(_, entry)| {
        incoming.iter().find(|new| new.line == entry.line).unwrap_or(entry).clone()
    }).collect::<Vec<_>>();
    let mut merged = Vec::with_capacity(max);
    for entry in working.into_iter().chain(incoming) {
        if seen.insert(entry.line.clone()) {
            merged.push(entry);
        }
        if merged.len() == max {
            break;
        }
    }
    merged
}

/// Refresh the fresh bridge feed when `force` is set or `auto_update` is on
/// and the update interval has elapsed. Updates and saves `state`.
pub async fn update(
    cfg: &Config,
    state: &mut ProbeState,
    force: bool,
) -> Result<FeedSummary> {
    super::install_crypto_provider();
    let now = unix_now();
    let due = (state.feed_at == 0
        || now.saturating_sub(state.feed_at) >= cfg.bridges.update_interval_s)
        && (state.feed_failed_at == 0 || now.saturating_sub(state.feed_failed_at) >= 900);
    if !force && (!cfg.bridges.auto_update || !due) {
        return Ok(FeedSummary {
            changed: false,
            fetched: state.fresh.len(),
            fresh: state.fresh.len(),
            country: state.feed_country.clone(),
            source: state.feed_source.clone(),
            updated_at: state.feed_at,
        });
    }

    info!(
        target: "duru_vpn::engine::bridges",
        "refreshing fresh bridge feed from Tor Moat/Onionoo"
    );
    let fetched = match tokio::time::timeout(FETCH_TIMEOUT, fetch(cfg)).await {
        Ok(fetched) => fetched,
        Err(_) => {
            let message = format!(
                "bridge feed timed out after {}s",
                FETCH_TIMEOUT.as_secs()
            );
            state.feed_failed_at = now;
            state.feed_error = Some(message.clone());
            let _ = state.save(cfg);
            return Err(anyhow!(message));
        }
    };

    if fetched.lines.is_empty() {
        let message = if fetched.errors.is_empty() {
            "bridge feed returned no usable bridge lines".to_owned()
        } else {
            fetched.errors.join("; ")
        };
        state.feed_failed_at = now;
        state.feed_error = Some(message.clone());
        let _ = state.save(cfg);
        warn!(target: "duru_vpn::engine::bridges", error = %message, "fresh bridge feed update produced nothing");
        return Err(anyhow!(message));
    }

    let max = cfg.bridges.max_fresh.clamp(1, 64);
    let fetched_count = fetched.lines.len();
    if !cfg.bridges.fetch_relays {
        state.fresh.retain(|entry| entry.source != "onionoo");
    }
    state.fresh = merge_candidates(state, fetched.lines, max, now);
    state.feed_at = now;
    state.feed_failed_at = 0;
    state.feed_country = fetched.country;
    state.feed_source = fetched.sources.into_iter().collect::<Vec<_>>().join("+");
    // A partial success is still usable, but surface missing providers.
    state.feed_error = (!fetched.errors.is_empty()).then(|| fetched.errors.join("; "));
    state.save(cfg)?;
    info!(
        target: "duru_vpn::engine::bridges",
        fetched = fetched_count,
        fresh = state.fresh.len(),
        country = ?state.feed_country,
        source = %state.feed_source,
        "fresh bridge feed updated"
    );
    Ok(FeedSummary {
        changed: true,
        fetched: fetched_count,
        fresh: state.fresh.len(),
        country: state.feed_country.clone(),
        source: state.feed_source.clone(),
        updated_at: now,
    })
}


#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn deduplicates_moat_feeds_and_accepts_settings_without_bridges() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let bridge = "192.0.2.1:443 1111111111111111111111111111111111111111";
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let count = stream.read(&mut request).await.unwrap();
                let first_line = String::from_utf8_lossy(&request[..count]);
                let body = if first_line.starts_with("POST /settings ") {
                    serde_json::json!({"country":"US","settings":[{},{"bridges":{"bridge_strings":[
                        bridge, bridge, "192.0.2.2:443 2222222222222222222222222222222222222222",
                        "192.0.2.3:443 3333333333333333333333333333333333333333"
                    ]}}]})
                } else {
                    assert!(first_line.starts_with("GET /builtin "));
                    serde_json::json!({"vanilla":[
                        "192.0.2.4:443 4444444444444444444444444444444444444444", bridge
                    ]})
                }.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(), body
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        let mut cfg = Config::default();
        cfg.bridges.fetch_relays = false;
        cfg.bridges.max_fresh = 3;
        let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(2)).build().unwrap();
        let fetched = fetch_from(&cfg, &client, &base).await;
        server.await.unwrap();
        assert_eq!(fetched.country.as_deref(), Some("US"));
        assert_eq!(fetched.lines.len(), 3);
        assert_eq!(fetched.lines[1].source, "builtin");
        assert!(fetched.lines[2].line.contains("192.0.2.2:"));
        assert!(fetched.errors.is_empty(), "{:?}", fetched.errors);
    }

    #[test]
    fn strongest_cached_bridge_survives_and_uses_updated_metadata() {
        let item = |line: &str, added_at| FreshBridge {
            line: line.into(), source: "bridgedb".into(), added_at,
        };
        let mut state = ProbeState::default();
        for (line, latency) in [("slow", 1800), ("fast", 90)] {
            state.fresh.push(item(line, 1));
            state.record(line, ProbeRecord {
                ok: true, bootstrap_ms: Some(2000), latency_ms: Some(latency),
                at: 5, error: None,
            });
        }
        let result = merge_candidates(&state, vec![item("a", 9), item("b", 9), item("fast", 9)], 3, 10);
        assert_eq!(result[0].line, "fast");
        assert_eq!(result[0].added_at, 9);
        assert_eq!(result.len(), 3);
    }

    #[test]
    fn new_candidates_do_not_evict_recently_working_cache() {
        let now = 90_000;
        let item = |name: &str| FreshBridge { line: name.to_owned(), source: "bridgedb".to_owned(), added_at: now };
        let mut state = ProbeState {
            fresh: vec![item("working"), item("untested")],
            ..Default::default()
        };
        state.record("working", ProbeRecord {
            ok: true, bootstrap_ms: Some(5_000), latency_ms: Some(85), error: None, at: now - 60,
        });
        let result = merge_candidates(&state, vec![item("fresh-a"), item("fresh-a"), item("fresh-b"), item("fresh-c")], 3, now);
        assert_eq!(result.into_iter().map(|entry| entry.line).collect::<Vec<_>>(), ["working", "fresh-a", "fresh-b"]);
    }
}
