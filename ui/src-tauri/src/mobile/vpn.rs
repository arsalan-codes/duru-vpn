//! Android VPN bridge: a Tauri plugin that talks to the Kotlin VpnService,
//! plus the JNI entry points for tun2proxy.
//!
//! `tun2proxy` ships a JNI wrapper for shadowsocks-android under a foreign
//! package name. Depending on it directly risks the linker dropping those
//! symbols from the final Tauri library, so this module installs its own
//! `dev.torbor.app.Tun2proxy` entry points and drives the public Rust API.

use std::sync::Mutex;

use clap::Parser as _;
use serde::{Deserialize, Serialize};
use tauri::plugin::{Builder as PluginBuilder, PluginHandle, TauriPlugin};
use tauri::{Manager, Runtime};

/// Handle to the Kotlin `VpnPlugin`, managed once during plugin setup.
pub struct VpnHandle<R: Runtime>(pub PluginHandle<R>);

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct VpnStatus {
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub sounds: bool,
    #[serde(default)]
    pub network: Option<serde_json::Value>,
    #[serde(default)]
    pub lockdown: Option<bool>,
    #[serde(default)]
    pub dns: Option<String>,
    #[serde(default)]
    pub guarded: Option<bool>,
    #[serde(default)]
    pub direct: Option<bool>,
    #[serde(default, rename = "resumeInMs")]
    pub resume_in_ms: Option<u64>,
    #[serde(default, rename = "privateDns")]
    pub private_dns: Option<String>,
    #[serde(default, rename = "privateDnsSpecifier")]
    pub private_dns_specifier: Option<String>,
    #[serde(default)]
    pub stopping: bool,
    #[serde(default)]
    pub error: Option<String>,
}

/// Registers the Kotlin plugin on Android.
pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    PluginBuilder::new("vpn")
        .setup(|app, api| {
            let handle = api.register_android_plugin("dev.torbor.app", "VpnPlugin")?;
            app.manage(VpnHandle(handle));
            Ok(())
        })
        .build()
}

fn handle<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<PluginHandle<R>, String> {
    app.try_state::<VpnHandle<R>>()
        .map(|state| state.0.clone())
        .ok_or_else(|| "the Android VPN plugin is not available".to_owned())
}

pub async fn start<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<VpnStatus, String> {
    let config = super::super::load_engine_config()?;
    let port = config.socks.listen.port();
    let (mode, apps) = config.tun.android_routing();
    // Android never enabled direct DNS. Keep legacy desktop configurations
    // on virtual DNS unless the user specifically selected a tunnel resolver.
    let resolver = (config.tun.dns == duru_vpn::config::TunDns::OverTcp)
        .then(|| config.tun.dns_addr.to_string()).unwrap_or_default();
    // The Android service renders a live notification that shows the active
    // route and engine details. Pass the configured engine summary (the
    // dynamic runtime state is read from the engine status file).
    let status_path = super::status_file_path();
    let engine = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "backend": config.engine.backend.as_str(),
        "aether_mode": config.engine.aether_mode.as_str(),
        "aether_protocol": config.engine.aether_protocol.as_str(),
        "aether_scan": config.engine.aether_scan.as_str(),
        "aether_ip": config.engine.aether_ip.as_str(),
        "aether_h2": config.engine.aether_h2,
        "lanes": config.tor.lanes,
        "connect_mode": config.tor.connect_mode.as_str(),
        "chain": config.engine.chain.iter().map(|kind| kind.as_str()).collect::<Vec<_>>(),
        "psiphon_region": config.engine.psiphon_region,
        "psiphon_protocol": config.engine.psiphon_protocol,
        "socks": config.socks.listen.to_string(),
        "resolver": resolver,
        "guarded": config.tun.ip_leak_protection,
        "services": if config.tun.bypass_enabled && mode.as_str() == "exclude" && resolver.is_empty() {
            config.tun.bypass_services.join("\n")
        } else { String::new() },
        "status_path": status_path.to_string_lossy(),
    });
    handle(app)?
        .run_mobile_plugin_async(
            "start",
            serde_json::json!({
                "socks_port": port,
                "apps": apps,
                "mode": mode.as_str(),
                "engine": engine.to_string(),
            }),
        )
        .await
        .map_err(|err| format!("VPN start failed: {err}"))
}

