//! Android glue for the app backend.
//!
//! The desktop app spawns `duru-vpn core` as a child process. Android forbids
//! spawning binaries from the app data directory, so the exact same engine
//! runs in-process on a Tauri runtime instead. This module owns the Android
//! paths, the in-process lifecycle, and a tracing sink that feeds the UI log
//! view (and logcat).

pub mod vpn;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::Manager;
use tokio::sync::watch;

use super::{
    lock, log_line, read_snapshot, resolve_config, settings_from, status_path_from, UiState,
    DEFAULT_CONFIG, Inner, LOG_CAP,
};

/// Android paths, published before the webview loads.
static ENGINE: OnceLock<EngineState> = OnceLock::new();

pub fn setup(
    app: &mut tauri::App,
    inner: Arc<Mutex<Inner>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let config_dir = app.path().app_config_dir()?;
    let data_root = app.path().app_data_dir()?;
    let cache_root = app.path().app_cache_dir()?;
    let data_dir = data_root.join("engine");
    let cache_dir = cache_root.join("engine");
    fs::create_dir_all(&config_dir)?;
    fs::create_dir_all(&data_dir)?;
    fs::create_dir_all(&cache_dir)?;

    let config = config_dir.join("config.toml");
    let status = data_dir.join("status.json");
    write_config(&config, &data_dir, &cache_dir, &status)?;

    let _ = super::ANDROID_CONFIG.set(config.clone());
    let _ = super::ANDROID_DATA.set(data_dir.clone());
    let _ = super::ANDROID_CACHE.set(cache_dir.clone());
    let _ = super::ANDROID_STATUS.set(status.clone());
    // A status file left over from a killed process belongs to no live engine.
    let _ = fs::remove_file(&status);

    init_logging(inner.clone());
    log_line(
        &inner,
        format!(
            "android backend ready config={} data={}",
            config.display(),
            data_dir.display()
        ),
    );
    Ok(())
}

/// Merge the mandatory Android paths into the user's configuration. The rest
/// of the file (including comments and settings edited in the UI) is kept.
fn write_config(
    path: &Path,
    data_dir: &Path,
    cache_dir: &Path,
    status: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let raw = fs::read_to_string(path).unwrap_or_else(|_| DEFAULT_CONFIG.to_owned());
    let mut document = raw.parse::<toml_edit::DocumentMut>()?;
    {
        use toml_edit::value;
        let paths = table(&mut document, "paths")?;
        paths["data_dir"] = value(data_dir.to_string_lossy().to_string());
        paths["cache_dir"] = value(cache_dir.to_string_lossy().to_string());

        let status_table = table(&mut document, "status")?;
        status_table["path"] = value(status.to_string_lossy().to_string());
        // The UI polls once a second; keep the status fresh.
        status_table["interval_s"] = value(1);

        // System-wide routing is the VpnService's job on Android; the engine
        // must never try to build a TUN device itself.
        let tun = table(&mut document, "tun")?;
        tun["enabled"] = value(false);
    }
    fs::write(path, document.to_string())?;
    Ok(())
}

fn table<'a>(
    document: &'a mut toml_edit::DocumentMut,
    name: &str,
) -> Result<&'a mut toml_edit::Table, Box<dyn std::error::Error>> {
    if !document.as_table().contains_key(name) {
        document
            .as_table_mut()
            .insert(name, toml_edit::Item::Table(toml_edit::Table::new()));
    }
    document
        .get_mut(name)
        .and_then(toml_edit::Item::as_table_mut)
        .ok_or_else(|| format!("`{name}` must be a TOML table").into())
}

