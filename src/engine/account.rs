//! Proton's device approval flow. The UI never receives session tokens or private keys.
mod access;
mod directory;
use super::{proton, unix_now};
use crate::config::Config;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    digest::{SHA512, digest},
    rand::{SecureRandom, SystemRandom},
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{net::Ipv4Addr, time::Duration};
use tokio::sync::Mutex;

const API: &str = "https://vpn-api.proton.me/";
const PREFIX: &str = "# Duru VPN session expires ";
fn generated_profile(text: &str) -> bool {
    text.starts_with(PREFIX) || text.starts_with("# Torbor session expires ")
}
// The Proton TV sign-in page always forks a session for the `android_tv-vpn`
// child client. Proton only lets that child pull the session when its
// `x-pm-appversion` client ID matches, so device sign-in has to use the
// current official Android TV identity and version.
const TV_APP_VERSION: &str = "android_tv-vpn@5.22.38.0+apk";
const TV_USER_AGENT: &str = "ProtonVPN/5.22.38.0 (Android 15; google Pixel 8)";
// Proton rejects `external-vpn@...` for credentialless guest enrollment with
// HTTP 422 Code 8004 ("Operation not allowed"). Only the Android VPN client
// identity is accepted, and its challenge frame must carry the Android device
// fields (see usque-app `proton_vpn/client.rs` `ClientConfig::for_guest`).
const GUEST_APP_VERSION: &str = "android-vpn@5.20.74.0+apk";
const GUEST_USER_AGENT: &str = "ProtonVPN/5.20.74.0 (Android 15; google Pixel 8)";
const GUEST_LOCALE: &str = "en";
fn client(
    app_version: &str,
    user_agent: &str,
    locale: Option<&str>,
    proxy: Option<reqwest::Proxy>,
) -> Result<reqwest::Client> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-pm-appversion", app_version.parse()?);
    headers.insert("accept", "application/vnd.protonmail.v1+json".parse()?);
    if let Some(locale) = locale {
        headers.insert("x-pm-locale", locale.parse()?);
    }
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .connect_timeout(Duration::from_secs(10));
    if let Some(proxy) = proxy {
        builder = builder.proxy(proxy);
    }
    Ok(builder
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .default_headers(headers)
        .user_agent(user_agent)
        .build()?)
}
#[derive(Clone, Serialize, Deserialize)]
struct Server {
    name: String,
    #[serde(default)]
    load: Option<u64>,
    #[serde(default)]
    manual_only: bool,
    #[serde(default)]
    penalty: u64,
    ip: Ipv4Addr,
    key: String,
    port: u16,
    domain: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    country: String,
    #[serde(default)]
    city: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Session {
    #[serde(default)]
    code: String,
    #[serde(default)]
    selector: String,
    #[serde(default)]
    deadline: u64,
    #[serde(default)]
    uid: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    guest: bool,
    #[serde(default)]
    tv: bool,
    #[serde(default)]
    installed: Option<String>,
    #[serde(default)]
    refresh: String,
    #[serde(default)]
    token_until: u64,
    #[serde(default)]
    servers: Vec<Server>,
    #[serde(default)]
    refreshed_at: u64,
    #[serde(default)]
    seed: [u8; 32],
}
static LOGIN: Mutex<Option<Session>> = Mutex::const_new(None);

/// Owner-only file that keeps the Proton session across restarts until the
/// user signs out. It holds the session tokens, refresh token and profile seed.
fn session_path(cfg: &Config) -> std::path::PathBuf {
    cfg.paths.data_dir.join("proton-account.json")
}
fn valid_country(code: &str) -> bool {
    code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase())
}
fn save_session(cfg: &Config, s: &Session) {
    if s.token.is_empty() && s.refresh.is_empty() {
        return;
    }
    let Ok(bytes) = serde_json::to_vec(s) else {
        return;
    };
    let _ = std::fs::create_dir_all(&cfg.paths.data_dir);
    if let Err(err) = super::psiphon::write_private(&session_path(cfg), &bytes) {
        tracing::warn!(error = %err, "could not save the Proton session");
    }
}
fn load_session(cfg: &Config) -> Option<Session> {
    let raw = std::fs::read(session_path(cfg)).ok()?;
    let mut s: Session = serde_json::from_slice(&raw).ok()?;
    if (s.token.is_empty() && s.refresh.is_empty())
        || s.uid.is_empty()
        || s.seed.iter().all(|b| *b == 0)
    {
        return None;
    }
    // Pending device-code state is not restored; a completed session is.
    s.code.clear();
    s.selector.clear();
    s.deadline = 0;
    // Reject tampered cached peers before they can become a WireGuard profile.
    s.servers.retain(|n| {
        !n.name.is_empty()
            && n.name.len() <= 64
            && !n.name.chars().any(char::is_control)
            && public_v4(&n.ip)
            && n.port > 0
            && valid_domain(&n.domain)
            && valid_key(&n.key)
            && valid_country(&n.country)
            && n.label.as_deref().is_none_or(valid_label)
    });
    // Older builds stored 100 for every missing load. Only discard that
    // placeholder from undated caches, never a current 100% report.
    if s.refreshed_at == 0 && s.servers.iter().all(|n| n.load == Some(100)) {
        for server in &mut s.servers {
            server.load = None;
        }
    }
    if let Some(name) = &s.installed {
        if !s.servers.iter().any(|n| &n.name == name) {
            s.installed = None;
        }
    }
    Some(s)
}
fn clear_session(cfg: &Config) {
    let _ = std::fs::remove_file(session_path(cfg));
}

fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .context("Incomplete response from Proton")
}
fn api(
    c: &reqwest::Client,
    s: &Session,
    path: &str,
    method: reqwest::Method,
) -> reqwest::RequestBuilder {
    c.request(method, format!("{API}{path}"))
        .header("x-pm-uid", &s.uid)
        .bearer_auth(&s.token)
}
/// Marks an HTTP 401 that can be recovered with the stored refresh token.
#[derive(Debug)]
struct Unauthorized;
impl std::fmt::Display for Unauthorized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Proton session expired. Sign in again or retry.")
    }
}
impl std::error::Error for Unauthorized {}
async fn send(req: reqwest::RequestBuilder, polling: bool) -> Result<Value> {
    receive(req, polling, false).await
}

async fn receive(
    req: reqwest::RequestBuilder,
    polling: bool,
    directory_get: bool,
) -> Result<Value> {
    let resp = req.send().await.map_err(|_| {
        if directory_get {
            anyhow::Error::new(directory::Unreachable)
        } else {
            anyhow::anyhow!("Unable to reach Proton VPN")
        }
    })?;
    if polling && resp.status().as_u16() == 422 {
        bail!("Approval is pending. Enter the code in your browser and retry.")
    }
    if resp.status().as_u16() == 429 {
        bail!("Proton rate limit reached. Wait before retrying.")
    }
    if resp.status().as_u16() == 401 {
        return Err(Unauthorized.into());
    }
    if matches!(resp.status().as_u16(), 403 | 422) {
        bail!(
            "Proton declined this session or requires verification. Use device approval or import a WireGuard profile."
        )
    }
    ensure!(
        resp.status().is_success(),
        "Proton returned HTTP {}. Try again or import a WireGuard profile.",
        resp.status().as_u16()
    );
    let bytes = resp.bytes().await.map_err(|_| {
        if directory_get {
            anyhow::Error::new(directory::Unreachable)
        } else {
            anyhow::anyhow!("Incomplete Proton response")
        }
    })?;
    let data: Value = serde_json::from_slice(&bytes).context("Invalid Proton response")?;
    ensure!(data["Code"] == 1000, "Proton did not accept the request");
    Ok(data)
}
async fn refresh(c: &reqwest::Client, cfg: &Config, s: &mut Session) -> Result<()> {
    ensure!(
        !s.refresh.is_empty(),
        "Session expired. Sign out and sign in again"
    );
    let data = send(
        c.post(format!("{API}auth/v4/refresh"))
            .header("x-pm-uid", &s.uid)
            .json(&json!({
                "UID": s.uid,
                "RefreshToken": s.refresh,
                "ResponseType": "token",
                "GrantType": "refresh_token",
                "RedirectURI": "http://protonmail.ch"
            })),
        false,
    )
    .await?;
    accept(s, &data)?;
    // Proton rotates refresh tokens: store the replacement before anything else.
    save_session(cfg, s);
    Ok(())
}
/// Authenticated request for the current session. A 401 rotates the token
/// once through the stored refresh token and retries the request.
async fn authed(
    c: &reqwest::Client,
    cfg: &Config,
    s: &mut Session,
    path: &str,
    method: reqwest::Method,
    body: Option<Value>,
) -> Result<Value> {
    let request = |s: &Session| {
        let mut req = api(c, s, path, method.clone());
        if let Some(body) = &body {
            req = req.json(body);
        }
        req
    };
    match receive(request(s), false, method == reqwest::Method::GET).await {
        Err(err) if err.downcast_ref::<Unauthorized>().is_some() => {
            refresh(c, cfg, s).await?;
            receive(request(s), false, method == reqwest::Method::GET).await
        }
        result => result,
    }
}
/// Mirrors usque-app's `valid_label`: Proton's agent `bouncing` feature only
/// accepts short alphanumeric labels.
fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 64
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}
fn valid_domain(domain: &str) -> bool {
    domain.len() <= 253
        && !domain.is_empty()
        && domain.is_ascii()
        && domain.split('.').count() >= 2
        && domain.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
/// Canonical 44-character base64 of a non-zero 32-byte X25519 key.
fn valid_key(value: &str) -> bool {
    value.len() == 44
        && STANDARD.decode(value).is_ok_and(|raw| {
            raw.len() == 32 && raw.iter().any(|b| *b != 0) && STANDARD.encode(&raw) == value
        })
}
/// Public IPv4 ranges only; mirrors usque-app's `nodes.rs` filter so private,
/// CGNAT, benchmark, documentation and multicast ranges never become a relay.
fn public_v4(ip: &Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0
        || a == 10
        || a == 127
        || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && (b == 168 || (b == 0 && (c == 0 || c == 2))))
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
        || (a == 203 && b == 0 && c == 113))
}
fn parse_ports(value: &Value) -> Option<Vec<u16>> {
    let ports = value.as_array()?;
    if ports.is_empty() || ports.len() > 32 {
        return None;
    }
    ports
        .iter()
        .map(|port| {
            port.as_u64()
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p > 0)
        })
        .collect()
}
// Proton has used both integer and boolean flags. In v2 an omitted
// flag inherits the status of the enclosing directory entry.
fn online(value: Option<&Value>) -> bool {
    matches!(value, None | Some(Value::Bool(true))) || value.and_then(Value::as_u64) == Some(1)
}