pub async fn stop<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<VpnStatus, String> {
    handle(app)?
        .run_mobile_plugin_async("stop", serde_json::json!({}))
        .await
        .map_err(|err| format!("VPN stop failed: {err}"))
}

pub async fn status<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<VpnStatus, String> {
    handle(app)?
        .run_mobile_plugin_async("status", serde_json::json!({}))
        .await
        .map_err(|err| format!("VPN status failed: {err}"))
}

pub async fn paste_subscription<R: Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<serde_json::Value, String> {
    handle(app)?
        .run_mobile_plugin_async("pasteSubscription", serde_json::json!({}))
        .await
        .map_err(|_| "Clipboard unavailable".to_string())
}

/// List installed Android applications for the App Bypass picker. The native
/// plugin returns app labels, package IDs and small PNG icon data URIs.
pub async fn installed_apps<R: Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<serde_json::Value, String> {
    handle(app)?
        .run_mobile_plugin_async("listApps", serde_json::json!({}))
        .await
        .map_err(|err| format!("Unable to list installed apps: {err}"))
}

// ---------------------------------------------------------------------------
// tun2proxy JNI
// ---------------------------------------------------------------------------

struct EndState {
    finished: bool,
    code: i32,
}

struct Tunnel {
    generation: i64,
    token: tun2proxy::CancellationToken,
    gate: duru_vpn::engine::packet_gate::PacketGate,
    block_direct: tun2proxy::CancellationToken,
}

#[derive(Default)]
struct TunnelRegistry {
    active: Option<Tunnel>,
    /// Highest start generation that was stopped. A `start` that reaches JNI
    /// after its matching stop was already issued returns immediately, so an
    /// immediate disconnect can never leave a forwarder blocked in `start`.
    cancelled_up_to: i64,
}

