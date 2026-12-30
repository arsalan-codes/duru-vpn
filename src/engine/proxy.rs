//! User-controlled server libraries. Subscription secrets never leave the native process.
mod health;
mod import;
mod latency;
use crate::config::{BackendKind, Config};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{future::Future, net::SocketAddr, path::PathBuf, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::Mutex,
};
const LIMIT: usize = 2 << 20;
static EDIT: Mutex<()> = Mutex::const_new(());
#[derive(Serialize, Deserialize, PartialEq, Clone)]
struct Node {
    name: String,
    out: Value,
}
#[derive(Serialize, Deserialize, Clone, Default)]
struct Usage {
    upload: u64,
    download: u64,
    /// 0 = unlimited.
    total: u64,
    /// Unix seconds; 0 = no expiry.
    expire: u64,
}

#[derive(Serialize, Deserialize)]
struct Feed {
    url: Option<String>,
    nodes: Vec<Node>,
    skipped: usize,
    /// Provider title (Profile-Title) or the user's own name.
    #[serde(default)]
    title: Option<String>,
    /// True once the user renames it; refresh keeps the user's name.
    #[serde(default)]
    renamed: bool,
    #[serde(default)]
    usage: Option<Usage>,
    /// Unix seconds of the last successful fetch.
    #[serde(default)]
    updated_at: u64,
    /// Profile-Update-Interval, in hours.
    #[serde(default)]
    update_interval_h: Option<u64>,
    #[serde(default)]
    support_url: Option<String>,
    #[serde(default)]
    web_page_url: Option<String>,
}
#[derive(Serialize, Deserialize, Default)]
struct Catalog {
    feeds: Vec<Feed>,
    active: [usize; 2],
    fallback: bool,
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    automatic: Option<bool>,
}

pub(super) fn configured(cfg: &Config, kind: BackendKind) -> bool {
    let mut c = cfg.clone();
    c.engine.backend = kind;
    load(&c).is_ok_and(|catalog| !catalog.feeds.is_empty())
}

fn path(cfg: &Config) -> PathBuf {
    cfg.profile_root
        .as_ref()
        .unwrap_or(&cfg.paths.data_dir)
        .join(format!("{}-servers.json", cfg.engine.backend.as_str()))
}
fn load(cfg: &Config) -> Result<Catalog> {
    let p = path(cfg);
    if !p.try_exists()? {
        let mut merged = Catalog::default();
        if cfg.engine.backend == BackendKind::Subscription {
            for kind in [BackendKind::Xray, BackendKind::SingBox] {
                let mut legacy = cfg.clone();
                legacy.engine.backend = kind;
                let old = load(&legacy)?;
                if merged.feeds.is_empty() && !old.feeds.is_empty() {
                    merged.active = old.active;
                    merged.automatic = old.automatic;
                    merged.fallback = old.fallback;
                }
                merged.feeds.extend(old.feeds);
            }
        }
        return Ok(merged);
    }
    let catalog: Catalog = serde_json::from_slice(&std::fs::read(p)?)?;
    ensure!(
        catalog.feeds.is_empty()
            || catalog
                .feeds
                .get(catalog.active[0])
                .and_then(|f| f.nodes.get(catalog.active[1]))
                .is_some(),
        "Invalid server selection"
    );
    Ok(catalog)
}

// Retain the old catalogs for existing chains. Once a merged library exists,
// Auto must respect removals and pins in that library.
pub(super) fn catalog_kinds(cfg: &Config) -> &'static [BackendKind] {
    let mut c = cfg.clone();
    c.engine.backend = BackendKind::Subscription;
    if path(&c).exists() {
        &[BackendKind::Subscription]
    } else {
        &[BackendKind::Xray, BackendKind::SingBox]
    }
}

fn protocol(node: &Node) -> String {
    node.out
        .get("protocol")
        .or_else(|| node.out.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("server")
        .to_ascii_lowercase()
}

fn core(node: &Node) -> BackendKind {
    if node.out.get("protocol").is_some() {
        BackendKind::Xray
    } else {
        BackendKind::SingBox
    }
}

async fn download(url: String, x: Option<bool>) -> Result<Feed> {
    super::install_crypto_provider();
    let err =
        || anyhow::anyhow!("Could not retrieve subscription. Your existing servers are unchanged.");
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .user_agent("DuruVPN")
        .build()?;
    let mut res = client.get(&url).send().await.map_err(|_| err())?;
    ensure!(
        res.status().is_success(),
        "Subscription returned HTTP {}",
        res.status().as_u16()
    );
    let meta = subscription_meta(res.headers());
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| err())? {
        ensure!(
            data.len() + chunk.len() <= LIMIT,
            "Subscription exceeds 2 MiB"
        );
        data.extend_from_slice(&chunk);
    }
    let mut feed = import::parse_for(
        std::str::from_utf8(&data).context("Expected text subscription")?,
        x,
        Some(url),
    )?;
    feed.title = meta.title;
    feed.usage = meta.usage;
    feed.update_interval_h = meta.update_interval_h;
    feed.support_url = meta.support_url;
    feed.web_page_url = meta.web_page_url;
    feed.updated_at = super::unix_now();
    Ok(feed)
}

#[derive(Default)]
struct SubscriptionMeta {
    title: Option<String>,
    usage: Option<Usage>,
    update_interval_h: Option<u64>,
    support_url: Option<String>,
    web_page_url: Option<String>,
}

/// Standard subscription headers (Hiddify/Streisand/NekoBox family):
/// Subscription-Userinfo, Profile-Title, Profile-Update-Interval,
/// support-url, profile-web-page-url. Missing headers clear old
/// values on refresh instead of showing stale usage.
fn subscription_meta(headers: &reqwest::header::HeaderMap) -> SubscriptionMeta {
    let text = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    let usage = text("subscription-userinfo").map(|value| {
        let mut usage = Usage::default();
        for pair in value.split(';') {
            if let Some((key, number)) = pair.trim().split_once('=') {
                let number: u64 = number.trim().parse().unwrap_or(0);
                match key.trim() {
                    "upload" => usage.upload = number,
                    "download" => usage.download = number,
                    "total" => usage.total = number,
                    "expire" => usage.expire = number,
                    _ => {}
                }
            }
        }
        usage
    });
    let title = text("profile-title").map(|value| {
        // Providers send plain text or `base64:<utf8>`.
        value
            .strip_prefix("base64:")
            .and_then(|encoded| {
                use base64::{Engine, engine::general_purpose::STANDARD};
                STANDARD
                    .decode(encoded.trim())
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok())
            })
            .unwrap_or(value)
    });
    let https = |value: Option<String>| value.filter(|v| v.starts_with("https://"));
    SubscriptionMeta {
        title,
        usage,
        update_interval_h: text("profile-update-interval")
            .and_then(|v| v.parse().ok()),
        support_url: https(text("support-url")),
        web_page_url: https(text("profile-web-page-url")),
    }
}

