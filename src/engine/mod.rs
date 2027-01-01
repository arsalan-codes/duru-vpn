pub mod aether;
mod auto;
mod smart;
pub mod connectivity;
#[cfg(any(target_os = "android", test))]
pub mod packet_gate;
#[cfg(any(target_os = "android", test))]
pub mod service_bypass;
mod quality;
pub mod bridge_feed;
pub mod bridge_monitor;
pub mod bridges;
pub mod lanes;
pub mod psiphon;
pub mod proxy;
pub mod account;
pub mod feedback;
pub mod support;
pub mod proton;
pub mod dns_tunnel;
mod chain;
pub mod runtime;
mod sidecar;
pub mod share;
pub mod pause;
pub mod route_health;
pub mod socks;
pub mod status;
pub mod tun;

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use arti_client::config::CfgPath;
use arti_client::{BootstrapBehavior, TorClient, TorClientConfig};
use tokio::net::TcpListener;
use tracing::{info, warn};

use crate::config::{BackendKind, Config};

pub async fn run(cfg: Config) -> Result<()> {
    run_until(cfg, shutdown_signal()).await
}

/// Run the engine until `shutdown` completes. Used by the CLI with a signal
/// handler and by the Android app with a cancellation channel.
pub async fn run_until<F>(cfg: Config, shutdown: F) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    connectivity::run(cfg, shutdown).await
}

async fn attempt<F>(mut cfg: Config, shutdown: F) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    if cfg.engine.backend == BackendKind::Auto && smart::eligible(&cfg) {
        return smart::run(cfg, shutdown).await;
    }
    if cfg.engine.backend == BackendKind::Chain {
        cfg.validate_settings()?;
        return chain::run(cfg, shutdown).await;
    }
    run_engine(cfg, shutdown).await
}