static TUNNEL: Mutex<TunnelRegistry> = Mutex::new(TunnelRegistry {
    active: None,
    cancelled_up_to: 0,
});

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Starts tun2proxy on the VpnService file descriptor. Blocks until the
/// forwarder exits (after `stop`, or on a fatal error) and returns 0 on a
/// clean exit, a negative value otherwise.
#[no_mangle]
pub extern "system" fn Java_dev_torbor_app_Tun2proxy_start(
    mut env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    tun_fd: jni::sys::jint,
    socks_port: jni::sys::jint,
    mtu: jni::sys::jint,
    generation: jni::sys::jlong,
    resolver: jni::objects::JString<'_>,
    services: jni::objects::JString<'_>,
) -> jni::sys::jint {
    let mtu = mtu.max(1280);
    let Ok(names) = env.get_string(&services) else { return -2 };
    let services: Vec<String> = String::from(names).lines().map(String::from).collect();
    let Ok(address) = env.get_string(&resolver) else { return -2 };
    let address: String = address.into();
    let tokens = [
        "tun2proxy".to_owned(),
        "--tun-fd".to_owned(),
        tun_fd.to_string(),
        "--close-fd-on-drop".to_owned(),
        "false".to_owned(),
        "--proxy".to_owned(),
        format!("socks5://127.0.0.1:{socks_port}"),
        "--dns".to_owned(),
        if address.is_empty() { "virtual" } else { "over-tcp" }.to_owned(),
        "--dns-addr".to_owned(),
        if address.is_empty() { "10.111.222.2".to_owned() } else { address },
        "--mtu".to_owned(),
        mtu.to_string(),
        "--ipv6-enabled".to_owned(),
        "--verbosity".to_owned(),
        "info".to_owned(),
    ];
    let mut args = match tun2proxy::Args::try_parse_from(tokens.iter().map(String::as_str)) {
        Ok(args) => args,
        Err(err) => {
            tracing::error!("invalid tun2proxy arguments: {err}");
            return -2;
        }
    };

    let token = tun2proxy::CancellationToken::new();
    let state = std::sync::Arc::new((
        Mutex::new(EndState {
            finished: false,
            code: 0,
        }),
        std::sync::Condvar::new(),
    ));

    // Hold the registry lock until the token is registered so a concurrent
    // stop(generation) either cancels this start before the thread launches or
    // finds and cancels the registered token — never misses it in between.
    {
        let mut registry = lock(&TUNNEL);
        if generation <= registry.cancelled_up_to {
            tracing::info!(
                generation,
                "tun2proxy start was cancelled before it began"
            );
            return -2;
        }
        if registry.active.is_some() {
            tracing::error!("tun2proxy is already running");
            return -1;
        }
        let gate = duru_vpn::engine::packet_gate::PacketGate::default();
        let worker_gate = gate.clone();
        let block_direct = token.child_token();
        let policy_token = block_direct.clone();
        let thread_token = token.clone();
        let thread_state = state.clone();
        if let Err(err) = std::thread::Builder::new()
            .name("tun2proxy".to_owned())
            .spawn(move || {
                let (state_lock, condvar) = &*thread_state;
                let code = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => match runtime.block_on(async move {
                        duru_vpn::engine::service_bypass::install(
                            &mut args, &services, policy_token,
                        ).await?;
                        let mut config = tun::Configuration::default();
                        config.raw_fd(tun_fd).close_fd_on_drop(false);
                        let device = tun::create_as_async(&config).map_err(std::io::Error::other)?;
                        tokio::spawn(tun2proxy::run(
                            worker_gate.wrap(device), mtu as u16, args, thread_token,
                        ))
                        .await?
                        .map_err(std::io::Error::other)
                    }) {
                        Ok(sessions) => {
                            tracing::info!("tun2proxy exited after {sessions} session(s)");
                            0
                        }
                        Err(err) => {
                            tracing::error!("tun2proxy failed: {err}");
                            -4
                        }
                    },
                    Err(err) => {
                        tracing::error!("cannot start tun2proxy runtime: {err}");
                        -4
                    }
                };
                {
                    let mut registry = lock(&TUNNEL);
                    let mine = registry
                        .active
                        .as_ref()
                        .is_some_and(|tunnel| tunnel.generation == generation);
                    if mine {
                        registry.active = None;
                    }
                }
                let mut guard = lock(state_lock);
                guard.finished = true;
                guard.code = code;
                condvar.notify_all();
            })
        {
            tracing::error!("cannot start tun2proxy thread: {err}");
            return -3;
        }
        registry.active = Some(Tunnel { generation, token, gate, block_direct });
    }

    // Wait for the forwarder to finish. `stop` cancels the token and wakes us.
    let (state_lock, condvar) = &*state;
    let mut guard = lock(state_lock);
    loop {
        if guard.finished {
            return guard.code;
        }
        guard = match condvar.wait(guard) {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
    }
}

/// Stops tun2proxy for `generation`. Returns 0 when a running instance was
/// asked to stop, -1 when none matched. Remembering the generation also
/// cancels a start that reaches JNI after this stop was issued.
///
/// Never blocks: this is called from Android's `VpnService` teardown on the
/// main thread. The forwarder observes the cancellation token and exits; the
/// service joins its worker and closes the descriptor off the main thread.
#[no_mangle]
pub extern "system" fn Java_dev_torbor_app_Tun2proxy_stop(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    generation: jni::sys::jlong,
) -> jni::sys::jint {
    let mut registry = lock(&TUNNEL);
    if generation > registry.cancelled_up_to {
        registry.cancelled_up_to = generation;
    }
    let matches = registry
        .active
        .as_ref()
        .is_some_and(|tunnel| tunnel.generation <= generation);
    if matches {
        if let Some(tunnel) = &registry.active {
            tunnel.token.cancel();
        }
        return 0;
    }
    -1
}

