pub mod aether;
pub mod bridge_feed;
pub mod bridge_monitor;
pub mod bridges;
pub mod lanes;
pub mod runtime;
pub mod socks;
pub mod status;
pub mod tun;

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use arti_client::config::CfgPath;
use arti_client::{BootstrapBehavior, TorClient, TorClientConfig};
use tokio::net::TcpListener;
use tracing::{info, warn};

use crate::config::Config;

pub async fn run(cfg: Config) -> Result<()> {
    run_until(cfg, shutdown_signal()).await
}

/// Run the engine until `shutdown` completes. Used by the CLI with a signal
/// handler and by the Android app with a cancellation channel.
pub async fn run_until<F>(mut cfg: Config, shutdown: F) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    install_crypto_provider();
    warn_unsupported(&cfg);
    if cfg.tun.enabled && !tun::has_net_admin() {
        anyhow::bail!(
            "TUN mode is enabled, but the engine lacks CAP_NET_ADMIN: run it as root, grant the capability with `sudo setcap cap_net_admin=ep $(command -v torbor)`, or disable TUN mode (`--no-tun` or [tun] enabled = false)"
        );
    }
    let mut shutdown = Box::pin(shutdown);
    if cfg.engine.backend == crate::config::BackendKind::Aether {
        return aether::run_until(cfg, shutdown).await;
    }
    let socks_password = cfg
        .socks
        .resolve_password()
        .context("failed to load the SOCKS password")?;

    let mut probe_state = bridges::ProbeState::load(&cfg);
    // Feed fetches and startup probes can take a while; keep the stop signal
    // responsive during them so disconnect never has to wait for a probe.
    let (bridge_status, bridge_lines) = tokio::select! {
        _ = &mut shutdown => return Ok(()),
        prepared = prepare_bridges(&cfg, &mut probe_state) => prepared?,
    };
    // PT helpers (lyrebird etc.) open sockets of their own that carry no
    // engine mark; bypass the literal bridge endpoints while TUN is on so
    // they can reach the bridge and are not dropped by the kill switch.
    if cfg.tun.enabled {
        for cidr in bridges::bypass_cidrs(&bridge_lines) {
            if !cfg.tun.bypass.contains(&cidr) {
                cfg.tun.bypass.push(cidr);
            }
        }
    }
    let cfg = Arc::new(cfg);
    let tor_config = build_tor_config(&cfg, &probe_state)?;
    // In TUN mode the engine's own Tor connections must bypass the tunnel,
    // so tag them with the firewall mark that the policy rules send via the
    // normal routing table.
    let mark = cfg.tun.enabled.then_some(runtime::ENGINE_MARK);
    let engine_runtime = runtime::create(mark).context("failed to prepare the engine runtime")?;
    let builder = TorClient::with_runtime(engine_runtime)
        .config(tor_config)
        .bootstrap_behavior(BootstrapBehavior::Manual);
    let creating = builder.create_unbootstrapped_async();
    let client = tokio::select! {
        biased;
        _ = &mut shutdown => {
            info!("shutdown requested while creating the Tor client");
            return Ok(());
        }
        client = creating => client.context("failed to create the Tor client")?,
    };

    let ready = Arc::new(AtomicBool::new(false));
    let tun_active = Arc::new(AtomicBool::new(false));
    let status_path = cfg.status.path.clone();
    let status_task = tokio::spawn(status::writer(
        client.clone(),
        cfg.clone(),
        ready.clone(),
        tun_active.clone(),
        bridge_status.clone(),
        unix_now(),
    ));
    // Every exit path after this point must stop the status writer and remove
    // its file. On Android the engine runs inside the app process, so an
    // aborted task or a failed bootstrap must not leave a live-looking status.
    let status_guard = status::WriterGuard::new(status_task, status_path);

    let outcome = async move {
        info!("bootstrapping Tor (this can take a while)");
        tokio::select! {
            _ = &mut shutdown => {
                info!("shutdown requested during bootstrap");
                return Ok(());
            }
            result = client.bootstrap() => {
                result.context("Tor bootstrap failed; check bridges, connectivity and the clock")?;
            }
        }
        ready.store(true, Ordering::SeqCst);
        info!("Tor is ready");

        let lanes = Arc::new(lanes::LaneSet::new(cfg.tor.lanes));
        let _prewarm_guard = if cfg.tor.prewarm {
            let client = client.clone();
            let lanes = lanes.clone();
            let target = cfg.tor.prewarm_target.clone();
            Some(AbortOnDrop(tokio::spawn(async move {
                lanes::prewarm(client, lanes, target).await;
            })))
        } else {
            None
        };

        let listener = TcpListener::bind(cfg.socks.listen).await.with_context(|| {
            format!(
                "failed to bind the SOCKS5 listener on {}",
                cfg.socks.listen
            )
        })?;
        info!(
            listen = %cfg.socks.listen,
            lanes = lanes.len(),
            mode = ?cfg.tor.connect_mode,
            "SOCKS5 listener ready"
        );

        let server = Arc::new(socks::Server::new(
            client,
            lanes,
            cfg.clone(),
            socks_password.clone(),
        ));

        // Bring up TUN mode only after the SOCKS front-end is listening, so the
        // forwarder always has somewhere to send its streams. Keep shutdown
        // responsive while route/nftables setup runs.
        let mut tun_handle: Option<tun::TunHandle> = None;
        if cfg.tun.enabled {
            let started = tokio::select! {
                biased;
                _ = &mut shutdown => {
                    info!("shutdown requested during TUN setup");
                    return Ok(());
                }
                started = tun::start(&cfg, cfg.socks.listen, socks_password.as_deref()) => started,
            };
            match started {
                Ok(handle) => {
                    tun_active.store(true, Ordering::Relaxed);
                    tun_handle = Some(handle);
                }
                Err(err) => return Err(err),
            }
        }

        // Background bridge monitoring starts once the tunnel is up: it
        // refreshes fresh bridges, re-probes the selected ones and scores new
        // candidates for the next connection in auto mode.
        let monitor = if cfg.bridges.enabled && (cfg.bridges.monitor || cfg.bridges.auto_update) {
            Some(bridge_monitor::spawn((*cfg).clone(), bridge_status.clone()))
        } else {
            None
        };

        let result = tokio::select! {
            r = server.serve(listener) => r,
            exit = wait_tun_exit(&mut tun_handle) => match exit {
                Ok(sessions) => Err(anyhow::anyhow!("the TUN forwarder stopped unexpectedly after {sessions} session(s)")),
                Err(err) => Err(anyhow::anyhow!("the TUN forwarder failed: {err}")),
            },
            _ = &mut shutdown => {
                info!("shutdown requested");
                Ok(())
            }
        };

        if let Some(monitor) = monitor {
            monitor.stop().await;
        }
        tun_active.store(false, Ordering::Relaxed);
        if let Some(handle) = tun_handle.take() {
            tun::stop(handle).await;
        }
        result
    }
    .await;

    drop(status_guard);
    outcome
}