fn available(
    data: &Value,
    tier: u64,
    defaults: &Value,
    previous: &[Server],
) -> Result<Vec<Server>> {
    // When a snapshot is missing, keep known manual-only restrictions
    // until Proton explicitly confirms that automatic selection is allowed.
    let manual: std::collections::HashSet<_> = previous
        .iter()
        .filter(|server| server.manual_only)
        .map(|server| server.name.as_str())
        .collect();
    let defaults = parse_ports(defaults).context("Invalid Proton client configuration")?;
    let logicals = data["LogicalServers"]
        .as_array()
        .context("Missing Proton server list")?;
    ensure!(logicals.len() <= 20_000, "Unexpected Proton server list");
    let mut list = vec![];
    for logical in logicals {
        // Current v2 directories omit `Status` on logicals and send only
        // `StatusReference`; a missing Status means available, not offline
        // (usque-app `nodes.rs` defaults it to 1 for the same reason).
        if logical
            .get("Features")
            .and_then(Value::as_u64)
            .is_none_or(|features| features & 33 != 0)
            || !online(logical.get("Status"))
            || logical
                .get("Tier")
                .and_then(Value::as_u64)
                .is_none_or(|value| value > tier)
        {
            continue;
        }
        let Some(name) = logical["Name"].as_str().filter(|name| {
            !name.is_empty() && name.len() <= 64 && !name.chars().any(char::is_control)
        }) else {
            continue;
        };
        let Some(country) = logical["ExitCountry"]
            .as_str()
            .filter(|code| valid_country(code))
        else {
            continue;
        };
        let city = logical["City"]
            .as_str()
            .filter(|city| city.len() <= 128 && !city.chars().any(char::is_control))
            .unwrap_or_default()
            .to_owned();
        for node in logical["Servers"].as_array().into_iter().flatten() {
            if !online(node.get("Status")) {
                continue;
            }
            let entry = match node.get("EntryPerProtocol") {
                None | Some(Value::Null) => None,
                Some(Value::Object(protocols)) => match protocols.get("WireGuardUDP") {
                    None => None,
                    Some(Value::Object(entry)) => Some(entry),
                    _ => continue,
                },
                _ => continue,
            };
            // Current directories omit EntryPerProtocol entirely and expose
            // only EntryIP; an explicit protocol override must win when present.
            let endpoint = match entry {
                Some(entry) => &entry["IPv4"],
                None => &node["EntryIP"],
            };
            let Some(ip) = endpoint
                .as_str()
                .and_then(|s| s.parse::<Ipv4Addr>().ok())
                .filter(public_v4)
            else {
                continue;
            };
            let ports = match entry.and_then(|entry| entry.get("Ports")) {
                None | Some(Value::Null) => defaults.clone(),
                Some(ports) => match parse_ports(ports) {
                    Some(ports) => ports,
                    None => continue,
                },
            };
            let Some(domain) = node["Domain"].as_str().filter(|d| valid_domain(d)) else {
                continue;
            };
            let label = match node.get("Label") {
                None | Some(Value::Null) => None,
                Some(Value::String(label)) if label.trim().is_empty() => None,
                Some(Value::String(label)) if valid_label(label) => Some(label.clone()),
                _ => continue,
            };
            let Some(key) = node["X25519PublicKey"].as_str().filter(|k| valid_key(k)) else {
                continue;
            };
            list.push(Server {
                name: name.to_string(),
                ip,
                key: key.to_owned(),
                port: ports[0],
                label,
                domain: domain.into(),
                load: logical["Load"]
                    .as_f64()
                    .filter(|n| (0.0..=100.0).contains(n))
                    .map(|n| n.round() as u64),
                manual_only: logical["AutoEligible"]
                    .as_bool()
                    .map_or_else(|| manual.contains(name), |eligible| !eligible),
                penalty: (logical["StatusReference"]["Penalty"]
                    .as_f64()
                    .unwrap_or(0.)
                    .clamp(0., 5.)
                    * 10.
                    + logical["PartialScore"].as_f64().unwrap_or(0.).clamp(0., 1.) * 20.)
                    as u64,
                country: country.to_owned(),
                city: city.clone(),
            });
            break;
        }
    }
    ensure!(
        !list.is_empty(),
        "No available WireGuard servers for your plan"
    );
    list.sort_by(|a, b| (a.load, &a.name).cmp(&(b.load, &b.name)));
    Ok(list)
}
fn keys(seed: &[u8; 32]) -> Result<(String, String)> {
    let pair = Ed25519KeyPair::from_seed_unchecked(seed)
        .map_err(|_| anyhow::anyhow!("Key generation failed"))?;
    let mut der = vec![0x30, 0x2a, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 3, 0x21, 0];
    der.extend_from_slice(pair.public_key().as_ref());
    let pem = format!(
        "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
        STANDARD.encode(der)
    );
    let mut private = digest(&SHA512, seed).as_ref()[..32].to_vec();
    private[0] &= 248;
    private[31] = (private[31] & 127) | 64;
    Ok((pem, STANDARD.encode(private)))
}
fn ranked(cfg: &Config, s: &Session) -> Vec<proton::Rank> {
    let mut ranking = proton::ranking(
        cfg,
        s.servers.iter().map(|n| {
            let prior = n.load.unwrap_or(50).saturating_add(n.penalty.min(70));
            (n.key.as_str(), prior)
        }),
    );
    ranking.sort_by_key(|r| s.servers[r.index].manual_only);
    ranking
}