/// What the user pasted, detected before parsing. The clipboard text
/// itself is never logged or echoed back.
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum InputKind {
    SubscriptionUrl,
    HttpUrl,
    Links,
    Base64,
    Json,
    Unknown,
}
fn classify(input: &str) -> InputKind {
    let s = input.trim().trim_start_matches('\u{feff}').trim();
    if s.is_empty() {
        return InputKind::Unknown;
    }
    if !s.contains('\n') && !s.contains(char::is_whitespace) {
        if s.starts_with("https://") {
            return InputKind::SubscriptionUrl;
        }
        if s.starts_with("http://") {
            return InputKind::HttpUrl;
        }
    }
    if s.to_ascii_lowercase().contains("[interface]") {
        return InputKind::Links;
    }
    if s.starts_with(['{', '[']) {
        return InputKind::Json;
    }
    if s.contains("://") {
        return InputKind::Links;
    }
    if s.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '-' | '_' | '\n' | '\r')
    }) && s.len() >= 16
    {
        return InputKind::Base64;
    }
    InputKind::Unknown
}
impl InputKind {
    fn as_str(self) -> &'static str {
        match self {
            InputKind::SubscriptionUrl => "subscription",
            InputKind::HttpUrl => "http",
            InputKind::Links => "links",
            InputKind::Base64 => "base64",
            InputKind::Json => "json",
            InputKind::Unknown => "unknown",
        }
    }
}

async fn fetch_feed(input: &str, x: Option<bool>) -> Result<(InputKind, Feed)> {
    ensure!(input.len() <= LIMIT, "Input exceeds 2 MiB");
    let kind = classify(input);
    let feed = match kind {
        InputKind::HttpUrl => bail!(
            "HTTP subscription links are not accepted because they expose the subscription secret. Use the HTTPS link instead."
        ),
        InputKind::SubscriptionUrl => download(input.trim().to_owned(), x).await?,
        InputKind::Unknown => bail!(
            "No subscription link or server config found. Copy an HTTPS subscription link or a server config and try again."
        ),
        _ => import::parse_for(input.trim(), x, None).map_err(|e| {
            // Parser errors never contain the input; keep the clear ones.
            let text = e.to_string();
            if text.contains("No supported servers") {
                anyhow::anyhow!(
                    "No supported servers found. Check that the copied config is complete."
                )
            } else {
                e
            }
        })?,
    };
    Ok((kind, feed))
}

fn duplicate_of(c: &Catalog, f: &Feed) -> Option<usize> {
    c.feeds.iter().position(|old| {
        if f.url.is_some() {
            old.url == f.url
        } else {
            old.nodes == f.nodes
        }
    })
}

/// Parse without saving, so the UI can show a short preview (type, count,
/// first names, cores) before the user confirms the import.
async fn preview(cfg: &Config, c: &Catalog, input: &str, x: Option<bool>) -> Result<Value> {
    let _ = cfg;
    let (kind, feed) = fetch_feed(input, x).await?;
    let duplicate = duplicate_of(c, &feed);
    Ok(json!({
        "kind": kind.as_str(),
        "count": feed.nodes.len(),
        "names": feed.nodes.iter().take(5).map(|n| &n.name).collect::<Vec<_>>(),
        "cores": {
            "xray": feed.nodes.iter().filter(|n| core(n) == BackendKind::Xray).count(),
            "sing-box": feed.nodes.iter().filter(|n| core(n) == BackendKind::SingBox).count(),
        },
        "skipped": feed.skipped,
        "remote": feed.url.is_some(),
        "duplicate": duplicate,
        "title": feed.title,
        "usage": feed.usage.as_ref().map(|u| json!({
            "upload": u.upload, "download": u.download,
            "total": u.total, "expire": u.expire,
        })),
    }))
}

