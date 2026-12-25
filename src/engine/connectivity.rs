//! Own the user's connect intent independently of a particular engine attempt.
//! Explicit shutdown wins over link changes, including while waiting for a retry.
use super::{status, tun, unix_now};
use crate::config::Config;
use anyhow::Result;
use std::{future::Future, sync::Arc, time::Duration};
use tokio::{
    sync::{oneshot, watch},
    time::sleep,
};

#[cfg(target_os = "android")]
static LINK: std::sync::LazyLock<watch::Sender<bool>> =
    std::sync::LazyLock::new(|| watch::channel(true).0);

#[cfg(target_os = "android")]
pub fn set_online(online: bool) {
    LINK.send_if_modified(|old| {
        let changed = *old != online;
        *old = online;
        changed
    });
}

#[cfg(target_os = "linux")]
fn has_route(v4: &str, v6: &str, tunnel: &str, carrier: impl Fn(&str) -> bool) -> bool {
    let usable = |name: &str| name != "lo" && name != tunnel && carrier(name);
    v4.lines().skip(1).any(|line| {
        let f: Vec<_> = line.split_whitespace().collect();
        f.len() >= 8
            && f[1] == "00000000"
            && f[7] == "00000000"
            && u32::from_str_radix(f[3], 16).is_ok_and(|flags| flags & 0x201 == 1)
            && usable(f[0])
    }) || v6.lines().any(|line| {
        let f: Vec<_> = line.split_whitespace().collect();
        f.len() >= 10
            && f[1] == "00"
            && f[0] == "0".repeat(32)
            && u32::from_str_radix(f[8], 16).is_ok_and(|flags| flags & 0x201 == 1)
            && usable(f[9])
    })
}

#[cfg(target_os = "linux")]
fn online(tunnel: &str) -> bool {
    // The app's own route lives in table 202, not the physical default table.
    // Unknown OS state must not force a working connection offline.
    let Ok(v4) = std::fs::read_to_string("/proc/net/route") else {
        return true;
    };
    let v6 = std::fs::read_to_string("/proc/net/ipv6_route").unwrap_or_default();
    has_route(&v4, &v6, tunnel, |name| {
        std::fs::read_to_string(format!("/sys/class/net/{name}/carrier"))
            .map_or(true, |s| s.trim() != "0")
    })
}

pub(super) async fn run(cfg: Config, shutdown: impl Future<Output = ()> + Send) -> Result<()> {
    #[cfg(target_os = "android")]
    let link = LINK.subscribe();
    #[cfg(not(target_os = "android"))]
    let (tx, link) = watch::channel(true);
    #[cfg(target_os = "linux")]
    let _poll = {
        let name = cfg.tun.name.clone();
        tx.send_replace(online(&name));
        super::AbortOnDrop(tokio::spawn(async move {
            loop {
                sleep(Duration::from_secs(1)).await;
                let next = online(&name);
                tx.send_if_modified(|old| {
                    let changed = next != *old;
                    *old = next;
                    changed
                });
            }
        }))
    };
    run_with_link(cfg, link, shutdown).await
}