/// Aborts a background task when dropped so it cannot outlive the engine.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Arti's rustls backend requires the embedder to install a process-wide
/// crypto provider. Desktop builds use native-tls instead, so this only
/// matters on Android.
pub(crate) fn install_crypto_provider() {
    #[cfg(target_os = "android")]
    {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            if rustls::crypto::ring::default_provider()
                .install_default()
                .is_err()
            {
                tracing::debug!("a rustls crypto provider was already installed");
            }
        });
    }
}

/// Refresh the fresh bridge feed if due, probe a bounded set of top
/// candidates at startup (so first start is fast and cached scores are
/// respected), then describe the bridge state for the status file.
async fn prepare_bridges(
    cfg: &Config,
    state: &mut bridges::ProbeState,
) -> Result<(Arc<Mutex<status::BridgesStatus>>, Vec<String>)> {
    let mut out = status::BridgesStatus::default();
    if !cfg.bridges.enabled {
        return Ok((Arc::new(Mutex::new(out)), Vec::new()));
    }
    out.enabled = true;
    out.mode = cfg.bridges.mode.as_str().to_owned();

    // Fetch up-to-date bridges from Tor Project Moat / BridgeDB (+ Onionoo)
    // when auto_update is enabled and the cached feed is missing or stale.
    // Network failures are non-fatal: built-in and user bridges still work.
    if cfg.bridges.auto_update {
        if let Err(err) = bridge_feed::update(cfg, state, false).await {
            warn!(error = %err, "could not refresh the fresh bridge feed; continuing with cached/built-in bridges");
        }
    }

    let cands = bridges::candidates(cfg, state);
    if cands.is_empty() {
        warn!("bridges are enabled but no bridge lines are configured");
        return Ok((Arc::new(Mutex::new(out)), Vec::new()));
    }

    if cfg.bridges.mode == crate::config::BridgeMode::Auto {
        let now = unix_now();
        let working_cached = cands
            .iter()
            .filter(|candidate| {
                state
                    .records
                    .get(&candidate.line)
                    .and_then(|history| history.last())
                    .is_some_and(|last| {
                        last.ok && now.saturating_sub(last.at) <= bridges::PROBE_TTL_S
                    })
            })
            .count();
        let needed = bridges::needs_probe(state, &cands, now);
        if needed.is_empty() {
            info!("bridge scores are fresh; background monitor will keep them updated");
        } else if working_cached >= cfg.bridges.top_n {
            info!(
                working = working_cached,
                pending = needed.len(),
                "using cached optimal bridges; background monitor will probe the rest"
            );
        } else if cfg.bridges.startup_probe_limit == 0 {
            info!(
                pending = needed.len(),
                "skipping blocking startup probes; using unprobed candidates and letting the background monitor rank them"
            );
        } else {
            // Probe only the most promising unprobed/stale candidates up front
            // (bounded, so startup cannot stall on dozens of dead bridges).
            let ranked_needed = bridges::rank(cfg, state, &needed);
            let batch: Vec<bridges::Candidate> = ranked_needed
                .into_iter()
                .filter(|ranked| ranked.pt_available)
                .take(cfg.bridges.startup_probe_limit)
                .map(|ranked| ranked.candidate)
                .collect();
            if !batch.is_empty() {
                info!(
                    candidates = batch.len(),
                    pending = needed.len(),
                    timeout_s = cfg.bridges.probe_timeout_s,
                    "probing top bridge candidates to rank them"
                );
                let mut progress =
                    |done: usize, total: usize, line: &str, record: &bridges::ProbeRecord| {
                        let transport = {
                            let value = bridges::transport_of(line);
                            if value.is_empty() {
                                "direct".to_owned()
                            } else {
                                value
                            }
                        };
                        let address = bridges::address_of(line);
                        if record.ok {
                            info!(
                                done,
                                total,
                                transport = %transport,
                                address = %address,
                                bootstrap_ms = record.bootstrap_ms,
                                latency_ms = record.latency_ms,
                                "bridge probe succeeded"
                            );
                        } else {
                            warn!(
                                done,
                                total,
                                transport = %transport,
                                address = %address,
                                error = record.error.as_deref().unwrap_or("failed"),
                                "bridge probe failed"
                            );
                        }
                    };
                bridges::probe_many(cfg, &batch, state, &mut progress).await;
                state.monitor_at = unix_now();
                if let Err(err) = state.save(cfg) {
                    warn!(error = %err, "failed to save bridge probe results");
                }
            }
        }
    }

    let lines = bridges::selection(cfg, state).context("failed to select bridges")?;
    out.active = !lines.is_empty();
    out.count = lines.len();
    let mut transports: Vec<String> = lines
        .iter()
        .map(|line| {
            let transport = bridges::transport_of(line);
            if transport.is_empty() {
                "direct".to_owned()
            } else {
                transport
            }
        })
        .collect();
    transports.sort();
    transports.dedup();
    out.transports = transports;
    out.summary = bridges::selection_summary(cfg, state);
    bridges::sync_status_from_state(cfg, state, &mut out);
    if let Err(err) = state.save(cfg) {
        warn!(error = %err, "failed to save bridge monitor state");
    }
    Ok((Arc::new(Mutex::new(out)), lines))
}

