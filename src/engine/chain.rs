use super::status::{Snapshot, WriterGuard};
use crate::config::{BackendKind, Config, ConnectMode};
use anyhow::{Context, Result, bail};
use std::{future::Future, net::SocketAddr, path::Path, time::Duration};
use tokio::{sync::watch, task::JoinSet};

fn read(path: &Path) -> Option<Snapshot> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

async fn stopped(tasks: &mut JoinSet<Result<()>>) -> Result<()> {
    if let Some(result) = tasks.join_next().await {
        result??;
    }
    bail!("A chain engine stopped")
}

pub(super) async fn run(cfg: Config, shutdown: impl Future<Output = ()>) -> Result<()> {
    if cfg.tun.enabled && !super::tun::has_net_admin() {
        bail!("{}", super::tun::admin_required_message());
    }
    if cfg.engine.chain.contains(&BackendKind::Proton) {
        super::proton::check_profile(&cfg)?;
    }
    if cfg.engine.chain.contains(&BackendKind::Psiphon) && !super::psiphon::profile_exists(&cfg) {
        bail!("Import the Psiphon profile first");
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(cfg.paths.data_dir.join("chain.lock"))?;
    lock.try_lock().context("A chain is already running")?;
    let (cancel, _) = watch::channel(false);
    let mut tasks = JoinSet::new();
    tokio::pin!(shutdown);
    let outcome = async {
        let mut paths = Vec::new();
        let mut upstream = None;
        for (i, &engine) in cfg.engine.chain.iter().enumerate() {
            // Per-hop readiness budget: a Lantern hop may need its full
            // first-run bootstrap (anonymous user + config fetch through
            // kindling), which the generic chain budget would cut short.
            let deadline = tokio::time::Instant::now()
                + Duration::from_secs(if engine == BackendKind::Lantern { 920 } else { 220 });
            let last = i+1 == cfg.engine.chain.len();
            let mut hop = cfg.clone();
            hop.engine.backend = engine;
            hop.profile_root = Some(cfg.profile_root.as_ref().unwrap_or(&cfg.paths.data_dir).clone());
            if cfg.engine.psiphon_profile.is_some() || super::psiphon::profile_path(&cfg).try_exists()? {
                hop.engine.psiphon_profile = Some(super::psiphon::profile_path(&cfg));
            }
            hop.engine.proton_profile = Some(super::proton::profile_path(&cfg));
            hop.mark_chain_entry = cfg.tun.enabled && i == 0;
            hop.tun.enabled = cfg.tun.enabled && last;
            hop.upstream = upstream;
            hop.tor.connect_mode = ConnectMode::Strict;
            if i > 0 {
                hop.bridges.enabled = false;
                hop.bridges.auto_update = false;
                hop.bridges.monitor = false;
                hop.tor.prewarm = false;
                hop.engine.aether_h2 = true;
            }
            hop.paths.data_dir = cfg.paths.data_dir.join("chain").join(engine.as_str());
            hop.paths.cache_dir = cfg.paths.cache_dir.join("chain").join(engine.as_str());
            hop.status.path = hop.paths.data_dir.join("status.json");
            hop.status.interval_s = 1;
            if !last {
                hop.socks.listen = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
                if hop.socks.listen == cfg.socks.listen { bail!("Chain port collision"); }
            }
            hop.validate()?;
            let path = hop.status.path.clone();
            if path.exists() { std::fs::remove_file(&path)?; }
            paths.push(path.clone());
            upstream = Some(hop.socks.listen);
            let mut rx = cancel.subscribe();
            tasks.spawn(super::run_engine(hop,async move {let _ = rx.wait_for(|x| *x).await;}));
            tokio::select! {
                biased;
                _ = &mut shutdown => return Ok(()),
                result = stopped(&mut tasks) => return result,
                result = tokio::time::timeout_at(deadline,async {
                    while !read(&path).is_some_and(|s| s.bootstrap_ready && s.socks.parse::<SocketAddr>().ok() == upstream) {
                        tokio::time::sleep(Duration::from_millis(150)).await;
                    }
                }) => result.with_context(||format!("{} failed to become ready",engine.as_str()))?,
            }
        }
        let route = cfg.engine.chain.iter().map(|h|h.as_str()).collect::<Vec<_>>().join(" → ");
        let _guard = WriterGuard::spawn(&cfg.status.path, |publisher| async move {
            loop {
                let mut ready = true;
                let mut last = None;
                for path in &paths {
                    last = read(path);
                    ready &= last.as_ref().is_some_and(|s|s.bootstrap_ready);
                }
                if let Some(mut snapshot) = last {
                    snapshot.backend = "chain".into();
                    snapshot.aether_mode = Some(route.clone());
                    snapshot.bootstrap_ready = ready;
                    snapshot.state = if ready {"ready"} else {"bootstrapping"}.into();
                    if let Err(error) = publisher.write(&snapshot) { tracing::warn!(%error,"Chain status failed"); }
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
        tokio::select! {
            _ = &mut shutdown => Ok(()),
            result = stopped(&mut tasks) => result,
        }
    }.await;
    cancel.send_replace(true);
    if tokio::time::timeout(Duration::from_secs(5), async {
        while tasks.join_next().await.is_some() {}
    })
    .await
    .is_err()
    {
        tasks.shutdown().await;
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use BackendKind::*;
    #[test]
    fn restrict_carriers_and_system_routes() {
        let mut cfg = Config::default();
        cfg.engine.backend = Chain;
        for hops in [
            vec![Tor, Proton],
            vec![Psiphon, Proton],
            vec![Tor, Tor],
            vec![Auto, Tor],
            vec![Chain, Proton],
        ] {
            cfg.engine.chain = hops;
            assert!(cfg.validate_settings().is_err());
        }
        cfg.engine.chain = vec![Tor, Aether, Proton];
        cfg.validate_settings().unwrap();
        cfg.engine.chain = vec![Lantern, Tor];
        cfg.validate_settings().unwrap();
        cfg.engine.chain = vec![Tor, Lantern];
        cfg.validate_settings().unwrap();
        cfg.engine.chain = vec![Lantern, Proton];
        assert!(cfg.validate_settings().is_err());
        cfg.tun.enabled = true;
        cfg.engine.chain = vec![Tor, Aether, Proton];
        assert!(cfg.validate_settings().is_err());
        cfg.engine.chain = vec![Aether, Proton];
        cfg.validate_settings().unwrap();
    }
}
