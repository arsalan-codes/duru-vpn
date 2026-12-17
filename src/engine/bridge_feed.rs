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
const TRACE_URL: &str = "https://www.cloudflare.com/cdn-cgi/trace";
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
    bridges: MoatBridges,
}

#[derive(Debug, Deserialize)]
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
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(Duration::from_secs(6))
        .user_agent(format!("Torbor/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|err| anyhow!("http client: {err}"))
}

async fn detect_country(client: &reqwest::Client) -> Option<String> {
    let response = client.get(TRACE_URL).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let text = response.text().await.ok()?;
    let code = text
        .lines()
        .find_map(|line| line.strip_prefix("loc="))?
        .trim()
        .to_ascii_uppercase();
    if code.len() == 2 && code.chars().all(|ch| ch.is_ascii_alphabetic()) {
        Some(code)
    } else {
        None
    }
}

async fn moat_settings(
    client: &reqwest::Client,
    country: Option<&str>,
) -> std::result::Result<(Vec<String>, Option<String>), String> {
    let body = match country {
        Some(code) => serde_json::json!({ "country": code.to_ascii_lowercase() }),
        None => serde_json::json!({}),
    };
    let response = client
        .post(format!("{MOAT}/settings"))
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
    let reply: MoatReply = response
        .json()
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

async fn moat_builtin(client: &reqwest::Client) -> std::result::Result<Vec<String>, String> {
    let response = client
        .get(format!("{MOAT}/builtin"))
        .send()
        .await
        .map_err(|err| format!("Moat builtin request failed: {err}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Moat builtin answered HTTP {}",
            response.status().as_u16()
        ));
    }
    let grouped: BTreeMap<String, Vec<String>> = response
        .json()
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
    let reply: OnionooReply = response
        .json()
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
    // Stable per-hour shuffle so the fresh list rotates without random state.
    let epoch_hour = unix_now() / 3600;
    lines.sort_by_key(|line| fnv1a(&format!("{epoch_hour}:{line}")));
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

    let explicit_country = cfg.bridges.fetch_country.clone();
    let mut country = explicit_country.clone();
    if country.is_none() {
        country = detect_country(&client).await;
    }

    // 1. Moat / BridgeDB country-specific bridges.
    let mut raw_lines: Vec<(String, &'static str)> = Vec::new();
    match moat_settings(&client, country.as_deref()).await {
        Ok((lines, answered)) => {
            if let Some(code) = answered {
                country = Some(code);
            }
            if lines.is_empty() && explicit_country.is_none() {
                // Moat currently returns settings for only some regions (for
                // example `ir`); ask for that distribution as a fallback so
                // the list still receives fresh bridges.
                if let Ok((fallback, answered)) = moat_settings(&client, Some("ir")).await {
                    if !fallback.is_empty() {
                        if let Some(code) = answered {
                            country = Some(code);
                        }
                        raw_lines.extend(fallback.into_iter().map(|l| (l, "bridgedb")));
                    }
                }
            } else {
                raw_lines.extend(lines.into_iter().map(|l| (l, "bridgedb")));
            }
        }
        Err(err) => fetched.errors.push(err),
    }

    // 2. Moat built-in lines (snowflake/obfs4 etc).
    match moat_builtin(&client).await {
        Ok(lines) => raw_lines.extend(lines.into_iter().map(|l| (l, "bridgedb"))),
        Err(err) => fetched.errors.push(err),
    }

    // 3. Optional fresh plain Tor relays as vanilla bridges.
    if cfg.bridges.fetch_relays {
        let limit = (cfg.bridges.max_fresh / 3).clamp(2, 8);
        match onionoo_relays(&client, limit).await {
            Ok(lines) => raw_lines.extend(lines.into_iter().map(|l| (l, "onionoo"))),
            Err(err) => fetched.errors.push(err),
        }
    }

    let now = unix_now();
    let mut seen = BTreeSet::new();
    for (raw, source) in raw_lines {
        let Some(line) = bridges::normalize_line(&raw) else {
            continue;
        };
        if !seen.insert(line.clone()) {
            continue;
        }
        let transport = bridges::transport_of(&line);
        if !transport.is_empty() && bridges::pt_for(cfg, &transport).is_none() {
            continue;
        }
        fetched.sources.insert(source.to_owned());
        fetched.lines.push(FreshBridge {
            line,
            source: source.to_owned(),
            added_at: now,
        });
        if fetched.lines.len() >= cfg.bridges.max_fresh.max(1) {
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

/// Refresh the fresh bridge feed when `force` is set or `auto_update` is on
/// and the update interval has elapsed. Updates and saves `state`.
pub async fn update(
    cfg: &Config,
    state: &mut ProbeState,
    force: bool,
) -> Result<FeedSummary> {
    super::install_crypto_provider();
    let now = unix_now();
    let due = state.feed_at == 0
        || now.saturating_sub(state.feed_at) >= cfg.bridges.update_interval_s.max(1);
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
        target: "torbor::engine::bridges",
        "refreshing fresh bridge feed from Tor Moat/Onionoo"
    );
    let fetched = match tokio::time::timeout(FETCH_TIMEOUT, fetch(cfg)).await {
        Ok(fetched) => fetched,
        Err(_) => {
            let message = format!(
                "bridge feed timed out after {}s",
                FETCH_TIMEOUT.as_secs()
            );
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
        state.feed_error = Some(message.clone());
        let _ = state.save(cfg);
        warn!(target: "torbor::engine::bridges", error = %message, "fresh bridge feed update produced nothing");
        return Err(anyhow!(message));
    }

    let max = cfg.bridges.max_fresh.clamp(1, 64);
    let fetched_count = fetched.lines.len();
    let mut merged: Vec<FreshBridge> = fetched.lines;
    let mut seen: BTreeSet<String> = merged.iter().map(|item| item.line.clone()).collect();
    // Keep previously fetched bridges that are still working if there is room.
    for old in state.fresh.drain(..) {
        if merged.len() >= max {
            break;
        }
        if seen.contains(&old.line) {
            continue;
        }
        let last = state.records.get(&old.line).and_then(|history| history.last());
        if recently_working(last, now) {
            seen.insert(old.line.clone());
            merged.push(old);
        }
    }
    merged.truncate(max);
    state.fresh = merged;
    state.feed_at = now;
    state.feed_country = fetched.country;
    state.feed_source = fetched.sources.into_iter().collect::<Vec<_>>().join("+");
    state.feed_error = None;
    state.save(cfg)?;
    info!(
        target: "torbor::engine::bridges",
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