/// Resolve when the TUN forwarder task ends; stays pending when TUN mode is off.
pub(crate) async fn wait_tun_exit(
    handle: &mut Option<tun::TunHandle>,
) -> std::result::Result<usize, String> {
    match handle {
        Some(handle) => match (&mut handle.task).await {
            Ok(Ok(sessions)) => Ok(sessions),
            Ok(Err(err)) => Err(err.to_string()),
            Err(err) => Err(format!("the forwarder task failed: {err}")),
        },
        None => std::future::pending().await,
    }
}

fn build_tor_config(
    cfg: &Config,
    probe_state: &bridges::ProbeState,
) -> Result<TorClientConfig> {
    let state_dir = cfg.paths.data_dir.join("arti-state");
    let cache_dir = cfg.paths.cache_dir.join("arti-cache");
    std::fs::create_dir_all(&state_dir)
        .with_context(|| format!("failed to create {}", state_dir.display()))?;
    std::fs::create_dir_all(&cache_dir)
        .with_context(|| format!("failed to create {}", cache_dir.display()))?;

    let mut builder = TorClientConfig::builder();
    builder
        .storage()
        .state_dir(CfgPath::new(state_dir.to_string_lossy().into_owned()))
        .cache_dir(CfgPath::new(cache_dir.to_string_lossy().into_owned()));
    builder
        .circuit_timing()
        .request_timeout(Duration::from_secs(cfg.tor.request_timeout_s))
        .request_max_retries(cfg.tor.request_max_retries)
        // Keep healthy circuits in service longer so bursts of new streams
        // do not wait on fresh circuit construction.
        .max_dirtiness(Duration::from_secs(15 * 60));
    // Ask Arti to keep spare exit circuits ready for the common web ports so
    // the first connection in each lane does not pay full circuit build time.
    builder
        .preemptive_circuits()
        .disable_at_threshold(16)
        .min_exit_circs_for_port(2)
        .set_initial_predicted_ports(vec![80, 443]);

    let lines = bridges::selection(cfg, probe_state)
        .context("failed to select bridges")?;
    if !lines.is_empty() {
        info!(
            bridges = %bridges::selection_summary(cfg, probe_state),
            "using bridges"
        );
        bridges::apply_to_builder(&mut builder, cfg, &lines)
            .context("invalid bridge configuration")?;
    }

    builder.build().context("invalid Tor configuration")
}

fn warn_unsupported(cfg: &Config) {
    if cfg.tor.exit_country.is_some() {
        warn!("tor.exit_country is configured but not applied yet; using Tor's default exit selection");
    }
    if cfg.bridges.enabled {
        let state = bridges::ProbeState::load(cfg);
        if !cfg.bridges.auto_update && bridges::candidates(cfg, &state).is_empty() {
            warn!("bridges are enabled but no bridge lines are configured; connecting directly");
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = term => {}
    }
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}