pub async fn manage(
    mut cfg: Config,
    kind: &str,
    action: &str,
    input: String,
    at: [usize; 2],
) -> Result<Value> {
    cfg.engine.backend = match kind {
        "subscription" => BackendKind::Subscription,
        "xray" => BackendKind::Xray,
        "sing-box" => BackendKind::SingBox,
        _ => bail!("Unknown server library"),
    };
    if action == "probe" {
        return latency::probe(&cfg, &load(&cfg)?, input.parse()?, at[0]).await;
    }
    if action == "probe_round" {
        // input: mode (round|periodic|suspended); at: [revision, round token]
        return latency::probe_round(&cfg, &load(&cfg)?, at[0] as u64, &input, at[1] as u64).await;
    }
    if action == "probe_one" {
        return latency::probe_one(&cfg, &load(&cfg)?, at).await;
    }
    if action == "preview" {
        let x = (kind != "subscription").then_some(kind == "xray");
        return preview(&cfg, &load(&cfg)?, &input, x).await;
    }
    let x = (kind != "subscription").then_some(kind == "xray");
    let _guard = EDIT.lock().await;
    let mut c = load(&cfg)?;
    let [i, j] = at;
    let stale = "This server list changed. Reopen Settings";
    match action {
        "list" => {}
        "add" => {
            let (_, f) = fetch_feed(&input, x).await?;
            ensure!(
                duplicate_of(&c, &f).is_none(),
                "Already imported. Use Refresh to update a subscription."
            );
            c.active = [c.feeds.len(), 0];
            c.feeds.push(f);
            c.automatic = x.is_none().then_some(true);
        }
        "select" => {
            c.feeds.get(i).and_then(|f| f.nodes.get(j)).context(stale)?;
            c.active = at;
            c.automatic = Some(false);
        }
        "remove" => {
            ensure!(i < c.feeds.len(), "{stale}");
            c.feeds.remove(i);
            if i == c.active[0] {
                c.active = [0, 0]
            } else if i < c.active[0] {
                c.active[0] -= 1;
            }
        }
        "rename" => {
            let feed = c.feeds.get_mut(i).context(stale)?;
            let name = input.trim();
            ensure!(!name.is_empty() && name.chars().count() <= 80, "Invalid name");
            feed.title = Some(name.to_owned());
            feed.renamed = true;
        }
        "refresh_all" => {
            for index in 0..c.feeds.len() {
                let Some(url) = c.feeds[index].url.clone() else {
                    continue;
                };
                // One failing subscription never blocks the others or
                // drops its existing servers.
                if let Ok(mut fresh) = download(url, x).await {
                    if c.feeds[index].renamed {
                        fresh.title = c.feeds[index].title.clone();
                        fresh.renamed = true;
                    }
                    if c.active[0] == index {
                        let selected = c.feeds[index].nodes[c.active[1]].clone();
                        c.active[1] = fresh
                            .nodes
                            .iter()
                            .position(|n| *n == selected)
                            .or_else(|| fresh.nodes.iter().position(|n| n.name == selected.name))
                            .unwrap_or(0);
                    }
                    c.feeds[index] = fresh;
                }
            }
        }
        "refresh" => {
            let old = c.feeds.get(i).context(stale)?;
            let mut fresh = download(old.url.clone().context("No remote subscription")?, x).await?;
            if old.renamed {
                fresh.title = old.title.clone();
                fresh.renamed = true;
            }
            if c.active[0] == i {
                let selected = &old.nodes[c.active[1]];
                c.active[1] = fresh
                    .nodes
                    .iter()
                    .position(|n| n == selected)
                    .or_else(|| fresh.nodes.iter().position(|n| n.name == selected.name))
                    .unwrap_or(0);
            }
            c.feeds[i] = fresh;
        }
        "automatic" => {
            c.automatic = match input.as_str() {
                "inherit" => None,
                "true" => Some(true),
                "false" => Some(false),
                _ => bail!("Invalid choice"),
            }
        }
        "fallback" => c.fallback = input == "true",
        _ => bail!("Unknown server operation"),
    }
    if action != "list" {
        if matches!(action, "add" | "remove" | "refresh" | "refresh_all") {
            c.revision += 1;
        }
        let bytes = serde_json::to_vec(&c)?;
        ensure!(bytes.len() <= 16 << 20, "Library exceeds 16 MiB");
        std::fs::create_dir_all(&cfg.paths.data_dir)?;
        super::psiphon::write_private(&path(&cfg), &bytes)?;
        let _ = std::fs::remove_file(path(&cfg).with_extension("recent"));
        if matches!(action, "add" | "remove" | "refresh" | "refresh_all") {
            // Prune history of removed servers; a refresh also resets
            // backoff, since failures may belong to the old list/network.
            let mut store = health::load_store(&cfg, &c);
            if action == "refresh" {
                for entry in &mut store.entries {
                    entry.reset_backoff();
                }
            }
            let _ = health::save_store(&cfg, &store);
        }
    }
    Ok(
        json!({"automatic":c.automatic,"revision":c.revision,"samples":latency::read(&cfg,&c),"health":health::view(&cfg,&c),"active":c.active,"fallback":c.fallback,"feeds":c.feeds.iter().map(|f|json!({"cores":f.nodes.iter().map(|n|core(n).as_str()).collect::<Vec<_>>(),"protocols":f.nodes.iter().map(|n|protocol(n)).collect::<Vec<_>>(),"names":f.nodes.iter().map(|n|&n.name).collect::<Vec<_>>(),"skipped":f.skipped,"remote":f.url.is_some(),"title":f.title,"updated_at":f.updated_at,"update_interval_h":f.update_interval_h,"support_url":f.support_url,"web_page_url":f.web_page_url,"usage":f.usage.as_ref().map(|u|json!({"upload":u.upload,"download":u.download,"total":u.total,"expire":u.expire}))})).collect::<Vec<_>>()}),
    )
}

fn config(cfg: &Config, node: &Node, listen: u16) -> Result<Value> {
    let x = core(node) == BackendKind::Xray;
    let mut out = node.out.clone();
    out["tag"] = json!("selected");
    let mut carrier = None;
    if let Some(addr) = cfg.upstream {
        // UDP transports cannot dial through the previous hop's SOCKS
        // listener; they must be the entry hop of the chain.
        if let Some(kind @ ("hysteria2" | "tuic" | "wireguard")) = out["type"].as_str() {
            bail!("{kind} needs UDP and cannot follow another hop; place it first in your chain");
        }
        if x {
            out["streamSettings"]["sockopt"]["dialerProxy"] = json!("carrier");
            carrier = Some(
                json!({"tag":"carrier","protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":addr.port()}]}}),
            );
        } else {
            out["detour"] = json!("carrier");
            carrier = Some(
                json!({"tag":"carrier","type":"socks","version":"5","server":"127.0.0.1","server_port":addr.port()}),
            );
        }
    }
    #[cfg(target_os = "linux")]
    if cfg.tun.enabled || super::tun::parked(cfg) {
        let mark = json!(super::runtime::ENGINE_MARK);
        if x {
            out["streamSettings"]["sockopt"]["mark"] = mark;
        } else {
            out["routing_mark"] = mark;
        }
    }
    if !x && out["type"] == "wireguard" {
        // WireGuard is a sing-box endpoint, not an outbound; the SOCKS
        // inbound routes into it, behind TUN or local proxy alike.
        return Ok(json!({
            "log": {"disabled": true},
            "inbounds": [{"type":"socks","listen":"127.0.0.1","listen_port":listen}],
            "endpoints": [out],
            "outbounds": [{"type":"direct","tag":"direct"}],
            "route": {"final": "selected"}
        }));
    }
    let mut outbound = vec![out];
    outbound.extend(carrier);
    Ok(if x {
        json!({"log":{"loglevel":"none"},"inbounds":[{"protocol":"socks","listen":"127.0.0.1","port":listen,"settings":{"auth":"noauth","udp":true}}],"outbounds":outbound})
    } else {
        json!({"log":{"disabled":true},"inbounds":[{"type":"socks","listen":"127.0.0.1","listen_port":listen}],"outbounds":outbound,"route":{"final":"selected"}})
    })
}
pub(super) fn binary(kind: BackendKind) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let path = std::env::current_exe()?.with_file_name(format!("{}.exe", kind.as_str()));
        ensure!(path.is_file(), "Missing Windows proxy core");
        return Ok(path);
    }
    #[cfg(not(windows))]
    {
        let mut paths = Vec::new();
        #[cfg(target_os = "android")]
        if let Some(dir) = super::bridges::android_native_lib_dir() {
            paths.push(dir.join(if kind == BackendKind::Lantern {
                "liblantern.so"
            } else if kind == BackendKind::Xray {
                "libxray.so"
            } else {
                "libsingbox.so"
            }));
        }
        paths.push(PathBuf::from("/usr/lib/duru-vpn").join(kind.as_str()));
        #[cfg(debug_assertions)]
        paths.push(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target/proxies")
                .join(kind.as_str()),
        );
        paths
            .into_iter()
            .find(|p| super::aether::is_executable(p))
            .context("Missing proxy core. Reinstall Duru VPN")
    }
}

