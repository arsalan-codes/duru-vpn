//! Pair & Share lifecycle: binds the LAN proxy while the engine is active,
//! keeps its status for the UI, and lists local-network addresses.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use duru_vpn::config::Config;
use duru_vpn::engine::share::{Credentials, Server, Upstream};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareAddress {
    pub interface: String,
    pub address: String,
    pub label: String,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShareStatusView {
    pub active: bool,
    pub port: Option<u16>,
    pub clients: usize,
    pub error: Option<String>,
    pub addresses: Vec<ShareAddress>,
}

#[derive(Default)]
struct Runtime {
    task: Option<tauri::async_runtime::JoinHandle<()>>,
    clients: Arc<AtomicUsize>,
    active: bool,
    port: Option<u16>,
    error: Option<String>,
}

#[derive(Clone)]
pub struct ShareManager {
    inner: Arc<Mutex<Runtime>>,
}

struct Snapshot {
    active: bool,
    port: Option<u16>,
    clients: usize,
    error: Option<String>,
}

static MANAGER: OnceLock<ShareManager> = OnceLock::new();

/// One process-wide share manager, shared by Tauri state and the Android
/// in-process engine task so an unexpected engine exit always closes the LAN
/// listener.
pub fn manager() -> &'static ShareManager {
    MANAGER.get_or_init(ShareManager::new)
}

impl ShareManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Runtime::default())),
        }
    }

    async fn snapshot(&self) -> Snapshot {
        let runtime = self.inner.lock().await;
        Snapshot {
            active: runtime.active,
            port: runtime.port,
            clients: runtime.clients.load(Ordering::Relaxed),
            error: runtime.error.clone(),
        }
    }

    pub(crate) async fn stop(&self) -> bool {
        let mut runtime = self.inner.lock().await;
        let was_active = runtime.active;
        runtime.stop().await;
        was_active
    }

    async fn start(
        &self,
        port: u16,
        upstream: Upstream,
        credentials: Credentials,
    ) -> Result<(), String> {
        let mut runtime = self.inner.lock().await;
        runtime.stop().await;
        let listener = match TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await {
            Ok(listener) => listener,
            Err(err) => {
                let message = format!("Cannot listen on port {port}: {err}");
                runtime.error = Some(message.clone());
                return Err(message);
            }
        };
        let clients = Arc::new(AtomicUsize::new(0));
        let server = Arc::new(Server::new(upstream, credentials, clients.clone()));
        let task = tauri::async_runtime::spawn(async move {
            if let Err(err) = server.serve(listener).await {
                tracing::warn!(error = %err, "Pair & Share stopped");
            }
        });
        runtime.task = Some(task);
        runtime.clients = clients;
        runtime.active = true;
        runtime.port = Some(port);
        runtime.error = None;
        Ok(())
    }
}

impl Runtime {
    async fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
        self.active = false;
        self.port = None;
        self.clients = Arc::new(AtomicUsize::new(0));
        self.error = None;
    }
}

/// Called when the in-process Android engine exits. It is safe after an
/// explicit stop (the listener is already closed) and guarantees cleanup after
/// an engine error before the UI's next poll.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) async fn stop_after_engine_exit() {
    if manager().stop().await {
        tracing::info!("Pair & Share stopped after the engine exited");
    }
}

fn load_config() -> Result<Config, String> {
    let path = crate::resolve_config()?;
    Config::load(&path).map_err(|err| format!("invalid configuration: {err:#}"))
}

fn runtime_config(config: &Config) -> Result<(u16, Upstream, Credentials), String> {
    let upstream_addr = config.socks.listen;
    if !upstream_addr.ip().is_loopback() {
        return Err("Pair & Share requires the SOCKS listener on loopback".to_owned());
    }
    let password = config
        .socks
        .resolve_password()
        .map_err(|err| format!("{err:#}"))?;
    Ok((
        config.share.port,
        Upstream {
            addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), upstream_addr.port()),
            username: config.socks.username.clone(),
            password,
        },
        Credentials {
            username: config.share.username.clone(),
            password: config.share.password.clone(),
        },
    ))
}

/// Start Pair & Share from the saved configuration, or stop it when disabled.
/// Failure to bind the LAN port is reported and logged without stopping the
/// VPN itself.
pub async fn start_from_config(state: &AppState) {
    let config = match load_config() {
        Ok(config) => config,
        Err(err) => {
            state.share.stop().await;
            crate::log_line(&state.inner, format!("Pair & Share: {err}"));
            return;
        }
    };
    if !config.share.enabled {
        state.share.stop().await;
        return;
    }
    let (port, upstream, credentials) = match runtime_config(&config) {
        Ok(value) => value,
        Err(err) => {
            let mut runtime = state.share.inner.lock().await;
            runtime.stop().await;
            runtime.error = Some(err.clone());
            drop(runtime);
            crate::log_line(&state.inner, format!("Pair & Share: {err}"));
            return;
        }
    };
    match state.share.start(port, upstream, credentials).await {
        Ok(()) => {
            crate::log_line(
                &state.inner,
                format!(
                    "Pair & Share listening on 0.0.0.0:{port} through 127.0.0.1:{}",
                    config.socks.listen.port()
                ),
            );
        }
        Err(err) => {
            crate::log_line(&state.inner, format!("Pair & Share: {err}"));
        }
    }
}

/// Apply share-only setting changes without restarting the VPN. The engine is
/// considered active when a status snapshot exists (managed or external).
pub async fn sync_after_settings(state: &AppState) {
    let active = crate::read_snapshot(&crate::current_status_path()).is_some();
    if active {
        start_from_config(state).await;
    } else {
        state.share.stop().await;
    }
}

pub async fn stop(state: &AppState) {
    if state.share.stop().await {
        crate::log_line(&state.inner, "Pair & Share stopped");
    }
}

pub async fn status(app: &tauri::AppHandle, state: &AppState) -> ShareStatusView {
    let snapshot = state.share.snapshot().await;
    let addresses = addresses(app).await;
    ShareStatusView {
        active: snapshot.active,
        port: snapshot.port,
        clients: snapshot.clients,
        error: snapshot.error,
        addresses,
    }
}

async fn addresses(app: &tauri::AppHandle) -> Vec<ShareAddress> {
    #[cfg(target_os = "android")]
    {
        match crate::mobile::vpn::share_addresses(app).await {
            Ok(value) => {
                let list = value
                    .get("addresses")
                    .cloned()
                    .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
                return serde_json::from_value(list).unwrap_or_default();
            }
            Err(err) => {
                tracing::warn!(error = %err, "Pair & Share address lookup failed");
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    let _ = app;
    desktop_addresses()
}

fn desktop_addresses() -> Vec<ShareAddress> {
    let address = UdpSocket::bind("0.0.0.0:0")
        .ok()
        .and_then(|socket| {
            socket.connect("192.0.2.1:80").ok()?;
            socket.local_addr().ok()
        })
        .map(|addr| addr.ip())
        .filter(|ip| ip.is_ipv4() && !ip.is_loopback() && !ip.is_unspecified());
    match address {
        Some(ip) => vec![ShareAddress {
            interface: "lan".to_owned(),
            address: ip.to_string(),
            label: "Local network".to_owned(),
            primary: true,
        }],
        None => Vec::new(),
    }
}