// ---------------------------------------------------------------------------
// Logging
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct LogWriter {
    inner: Arc<Mutex<Inner>>,
}

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        for line in text.lines() {
            let line = line.trim_end();
            if line.trim().is_empty() {
                continue;
            }
            let mut guard = lock(&self.inner);
            if guard.log.len() >= LOG_CAP {
                guard.log.pop_front();
            }
            guard.log.push_back(line.to_owned());
        }
        android_logcat(&text);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogWriter {
    type Writer = LogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

fn init_logging(inner: Arc<Mutex<Inner>>) {
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_target(false)
        .with_writer(LogWriter { inner });
    if subscriber.try_init().is_err() {
        // Another layer (e.g. a test harness) already installed a subscriber.
    }
}

#[cfg(target_os = "android")]
fn android_logcat(text: &str) {
    use std::ffi::CString;
    extern "C" {
        fn __android_log_write(prio: i32, tag: *const std::os::raw::c_char, text: *const std::os::raw::c_char) -> i32;
    }
    let cleaned = text.replace('\0', "");
    if let (Ok(tag), Ok(message)) = (
        CString::new("duru-vpn"),
        CString::new(cleaned.trim_end_matches('\n')),
    ) {
        if !message.as_bytes().is_empty() {
            unsafe {
                __android_log_write(4, tag.as_ptr(), message.as_ptr());
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
fn android_logcat(_text: &str) {}

// ---------------------------------------------------------------------------
// In-process engine
// ---------------------------------------------------------------------------

struct EngineLife {
    running: bool,
    stopping: bool,
    generation: u64,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
}

struct EngineState {
    running: AtomicBool,
    started_at: AtomicU64,
    error: Mutex<Option<String>>,
    life: Mutex<EngineLife>,
    /// True while an engine task is active; watched by stop callers so
    /// concurrent stops all observe completion instead of consuming a one-shot
    /// done channel.
    active_tx: watch::Sender<bool>,
    /// Last generation whose teardown fully unwound. A start is refused while
    /// `stopping` is set, so an aborted task can never race a fresh engine and
    /// remove its status file or network state.
    settled_tx: watch::Sender<u64>,
}

fn engine() -> &'static EngineState {
    ENGINE.get_or_init(|| {
        let (active_tx, _) = watch::channel(false);
        let (settled_tx, _) = watch::channel(0);
        EngineState {
            running: AtomicBool::new(false),
            started_at: AtomicU64::new(0),
            error: Mutex::new(None),
            life: Mutex::new(EngineLife {
                running: false,
                stopping: false,
                generation: 0,
                shutdown: None,
                task: None,
            }),
            active_tx,
            settled_tx,
        }
    })
}

fn status_file_path() -> PathBuf {
    super::ANDROID_STATUS
        .get()
        .cloned()
        .unwrap_or_else(super::current_status_path)
}

/// Mark a generation fully stopped. Only the generation that is still current
/// is allowed to clear the state, so a late reaper cannot disturb a newer run.
fn finalize_engine(state: &'static EngineState, generation: u64) {
    let mut life = lock(&state.life);
    if life.generation != generation {
        return;
    }
    // Remove the status while holding the lifecycle lock: `start_engine` needs
    // the same lock, so a new run cannot publish a status file that this
    // teardown then deletes.
    let _ = fs::remove_file(status_file_path());
    life.running = false;
    life.stopping = false;
    life.shutdown = None;
    life.task = None;
    state.running.store(false, Ordering::SeqCst);
    let _ = state.active_tx.send_replace(false);
    let _ = state.settled_tx.send_replace(generation);
}

pub(super) fn validate_proxy(config: &duru_vpn::config::Config) -> Result<(), String> {
    if config.socks.listen.ip() != std::net::Ipv4Addr::LOCALHOST {
        return Err("Android VPN requires the SOCKS listener on 127.0.0.1".to_owned());
    }
    if config.engine.backend != duru_vpn::config::BackendKind::Aether
        && (config.socks.password.is_some() || config.socks.password_file.is_some())
    {
        return Err("Android VPN requires a local SOCKS listener without password authentication".to_owned());
    }
    Ok(())
}

pub fn start_engine(inner: &Arc<Mutex<Inner>>) -> Result<(), String> {
    let state = engine();
    let mut life = lock(&state.life);
    if life.stopping {
        return Err("the engine is still stopping; try again in a moment".to_owned());
    }
    if life.running {
        return Ok(());
    }

    let config = resolve_config()?;
    let cfg = duru_vpn::config::Config::load(&config)
        .map_err(|err| format!("invalid configuration: {err:#}"))?;
    validate_proxy(&cfg)?;
    let status = status_file_path();
    let _ = fs::remove_file(&status);

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    life.generation = life.generation.wrapping_add(1);
    let generation = life.generation;
    life.running = true;
    life.shutdown = Some(shutdown_tx);
    *lock(&state.error) = None;
    state.started_at.store(unix_now(), Ordering::SeqCst);
    state.running.store(true, Ordering::SeqCst);
    let _ = state.active_tx.send_replace(true);

    log_line(
        inner,
        format!("engine starting in-process config={}", config.display()),
    );

    let inner_task = inner.clone();
    let handle = tauri::async_runtime::spawn(async move {
        let outcome = duru_vpn::engine::run_until(cfg, async move {
            let _ = shutdown_rx.await;
        })
        .await;
        crate::share::stop_after_engine_exit().await;
        let error = outcome.err().map(|err| format!("{err:#}"));
        let mut life = lock(&state.life);
        if life.generation != generation {
            return;
        }
        let stopping = life.stopping;
        life.running = false;
        life.task = None;
        life.shutdown = None;
        state.running.store(false, Ordering::SeqCst);
        let _ = state.active_tx.send_replace(false);
        if let Some(message) = error {
            if !stopping {
                *lock(&state.error) = Some(message.clone());
                log_line(&inner_task, format!("engine error: {message}"));
            }
        }
        if !stopping {
            let _ = fs::remove_file(&status);
        } else {
            // If the stop caller's future was dropped (app shutdown, cancelled
            // command), the engine still finalizes its own generation.
            drop(life);
            finalize_engine(state, generation);
        }
    });
    life.task = Some(handle);
    Ok(())
}

pub async fn stop_engine(inner: &Arc<Mutex<Inner>>) -> Result<(), String> {
    let state = engine();
    let (generation, log_stop, already_stopping) = {
        let mut life = lock(&state.life);
        if !life.running && !life.stopping {
            let _ = fs::remove_file(status_file_path());
            return Ok(());
        }
        let generation = life.generation;
        let already_stopping = life.stopping;
        if !already_stopping {
            if let Some(tx) = life.shutdown.take() {
                let _ = tx.send(());
            }
            life.stopping = true;
            log_line(inner, "stopping the in-process engine");
        }
        (generation, !already_stopping, already_stopping)
    };

    let wait_settled = async {
        let mut settled = state.settled_tx.subscribe();
        loop {
            if *settled.borrow() >= generation {
                break;
            }
            if settled.changed().await.is_err() {
                break;
            }
        }
    };

    // A concurrent stop only waits for the owner of this generation; it must
    // never finalize while the engine task may still be unwinding.
    if already_stopping {
        return tokio::time::timeout(Duration::from_secs(15), wait_settled)
            .await
            .map_err(|_| "the engine is still stopping".to_owned());
    }

    // Give the engine's cooperative shutdown a short window first; long
    // bootstrap/probe phases and the Aether child are cancellation-aware.
    let mut active_rx = state.active_tx.subscribe();
    let wait_active = async {
        loop {
            if !*active_rx.borrow() {
                break;
            }
            if active_rx.changed().await.is_err() {
                break;
            }
        }
    };
    let stopped = tokio::time::timeout(Duration::from_secs(3), wait_active)
        .await
        .is_ok();

    if !stopped {
        let handle = {
            let mut life = lock(&state.life);
            if life.generation == generation {
                life.task.take()
            } else {
                None
            }
        };
        if let Some(handle) = handle {
            log_line(
                inner,
                "engine did not stop within 3 seconds; aborting its task",
            );
            // The engine is no longer a usable running instance even if its
            // future still has a few guards to unwind.
            state.running.store(false, Ordering::SeqCst);
            handle.abort();
            // The reaper owns finalization: it keeps `stopping` set until the
            // aborted future has actually dropped every guard, so an immediate
            // restart cannot collide with stale status/TUN cleanup.
            tauri::async_runtime::spawn(async move {
                let _ = handle.await;
                finalize_engine(state, generation);
            });
            // Most aborts unwind in milliseconds. Wait briefly so the common
            // case returns with a fully settled engine, but never finalize
            // early on timeout.
            tokio::time::timeout(Duration::from_secs(6), wait_settled)
                .await
                .map_err(|_| "the engine is still stopping".to_owned())?;
            if log_stop {
                log_line(inner, "engine stopped");
            }
            return Ok(());
        }
    }

    finalize_engine(state, generation);
    if log_stop {
        log_line(inner, "engine stopped");
    }
    Ok(())
}

pub fn build_state(inner: &Arc<Mutex<Inner>>, include_logs: bool) -> Result<UiState, String> {
    let config = super::load_config_info();
    let mut error = config.error.clone();
    let settings = settings_from(config.value.as_ref());
    let status_path = status_path_from(config.value.as_ref());
    let state = engine();
    let running = state.running.load(Ordering::SeqCst);
    let engine_error = lock(&state.error).clone();

    let snapshot = if running {
        read_snapshot(&status_path).map(|mut snapshot| {
            snapshot.running = true;
            snapshot
        })
    } else {
        None
    };

    let engine = if running {
        match snapshot.as_ref().map(|snapshot| snapshot.state.as_str()) {
            Some("ready") => "running",
            _ => "starting",
        }
    } else if engine_error.is_some() {
        "error"
    } else {
        "stopped"
    };
    if error.is_none() && engine == "error" {
        error = engine_error;
    }

    let logs = if include_logs {
        let guard = lock(inner);
        guard.log.iter().cloned().collect()
    } else {
        Vec::new()
    };

    Ok(UiState {
        engine: engine.to_owned(),
        managed: running,
        streams: snapshot.as_ref().and_then(|s| super::network::streams(super::parse_listen(&s.socks).ok()?.port())),
        snapshot,
        logs,
        config_path: config.path.display().to_string(),
        settings,
        error,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        binary_path: None,
        demo: false,
        mobile: true,
        platform: "android",
        traffic_paused: false,
        network: None,
        elevated: false,
        auto_connect: false,
    })
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}