fn summary(cfg: &Config, s: &Session) -> Value {
    if s.token.is_empty() {
        json!({"code": s.code})
    } else {
        let ranking = ranked(cfg, s);
        let servers: Vec<_> = ranking
            .into_iter()
            .map(|rank| {
                let n = &s.servers[rank.index];
                json!({
                    "index": rank.index,
                    "name": n.name,
                    "load": n.load,
                    "manual_only": n.manual_only,
                    "country": n.country,
                    "city": n.city,
                    "latency_ms": rank.latency_ms,
                    "kbps": rank.kbps,
                    "failures": rank.failures,
                    "measured_at": rank.measured_at,
                })
            })
            .collect();
        json!({
            "guest": s.guest,
            "signed_in": true,
            "installed": s.installed,
            "refreshed_at": s.refreshed_at,
            "servers": servers,
        })
    }
}
// Credentialless provisioning follows the public sessions → guest → scopes flow.
// Send no persistent hardware identifier and never retry a rejected enrollment.
// Proton only accepts the credentialless frame from the Android VPN client, so
// it carries that client's device fields (usque-app `client.rs` `for_guest`).
fn device_hash(description: &str) -> i64 {
    let mut weight: i64 = 1;
    let mut device: i64 = 0;
    for byte in description.bytes() {
        device = device.wrapping_add((byte as i8 as i64).wrapping_mul(weight));
        weight = (weight * 7) % 100_000_007;
    }
    device
}
fn payload(login: bool) -> Value {
    let mut device = json!({
        "v":"2.0.7",
        "appLang":"en",
        "timezone":"UTC",
        "deviceName": device_hash("Pixel 8/google shiba"),
        "regionCode":"US",
        "timezoneOffset": 0,
        "isJailbreak": false,
        "preferredContentSize":"1.0",
        "storageCapacity": 128.0,
        "isDarkmodeOn": false,
        "keyboards": [],
    });
    if login {
        device["type"] = json!("me.proton.core.challenge.data.frame.ChallengeFrame.Device");
    }
    json!({"Payload":{"vpn-android-v4-challenge-0":device}})
}
fn accept(s: &mut Session, data: &Value) -> Result<()> {
    let uid = field(data, "UID")?;
    let token = field(data, "AccessToken")?;
    s.uid = uid.into();
    s.token = token.into();
    if let Some(refresh) = data["RefreshToken"]
        .as_str()
        .filter(|value| !value.is_empty())
    {
        s.refresh = refresh.into();
    }
    s.token_until = unix_now() + data["ExpiresIn"].as_u64().unwrap_or(3600).min(86400);
    Ok(())
}
async fn enroll(c: &reqwest::Client) -> Result<Session> {
    let mut seed = [0; 32];
    SystemRandom::new()
        .fill(&mut seed)
        .map_err(|_| anyhow::anyhow!("Random source unavailable"))?;
    let mut s = Session {
        uid: String::new(),
        token: String::new(),
        guest: true,
        tv: false,
        refresh: String::new(),
        token_until: 0,
        seed,
        refreshed_at: 0,
        servers: vec![],
        installed: None,
        code: String::new(),
        selector: String::new(),
        deadline: 0,
    };
    let anon = send(
        c.post(format!("{API}auth/v4/sessions"))
            .json(&payload(false)),
        false,
    )
    .await?;
    ensure!(
        anon["UserID"].as_str().is_none_or(str::is_empty),
        "Unexpected account in guest session"
    );
    accept(&mut s, &anon)?;
    let result = async {
        let guest = send(
            api(c, &s, "auth/v4/credentialless", reqwest::Method::POST).json(&payload(true)),
            false,
        )
        .await?;
        field(&guest, "UserID")?;
        accept(&mut s, &guest)?;
        let scopes = send(api(c, &s, "auth/v4/scopes", reqwest::Method::GET), false).await?;
        ensure!(
            scopes["Scopes"]
                .as_array()
                .is_some_and(|a| a.len() <= 128 && a.iter().all(Value::is_string)),
            "Missing guest permissions"
        );
        Ok::<(), anyhow::Error>(())
    }
    .await;
    if let Err(e) = result {
        let _ = api(c, &s, "auth/v4", reqwest::Method::DELETE)
            .timeout(Duration::from_secs(5))
            .send()
            .await;
        return Err(e);
    }
    Ok(s)
}
async fn directory(c: &reqwest::Client, cfg: &Config, s: &mut Session) -> Result<()> {
    let plan = authed(c, cfg, s, "vpn/v2", reqwest::Method::GET, None).await?;
    ensure!(
        plan["VPN"]["Status"] == 1
            && plan["VPN"]["MaxConnect"].as_u64().unwrap_or(0) > 0
            && plan["Delinquent"] == 0,
        "Proton VPN access is unavailable on this session"
    );
    let tier = plan["VPN"]["MaxTier"]
        .as_u64()
        .context("Proton plan unavailable")?;
    let config = authed(c, cfg, s, "vpn/v2/clientconfig", reqwest::Method::GET, None).await?;
    let mut data = authed(
        c,
        cfg,
        s,
        "vpn/v2/logicals?WithEntriesForProtocols=WireGuardUDP&WithState=true",
        reqwest::Method::GET,
        None,
    )
    .await?;
    directory::apply_status(c, cfg, s, &mut data).await?;
    install_directory(
        cfg,
        s,
        &data,
        tier,
        &config["DefaultPorts"]["WireGuard"]["UDP"],
    )
}