fn command(kind: BackendKind) -> Result<Command> {
    let mut cmd = Command::new(binary(kind)?);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    if kind == BackendKind::Xray {
        cmd.args(["run", "-config", "stdin:"]);
    } else {
        cmd.args(["run", "-c", "stdin"]);
    }
    Ok(cmd)
}

// Do not discard a working server solely because one origin (or HTTP on
// port 80) is filtered. Fast replies still require only one request.
async fn check_either(
    primary: impl Future<Output = Result<()>>,
    backup: impl Future<Output = Result<()>>,
) -> Result<()> {
    tokio::pin!(primary);
    tokio::select! {
        result = &mut primary => return if result.is_ok() { result } else { backup.await },
        _ = tokio::time::sleep(Duration::from_millis(900)) => {}
    }
    tokio::pin!(backup);
    tokio::select! {
        result = &mut primary => if result.is_ok() { result } else { backup.await },
        result = &mut backup => if result.is_ok() { result } else { primary.await },
    }
}

async fn https_check(addr: SocketAddr, url: &str, limit: Duration) -> Result<()> {
    super::install_crypto_provider();
    let client = super::smart::client_with_timeout(addr, limit)?;
    let status = client.head(url).send().await?.status();
    ensure!(status.is_success(), "HTTPS test failed");
    Ok(())
}

const ALTERNATE: &str = "https://speed.cloudflare.com/__down?bytes=1";
pub(super) async fn check_tunnel(addr: SocketAddr) -> Result<()> {
    check_tunnel_with_timeout(addr, Duration::from_secs(6)).await
}

/// Check a core's exit path with an explicit per-origin timeout.
/// Lantern's first Smart Location connection can take longer than the
/// generic 6-second health-check budget; a short budget made a healthy
/// core fail readiness repeatedly and look stuck in bootstrap.
pub(super) async fn check_tunnel_with_timeout(
    addr: SocketAddr,
    limit: Duration,
) -> Result<()> {
    check_either(http_check(addr, limit), https_check(addr, ALTERNATE, limit)).await
}

/// Startup exit check with one retry: a single transient failure (slow
/// first circuit, filtered origin) must not discard a working core.
/// Each attempt is capped at 6s, so the worst case stays bounded.
pub(super) async fn check_tunnel_retry(addr: SocketAddr) -> Result<()> {
    match check_tunnel(addr).await {
        Ok(()) => Ok(()),
        Err(first) => {
            tracing::warn!(error = %first, "exit check failed; retrying once before discarding the core");
            tokio::time::sleep(Duration::from_millis(500)).await;
            check_tunnel(addr).await
        }
    }
}

async fn http_check(addr: SocketAddr, limit: Duration) -> Result<()> {
    tokio::time::timeout(limit, async {
        let mut s = tokio::net::TcpStream::connect(addr).await?;
        s.write_all(&[5, 1, 0]).await?;
        let mut hello = [0; 2];
        s.read_exact(&mut hello).await?;
        ensure!(hello == [5, 0], "SOCKS handshake failed");
        s.write_all(b"\x05\x01\x00\x03\x0bexample.com\x00\x50")
            .await?;
        let mut header = [0; 4];
        s.read_exact(&mut header).await?;
        ensure!(
            header[..2] == [5, 0],
            "The selected server rejected the tunnel"
        );
        let size = match header[3] {
            1 => 6,
            4 => 18,
            3 => s.read_u8().await? as usize + 2,
            _ => bail!("Invalid SOCKS address"),
        };
        s.read_exact(&mut vec![0; size]).await?;
        s.write_all(b"HEAD / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n")
            .await?;
        let mut reply = [0; 5];
        s.read_exact(&mut reply).await?;
        ensure!(&reply == b"HTTP/", "Server did not return HTTP");
        Ok(())
    })
    .await
    .context("Server connection check timed out")?
}

pub(super) struct Attempt {
    path: PathBuf,
    selection: [usize; 2],
}
impl Attempt {
    pub(super) async fn monitor(&self, addr: SocketAddr) {
        if let Ok(data) = serde_json::to_vec(&(self.selection, super::unix_now())) {
            let _ = super::psiphon::write_private(&self.path, &data);
        }
        let mut failed = 0;
        while failed < 3 {
            tokio::time::sleep(Duration::from_secs(if failed == 0 { 60 } else { 15 })).await;
            // Desktop Pause refuses sessions on purpose; that is not a
            // server failure and must not trigger fallback.
            if super::pause::is_paused() {
                continue;
            }
            if check_tunnel(addr).await.is_ok() {
                failed = 0;
            } else if !super::pause::is_paused() {
                // Re-check Pause after probing: a Pause that began
                // mid-probe refuses sessions on purpose.
                failed += 1;
            }
        }
    }
}

/// Post-ready exit health monitor shared by engines that have no
/// monitor of their own (Lantern, Psiphon, Proton without an agent,
/// Aether): three consecutive failed exit checks end the attempt so the
/// connectivity/Auto layer can restart or fall back instead of showing
/// a dead tunnel as "connected" forever. Checks go through the engine's
/// private SOCKS port, never direct, and are skipped while paused.
pub(super) async fn health_monitor(addr: SocketAddr) {
    let mut failed = 0;
    loop {
        tokio::time::sleep(Duration::from_secs(if failed == 0 { 90 } else { 20 })).await;
        if super::pause::is_paused() {
            continue;
        }
        if check_tunnel(addr).await.is_ok() {
            failed = 0;
        } else if !super::pause::is_paused() {
            failed += 1;
            tracing::warn!(failed, "engine exit health check failed");
            if failed >= 3 {
                return;
            }
        }
    }
}

/// Whether Lantern may run behind the system tunnel. On Linux it cannot:
/// Radiance opens its own sockets with no bypass mark, so the kill switch
/// would strangle it. On Windows the sing-box front-end bypasses
/// `lantern.exe` by process name, so TUN mode works. Pure for testing.
pub(super) fn lantern_tun_supported(tun_enabled: bool, windows: bool) -> bool {
    !tun_enabled || windows
}