/// List Wi-Fi, Ethernet, hotspot and USB-tethering IPv4 addresses for Pair &
/// Share. Only local interface metadata crosses the bridge.
pub async fn share_addresses<R: Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<serde_json::Value, String> {
    handle(app)?
        .run_mobile_plugin_async("shareAddresses", serde_json::json!({}))
        .await
        .map_err(|err| format!("Unable to read local network addresses: {err}"))
}

pub async fn open<R: Runtime>(app: &tauri::AppHandle<R>, kind: &str, value: &str) -> Result<(), String> {
    let _: serde_json::Value = handle(app)?
        .run_mobile_plugin_async("openExternal", serde_json::json!({"kind":kind,"value":value}))
        .await
        .map_err(|err| err.to_string())?;
    Ok(())
}

#[no_mangle]
pub extern "system" fn Java_dev_torbor_app_Tun2proxy_networkChanged(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    online: jni::sys::jboolean,
) {
    duru_vpn::engine::connectivity::set_online(online != 0);
}

#[no_mangle]
pub extern "system" fn Java_dev_torbor_app_Tun2proxy_cancelEngine(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
) {
    let mut life = super::lock(&super::engine().life);
    if let Some(stop) = life.shutdown.take() {
        let _ = stop.send(());
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_torbor_app_Tun2proxy_setPaused(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    generation: jni::sys::jlong,
    paused: jni::sys::jboolean,
) -> jni::sys::jboolean {
    let registry = lock(&TUNNEL);
    if let Some(tunnel) = &registry.active {
        if tunnel.generation == generation && !tunnel.token.is_cancelled() {
            tunnel.gate.pause(paused != 0);
            return 1;
        }
    }
    0
}

/// Android lockdown may become active while a VPN is already running.
#[no_mangle]
pub extern "system" fn Java_dev_torbor_app_Tun2proxy_blockDirect(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    generation: jni::sys::jlong,
) {
    let registry = lock(&TUNNEL);
    if let Some(tunnel) = registry.active.as_ref().filter(|t| t.generation == generation) {
        tunnel.block_direct.cancel();
    }
}

/// Read just the current generation. Never substitute device-wide totals.
#[no_mangle]
pub extern "system" fn Java_dev_torbor_app_Tun2proxy_traffic(
    env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    generation: jni::sys::jlong,
) -> jni::sys::jlongArray {
    let values = {
        let registry = lock(&TUNNEL);
        let Some(active) = registry.active.as_ref().filter(|t| {
            t.generation == generation && !t.token.is_cancelled()
        }) else {
            return std::ptr::null_mut();
        };
        active.gate.counters().map(|n| n as i64)
    };
    env.new_long_array(3)
        .and_then(|array| {
            env.set_long_array_region(&array, 0, &values)?;
            Ok(array.into_raw())
        })
        .unwrap_or(std::ptr::null_mut())
}

pub async fn control<R: Runtime>(
    app: &tauri::AppHandle<R>, action: &str,
) -> Result<VpnStatus, String> {
    handle(app)?
        .run_mobile_plugin_async("control", serde_json::json!({ "action": action }))
        .await
        .map_err(|err| format!("VPN control failed: {err}"))
}

pub async fn privacy<R: Runtime>(
    app: &tauri::AppHandle<R>, action: &str,
) -> Result<serde_json::Value, String> {
    handle(app)?
        .run_mobile_plugin_async("privacy", serde_json::json!({ "action": action }))
        .await
        .map_err(|err| format!("Android privacy settings: {err}"))
}