fn install_directory(
    cfg: &Config,
    s: &mut Session,
    data: &Value,
    tier: u64,
    ports: &Value,
) -> Result<()> {
    // Validate the replacement before changing the current selection or cache.
    s.servers = available(data, if s.guest { 0 } else { tier }, ports, &s.servers)?;
    s.refreshed_at = unix_now();
    // The refreshed directory may no longer contain the installed name.
    if let Some(name) = &s.installed {
        if !s.servers.iter().any(|n| &n.name == name) {
            s.installed = None;
        }
    }
    save_session(cfg, s);
    Ok(())
}
fn agent(s: &Session, n: &Server, cert: &Value, expiry: u64) -> Result<String> {
    let pem = field(cert, "Certificate")?;
    ensure!(
        pem.contains("-----BEGIN CERTIFICATE-----") && pem.len() < 16000,
        "Invalid Proton certificate"
    );
    let mut key = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    key.extend_from_slice(&s.seed);
    Ok(STANDARD.encode(serde_json::to_vec(&json!({"domain":n.domain,"label":n.label,"certificate":pem,"key":STANDARD.encode(key),"expires":expiry}))?))
}
fn due(session: Option<&Session>, now: u64) -> bool {
    session.is_some_and(|s| {
        !s.token.is_empty()
            && now
                .checked_sub(s.refreshed_at)
                .is_none_or(|age| age >= 15 * 60)
    })
}

fn forget(cfg: &Config, state: &mut Option<Session>) -> Result<Option<Session>> {
    let old = state.take();
    clear_session(cfg);
    let path = proton::profile_path(cfg);
    if std::fs::read_to_string(&path).is_ok_and(|s| generated_profile(&s)) {
        std::fs::remove_file(path)?;
    }
    Ok(old)
}

pub async fn account(
    cfg: &Config,
    action: &str,
    index: usize,
    active: bool,
    proxy_only: bool,
) -> Result<Value> {
    super::install_crypto_provider();
    let mut state = LOGIN.lock().await;

    if state
        .as_ref()
        .is_some_and(|s| s.token.is_empty() && s.deadline <= unix_now())
    {
        *state = None;
    }
    // Restore the saved Proton session so the user stays signed in across app
    // restarts until they explicitly sign out.
    if state.is_none() {
        *state = load_session(cfg);
    }
    if action == "status" || (action == "sync" && (!active || !due(state.as_ref(), unix_now()))) {
        return Ok(state.as_ref().map(|s| summary(cfg, s)).unwrap_or(json!({})));
    }
    let action = if action == "sync" { "poll" } else { action };
    ensure!(
        matches!(
            action,
            "start" | "guest" | "auto" | "poll" | "select" | "logout"
        ),
        "Unknown account action"
    );
    let local_logout =
        action == "logout" && !active && !proxy_only && !super::auto::pinned_bridge(cfg);
    let access = match access::Access::open(cfg, active, proxy_only, local_logout).await {
        Ok(access) => access,
        Err(_) if action == "logout" => {
            forget(cfg, &mut state)?;
            bail!("Local session cleared. Check active sessions in your Proton account.")
        }
        Err(error) => return Err(error),
    };
    let result = account_request(cfg, action, index, &mut state, &access).await;
    let retry = access.proxy.is_none()
        && result
            .as_ref()
            .is_err_and(|e| e.is::<directory::Unreachable>());
    access.close().await;
    if retry {
        // Only a directory GET may be repeated. Enrollment, device approval,
        // refresh token rotations and certificate POSTs are never replayed.
        let access = access::Access::open(cfg, false, true, false).await?;
        let next = if action == "guest" { "auto" } else { action };
        let result = account_request(cfg, next, index, &mut state, &access).await;
        access.close().await;
        return result;
    }
    result
}