async fn run_engine<F>(mut cfg: Config, shutdown: F) -> Result<()>
where F: Future<Output = ()> + Send + 'static,
{
    install_crypto_provider();
    if cfg.tun.enabled && !tun::has_net_admin() {
        status::set_tun_error(tun::admin_required_message());
        status::set_phase(status::Phase::Retrying);
        anyhow::bail!("{}", tun::admin_required_message());
    }
    let mut shutdown = Box::pin(shutdown);
    match cfg.engine.backend {
        BackendKind::Aether => return aether::run_until(cfg, shutdown).await,
        BackendKind::Chain => anyhow::bail!("Nested chains are unsupported"),
        BackendKind::Proton => return proton::run_until(cfg, shutdown).await,
        BackendKind::Psiphon => return psiphon::run_until(cfg, shutdown).await,
        BackendKind::Lantern => return proxy::lantern(cfg, shutdown).await,
        BackendKind::DnsTunnel => return dns_tunnel::run_until(cfg, shutdown).await,
        BackendKind::Subscription | BackendKind::Xray | BackendKind::SingBox => return proxy::run(cfg, shutdown).await,
        BackendKind::Tor | BackendKind::Auto => {}
    }
    let socks_password = cfg
        .socks
        .resolve_password()
        .context("failed to load the SOCKS password")?;

    let ready = Arc::new(AtomicBool::new(false));
    let tun_active = Arc::new(AtomicBool::new(false));
    let (route_tx, route_rx) = tokio::sync::watch::channel(None);
    let status_guard = status::WriterGuard::spawn(&cfg.status.path, |publisher| {
        status::writer(
            publisher,
            route_rx,
            Arc::new(cfg.clone()),
            ready.clone(),
            tun_active.clone(),
            unix_now(),
        )
    });

    let connect_started = Instant::now();
    let mut probe_state = bridges::ProbeState::load(&cfg);
    // Feed fetches and startup probes can take a while; keep the stop signal
    // responsive during them so disconnect never has to wait for a probe.
    let automatic = cfg.engine.backend == BackendKind::Auto;
    let (client, bridge_status, bridge_lines) = if automatic {
        if !auto::pinned_bridge(&cfg) && probe_state.fresh.is_empty() && cfg.bridges.auto_update {
            tokio::select! {
                biased;
                _ = &mut shutdown => return Ok(()),
                _ = tokio::time::timeout(Duration::from_secs(3), async {
                    if let Ok(Some(_lease)) = bridges::ProbeState::try_lease(&cfg) {
                        let _ = bridge_feed::update(&cfg, &mut probe_state, false).await;
                    }
                }) => {}
            }
        }
        let stage_started = Instant::now();
        let route = tokio::select! {
            biased;
            _ = &mut shutdown => return Ok(()),
            route = auto::select(&cfg, &probe_state) => route?,
        };
        log_stage("auto_select", stage_started);
        route
    } else {
        let stage_started = Instant::now();
        let (bridge_status, bridge_lines) = tokio::select! {
            biased;
            _ = &mut shutdown => return Ok(()),
            prepared = prepare_bridges(&cfg, &mut probe_state) => prepared?,
        };
        log_stage("bridge_prep", stage_started);
        let stage_started = Instant::now();
        let client = tokio::select! {
            biased;
            _ = &mut shutdown => return Ok(()),
            client = create_client(&cfg, &bridge_lines) => client?,
        };
        log_stage("create_client", stage_started);
        (client, bridge_status, bridge_lines)
    };
    if cfg.tun.enabled || tun::parked(&cfg) {
        // Also when a parked front-end is already routing (kill switch
        // held between attempts): the PT helper's sockets carry no mark,
        // so its bridge endpoint must stay excluded from the tunnel.
        cfg.bridge_routes = bridge_routes(&cfg, &bridge_lines).await;
    }
    let cfg = Arc::new(cfg);

    route_tx.send_replace(Some((client.clone(), bridge_status.clone())));

    let outcome = async move {
        if !automatic {
            info!("bootstrapping Tor (this can take a while)");
            let stage_started = Instant::now();
            tokio::select! {
                biased;
                _ = &mut shutdown => {
                    info!("shutdown requested during bootstrap");
                    return Ok(());
                }
                result = tokio::time::timeout(Duration::from_secs(180), client.bootstrap()) => {
                    result.context("Tor bootstrap timed out; check connectivity or try Auto")?
                        .context("Tor bootstrap failed; check bridges, connectivity and the clock")?;
                }
            }
            log_stage("bootstrap", stage_started);
        }

        let exit_country = cfg
            .tor
            .exit_country
            .as_deref()
            .map(str::parse::<arti_client::CountryCode>)
            .transpose()
            .context("invalid tor.exit_country")?;
        let lanes = Arc::new(lanes::LaneSet::with_exit_country(cfg.tor.lanes, exit_country));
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

        let health_client = client.clone();
        let server = Arc::new(socks::Server::new(
            client,
            lanes,
            cfg.clone(),
            socks_password.clone(),
        ));

        // Bring up TUN mode only after the SOCKS front-end is listening, so the
        // forwarder always has somewhere to send its streams. Keep shutdown
        // responsive while route/nftables setup runs.
        // The TUN front-end follows desktop Pause: stopped while paused
        // (system direct, engine warm), restarted on Resume.
        let mut pausable_tun = tun::PausableTun::new(
            (*cfg).clone(),
            cfg.socks.listen,
            socks_password.clone(),
            tun_active.clone(),
        );
        if cfg.tun.enabled {
            let stage_started = Instant::now();
            let started = tokio::select! {
                biased;
                _ = &mut shutdown => {
                    info!("shutdown requested during TUN setup");
                    pausable_tun.release().await;
                    return Ok(());
                }
                started = pausable_tun.start_initial() => started,
            };
            if let Err(err) = started {
                // tun::start already recorded the exact tun_error;
                // the retrying phase lets status publish it as a
                // settled tun_state=failed instead of installing.
                status::set_phase(status::Phase::Retrying);
                pausable_tun.release().await;
                return Err(err);
            }
            log_stage("tun_start", stage_started);
        }

        ready.store(true, Ordering::Release);
        log_stage("ready", connect_started);

        // Background bridge monitoring starts once the tunnel is up: it
        // refreshes fresh bridges, re-probes the selected ones and scores new
        // candidates for the next connection in auto mode.
        let monitor = if (automatic || cfg.bridges.enabled) && (cfg.bridges.monitor || cfg.bridges.auto_update) {
            Some(bridge_monitor::spawn((*cfg).clone(), bridge_status.clone()))
        } else {
            None
        };

        // Disconnect wins over Pause and over a TUN transition.
        let result = tokio::select! {
            biased;
            _ = &mut shutdown => {
                info!("shutdown requested");
                Ok(())
            }
            r = server.serve(listener) => r,
            _ = tor_health_monitor(health_client) => {
                Err(anyhow::anyhow!("repeated Tor exit health checks failed"))
            }
            exit = pausable_tun.run() => match exit {
                Ok(()) => Err(anyhow::anyhow!("the TUN forwarder stopped unexpectedly")),
                Err(err) => Err(err),
            },
        };

        ready.store(false, Ordering::Release);
        tun_active.store(false, Ordering::Relaxed);
        tokio::join!(
            async {
                if let Some(monitor) = monitor {
                    monitor.stop().await;
                }
            },
            async {
                pausable_tun.release().await;
            },
        );
        result
    }
    .await;

    drop(status_guard);
    outcome
}