/// Whether Lantern already has a fetched Smart Location configuration
/// cached from an earlier standalone or chain connection. A cold first run
/// creates an anonymous user and fetches its config through kindling, which
/// can take minutes and is too heavy for an Auto race candidate; Auto only
/// includes Lantern once its profile is warm (using Lantern standalone or in
/// a chain warms it). Pure enough to test.
pub(super) fn lantern_warm(cfg: &Config) -> bool {
    let dir = cfg.paths.data_dir.join("lantern");
    let config = std::fs::metadata(dir.join("config.json"));
    if !config.is_ok_and(|metadata| metadata.len() > 0) {
        return false;
    }
    std::fs::read(dir.join("servers.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<serde_json::Value>>(&bytes).ok())
        .is_some_and(|servers| !servers.is_empty())
}

/// Version reported to Lantern's cloud as X-Lantern-App-Version. Lantern's
/// config endpoint rejects Duru's own 0.9.x version with HTTP 400, which
/// leaves a cold profile unable to fetch its config and never connect.
/// Report a Lantern-compatible 9.x app version instead; Duru's real version
/// stays in Duru's logs and UI.
pub(super) const LANTERN_COMPAT_VERSION: &str = "9.2.0";

/// Environment for the Lantern core. As a later chain hop, Radiance dials
/// its servers through the previous hop's SOCKS listener (the
/// `duru-carrier` detour our Radiance patch adds); as the entry hop or
/// standalone it dials directly and the next hop dials through Lantern's
/// own SOCKS inbound. Pure for testing.
pub(super) fn lantern_env(
    internal: SocketAddr,
    upstream: Option<SocketAddr>,
    country: Option<&str>,
) -> Vec<(&'static str, String)> {
    let mut env = vec![
        ("RADIANCE_SOCKS_ADDRESS", internal.to_string()),
        // Radiance reports this as the app version to Lantern's servers.
        ("RADIANCE_VERSION", LANTERN_COMPAT_VERSION.to_owned()),
    ];
    if let Some(upstream) = upstream {
        env.push(("RADIANCE_OUTBOUND_SOCKS_ADDRESS", upstream.to_string()));
    }
    // The sidecar reads the chosen exit country from here; absent
    // means Smart Location. The same choice applies standalone and
    // as a chain hop, since both share the Lantern profile.
    if let Some(country) = country {
        env.push(("DURU_LANTERN_COUNTRY", country.to_owned()));
    }
    env
}

pub(super) async fn lantern(cfg: Config, shutdown: impl Future<Output = ()>) -> Result<()> {
    ensure!(
        lantern_tun_supported(cfg.tun.enabled, cfg!(windows)),
        "Experimental Lantern requires local proxy mode on Linux (its sockets cannot bypass the kill switch); on Windows the system tunnel bypasses lantern.exe by name"
    );
    std::net::TcpListener::bind(cfg.socks.listen).context("Lantern proxy port already in use")?;
    let internal = super::pause::internal_addr(cfg.socks.listen)?;
    // A chain hop shares the standalone Lantern profile (device ID, cached
    // Smart Location config) instead of bootstrapping a second identity
    // under chain/lantern on first use.
    let root = cfg
        .profile_root
        .clone()
        .unwrap_or_else(|| cfg.paths.data_dir.clone());
    let dir = root.join("lantern");
    std::fs::create_dir_all(&dir)?;
    let mut cmd =
        Command::new(binary(BackendKind::Lantern).context("Radiance is missing from this build")?);
    cmd.arg(dir);
    for (key, value) in lantern_env(
        internal,
        cfg.upstream,
        cfg.engine.lantern_country.as_deref(),
    ) {
        cmd.env(key, value);
    }
    super::psiphon::supervise(cfg, cmd, Vec::new(), shutdown, None, internal).await
}

pub(super) async fn run(cfg: Config, shutdown: impl Future<Output = ()>) -> Result<()> {
    let c = load(&cfg)?;
    let [i, j] = c.active;
    let feed = c
        .feeds
        .get(i)
        .context("Import a server in Settings first")?;
    let recent = path(&cfg).with_extension("recent");
    let count = if c.fallback {
        feed.nodes.len().min(4)
    } else {
        1
    };
    let mut order: Vec<usize> = (0..count).map(|k| (j + k) % feed.nodes.len()).collect();
    if let Ok(bytes) = std::fs::read(&recent) {
        if let Ok(([list, index], ts)) = serde_json::from_slice::<([usize; 2], u64)>(&bytes) {
            if i == list && super::unix_now().saturating_sub(ts) < 86400 {
                if let Some(pos) = order.iter().position(|n| *n == index) {
                    order.swap(0, pos);
                }
            }
        }
    }
    tokio::pin!(shutdown);
    let automatic = c.automatic.unwrap_or(cfg.auto_select_servers);
    let order = if automatic {
        tokio::select! {_=&mut shutdown=>return Ok(()),order=latency::best(&cfg,&c)=>order}
    } else {
        order.into_iter().map(|j| [i, j]).collect()
    };
    let count = order.len();
    let mut last = None;
    for (attempt_no, [i, index]) in order.into_iter().enumerate() {
        // Cheap DNS/TCP precheck before spawning a core (2s budget,
        // same check the health rounds use): a dead endpoint fails in
        // seconds instead of burning the core startup + exit check.
        // Skipped for chain hops — the endpoint is only reachable
        // through the carrier, and dialing it direct would both leak
        // and false-fail. The engine process itself bypasses the TUN
        // front-end (Windows process rule / Linux mark), so the
        // precheck measures the real path in TUN mode too. If this is
        // the last candidate, spawn anyway: the core may resolve or
        // dial where the precheck could not.
        if cfg.upstream.is_none() {
            let precheck = tokio::select! {
                _ = &mut shutdown => return Ok(()),
                result = health::precheck(&cfg, &c.feeds[i].nodes[index]) => result,
            };
            if let health::Precheck::Failed(reason) = precheck {
                if attempt_no + 1 < count {
                    tracing::warn!(
                        reason = reason.as_str(),
                        "server endpoint unreachable; skipping to the next candidate"
                    );
                    if automatic {
                        latency::failed(&cfg, &c, [i, index]).await;
                    }
                    last = Some(anyhow::anyhow!(
                        "server endpoint unreachable before start ({})",
                        reason.as_str()
                    ));
                    continue;
                }
                tracing::warn!(
                    reason = reason.as_str(),
                    "server endpoint precheck failed; trying the core anyway (last candidate)"
                );
            }
        }
        let mut cmd = match command(core(&c.feeds[i].nodes[index])) {
            Ok(cmd) => cmd,
            Err(e) => {
                last = Some(e);
                continue;
            }
        };
        #[cfg(target_os = "linux")]
        if cfg.tun.enabled || super::tun::parked(&cfg) {
            super::tun::inherit_net_admin(&mut cmd);
        }
        // The core listens on a private port; supervise() binds the
        // public SOCKS port with the Pause-aware front relay.
        let internal = match super::pause::internal_addr(cfg.socks.listen) {
            Ok(addr) => addr,
            Err(e) => {
                last = Some(e);
                continue;
            }
        };
        let conf = match config(&cfg, &c.feeds[i].nodes[index], internal.port()) {
            Ok(v) => v,
            Err(e) => {
                last = Some(e);
                continue;
            }
        };
        let attempt =
            (count > 1 && (!cfg.tun.enabled || cfg.parked_tun.is_some())).then(|| Attempt {
                path: recent.clone(),
                selection: [i, index],
            });
        match super::psiphon::supervise(
            cfg.clone(),
            cmd,
            serde_json::to_vec(&conf)?,
            shutdown.as_mut(),
            attempt.map(super::psiphon::Monitor::Proxy),
            internal,
        )
        .await
        {
            Ok(()) => return Ok(()),
            Err(err) => {
                if automatic {
                    latency::failed(&cfg, &c, [i, index]).await;
                }
                last = Some(err);
            }
        }
    }
    Err(last.context("No supported server selected")?)
        .context("Server failed. Check your profile or select another server")
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    const VLESS: &str = "vless://c772aeb1-2dbb-41fd-9854-08045cee5d14@node.example:443?security=tls&type=ws&path=%2Fa&sni=node.example#West%201";
    #[test]
    fn lantern_tun_is_windows_only() {
        assert!(lantern_tun_supported(false, false));
        assert!(lantern_tun_supported(false, true));
        assert!(lantern_tun_supported(true, true));
        assert!(!lantern_tun_supported(true, false));
    }
    #[test]
    fn lantern_auto_candidate_requires_a_cached_profile() {
        let dir = std::env::temp_dir().join(format!("duru-lantern-warm-{}", std::process::id()));
        let mut cfg = Config::default();
        cfg.paths.data_dir = dir.clone();
        let lantern = dir.join("lantern");
        std::fs::create_dir_all(&lantern).unwrap();
        assert!(!lantern_warm(&cfg), "missing files are cold");
        std::fs::write(lantern.join("config.json"), b"{}").unwrap();
        assert!(!lantern_warm(&cfg), "config without servers is cold");
        std::fs::write(lantern.join("servers.json"), b"[]").unwrap();
        assert!(!lantern_warm(&cfg), "an empty server list is cold");
        std::fs::write(lantern.join("servers.json"), br#"[{"tag":"lantern-1"}]"#).unwrap();
        assert!(lantern_warm(&cfg), "cached config and servers are warm");
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn lantern_chain_hop_dials_through_upstream_socks() {
        let internal: SocketAddr = "127.0.0.1:19090".parse().unwrap();
        let entry = lantern_env(internal, None, None);
        assert!(entry.contains(&("RADIANCE_VERSION", "9.2.0".to_owned())));
        assert!(
            entry
                .iter()
                .all(|(k, _)| *k != "RADIANCE_OUTBOUND_SOCKS_ADDRESS")
        );
        // No country choice means Smart Location: no env at all.
        assert!(entry.iter().all(|(k, _)| *k != "DURU_LANTERN_COUNTRY"));
        let upstream: SocketAddr = "127.0.0.1:19091".parse().unwrap();
        let later = lantern_env(internal, Some(upstream), Some("DE"));
        assert!(later.contains(&("RADIANCE_OUTBOUND_SOCKS_ADDRESS", upstream.to_string())));
        assert!(later.contains(&("RADIANCE_SOCKS_ADDRESS", internal.to_string())));
        // The country choice reaches the sidecar in a chain too.
        assert!(later.contains(&("DURU_LANTERN_COUNTRY", "DE".to_owned())));
    }
    #[tokio::test]
    async fn second_origin_only_runs_when_needed() {
        check_either(async { Ok(()) }, async { panic!("unexpected backup") })
            .await
            .unwrap();
        check_either(async { bail!("blocked") }, async { Ok(()) })
            .await
            .unwrap();
        assert!(
            check_either(async { bail!("failed") }, async { bail!("failed") })
                .await
                .is_err()
        );
        tokio::time::timeout(
            Duration::from_secs(3),
            check_either(std::future::pending(), async { Ok(()) }),
        )
        .await
        .unwrap()
        .unwrap();
    }
    fn setup(x: bool) -> Config {
        let mut cfg = Config::default();
        cfg.engine.backend = if x {
            BackendKind::Xray
        } else {
            BackendKind::SingBox
        };
        cfg.socks.listen = "127.0.0.1:19089".parse().unwrap();
        cfg.tun.enabled = false;
        cfg
    }
    #[tokio::test]
    async fn stale_checks_never_replace_a_new_selection() {
        for x in [true, false] {
            let mut cfg = setup(x);
            let kind = cfg.engine.backend.as_str();
            cfg.paths.data_dir =
                std::env::temp_dir().join(format!("duru-vpn-sample-{}-{kind}", std::process::id()));
            let server = if x {
                json!({
                    "protocol": "shadowsocks",
                    "settings": {"servers": [{"address": "127.0.0.1", "port": 1, "method": "aes-128-gcm", "password": "x"}]},
                    "streamSettings": {"network": "tcp", "security": "none"}
                })
            } else {
                json!({"type": "shadowsocks", "server": "127.0.0.1", "server_port": 1, "method": "aes-128-gcm", "password": "x"})
            };
            let lib = manage(cfg.clone(), kind, "add", server.to_string(), [0, 0])
                .await
                .unwrap();
            let rev = lib["revision"].to_string();
            assert!(
                manage(cfg.clone(), kind, "probe", "0".into(), [0, 0])
                    .await
                    .is_err()
            );
            if binary(cfg.engine.backend).is_ok() {
                let result = manage(cfg.clone(), kind, "probe", rev.clone(), [0, 0])
                    .await
                    .unwrap();
                assert_eq!(result["next"], 0);
                assert!(result["samples"][0]["latency"].is_null());
                assert_eq!(latency::read(&cfg, &load(&cfg).unwrap()).len(), 1);
            }
            manage(cfg.clone(), kind, "automatic", "true".into(), [0, 0])
                .await
                .unwrap();
            let pinned = manage(cfg.clone(), kind, "select", String::new(), [0, 0])
                .await
                .unwrap();
            assert_eq!(pinned["automatic"], false);
            let empty = manage(cfg.clone(), kind, "remove", String::new(), [0, 0])
                .await
                .unwrap();
            assert_eq!(empty["samples"], json!([]));
            assert!(
                manage(cfg.clone(), kind, "probe", rev, [0, 0])
                    .await
                    .is_err()
            );
            std::fs::remove_dir_all(&cfg.paths.data_dir).unwrap();
        }
    }
    #[tokio::test]
    async fn mixed_subscription_dispatches_per_node_and_keeps_secrets_native() {
        let mut cfg = setup(true);
        cfg.paths.data_dir =
            std::env::temp_dir().join(format!("duru-mixed-{}", std::process::id()));
        cfg.engine.backend = BackendKind::Subscription;
        let input = STANDARD.encode(format!(
            "{VLESS}\nhy2://password@server.example:443#Fast\nunknown://bad"
        ));
        let add = || manage(cfg.clone(), "subscription", "add", input.clone(), [0, 0]);
        let result = add().await.unwrap();
        assert_eq!(result["feeds"][0]["cores"], json!(["xray", "sing-box"]));
        assert_eq!(result["feeds"][0]["skipped"], 1);
        assert_eq!(result["automatic"], true);
        assert!(!result.to_string().contains("password"));
        assert!(add().await.is_err());
        let pinned = manage(cfg.clone(), "subscription", "select", String::new(), [0, 1])
            .await
            .unwrap();
        assert_eq!(pinned["active"], json!([0, 1]));
        assert_eq!(pinned["automatic"], false);
        let catalog = load(&cfg).unwrap();
        let nodes = &catalog.feeds[0].nodes;
        assert_eq!(
            config(&cfg, &nodes[0], cfg.socks.listen.port()).unwrap()["outbounds"][0]["protocol"],
            "vless"
        );
        assert_eq!(
            config(&cfg, &nodes[1], cfg.socks.listen.port()).unwrap()["outbounds"][0]["type"],
            "hysteria2"
        );
        std::fs::remove_dir_all(&cfg.paths.data_dir).unwrap();
    }

    #[tokio::test]
    async fn removing_migrated_feeds_does_not_restore_them_in_auto() {
        let mut cfg = setup(true);
        cfg.paths.data_dir =
            std::env::temp_dir().join(format!("duru-migration-{}", std::process::id()));
        manage(cfg.clone(), "xray", "add", VLESS.into(), [0, 0])
            .await
            .unwrap();
        assert!(configured(&cfg, BackendKind::Subscription));
        manage(cfg.clone(), "subscription", "remove", String::new(), [0, 0])
            .await
            .unwrap();
        assert!(!configured(&cfg, BackendKind::Subscription));
        assert_eq!(catalog_kinds(&cfg), &[BackendKind::Subscription]);
        std::fs::remove_dir_all(&cfg.paths.data_dir).unwrap();
    }

    #[test]
    fn classify_clipboard_input() {
        assert_eq!(
            classify(" https://example.com/sub?t=x \n"),
            InputKind::SubscriptionUrl
        );
        assert_eq!(classify("http://example.com/sub"), InputKind::HttpUrl);
        assert_eq!(classify(VLESS), InputKind::Links);
        assert_eq!(
            classify(&format!("{VLESS}\ntrojan://s@h.example:443")),
            InputKind::Links
        );
        assert_eq!(classify(r#"{"outbounds":[]}"#), InputKind::Json);
        assert_eq!(classify(&STANDARD.encode(VLESS)), InputKind::Base64);
        assert_eq!(classify("hello there, no servers"), InputKind::Unknown);
        assert_eq!(classify(""), InputKind::Unknown);
    }

    #[tokio::test]
    async fn preview_parses_without_saving_or_leaking() {
        let mut cfg = setup(true);
        cfg.paths.data_dir =
            std::env::temp_dir().join(format!("duru-preview-{}", std::process::id()));
        cfg.engine.backend = BackendKind::Subscription;
        let input = format!("{VLESS}\nhy2://password@server.example:443#Fast\nunknown://bad");
        let p = manage(
            cfg.clone(),
            "subscription",
            "preview",
            input.clone(),
            [0, 0],
        )
        .await
        .unwrap();
        assert_eq!(p["kind"], "links");
        assert_eq!(p["count"], 2);
        assert_eq!(p["names"], json!(["West 1", "Fast"]));
        assert_eq!(p["cores"], json!({"xray": 1, "sing-box": 1}));
        assert_eq!(p["skipped"], 1);
        assert_eq!(p["duplicate"], Value::Null);
        assert!(!p.to_string().contains("password"));
        // Nothing was saved by the preview.
        let list = manage(cfg.clone(), "subscription", "list", String::new(), [0, 0])
            .await
            .unwrap();
        assert_eq!(list["feeds"], json!([]));
        // After importing, the same input previews as a duplicate.
        manage(cfg.clone(), "subscription", "add", input.clone(), [0, 0])
            .await
            .unwrap();
        let p = manage(cfg.clone(), "subscription", "preview", input, [0, 0])
            .await
            .unwrap();
        assert_eq!(p["duplicate"], 0);
        // HTTP subscription links are refused with a clear reason.
        let err = manage(
            cfg.clone(),
            "subscription",
            "preview",
            "http://example.com/sub".into(),
            [0, 0],
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("HTTPS"), "{err}");
        // Garbage gets guidance, never an echo of the clipboard.
        let err = manage(
            cfg.clone(),
            "subscription",
            "add",
            "my secret diary text".into(),
            [0, 0],
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("No subscription link"), "{err}");
        assert!(!err.contains("diary"));
        std::fs::remove_dir_all(&cfg.paths.data_dir).unwrap();
    }

    #[test]
    fn import_filters_untrusted_options() {
        for x in [true, false] {
            let f = import::parse(
                &STANDARD.encode(format!("{VLESS}\nunsupported://bad")),
                x,
                None,
            )
            .unwrap();
            assert_eq!(f.nodes[0].name, "West 1");
            assert_eq!(f.skipped, 1);
            assert!(
                import::parse("trojan://secret@a.example:443?allowInsecure=1", x, None).is_err()
            );
        }
        assert!(import::parse(r#"{"type":"shadowsocks","server":"example.com","server_port":80,"plugin":"command"}"#,false,None).is_err());
    }
    #[test]
    fn check_pinned_binaries() {
        for x in [true, false] {
            let mut cfg = setup(x);
            let Ok(bin) = binary(cfg.engine.backend) else {
                continue;
            };
            for link in [
                VLESS,
                "trojan://secret@node.example:443?type=grpc&serviceName=tunnel",
                "ss://YWVzLTI1Ni1nY206c2VjcmV0@node.example:8443",
                "vless://c772aeb1-2dbb-41fd-9854-08045cee5d14@node.example:443?security=reality&pbk=CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk&sid=0123abcd&spx=%2F&fp=chrome&sni=www.example.com&flow=xtls-rprx-vision&type=tcp#Reality",
            ] {
                let feed = import::parse(link, x, None).unwrap();
                for hop in [None, Some("127.0.0.1:9090".parse().unwrap())] {
                    cfg.upstream = hop;
                    let mut cmd = std::process::Command::new(&bin);
                    if x {
                        cmd.args(["run", "-test", "-config", "stdin:"]);
                    } else {
                        cmd.args(["check", "-c", "stdin"]);
                    }
                    let mut child = cmd.stdin(std::process::Stdio::piped()).spawn().unwrap();
                    serde_json::to_writer(
                        child.stdin.take().unwrap(),
                        &config(&cfg, &feed.nodes[0], cfg.socks.listen.port()).unwrap(),
                    )
                    .unwrap();
                    assert!(child.wait().unwrap().success());
                }
            }
        }
    }

    #[test]
    fn udp_protocols_must_be_chain_entry_and_validate() {
        let mut cfg = setup(false);
        for link in [
            "hysteria2://secret@node.example:443?sni=node.example&obfs=salamander&obfs-password=pw&upmbps=50&downmbps=200&mport=20000-30000#Hy2",
            "wg://AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE%3D@node.example:51820?publickey=AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI%3D&address=10.0.0.2/32&mtu=1280&reserved=1,2,3#WG",
        ] {
            let feed = import::parse(link, false, None).unwrap();
            cfg.upstream = None;
            let conf = config(&cfg, &feed.nodes[0], cfg.socks.listen.port()).unwrap();
            if feed.nodes[0].out["type"] == "wireguard" {
                assert_eq!(conf["endpoints"][0]["type"], "wireguard");
                assert_eq!(conf["route"]["final"], "selected");
            }
            if let Ok(bin) = binary(BackendKind::SingBox) {
                let mut child = std::process::Command::new(&bin)
                    .args(["check", "-c", "stdin"])
                    .stdin(std::process::Stdio::piped())
                    .spawn()
                    .unwrap();
                serde_json::to_writer(child.stdin.take().unwrap(), &conf).unwrap();
                assert!(child.wait().unwrap().success(), "{link}");
            }
            cfg.upstream = Some("127.0.0.1:9090".parse().unwrap());
            let err = config(&cfg, &feed.nodes[0], cfg.socks.listen.port())
                .unwrap_err()
                .to_string();
            assert!(err.contains("place it first"), "{err}");
        }
    }

    #[tokio::test]
    async fn fallback_through_real_cores_and_clean_shutdown() {
        for x in [true, false] {
            let mut cfg = setup(x);
            if binary(cfg.engine.backend).is_err() {
                continue;
            }
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let node = |p: u16| {
                if x {
                    json!({"protocol":"socks","settings":{"servers":[{"address":"127.0.0.1","port":p}]}})
                } else {
                    json!({"type":"socks","server":"127.0.0.1","server_port":p})
                }
            };
            cfg.paths.data_dir =
                std::env::temp_dir().join(format!("duru-vpn-check-{port}-{}", std::process::id()));
            cfg.status.path = cfg.paths.data_dir.join("status.json");
            cfg.socks.listen = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap();
            let kind = cfg.engine.backend.as_str();
            manage(
                cfg.clone(),
                kind,
                "add",
                json!([node(1), node(port)]).to_string(),
                [0, 0],
            )
            .await
            .unwrap();
            manage(cfg.clone(), kind, "fallback", "true".into(), [0, 0])
                .await
                .unwrap();
            let task = tokio::spawn(async move {
                // Serve once for the initial failover and again after link
                // recovery. A real SOCKS server also sees the engine's
                // bare TCP precheck connections (connect + close, no
                // greeting) before each core start; tolerate those like
                // a real server instead of counting them as serves.
                let mut served = 0;
                while served < 2 {
                    let (mut s, _) = listener.accept().await.unwrap();
                    let mut buf = [0; 512];
                    if s.read_exact(&mut buf[..2]).await.is_err() {
                        continue; // bare precheck connection
                    }
                    let size = buf[1] as usize;
                    if s.read_exact(&mut buf[..size]).await.is_err() {
                        continue;
                    }
                    if s.write_all(&[5, 0]).await.is_err() {
                        continue;
                    }
                    if s.read_exact(&mut buf[..5]).await.is_err() {
                        continue;
                    }
                    let size = buf[4] as usize + 2;
                    if s.read_exact(&mut buf[..size]).await.is_err() {
                        continue;
                    }
                    if s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80])
                        .await
                        .is_err()
                    {
                        continue;
                    }
                    let Ok(n) = s.read(&mut buf).await else {
                        continue;
                    };
                    assert!(buf[..n].starts_with(b"HEAD"));
                    s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                        .await
                        .unwrap();
                    served += 1;
                }
            });
            let recent = path(&cfg).with_extension("recent");
            cfg.status.interval_s = 1;
            let (network, link) = tokio::sync::watch::channel(true);
            let stop = async {
                for (expected, next) in [
                    ("ready", Some(false)),
                    ("paused", Some(true)),
                    ("ready", None),
                ] {
                    loop {
                        let current = std::fs::read(&cfg.status.path)
                            .ok()
                            .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
                        if current.is_some_and(|s| s["state"] == expected) {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                    if let Some(online) = next {
                        network.send_replace(online);
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(30), async {
                super::super::connectivity::run_with_link(cfg.clone(), link, stop)
                    .await
                    .unwrap();
                task.await.unwrap();
            })
            .await
            .unwrap();
            assert!(!cfg.status.path.exists());
            let pair: ([usize; 2], u64) =
                serde_json::from_slice(&std::fs::read(recent).unwrap()).unwrap();
            assert_eq!(pair.0, [0, 1]);
            assert!(
                tokio::net::TcpStream::connect(cfg.socks.listen)
                    .await
                    .is_err()
            );
            std::fs::remove_dir_all(&cfg.paths.data_dir).unwrap();
        }
    }
}

#[test]
fn subscription_headers_parse_usage_title_and_expiry() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        "subscription-userinfo",
        "upload=100; download=200; total=1000; expire=1893456000"
            .parse()
            .unwrap(),
    );
    headers.insert("profile-title", "base64:2KfYtNiq2LHYp9qp".parse().unwrap());
    headers.insert("profile-update-interval", "12".parse().unwrap());
    headers.insert("support-url", "http://insecure.example".parse().unwrap());
    let meta = subscription_meta(&headers);
    let usage = meta.usage.unwrap();
    assert_eq!((usage.upload, usage.download, usage.total, usage.expire), (100, 200, 1000, 1893456000));
    assert_eq!(meta.title.as_deref(), Some("اشتراک"));
    assert_eq!(meta.update_interval_h, Some(12));
    assert!(meta.support_url.is_none());
    let empty = subscription_meta(&reqwest::header::HeaderMap::new());
    assert!(empty.usage.is_none() && empty.title.is_none());
}