async fn account_request(
    cfg: &Config,
    action: &str,
    index: usize,
    state: &mut Option<Session>,
    access: &access::Access,
) -> Result<Value> {
    let guest_client = client(
        GUEST_APP_VERSION,
        GUEST_USER_AGENT,
        Some(GUEST_LOCALE),
        access.proxy.clone(),
    )?;
    let tv_client = client(TV_APP_VERSION, TV_USER_AGENT, None, access.proxy.clone())?;
    if action == "logout" {
        let mut old = forget(cfg, state)?;
        let mut revoked = true;
        if let Some(s) = old.as_mut().filter(|s| !s.token.is_empty()) {
            let client = if s.tv { &tv_client } else { &guest_client };
            revoked = authed(client, cfg, s, "auth/v4", reqwest::Method::DELETE, None)
                .await
                .is_ok();
        }
        // A token refresh during the DELETE must not resurrect the saved file.
        clear_session(cfg);
        ensure!(
            revoked,
            "Local session cleared. Check active sessions in your Proton account."
        );
        return Ok(json!({}));
    }
    if action == "guest" {
        ensure!(state.is_none(), "Sign out before starting another session");
        ensure!(
            cfg.engine.proton_profile.is_none(),
            "Remove the proton_profile override first"
        );
        let session = enroll(&guest_client).await?;
        save_session(cfg, &session);
        *state = Some(session);
    }
    if action == "start" {
        ensure!(
            state.as_ref().is_none_or(|s| s.token.is_empty()),
            "Sign out first"
        );
        let data = send(tv_client.get(format!("{API}auth/v4/sessions/forks")), false).await?;
        let selector = field(&data, "Selector")?.to_owned();
        ensure!(
            selector
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
            "Invalid device selector"
        );
        let mut seed = [0; 32];
        SystemRandom::new()
            .fill(&mut seed)
            .map_err(|_| anyhow::anyhow!("Random source unavailable"))?;
        *state = Some(Session {
            code: field(&data, "UserCode")?.to_owned(),
            selector,
            deadline: unix_now() + 600,
            uid: String::new(),
            token: String::new(),
            guest: false,
            tv: true,
            installed: None,
            refresh: String::new(),
            token_until: 0,
            refreshed_at: 0,
            servers: vec![],
            seed,
        });
    }
    let s = state.as_mut().context("Start Proton sign-in again")?;
    let client = if s.tv { &tv_client } else { &guest_client };
    if !s.token.is_empty() && s.token_until <= unix_now() + 60 {
        refresh(client, cfg, s).await?;
    }
    // Guest enrollment always loads the directory; the automatic server option
    // refreshes it so the best server is chosen from current load values.
    if action == "guest" || action == "auto" {
        directory(client, cfg, s).await?;
    }
    match action {
        "start" => {}
        "poll" => {
            if s.token.is_empty() {
                let data = send(
                    client.get(format!("{API}auth/v4/sessions/forks/{}", s.selector)),
                    true,
                )
                .await?;
                accept(s, &data)?;
                // Keep the approved session even if fetching servers fails.
                save_session(cfg, s);
            }
            directory(client, cfg, s).await?;
        }
        "select" | "guest" | "auto" => {
            ensure!(
                cfg.engine.proton_profile.is_none(),
                "Remove the proton_profile override before signing in"
            );
            let choice = if action == "select" {
                index
            } else {
                ranked(cfg, s)
                    .first()
                    .filter(|r| !s.servers[r.index].manual_only)
                    .context("No automatic Proton route. Choose a server manually.")?
                    .index
            };
            // Clone the selected peer so the session can be mutably borrowed
            // for the authenticated certificate request below.
            let n = s.servers.get(choice).cloned().context("Select a server")?;
            let (pem, secret) = keys(&s.seed)?;
            let cert = authed(
                client,
                cfg,
                s,
                "vpn/v1/certificate",
                reqwest::Method::POST,
                Some(json!({"ClientPublicKey":pem,"ClientPublicKeyMode":"EC","DeviceName":"Duru VPN","Mode":"session","Features":[]})),
            )
            .await?;
            let expiry = cert["ExpirationTime"]
                .as_u64()
                .filter(|v| *v > unix_now())
                .context("Proton certificate unavailable")?;
            let agent = agent(s, &n, &cert, expiry)?;
            let path = proton::profile_path(cfg);
            if path.try_exists()? && !generated_profile(&std::fs::read_to_string(&path)?) {
                super::psiphon::write_private(
                    &path.with_extension(format!("conf.{}.bak", unix_now())),
                    &std::fs::read(path)?,
                )?;
            }
            proton::install_profile(
                cfg,
                &format!(
                    "{PREFIX}{expiry}\n# Duru VPN agent {agent}\n[Interface]\nPrivateKey = {secret}\nAddress = 10.2.0.2/32\nDNS = 10.2.0.1\n[Peer]\nPublicKey = {}\nEndpoint = {}:{}\nAllowedIPs = 0.0.0.0/0\nPersistentKeepalive = 25\n",
                    n.key, n.ip, n.port
                ),
            )?;
            s.installed = Some(n.name.clone());
            save_session(cfg, s);
        }
        _ => bail!("Unknown account action"),
    }
    let mut result = summary(cfg, s);
    result["via"] = json!(access.label);
    Ok(result)
}