/// Tor post-ready health: Arti's ready flag latches, so a tunnel that
/// dies after bootstrap would show "connected" forever. Probe a real
/// exit stream periodically; three consecutive failures end the attempt
/// for the connectivity layer to restart. The probe rides Tor itself,
/// never the direct network. Skipped while paused: Pause keeps the
/// engine warm on purpose, and a probe failure then must not kill it.
async fn tor_health_monitor(client: Arc<TorClient<runtime::EngineRuntime>>) {
    let mut failed = 0;
    let mut watchdog = route_health::Watchdog::new(unix_now());
    loop {
        tokio::time::sleep(Duration::from_secs(if failed == 0 { 120 } else { 30 })).await;
        if pause::is_paused() {
            continue;
        }
        let started = Instant::now();
        let probe = tokio::time::timeout(
            Duration::from_secs(45),
            client.connect(("example.com", 80)),
        )
        .await;
        // A Pause that began mid-probe refuses sessions on purpose and
        // must not be recorded as an engine failure.
        if pause::is_paused() {
            continue;
        }
        let reading = match &probe {
            Ok(Ok(_)) => Ok(started.elapsed().as_millis().max(1) as u64),
            _ => Err(()),
        };
        let health = watchdog.observe(unix_now(), reading);
        route_health::set(health);
        match probe {
            Ok(Ok(_stream)) => failed = 0,
            _ => {
                failed += 1;
                warn!(failed, "Tor exit health check failed");
                if failed >= 3 {
                    return;
                }
            }
        }
    }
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

    let lease = bridges::ProbeState::try_lease(cfg)?;
    if lease.is_some() {
        *state = bridges::ProbeState::load(cfg);
    }
    // A pinned or recently verified route should not wait on a feed HTTP
    // timeout. The background monitor will refresh it once connected.
    let now = unix_now();
    let mut cands = bridges::candidates(cfg, state);
    let warm = auto::pinned_bridge(cfg) || cands.iter().any(|entry| {
        state.records.get(&entry.line).and_then(|history| history.last())
            .is_some_and(|last| last.ok && now.saturating_sub(last.at) <= bridges::PROBE_TTL_S)
            && bridges::pt_available(cfg, entry)
    });
    if !warm && cfg.bridges.auto_update && lease.is_some() {
        match bridge_feed::update(cfg, state, false).await {
            Ok(report) if report.changed => cands = bridges::candidates(cfg, state),
            Err(err) => warn!(error = %err, "could not refresh bridge feed; using cached/built-in bridges"),
            _ => {}
        }
    }

    if cands.is_empty() {
        anyhow::bail!("bridges are enabled but no bridge lines are available; add a bridge or turn off bridge-only Tor");
    }

    if cfg.bridges.mode == crate::config::BridgeMode::Auto && lease.is_some() {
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
    Ok((Arc::new(Mutex::new(out)), lines))
}

async fn create_client(
    cfg: &Config,
    lines: &[String],
) -> Result<Arc<TorClient<runtime::EngineRuntime>>> {
    let tor_config = build_tor_config(cfg, lines)?;
    let mark = (cfg.tun.enabled || tun::parked(cfg)).then_some(runtime::ENGINE_MARK);
    let engine_runtime = runtime::create_with_proxy(mark, cfg.upstream).context("failed to prepare the engine runtime")?;
    // Client creation loads state and spawns the PT manager; a wedged
    // transport or locked state dir must not hang Connect forever.
    // Probes already bound this at 30s; the real attempt now does too.
    tokio::time::timeout(
        Duration::from_secs(30),
        TorClient::with_runtime(engine_runtime)
            .config(tor_config)
            .bootstrap_behavior(BootstrapBehavior::Manual)
            .create_unbootstrapped_async(),
    )
    .await
    .context(
        "Tor client creation timed out after 30s; a pluggable transport or the Tor state directory may be stuck — try again or switch route",
    )?
    .context("failed to create the Tor client")
}

/// Bridge endpoints to exclude from the TUN front-end. Literal IPs come
/// from [`bridges::bypass_cidrs`]. Domain bridges (WebTunnel/Snowflake
/// fronting) have no literal endpoint: on Linux the PT helper's unmarked
/// sockets would be captured by the tunnel/kill switch, so resolve the
/// domain once, before TUN install, and exclude the answers. Skipped on
/// Windows (the process-name bypass already keeps every PT direct, and
/// resolving through a parked front-end would return fake IPs) and when
/// a parked front-end is already up on Linux for the same fake-IP
/// reason; resolution is best-effort and time-bounded either way.
async fn bridge_routes(cfg: &Config, lines: &[String]) -> Vec<String> {
    let mut routes = bridges::bypass_cidrs(lines);
    if !cfg!(target_os = "linux") || tun::parked(cfg) {
        return routes;
    }
    let hosts = domain_bridge_hosts(lines);
    if hosts.is_empty() {
        return routes;
    }
    // Resolve all domain bridges concurrently under one shared deadline,
    // so several blocked/fake-IP lookups cannot add two seconds each to
    // every connect before Tor bootstrap starts.
    let mut lookups = tokio::task::JoinSet::new();
    for host in hosts {
        lookups.spawn(async move {
            let result = tokio::time::timeout(Duration::from_secs(2), async {
                let addrs = tokio::net::lookup_host((host.as_str(), 443)).await?;
                Ok::<_, std::io::Error>(addrs.take(4).map(|addr| addr.ip()).collect::<Vec<_>>())
            })
            .await;
            (host, result)
        });
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !lookups.is_empty() {
        match tokio::time::timeout_at(deadline, lookups.join_next()).await {
            Ok(Some(Ok((_host, Ok(Ok(ips)))))) => {
                for ip in ips {
                    let cidr = match ip {
                        std::net::IpAddr::V4(v4) => format!("{v4}/32"),
                        std::net::IpAddr::V6(v6) => format!("{v6}/128"),
                    };
                    if !routes.contains(&cidr) {
                        routes.push(cidr);
                    }
                }
            }
            Ok(Some(Ok((host, _)))) => {
                warn!(host = %host, "could not resolve domain bridge for TUN bypass; PT traffic may be captured by the tunnel");
            }
            Ok(Some(Err(_))) => {}
            Ok(None) => break,
            Err(_) => {
                lookups.abort_all();
                warn!("timed out resolving domain bridges for TUN bypass; PT traffic may be captured by the tunnel");
                break;
            }
        }
    }
    routes
}

/// Hostnames of domain-based bridges: the bridge address host when it is
/// not a literal IP, plus the `url=` host (WebTunnel dials the URL, which
/// may differ from the address field). Pure for testing.
fn domain_bridge_hosts(lines: &[String]) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    let mut push = |host: &str| {
        let host = host.trim().trim_matches(['[', ']']);
        if !host.is_empty()
            && host.parse::<std::net::IpAddr>().is_err()
            && !hosts.iter().any(|seen| seen.eq_ignore_ascii_case(host))
        {
            hosts.push(host.to_owned());
        }
    };
    for line in lines {
        let address = bridges::address_of(line);
        let host = if let Some(rest) = address.strip_prefix('[') {
            rest.split(']').next().unwrap_or("")
        } else {
            address.rsplit_once(':').map(|(host, _)| host).unwrap_or("")
        };
        push(host);
        for token in line.split_whitespace() {
            if let Some(url) = token.strip_prefix("url=") {
                if let Some(authority) = url.split("://").nth(1) {
                    let authority = authority.split('/').next().unwrap_or("");
                    let host = authority
                        .rsplit_once(':')
                        .map(|(host, _)| host)
                        .unwrap_or(authority);
                    push(host);
                }
            }
        }
    }
    hosts
}

/// One structured line per connect stage so a slow Connect can be
/// attributed (bridge prep vs client creation vs bootstrap vs TUN)
/// from the log alone.
fn log_stage(stage: &str, started: Instant) {
    info!(
        stage,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "connect stage"
    );
}

fn build_tor_config(cfg: &Config, lines: &[String]) -> Result<TorClientConfig> {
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

    if !lines.is_empty() {
        bridges::apply_to_builder(&mut builder, cfg, lines)
            .context("invalid bridge configuration")?;
    }

    builder.build().context("invalid Tor configuration")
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

#[cfg(test)]
mod tests {
    use super::domain_bridge_hosts;

    #[test]
    fn domain_bridge_hosts_skips_literals_and_reads_url() {
        let lines = vec![
            "Bridge obfs4 192.0.2.30:443 ABC cert=x iat-mode=0".to_owned(),
            "Bridge webtunnel bridge.example.net:443 ABC url=https://cdn.example.org/path".to_owned(),
            "Bridge snowflake 192.0.2.40:80 ABC url=https://snow.example.net/ front=front.example.net".to_owned(),
            "Bridge webtunnel bridge.example.net:443 ABC url=https://cdn.example.org/other".to_owned(),
        ];
        assert_eq!(
            domain_bridge_hosts(&lines),
            vec![
                "bridge.example.net".to_owned(),
                "cdn.example.org".to_owned(),
                "snow.example.net".to_owned(),
            ]
        );
    }
}
