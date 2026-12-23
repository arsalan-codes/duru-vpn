//! Select the control-plane path before sending any Proton credentials.
//! Temporary engines have their own loopback ports, data and status files.
//! Only a TLS reachability check races. A login or token rotation runs once.
use super::{API, Config};
use crate::{
    config::{AetherMode, BackendKind},
    engine::{self, auto, psiphon, status::Snapshot},
};
use anyhow::{Result, bail, ensure};
use std::{
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinSet,
    time::{sleep, timeout},
};

pub(super) struct Access {
    pub proxy: Option<reqwest::Proxy>,
    pub label: &'static str,
    workers: JoinSet<()>,
    keep: watch::Sender<Option<usize>>,
}

fn listener_proxy(cfg: &Config) -> Result<reqwest::Proxy> {
    let mut addr = cfg.socks.listen;
    if addr.ip().is_unspecified() {
        addr.set_ip(if addr.is_ipv4() {
            Ipv4Addr::LOCALHOST.into()
        } else {
            std::net::Ipv6Addr::LOCALHOST.into()
        });
    }
    ensure!(
        addr.ip().is_loopback() && addr.port() != 0,
        "Proton requires a local SOCKS listener"
    );
    let mut url = url::Url::parse(&format!("socks5h://{addr}"))?;
    if matches!(cfg.engine.backend, BackendKind::Tor | BackendKind::Auto)
        && let Some(password) = cfg.socks.resolve_password()?
    {
        url.set_username(&cfg.socks.username)
            .map_err(|_| anyhow::anyhow!("Invalid proxy username"))?;
        url.set_password(Some(&password))
            .map_err(|_| anyhow::anyhow!("Invalid proxy password"))?;
    }
    Ok(reqwest::Proxy::all(url)?)
}

async fn reachable(proxy: Option<reqwest::Proxy>) -> bool {
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5));
    if let Some(proxy) = proxy {
        builder = builder.proxy(proxy);
    }
    let Ok(client) = builder.build() else {
        return false;
    };
    // Even an HTTP error proves TLS reachability. Never replay a rejected
    // authentication attempt or try to work around a rate limit.
    client
        .head(format!("{API}vpn/v2/clientconfig"))
        .send()
        .await
        .is_ok()
}

fn routes(cfg: &Config) -> Vec<BackendKind> {
    use BackendKind::*;
    if auto::pinned_bridge(cfg) {
        return vec![Tor];
    }
    match cfg.engine.backend {
        Tor | Psiphon | Aether | Xray | SingBox | Subscription => vec![cfg.engine.backend],
        Chain => match cfg.engine.chain.iter().position(|k| *k == Proton) {
            Some(0) => vec![Psiphon, Aether],
            Some(1) => vec![cfg.engine.chain[0]],
            _ => vec![Chain],
        },
        _ => vec![Psiphon, Aether],
    }
}

fn isolated(cfg: &Config, kind: BackendKind, addr: SocketAddr) -> Result<Config> {
    let mut trial = cfg.clone();
    trial.engine.backend = kind;
    if kind == BackendKind::Chain {
        if let Some(i) = trial
            .engine
            .chain
            .iter()
            .position(|k| *k == BackendKind::Proton)
        {
            trial.engine.chain.truncate(i);
        }
    }
    if matches!(
        cfg.engine.backend,
        BackendKind::Auto | BackendKind::Proton | BackendKind::Chain
    ) {
        trial.engine.aether_mode = AetherMode::Aether;
    }
    trial.tun.enabled = false;
    trial.socks.listen = addr;
    trial.socks.allow_non_loopback = false;
    trial.socks.password = None;
    trial.socks.password_file = None;
    trial.profile_root = Some(cfg.paths.data_dir.clone());
    if psiphon::profile_path(cfg).is_file() {
        trial.engine.psiphon_profile = Some(psiphon::profile_path(cfg));
    }
    trial.paths.data_dir = cfg
        .paths
        .data_dir
        .join("proton-refresh")
        .join(kind.as_str());
    trial.paths.cache_dir = cfg
        .paths
        .cache_dir
        .join("proton-refresh")
        .join(kind.as_str());
    trial.status.path = trial.paths.data_dir.join("status.json");
    trial.status.interval_s = 1;
    trial.bridges.monitor = false;
    trial.bridges.auto_update = false;
    trial.validate()?;
    Ok(trial)
}