#[test]
fn tv_identity_matches_proton_tv_child_client() {
    assert_eq!(
        TV_APP_VERSION.split('@').next(),
        Some("android_tv-vpn"),
        "device sign-in sessions are forked for the TV child client"
    );
}

#[test]
fn filter_plan_and_offline_servers() {
    let node = json!({"Status":1,"Features":16,"Domain":"free.protonvpn.net","EntryIP":"89.187.180.55","X25519PublicKey":STANDARD.encode([1;32])});
    let list = json!({"LogicalServers":[{"Name":"paid","Status":1,"Tier":2,"Features":16,"ExitCountry":"US","City":"New York","Servers":[node]},{"Name":"free","Status":1,"Tier":0,"Features":16,"ExitCountry":"DE","City":"Frankfurt","Servers":[node]},{"Name":"off","Status":0,"Tier":0,"Features":16,"ExitCountry":"US","Servers":[node]}]});
    let servers = available(&list, 0, &json!([51820]), &[]).unwrap();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].name, "free");
    assert_eq!(servers[0].country, "DE");
    assert_eq!(servers[0].city, "Frankfurt");
}

#[test]
fn directory_without_logical_status_is_accepted() {
    // Proton's v2 directory omits `Status` on logicals and sends only
    // `StatusReference`; those servers must stay selectable.
    let node = json!({"Status":1,"Domain":"node-us-72.protonvpn.net","EntryIP":"89.187.185.161","X25519PublicKey":STANDARD.encode([3;32]),"Label":"0"});
    let list = json!({"LogicalServers":[{"Name":"US-FREE#46","Tier":0,"Features":16,"ExitCountry":"US","City":"Miami","StatusReference":{"Index":51,"Cost":0,"Penalty":3},"Servers":[node]}]});
    let servers = available(&list, 0, &json!([443, 88, 1224, 51820, 500, 4500]), &[]).unwrap();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].port, 443);
    assert_eq!(servers[0].domain, "node-us-72.protonvpn.net");
    assert_eq!(servers[0].label.as_deref(), Some("0"));
    assert_eq!(servers[0].country, "US");
}

#[test]
fn directory_honors_inherited_and_explicit_node_status() {
    let node = json!({"Domain":"node.example","EntryIP":"89.187.185.161","X25519PublicKey":STANDARD.encode([3;32])});
    let mut list = json!({"LogicalServers":[{"Name":"US#1","Tier":0,"Features":16,"ExitCountry":"US","Servers":[node]}]});
    let read = |list: &Value| available(list, 0, &json!([443]), &[]);
    assert_eq!(read(&list).unwrap()[0].load, None);
    list["LogicalServers"][0]["Servers"][0]["Status"] = json!(false);
    assert!(read(&list).is_err());
    list["LogicalServers"][0]["Servers"][0]["Status"] = json!(true);
    assert!(read(&list).is_ok());
    list["LogicalServers"][0]["Status"] = json!(false);
    assert!(read(&list).is_err());
}

#[test]
fn protocol_specific_port_and_ip_take_priority() {
    let mut directory = json!({"LogicalServers":[{"Name":"free","Status":1,"Tier":0,"Features":16,"ExitCountry":"CH","City":"Zurich","Servers":[{"Status":1,"EntryIP":"89.187.180.55","Domain":"vpn.example","X25519PublicKey":STANDARD.encode([1;32]),"EntryPerProtocol":{"WireGuardUDP":{"IPv4":"89.187.180.66","Ports":[443]}}}]}]});
    let nodes = available(&directory, 0, &json!([51820]), &[]).unwrap();
    assert_eq!(nodes[0].port, 443);
    assert_eq!(nodes[0].ip.to_string(), "89.187.180.66");
    assert_eq!(nodes[0].country, "CH");
    directory["LogicalServers"][0]["Servers"][0]["EntryPerProtocol"]["WireGuardUDP"]["IPv4"] =
        json!("127.0.0.1");
    assert!(available(&directory, 0, &json!([51820]), &[]).is_err());
    directory["LogicalServers"][0]["Servers"][0]["EntryPerProtocol"]["WireGuardUDP"]["IPv4"] =
        json!("89.187.180.66");
    directory["LogicalServers"][0]["Servers"][0]["X25519PublicKey"] = json!("not-a-valid-key");
    assert!(available(&directory, 0, &json!([51820]), &[]).is_err());
}

#[test]
fn guest_device_hash_and_identity_match_usque_reference() {
    assert_eq!(device_hash("Pixel 8/google shiba"), 73_362_205_250);
    assert_eq!(
        GUEST_APP_VERSION.split('@').next(),
        Some("android-vpn"),
        "guest enrollment uses the Android VPN client identity"
    );
    let frame = payload(true);
    assert_eq!(
        frame["Payload"]["vpn-android-v4-challenge-0"]["timezone"],
        "UTC"
    );
    assert_eq!(
        frame["Payload"]["vpn-android-v4-challenge-0"]["type"],
        "me.proton.core.challenge.data.frame.ChallengeFrame.Device"
    );
    assert!(payload(false)["Payload"]["vpn-android-v4-challenge-0"]["type"].is_null());
}

