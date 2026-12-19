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

const API: &str = "https://api.protonvpn.ch/";
const PREFIX: &str = "# Torbor session expires ";
struct Server {
    name: String,
    load: u64,
    ip: Ipv4Addr,
    key: String,
}
struct Session {
    code: String,
    selector: String,
    deadline: u64,
    uid: String,
    token: String,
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
    ensure!(
        resp.status().is_success(),
        "Proton returned HTTP {}. Try again or import a WireGuard profile.",
        resp.status().as_u16()
    );
    let data: Value = resp.json().await.context("Invalid Proton response")?;
    ensure!(data["Code"] == 1000, "Proton did not accept the request");
    Ok(data)
}
fn available(data: &Value, tier: u64) -> Result<Vec<Server>> {
    let mut list = vec![];
    for logical in data["LogicalServers"]
        .as_array()
        .context("Missing Proton server list")?
    {
        if logical["Status"] != 1 || logical["Tier"].as_u64().unwrap_or(u64::MAX) > tier {
            continue;
        }
        let Some(name) = logical["Name"].as_str() else {
            continue;
        };
        for node in logical["Servers"].as_array().into_iter().flatten() {
            if node["Status"] != 1 {
                continue;
            }
            let Some(ip) = node["EntryIP"]
                .as_str()
                .and_then(|s| s.parse::<Ipv4Addr>().ok())
            else {
                continue;
            };
            let Some(key) = node["X25519PublicKey"]
                .as_str()
                .filter(|s| STANDARD.decode(s).is_ok_and(|v| v.len() == 32))
            else {
                continue;
            };
            list.push(Server {
                name: name.to_string(),
                ip,
                key: key.to_owned(),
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
        json!({"servers":s.servers.iter().map(|n|format!("{} · {}%",n.name,n.load)).collect::<Vec<_>>()})
    }
}
pub async fn account(cfg: &Config, action: &str, index: usize) -> Result<Value> {
    super::install_crypto_provider();
    let mut state = LOGIN.lock().await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .user_agent("Torbor")
        .default_headers({
            let mut h = reqwest::header::HeaderMap::new();
            h.insert(
                "x-pm-appversion",
                concat!("torbor-vpn@", env!("CARGO_PKG_VERSION")).parse()?,
            );
            h.insert("accept", "application/vnd.protonmail.v1+json".parse()?);
            h
        })
        .build()?;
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
            let ok = api(&client, &s, "auth/v4", reqwest::Method::DELETE)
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
    if action == "start" {
        ensure!(
            state.as_ref().is_none_or(|s| s.token.is_empty()),
            "Sign out first"
        );
        let data = send(client.get(format!("{API}auth/v4/sessions/forks")), false).await?;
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
            servers: vec![],
            seed,
        });
    }
    let s = state.as_mut().context("Start Proton sign-in again")?;
    match action {
        "start" => {}
        "poll" => {
            if s.token.is_empty() {
                let data = send(
                    client.get(format!("{API}auth/v4/sessions/forks/{}", s.selector)),
                    true,
                )
                .await?;
                s.uid = field(&data, "UID")?.to_owned();
                s.token = field(&data, "AccessToken")?.to_owned();
            }
            let plan = send(api(&client, s, "vpn/v2", reqwest::Method::GET), false).await?;
            let tier = plan["VPN"]["MaxTier"]
                .as_u64()
                .context("Proton plan unavailable")?;
            let data = send(
                api(
                    &client,
                    s,
                    "vpn/v1/logicals?WithState=1",
                    reqwest::Method::GET,
                ),
                false,
            )
            .await?;
            s.servers = available(&data, tier)?;
        }
        "select" => {
            ensure!(
                cfg.engine.proton_profile.is_none(),
                "Remove the proton_profile override before signing in"
            );
            let n = s.servers.get(index).context("Select a server")?;
            let (pem, secret) = keys(&s.seed)?;
            let cert=send(api(&client,s,"vpn/v1/certificate",reqwest::Method::POST).json(&json!({"ClientPublicKey":pem,"ClientPublicKeyMode":"EC","DeviceName":"Torbor","Mode":"session","Features":[]})),false).await?;
            let expiry = cert["ExpirationTime"]
                .as_u64()
                .filter(|v| *v > unix_now())
                .context("Proton certificate unavailable")?;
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
                    "{PREFIX}{expiry}\n[Interface]\nPrivateKey = {secret}\nAddress = 10.2.0.2/32\nDNS = 10.2.0.1\n[Peer]\nPublicKey = {}\nEndpoint = {}:51820\nAllowedIPs = 0.0.0.0/0\nPersistentKeepalive = 25\n",
                    n.key, n.ip
                ),
            )?;
        }
        _ => bail!("Unknown account action"),
    }
    Ok(summary(s))
}

#[test]
fn filter_plan_and_offline_servers() {
    let node = json!({"Status":1,"EntryIP":"192.0.2.1","X25519PublicKey":STANDARD.encode([1;32])});
    let list = json!({"LogicalServers":[{"Name":"paid","Status":1,"Tier":2,"Servers":[node]},{"Name":"free","Status":1,"Tier":0,"Servers":[node]},{"Name":"off","Status":0,"Tier":0,"Servers":[node]}]});
    let servers = available(&list, 0).unwrap();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].name, "free");
}