impl Access {
    pub async fn open(cfg: &Config, active: bool, proxy_only: bool, local: bool) -> Result<Self> {
        let mut access = Self {
            proxy: None,
            label: "Direct",
            workers: JoinSet::new(),
            keep: watch::channel(None).0,
        };
        if local {
            return Ok(access);
        }
        if active {
            // No direct fallback when the user has an active session.
            access.proxy = Some(listener_proxy(cfg)?);
            access.label = "Current connection";
            return Ok(access);
        }
        if !proxy_only && !auto::pinned_bridge(cfg) && reachable(None).await {
            return Ok(access);
        }

        let (ready, mut rx) = mpsc::channel(3);
        let mut reservations = Vec::new();
        for kind in routes(cfg) {
            let socket = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
            let addr = socket.local_addr()?;
            if addr.port() == cfg.socks.listen.port() {
                continue;
            }
            reservations.push((kind, socket));
        }
        for (i, (kind, socket)) in reservations.into_iter().enumerate() {
            let addr = socket.local_addr()?;
            let Ok(trial) = isolated(cfg, kind, addr) else {
                continue;
            };
            let path = trial.status.path.clone();
            let proxy = listener_proxy(&trial)?;
            let ready = ready.clone();
            let mut keep = access.keep.subscribe();
            drop(socket);
            access.workers.spawn(async move {
                let cancel = async move {
                    let _ = keep.wait_for(|id| id.is_some_and(|id| id != i)).await;
                };
                let (stop, failed) = tokio::sync::oneshot::channel::<()>();
                let run = engine::attempt(trial, async move {
                    tokio::select! { _ = cancel => {}, _ = failed => {} }
                });
                tokio::pin!(run);
                let check = async {
                    loop {
                        sleep(Duration::from_millis(250)).await;
                        let snapshot = std::fs::read(&path)
                            .ok()
                            .and_then(|b| serde_json::from_slice::<Snapshot>(&b).ok());
                        if snapshot.is_some_and(|s| {
                            s.pid == std::process::id()
                                && s.bootstrap_ready
                                && s.socks == addr.to_string()
                        }) {
                            break;
                        }
                    }
                    reachable(Some(proxy.clone())).await
                };
                tokio::select! {
                    _ = &mut run => {}
                    ok = check => {
                        if ok {
                            let _ = ready.send((i,kind,proxy)).await;
                        } else {
                            let _ = stop.send(());
                        }
                        let _ = run.await;
                    }
                }
            });
        }
        drop(ready);
        let next = timeout(Duration::from_secs(45), rx.recv())
            .await
            .ok()
            .flatten();
        let Some((id, kind, proxy)) = next else {
            access.close().await;
            bail!(
                "No route to Proton. Connect a working proxy and refresh. Your saved directory is unchanged."
            );
        };
        access.keep.send_replace(Some(id));
        access.proxy = Some(proxy);
        access.label = kind.as_str();
        Ok(access)
    }
    pub async fn close(mut self) {
        self.keep.send_replace(Some(usize::MAX));
        if timeout(Duration::from_secs(3), async {
            while self.workers.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            self.workers.shutdown().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temporary_engines_never_bootstrap_through_proton() {
        let mut cfg = Config::default();
        cfg.engine.backend = BackendKind::Proton;
        assert!(!routes(&cfg).contains(&BackendKind::Proton));
        cfg.engine.backend = BackendKind::Chain;
        cfg.engine.chain = vec![BackendKind::Aether, BackendKind::Proton];
        assert_eq!(routes(&cfg), vec![BackendKind::Aether]);
        cfg.engine.chain = vec![BackendKind::Tor, BackendKind::Aether, BackendKind::Proton];
        assert_eq!(routes(&cfg), vec![BackendKind::Chain]);
        cfg.bridges.enabled = true;
        cfg.bridges.mode = crate::config::BridgeMode::Manual;
        cfg.bridges.selected = Some("chosen".into());
        assert_eq!(routes(&cfg), vec![BackendKind::Tor]);
    }
    #[tokio::test]
    async fn proton_reachability_resolves_the_api_name_inside_the_proxy() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        engine::install_crypto_provider();
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = Config::default();
        cfg.socks.listen = server.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut client, _) = server.accept().await.unwrap();
            let mut buf = [0; 256];
            client.read_exact(&mut buf[..3]).await.unwrap();
            client.write_all(&[5, 0]).await.unwrap();
            client.read_exact(&mut buf[..5]).await.unwrap();
            assert_eq!(buf[3], 3);
            let len = buf[4] as usize;
            client.read_exact(&mut buf[..len]).await.unwrap();
            assert_eq!(&buf[..len], b"vpn-api.proton.me");
        });
        let access = Access::open(&cfg, true, true, false).await.unwrap();
        assert!(!reachable(access.proxy.clone()).await);
        timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
        access.close().await;
    }
    #[tokio::test]
    async fn active_session_never_silently_switches_to_direct() {
        let mut cfg = Config::default();
        let access = Access::open(&cfg, true, false, false).await.unwrap();
        assert!(access.proxy.is_some() && access.workers.is_empty());
        cfg.socks.listen = "192.0.2.1:1234".parse().unwrap();
        assert!(Access::open(&cfg, true, false, false).await.is_err());
    }
}
