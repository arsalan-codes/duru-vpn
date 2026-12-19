//! Proton's device approval flow. The UI never receives session tokens or private keys.
use super::{proton, unix_now};
use crate::config::Config;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    digest::{SHA512, digest},
    rand::{SecureRandom, SystemRandom},
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{Value, json};
use std::{net::Ipv4Addr, time::Duration};
use tokio::sync::Mutex;

const API: &str = "https://vpn-api.proton.me/";
const PREFIX: &str = "# Torbor session expires ";
// The Proton TV sign-in page always forks a session for the `android_tv-vpn`
// child client. Proton only lets that child pull the session when its
// `x-pm-appversion` client ID matches, so device sign-in has to use the
// current official Android TV identity and version.
const TV_APP_VERSION: &str = "android_tv-vpn@5.22.38.0+apk";
const TV_USER_AGENT: &str = "ProtonVPN/5.22.38.0 (Android 15; google Pixel 8)";
fn client(app_version: &str, user_agent: &str) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .default_headers({
            let mut h = reqwest::header::HeaderMap::new();
            h.insert("x-pm-appversion", app_version.parse()?);
            h.insert("accept", "application/vnd.protonmail.v1+json".parse()?);
            h
        })
        .user_agent(user_agent)
        .build()?)
}
struct Server {
    name: String,
    load: u64,
    ip: Ipv4Addr,
    key: String,
    port: u16,
    domain: String,
    label: Option<String>,
}
struct Session {
    code: String,
    selector: String,
    deadline: u64,
    uid: String,
    token: String,
    guest: bool,
    tv: bool,
    installed: Option<String>,
    refresh: String,
    token_until: u64,
    servers: Vec<Server>,
    seed: [u8; 32],
}
static LOGIN: Mutex<Option<Session>> = Mutex::const_new(None);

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
async fn send(req: reqwest::RequestBuilder, polling: bool) -> Result<Value> {
    let resp = req
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("Unable to reach Proton VPN"))?;
    if polling && resp.status().as_u16() == 422 {
        bail!("Approval is pending. Enter the code in your browser and retry.")
    }
    if resp.status().as_u16() == 429 {
        bail!("Proton rate limit reached. Wait before retrying.")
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
    let data: Value = resp.json().await.context("Invalid Proton response")?;
    ensure!(data["Code"] == 1000, "Proton did not accept the request");
    Ok(data)
}
fn available(data: &Value, tier: u64, defaults: &Value) -> Result<Vec<Server>> {
    let mut list = vec![];
    for logical in data["LogicalServers"]
        .as_array()
        .context("Missing Proton server list")?
    {
        if logical["Features"].as_u64().unwrap_or(0) & 33 != 0
            || logical["Status"] != 1
            || logical["Tier"].as_u64().unwrap_or(u64::MAX) > tier
        {
            continue;
        }
        let Some(name) = logical["Name"].as_str() else {
            continue;
        };
        for node in logical["Servers"].as_array().into_iter().flatten() {
            if node["Status"] != 1 {
                continue;
            }
            let entry = &node["EntryPerProtocol"]["WireGuardUDP"];
            let endpoint = if entry.is_null() {
                &node["EntryIP"]
            } else {
                &entry["IPv4"]
            };
            let ports = if entry["Ports"].is_null() {
                defaults
            } else {
                &entry["Ports"]
            };
            let Some(port) = ports.as_array().and_then(|a| {
                a.iter()
                    .find_map(|p| u16::try_from(p.as_u64()?).ok().filter(|n| *n > 0))
            }) else {
                continue;
            };
            let Some(domain) = node["Domain"].as_str().filter(|d| {
                d.contains('.')
                    && d.len() <= 253
                    && d.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            }) else {
                continue;
            };
            let label = node["Label"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let Some(ip) = endpoint
                .as_str()
                .and_then(|s| s.parse::<Ipv4Addr>().ok())
                .filter(|ip| {
                    !ip.is_private()
                        && !ip.is_loopback()
                        && !ip.is_unspecified()
                        && !ip.is_link_local()
                        && !ip.is_multicast()
                        && !ip.is_broadcast()
                })
            else {
                continue;
            };
            let Some(key) = node["X25519PublicKey"].as_str().filter(|s| {
                STANDARD
                    .decode(s)
                    .is_ok_and(|v| v.len() == 32 && v.iter().any(|b| *b != 0))
            }) else {
                continue;
            };
            list.push(Server {
                name: name.to_string(),
                ip,
                key: key.to_owned(),
                port,
                label,
                domain: domain.into(),
                load: logical["Load"].as_u64().unwrap_or(100),
            });
            break;
        }
    }
    ensure!(
        !list.is_empty(),
        "No available WireGuard servers for your plan"
    );
    list.sort_by_key(|s| s.load);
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
fn summary(s: &Session) -> Value {
    if s.token.is_empty() {
        json!({"code":s.code})
    } else {
        json!({"guest":s.guest,"installed":s.installed,"servers":s.servers.iter().map(|n|format!("{} · {}%",n.name,n.load)).collect::<Vec<_>>()})
    }
}
// Credentialless provisioning follows the public sessions → guest → scopes flow.
// Send no persistent hardware identifier and never retry a rejected enrollment.
fn payload(login: bool) -> Value {
    let mut device = json!({"v":"2.0.7","appLang":"en","deviceName":0,"keyboards":[]});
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
    s.refresh = data["RefreshToken"].as_str().unwrap_or_default().into();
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
async fn directory(c: &reqwest::Client, s: &mut Session) -> Result<()> {
    let plan = send(api(c, s, "vpn/v2", reqwest::Method::GET), false).await?;
    ensure!(
        plan["VPN"]["Status"] == 1
            && plan["VPN"]["MaxConnect"].as_u64().unwrap_or(0) > 0
            && plan["Delinquent"] == 0,
        "Proton VPN access is unavailable on this session"
    );
    let tier = plan["VPN"]["MaxTier"]
        .as_u64()
        .context("Proton plan unavailable")?;
    let config = send(
        api(c, s, "vpn/v2/clientconfig", reqwest::Method::GET),
        false,
    )
    .await?;
    let data = send(
        api(
            c,
            s,
            "vpn/v2/logicals?WithEntriesForProtocols=WireGuardUDP&WithState=true",
            reqwest::Method::GET,
        ),
        false,
    )
    .await?;
    s.servers = available(
        &data,
        if s.guest { 0 } else { tier },
        &config["DefaultPorts"]["WireGuard"]["UDP"],
    )?;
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
pub async fn account(cfg: &Config, action: &str, index: usize) -> Result<Value> {
    super::install_crypto_provider();
    let mut state = LOGIN.lock().await;
    let external_client = client(
        concat!("external-vpn@", env!("CARGO_PKG_VERSION")),
        concat!(
            "Torbor/",
            env!("CARGO_PKG_VERSION"),
            " (independent Proton VPN client)"
        ),
    )?;
    let tv_client = client(TV_APP_VERSION, TV_USER_AGENT)?;
    if state
        .as_ref()
        .is_some_and(|s| s.token.is_empty() && s.deadline <= unix_now())
    {
        *state = None;
    }
    if action == "status" {
        return Ok(state.as_ref().map(summary).unwrap_or(json!({})));
    }
    if action == "logout" {
        let old = state.take();
        let path = proton::profile_path(cfg);
        if std::fs::read_to_string(&path).is_ok_and(|s| s.starts_with(PREFIX)) {
            std::fs::remove_file(path)?;
        }
        if let Some(s) = old.filter(|s| !s.token.is_empty()) {
            let client = if s.tv { &tv_client } else { &external_client };
            let ok = api(client, &s, "auth/v4", reqwest::Method::DELETE)
                .send()
                .await
                .is_ok_and(|r| r.status().is_success());
            ensure!(
                ok,
                "Local session cleared. Check active sessions in your Proton account."
            );
        }
        return Ok(json!({}));
    }
    if action == "guest" {
        ensure!(state.is_none(), "Sign out before starting another session");
        ensure!(
            cfg.engine.proton_profile.is_none(),
            "Remove the proton_profile override first"
        );
        *state = Some(enroll(&external_client).await?);
    }
    if action == "start" {
        ensure!(
            state.as_ref().is_none_or(|s| s.token.is_empty()),
            "Sign out first"
        );
        let data = send(
            tv_client.get(format!("{API}auth/v4/sessions/forks")),
            false,
        )
        .await?;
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
            servers: vec![],
            seed,
        });
    }
    let s = state.as_mut().context("Start Proton sign-in again")?;
    let client = if s.tv { &tv_client } else { &external_client };
    if !s.token.is_empty() && s.token_until <= unix_now() + 60 {
        ensure!(
            !s.refresh.is_empty(),
            "Session expired. Sign out and sign in again"
        );
        let data=send(client.post(format!("{API}auth/v4/refresh")).header("x-pm-uid",&s.uid)
            .json(&json!({"UID":s.uid,"RefreshToken":s.refresh,"ResponseType":"token","GrantType":"refresh_token","RedirectURI":"http://protonmail.ch"})),false).await?;
        accept(s, &data)?;
    }
    if action == "guest" {
        directory(client, s).await?;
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
            }
            directory(client, s).await?;
        }
        "select" | "guest" => {
            ensure!(
                cfg.engine.proton_profile.is_none(),
                "Remove the proton_profile override before signing in"
            );
            let n = s
                .servers
                .get(if action == "guest" { 0 } else { index })
                .context("Select a server")?;
            let (pem, secret) = keys(&s.seed)?;
            let cert=send(api(client,s,"vpn/v1/certificate",reqwest::Method::POST).json(&json!({"ClientPublicKey":pem,"ClientPublicKeyMode":"EC","DeviceName":"Torbor","Mode":"session","Features":[]})),false).await?;
            let expiry = cert["ExpirationTime"]
                .as_u64()
                .filter(|v| *v > unix_now())
                .context("Proton certificate unavailable")?;
            let agent = agent(s, n, &cert, expiry)?;
            let path = proton::profile_path(cfg);
            if path.try_exists()? && !std::fs::read_to_string(&path)?.starts_with(PREFIX) {
                super::psiphon::write_private(
                    &path.with_extension(format!("conf.{}.bak", unix_now())),
                    &std::fs::read(path)?,
                )?;
            }
            proton::install_profile(
                cfg,
                &format!(
                    "{PREFIX}{expiry}\n# Torbor agent {agent}\n[Interface]\nPrivateKey = {secret}\nAddress = 10.2.0.2/32\nDNS = 10.2.0.1\n[Peer]\nPublicKey = {}\nEndpoint = {}:{}\nAllowedIPs = 0.0.0.0/0\nPersistentKeepalive = 25\n",
                    n.key, n.ip, n.port
                ),
            )?;
            s.installed = Some(n.name.clone());
        }
        _ => bail!("Unknown account action"),
    }
    Ok(summary(s))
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
    let node = json!({"Status":1,"Domain":"free.protonvpn.net","EntryIP":"192.0.2.1","X25519PublicKey":STANDARD.encode([1;32])});
    let list = json!({"LogicalServers":[{"Name":"paid","Status":1,"Tier":2,"Servers":[node]},{"Name":"free","Status":1,"Tier":0,"Servers":[node]},{"Name":"off","Status":0,"Tier":0,"Servers":[node]}]});
    let servers = available(&list, 0, &json!([51820])).unwrap();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].name, "free");
}

#[test]
fn protocol_specific_port_and_ip_take_priority() {
    let mut directory = json!({"LogicalServers":[{"Name":"free","Status":1,"Tier":0,"Servers":[{"Status":1,"EntryIP":"192.0.2.1","Domain":"vpn.example","X25519PublicKey":STANDARD.encode([1;32]),"EntryPerProtocol":{"WireGuardUDP":{"IPv4":"192.0.2.5","Ports":[443]}}}]}]});
    let nodes = available(&directory, 0, &json!([51820])).unwrap();
    assert_eq!(nodes[0].port, 443);
    assert_eq!(nodes[0].ip.to_string(), "192.0.2.5");
    directory["LogicalServers"][0]["Servers"][0]["EntryPerProtocol"]["WireGuardUDP"]["IPv4"] =
        json!("127.0.0.1");
    assert!(available(&directory, 0, &json!([51820])).is_err());
}