pub(super) async fn run_with_link(
    mut cfg: Config,
    link: watch::Receiver<bool>,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<()> {
    if cfg.tun.enabled {
        cfg.parked_tun = Some(Arc::default());
    }
    // Desktop Pause flag-file watcher for the whole session (all
    // engines, chains and Auto candidates share the published state).
    // The initial state is read synchronously inside watch().
    let _pause_guard = super::pause::watch(cfg.pause_file_path());
    // A parked TUN front-end (kept across network attempts) must also
    // come down while paused, even when no engine attempt is running
    // to own it, or the system would stay routed into a dead tunnel
    // instead of going direct. On Resume the next attempt restarts it.
    let _parked_pause_guard = {
        let cfg = cfg.clone();
        super::AbortOnDrop(tokio::spawn(async move {
            loop {
                if super::pause::is_paused() {
                    if let Some(handle) = tun::take_parked(&cfg) {
                        tracing::info!(
                            "desktop Pause: stopping the parked TUN front-end so the system goes direct"
                        );
                        tun::stop(handle).await;
                    }
                }
                sleep(Duration::from_millis(250)).await;
            }
        }))
    };
    let result = supervise(&cfg, link, shutdown, |attempt, stop| {
        super::attempt(attempt, async move {
            let _ = stop.await;
        })
    })
    .await;
    if let Some(handle) = tun::take_parked(&cfg) {
        tun::stop(handle).await;
    }
    result
}

async fn stable(link: &mut watch::Receiver<bool>, online: bool, delay: Duration) {
    loop {
        if link.wait_for(|value| *value == online).await.is_err() {
            return std::future::pending().await;
        }
        tokio::select! {
            biased;
            _ = link.changed() => continue,
            _ = sleep(delay) => return,
        }
    }
}

fn paused(cfg: &Config, state: &str) -> status::WriterGuard {
    let mut snapshot = status::Snapshot {
        version: env!("CARGO_PKG_VERSION").into(),
        pid: std::process::id(),
        running: true,
        state: state.into(),
        started_at: unix_now(),
        updated_at: unix_now(),
        bootstrap_fraction: 0.,
        bootstrap_ready: false,
        paused: super::pause::is_paused(),
        blocked: false,
        blocked_reason: None,
        mode: cfg.tor.connect_mode,
        backend: cfg.engine.backend.as_str().into(),
        lanes: cfg.tor.lanes,
        socks: cfg.socks.listen.to_string(),
        auto_route: None,
        aether_mode: None,
        bridges: Default::default(),
        tun: status::TunStatus {
            enabled: cfg.tun.enabled,
            // While desktop Pause is engaged the front-end is down and
            // the system is direct, whatever is still parked.
            active: tun::parked(cfg) && !super::pause::is_paused(),
            kill_switch: tun::parked(cfg)
                && !super::pause::is_paused()
                && cfg.tun.kill_switch,
            name: cfg.tun.name.clone(),
            ..Default::default()
        },
    };
    status::WriterGuard::spawn(&cfg.status.path, |publisher| async move {
        loop {
            snapshot.updated_at = unix_now();
            if let Err(e) = publisher.write(&snapshot) {
                tracing::warn!(error=%e, "Failed to publish network state");
            }
            sleep(Duration::from_secs(5)).await;
        }
    })
}

// Own the SOCKS port while the engine is down for a network outage.
// Resumed clients fail promptly and retry after the engine is back;
// during desktop Pause they relay direct instead, like every other
// SOCKS entry point, with the configured credentials still required.
async fn hold_port(cfg: &Config) {
    if let Ok(listener) = tokio::net::TcpListener::bind(cfg.socks.listen).await {
        let credentials = cfg
            .socks
            .resolve_password()
            .ok()
            .flatten()
            .map(|password| (cfg.socks.username.clone(), password));
        let mut sessions = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break };
                    while sessions.try_join_next().is_some() {}
                    if !super::pause::is_paused() || sessions.len() >= 512 {
                        drop(stream);
                        continue;
                    }
                    let credentials = credentials.clone();
                    let state = super::pause::receiver();
                    sessions.spawn(async move {
                        tokio::select! {
                            _ = super::pause::direct_socks_session(
                                &mut stream,
                                credentials
                                    .as_ref()
                                    .map(|(user, pass)| (user.as_str(), pass.as_str())),
                            ) => {}
                            _ = super::pause::wait_transition(state, true) => {}
                        }
                    });
                }
                Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
            }
        }
    }
    std::future::pending().await
}