#[test]
fn session_persists_across_restarts_and_clears_on_logout() {
    let dir = std::env::temp_dir().join(format!("duru-vpn-account-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut cfg = Config::default();
    cfg.paths.data_dir = dir.clone();
    let session = Session {
        code: "CODE".into(),
        selector: "SEL".into(),
        deadline: 123,
        uid: "uid-1".into(),
        token: "access".into(),
        guest: false,
        tv: true,
        installed: Some("DE#1".into()),
        refresh: "refresh".into(),
        token_until: 9_999,
        refreshed_at: 0,
        servers: vec![Server {
            name: "DE#1".into(),
            load: Some(12),
            manual_only: false,
            penalty: 0,
            ip: "89.187.180.55".parse().unwrap(),
            key: STANDARD.encode([1; 32]),
            port: 443,
            domain: "node.example".into(),
            label: Some("0".into()),
            country: "DE".into(),
            city: "Frankfurt".into(),
        }],
        seed: [7; 32],
    };
    save_session(&cfg, &session);
    let mut loaded = load_session(&cfg).expect("saved session is restored");
    assert_eq!(loaded.uid, "uid-1");
    assert_eq!(loaded.refresh, "refresh");
    assert_eq!(loaded.installed.as_deref(), Some("DE#1"));
    assert_eq!(loaded.servers[0].country, "DE");
    assert_eq!(loaded.servers[0].city, "Frankfurt");
    loaded.refreshed_at = 100;
    assert!(!due(Some(&loaded), 999));
    assert!(due(Some(&loaded), 1000));
    assert!(!due(None, 1000));
    // Pending device-login state is not resurrected.
    assert!(loaded.code.is_empty() && loaded.selector.is_empty() && loaded.deadline == 0);
    let value = summary(&cfg, &loaded);
    assert_eq!(value["installed"], "DE#1");
    assert_eq!(value["servers"][0]["country"], "DE");
    assert_eq!(value["servers"][0]["load"], 12);
    let mut other = loaded.servers[0].clone();
    other.load = Some(50);
    loaded.servers[0].manual_only = true;
    loaded.servers.push(other);
    let sorted = summary(&cfg, &loaded);
    assert_eq!(sorted["servers"][0]["index"], 1);
    assert_eq!(sorted["servers"][1]["index"], 0);
    assert_eq!(sorted["servers"][1]["manual_only"], true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(session_path(&cfg))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "session file must stay owner-only");
    }
    clear_session(&cfg);
    assert!(load_session(&cfg).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn refresh_replaces_only_a_valid_guest_directory_and_preserves_known_restrictions() {
    let dir = std::env::temp_dir().join(format!("duru-directory-{}", std::process::id()));
    let mut cfg = Config::default();
    cfg.paths.data_dir = dir.clone();
    let mut s: Session = serde_json::from_value(json!({
        "guest":true,"uid":"guest","token":"test","seed":vec![1;32]
    }))
    .unwrap();
    let node = json!({"EntryIP":"89.187.185.161","Domain":"node.example","X25519PublicKey":STANDARD.encode([1;32])});
    let logical = |name: &str, tier| json!({"Name":name,"Tier":tier,"Features":16,"ExitCountry":"US","Servers":[node]});
    let mut data = json!({"LogicalServers":[logical("US-FREE#94",0),logical("US#1",2)]});
    let ports = json!([443]);
    data["LogicalServers"][0]["Load"] = json!(100);
    data["LogicalServers"][0]["AutoEligible"] = json!(false);
    install_directory(&cfg, &mut s, &data, 2, &ports).unwrap();
    assert_eq!(s.servers.len(), 1);
    assert_eq!(load_session(&cfg).unwrap().servers[0].load, Some(100));
    s.refreshed_at = 0;
    s.installed = Some("US-FREE#94".into());
    save_session(&cfg, &s);
    let mut restored = load_session(&cfg).unwrap();
    assert_eq!(restored.servers[0].load, None);
    data["LogicalServers"][0] = logical("US-FREE#94", 0);
    data["LogicalServers"]
        .as_array_mut()
        .unwrap()
        .push(logical("US-FREE#95", 0));
    install_directory(&cfg, &mut restored, &data, 2, &ports).unwrap();
    let saved = load_session(&cfg).unwrap();
    assert!(saved.refreshed_at > 0);
    assert_eq!(saved.installed.as_deref(), Some("US-FREE#94"));
    assert_eq!(saved.servers.len(), 2);
    assert_eq!(summary(&cfg, &saved)["servers"][0]["name"], "US-FREE#95");
    let cache = std::fs::read(session_path(&cfg)).unwrap();
    assert!(
        install_directory(
            &cfg,
            &mut restored,
            &json!({"LogicalServers":[]}),
            2,
            &ports
        )
        .is_err()
    );
    assert_eq!(restored.servers.len(), 2);
    assert_eq!(cache, std::fs::read(session_path(&cfg)).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}