async fn supervise<F, Fut>(
    cfg: &Config,
    mut link: watch::Receiver<bool>,
    shutdown: impl Future<Output = ()>,
    mut start: F,
) -> Result<()>
where
    F: FnMut(Config, oneshot::Receiver<()>) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    tokio::pin!(shutdown);
    let mut recovering = false;
    let mut retries = 0;
    let mut lost = false;
    loop {
        if lost || !*link.borrow_and_update() {
            tracing::info!("Network unavailable, pausing engine");
            let _state = paused(cfg, "paused");
            tokio::select! {
                biased;
                _ = &mut shutdown => return Ok(()),
                _ = stable(&mut link, true, Duration::from_millis(1200)) => {}
                _ = hold_port(cfg) => unreachable!(),
            }
            lost = false;
            recovering = true;
            retries = 0;
        }
        let (stop, cancelled) = oneshot::channel();
        let started = tokio::time::Instant::now();
        let attempt = start(cfg.clone(), cancelled);
        tokio::pin!(attempt);
        let result = tokio::select! {
            biased;
            _ = &mut shutdown => {
                let _ = stop.send(());
                return attempt.await;
            }
            _ = stable(&mut link, false, Duration::from_millis(800)) => {
                let _ = stop.send(());
                let _ = attempt.await;
                // The link may already be back by the time shutdown finishes.
                // Still wait for the full quiet window before starting again.
                lost = true;
                continue;
            }
            result = &mut attempt => result,
        };
        if !*link.borrow() {
            continue;
        }
        if result.is_ok()
            || !recovering
            || retries >= 3
            || started.elapsed() > Duration::from_secs(240)
        {
            return result;
        }
        let _state = paused(cfg, "retrying");
        let delay = Duration::from_secs(2 << retries);
        retries += 1;
        tokio::select! {
            biased;
            _ = &mut shutdown => return Ok(()),
            _ = link.changed() => lost = true,
            _ = sleep(delay) => {},
            _ = hold_port(cfg) => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::timeout;

    #[test]
    #[cfg(target_os = "linux")]
    fn ignores_own_tunnel_reject_routes_and_unplugged_links() {
        let v4 = "Iface Destination\nduru0 00000000 00 0001 0 0 0 00000000\nwlan0 00000000 00 0003 0 0 1 00000000";
        let v6 = "00000000000000000000000000000000 00 0 00 0 0 0 0 00000201 lo";
        assert!(!has_route(v4, v6, "duru0", |name| name != "wlan0"));
        assert!(has_route(v4, v6, "duru0", |_| true));
        assert!(has_route(
            "",
            &v6.replace("201 lo", "003 eth0"),
            "duru0",
            |_| true
        ));
    }

    #[tokio::test]
    async fn startup_offline_rejects_stale_connections_and_does_not_restart_on_cancel() {
        let mut cfg = Config::default();
        let dir = std::env::temp_dir().join(format!("duru-offline-{}", std::process::id()));
        cfg.status.path = dir.join("status.json");
        cfg.socks.listen = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let addr = cfg.socks.listen;
        let (network, link) = watch::channel(false);
        let (cancel, stop) = oneshot::channel();
        let task = tokio::spawn(async move {
            supervise(
                &cfg,
                link,
                async {
                    let _ = stop.await;
                },
                |_, _| async { panic!("unexpected engine startup") },
            )
            .await
            .unwrap()
        });
        timeout(Duration::from_secs(3), async {
            let client = loop {
                if let Ok(client) = tokio::net::TcpStream::connect(addr).await {
                    break client;
                }
                sleep(Duration::from_millis(20)).await;
            };
            client.readable().await.unwrap();
            assert_eq!(client.try_read(&mut [0; 1]).unwrap(), 0);
            network.send_replace(true);
            sleep(Duration::from_millis(150)).await;
            cancel.send(()).unwrap();
            task.await.unwrap();
            assert!(tokio::net::TcpStream::connect(addr).await.is_err());
        })
        .await
        .unwrap();
        let _ = std::fs::remove_dir(dir);
    }

    #[tokio::test]
    async fn pause_resumes_once_and_manual_stop_cancels_pending_resume() {
        let mut cfg = Config::default();
        let dir = std::env::temp_dir().join(format!("duru-link-{}", std::process::id()));
        cfg.status.path = dir.join("status.json");
        cfg.socks.listen = "127.0.0.1:0".parse().unwrap();
        let path = cfg.status.path.clone();
        let (network, link) = watch::channel(true);
        let (cancel, stop) = oneshot::channel();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            supervise(
                &cfg,
                link,
                async {
                    let _ = stop.await;
                },
                move |_, signal| {
                    let tx = tx.clone();
                    async move {
                        tx.send(true).unwrap();
                        signal.await.unwrap();
                        tx.send(false).unwrap();
                        Ok(())
                    }
                },
            )
            .await
            .unwrap()
        });
        timeout(Duration::from_secs(8), async {
            assert_eq!(rx.recv().await, Some(true));
            network.send_replace(false);
            sleep(Duration::from_millis(100)).await;
            network.send_replace(true);
            sleep(Duration::from_millis(900)).await;
            assert!(rx.try_recv().is_err());
            network.send_replace(false);
            assert_eq!(rx.recv().await, Some(false));
            while !path.exists() {
                sleep(Duration::from_millis(20)).await;
            }
            let status: status::Snapshot =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(status.state, "paused");
            network.send_replace(true);
            assert_eq!(rx.recv().await, Some(true));
            network.send_replace(false);
            assert_eq!(rx.recv().await, Some(false));
            cancel.send(()).unwrap();
            network.send_replace(true);
            task.await.unwrap();
            assert!(rx.recv().await.is_none());
            assert!(!path.exists());
        })
        .await
        .unwrap();
        let _ = std::fs::remove_dir(dir);
    }
}
