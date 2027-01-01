use super::load_engine_config;
use serde_json::Value;

#[tauri::command]
pub async fn server_library(
    kind: String,
    action: String,
    input: String,
    at: [usize; 2],
) -> Result<Value, String> {
    duru_vpn::engine::proxy::manage(load_engine_config()?, &kind, &action, input, at)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn default_psiphon() -> Result<(), String> {
    duru_vpn::engine::psiphon::use_builtin(&load_engine_config()?).map_err(|e| e.to_string())
}

use duru_vpn::engine::{account, support};
use tauri::Manager;

#[tauri::command]
pub async fn proton_account(
    state: tauri::State<'_, super::AppState>,
    action: String,
    index: usize,
    proxy_only: Option<bool>,
) -> Result<Value, String> {
    let active = if action == "status" {
        false
    } else {
        let inner = state.inner.clone();
        let current =
            tauri::async_runtime::spawn_blocking(move || super::build_state(&inner, false))
                .await
                .map_err(|e| e.to_string())??;
        if current.engine == "starting" && action != "logout" {
            return Err(
                "Wait for the connection to become ready or disconnect before refreshing.".into(),
            );
        }
        matches!(current.engine.as_str(), "running" | "external" | "starting")
    };
    account::account(
        &load_engine_config()?,
        &action,
        index,
        active,
        proxy_only.unwrap_or(false),
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn open_page(app: tauri::AppHandle, page: String, body: String) -> Result<(), String> {
    let url = support::page(&page, &body).await.map_err(|e| e.to_string())?;
    #[cfg(target_os = "android")]
    return super::mobile::vpn::open(&app, "page", &url).await;
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        let mut command = std::process::Command::new(if cfg!(windows) {
            "explorer.exe"
        } else {
            "xdg-open"
        });
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        command
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|_| "Could not open your browser".to_owned())?;
        Ok(())
    }
}
#[tauri::command]
pub async fn check_update() -> Result<Value, String> {
    support::check().await.map_err(|e| e.to_string())
}
/// Emit a download/install progress event to the web view.
fn emit_update(app: &tauri::AppHandle, stage: &str, p: support::DownloadProgress) {
    use tauri::Emitter;
    let percent = if p.total > 0 {
        ((p.downloaded.min(p.total) as f64 / p.total as f64) * 100.0).floor() as u8
    } else {
        0
    };
    let _ = app.emit(
        "update-progress",
        serde_json::json!({
            "stage": stage,
            "downloaded": p.downloaded,
            "total": p.total,
            "percent": percent.min(100),
            "speed_bps": p.speed_bps,
            "resumed_from": p.resumed_from,
            "restarted": p.restarted,
        }),
    );
}

fn update_control() -> &'static support::DownloadControl {
    static CONTROL: std::sync::OnceLock<support::DownloadControl> = std::sync::OnceLock::new();
    CONTROL.get_or_init(support::DownloadControl::new)
}

fn updates_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("updates"))
}

/// Pause the running download; the partial file stays for Resume.
#[tauri::command]
pub fn pause_update() {
    update_control().pause();
}

/// Cancel the running download, or discard a pending partial file
/// left from a previous session.
#[tauri::command]
pub fn cancel_update(app: tauri::AppHandle) -> Result<(), String> {
    update_control().cancel();
    support::discard_download(&updates_dir(&app)?);
    Ok(())
}

/// A paused/interrupted download waiting on disk, if any.
#[tauri::command]
pub fn update_download_state(app: tauri::AppHandle) -> Result<Option<Value>, String> {
    Ok(support::pending_download(&updates_dir(&app)?))
}

#[tauri::command]
pub async fn install_update(app: tauri::AppHandle, tag: String) -> Result<(), String> {
    let dir = updates_dir(&app)?;
    let control = update_control();
    control.reset();
    emit_update(&app, "downloading", support::DownloadProgress::default());
    let progress_app = app.clone();
    let path = support::download_controlled(&tag, &dir, control, move |p| {
        emit_update(&progress_app, "downloading", p);
    })
    .await
    .map_err(|err| {
        let text = err.to_string();
        if text == support::DOWNLOAD_PAUSED {
            text
        } else if text == support::DOWNLOAD_CANCELLED {
            text
        } else {
            format!("{text} Check for updates again.")
        }
    })?;
    let done = support::DownloadProgress {
        downloaded: 1,
        total: 1,
        ..Default::default()
    };
    emit_update(&app, "verifying", done);
    #[cfg(windows)]
    {
        emit_update(&app, "installing", done);
        // The asset is the Setup.exe installer; legacy ZIP releases
        // cannot install themselves, so open the folder instead.
        if !path.extension().is_some_and(|ext| ext == "exe") {
            let mut command = std::process::Command::new("explorer.exe");
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
            let _ = command.arg(&dir).spawn();
            return Err(
                "This release only has a portable ZIP; it was downloaded to the updates folder."
                    .into(),
            );
        }
        // Silent in-place upgrade for however this copy was installed
        // (all-users / per-user / portable folder), relaunching the new
        // build afterwards. We stay alive while Setup runs so a
        // declined UAC/SmartScreen prompt surfaces as an error here
        // instead of the app having already exited; Setup closes us
        // via Restart Manager when it needs our files unlocked.
        let log = super::win_update::log_path(&dir);
        let setup = path.clone();
        tauri::async_runtime::spawn_blocking(move || {
            super::win_update::run_installer(&setup, &log)
        })
        .await
        .map_err(|e| e.to_string())??;
        emit_update(&app, "done", done);
        // Setup succeeded and relaunched the new build; this old
        // process exits so it cannot hold the engine, the tray or the
        // single-instance lock against it. (Usually Restart Manager
        // has already closed us and this line is never reached.)
        let exit_app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(900));
            exit_app.exit(0);
        });
        return Ok(());
    }
    #[cfg(target_os = "android")]
    {
        emit_update(&app, "installing", done);
        let result =
            super::mobile::vpn::open(&app, "apk", path.to_str().ok_or("Invalid path")?).await;
        if result.is_ok() {
            emit_update(&app, "done", done);
        }
        result
    }
    #[cfg(all(unix, not(target_os = "android")))]
    {
        emit_update(&app, "installing", done);
        let name = path.to_string_lossy().into_owned();
        let args: Vec<String> = if name.ends_with(".deb") {
            vec!["/usr/bin/apt-get".into(), "install".into(), "-y".into(), name]
        } else if name.ends_with(".rpm") {
            vec!["/usr/bin/dnf".into(), "install".into(), "-y".into(), name]
        } else {
            vec![
                "/usr/bin/pacman".into(),
                "-U".into(),
                "--noconfirm".into(),
                name,
            ]
        };
        let status = tauri::async_runtime::spawn_blocking(move || {
            std::process::Command::new("/usr/bin/pkexec")
                .args(&args)
                .status()
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|_| "Install polkit or use the Releases page.".to_owned())?;
        if !status.success() {
            return Err("Installation cancelled or failed.".into());
        }
        emit_update(&app, "done", done);
        Ok(())
    }
}
#[tauri::command]
pub async fn service_access() -> Result<Vec<(&'static str, u16)>, String> {
    let (client, _) = super::proxy_client()?;
    Ok(check_services(client).await)
}

async fn check_services(client: reqwest::Client) -> Vec<(&'static str, u16)> {
    // Only fixed public pages, always over the local proxy. Each request has
    // its own deadline so a blocked service cannot delay the others.
    let mut tasks = Vec::new();
    for (name, url) in [
        ("Google", "https://www.google.com/generate_204"),
        ("Gemini", "https://gemini.google.com/"),
        ("YouTube", "https://www.youtube.com/"),
        ("ChatGPT", "https://chatgpt.com/"),
        ("Claude", "https://claude.ai/"),
    ] {
        let request = client.get(url).timeout(std::time::Duration::from_secs(12));
        tasks.push((
            name,
            tauri::async_runtime::spawn(async move {
                request
                    .send()
                    .await
                    .map_or(0, |resp| resp.status().as_u16())
            }),
        ));
    }
    let mut results = Vec::new();
    for (name, task) in tasks {
        results.push((name, task.await.unwrap_or(0)));
    }
    results
}

#[test]
fn service_access_resolves_all_hosts_through_socks_and_isolates_errors() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};
    let mock = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = reqwest::Proxy::all(format!("socks5h://{}", mock.local_addr().unwrap())).unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .proxy(proxy)
        .build()
        .unwrap();
    mock.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(5);
        let mut hosts = Vec::new();
        // Hold all responses until the entire batch has reached the local proxy.
        let mut batch = Vec::new();
        while batch.len() < 5 && Instant::now() < until {
            if let Ok((stream, _)) = mock.accept() {
                batch.push(stream);
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        for mut stream in batch {
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut buf = [0; 256];
            stream.read_exact(&mut buf[..3]).unwrap();
            stream.write_all(&[5, 0]).unwrap();
            stream.read_exact(&mut buf[..5]).unwrap();
            assert_eq!(buf[3], 3);
            let len = buf[4] as usize;
            stream.read_exact(&mut buf[..len]).unwrap();
            hosts.push(String::from_utf8_lossy(&buf[..len]).to_string());
            stream.write_all(&[5, 4, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
        }
        hosts.sort();
        hosts
    });
    let results = tauri::async_runtime::block_on(check_services(client));
    assert_eq!(
        results,
        [
            ("Google", 0),
            ("Gemini", 0),
            ("YouTube", 0),
            ("ChatGPT", 0),
            ("Claude", 0)
        ]
    );
    assert_eq!(
        server.join().unwrap(),
        [
            "chatgpt.com",
            "claude.ai",
            "gemini.google.com",
            "www.google.com",
            "www.youtube.com"
        ]
    );
}

fn valid_country(region: &str) -> bool {
    region.len() == 2
        && region.bytes().all(|b| b.is_ascii_uppercase())
        && !matches!(region, "XX" | "ZZ")
}

// Both fields must come from the same HTTPS response on the proxied connection.
// Never look up a requested region or an address on the direct interface.
fn parse_trace(trace: &str) -> Option<Value> {
    let get = |key: &str| trace.lines().find_map(|line| line.strip_prefix(key));
    let ip = get("ip=")?.parse::<std::net::IpAddr>().ok()?;
    let region = get("loc=")?;
    if !valid_country(region) {
        return None;
    }
    Some(serde_json::json!({"ip":ip.to_string(),"country":region}))
}

fn clean_geo_text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.len() <= 80 && !text.chars().any(char::is_control))
        .map(ToOwned::to_owned)
}

// ipwho.is returns the exit address with city/region in one HTTPS response;
// both fields come from the same proxied lookup as the address.
fn parse_geo(body: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(body).ok()?;
    if value.get("success").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let ip = value.get("ip")?.as_str()?.parse::<std::net::IpAddr>().ok()?;
    let region = value.get("country_code")?.as_str()?;
    if !valid_country(region) {
        return None;
    }
    let mut info = serde_json::json!({"ip":ip.to_string(),"country":region});
    if let Some(city) = clean_geo_text(&value, "city") {
        info["city"] = Value::String(city);
    }
    if let Some(country) = clean_geo_text(&value, "country") {
        info["country_name"] = Value::String(country);
    }
    if let Some(subregion) = clean_geo_text(&value, "region") {
        info["region"] = Value::String(subregion);
    }
    Some(info)
}

async fn read_limited(
    mut res: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, &'static str> {
    if !res.status().is_success() {
        return Err("Exit location unavailable");
    }
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| "Incomplete response")? {
        if data.len() + chunk.len() > limit {
            return Err("Unexpected trace response");
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

// City/region lookups are cached per exit IP so frequent UI refreshes and
// shared exits never hammer the geolocation service.
static GEO_CACHE: std::sync::LazyLock<std::sync::Mutex<Option<(String, Value, std::time::Instant)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

async fn geolocate(client: &reqwest::Client, ip: &str) -> Option<Value> {
    if let Ok(cache) = GEO_CACHE.lock() {
        if let Some((cached_ip, value, at)) = cache.as_ref() {
            if cached_ip == ip && at.elapsed() < std::time::Duration::from_secs(6 * 3600) {
                return Some(value.clone());
            }
        }
    }
    let res = client
        .get(format!("https://ipwho.is/{ip}"))
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    let data = read_limited(res, 8192).await.ok()?;
    let value = parse_geo(&String::from_utf8_lossy(&data))?;
    if value.get("ip").and_then(Value::as_str) != Some(ip) {
        return None;
    }
    if let Ok(mut cache) = GEO_CACHE.lock() {
        *cache = Some((ip.to_owned(), value.clone(), std::time::Instant::now()));
    }
    Some(value)
}

#[tauri::command]
pub async fn exit_location() -> Result<Value, String> {
    let (client, _) = super::proxy_client()?;
    let start = std::time::Instant::now();
    let res = client
        .get("https://www.cloudflare.com/cdn-cgi/trace")
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
        .map_err(|_| "Exit location unavailable")?;
    let data = read_limited(res, 8192).await?;
    let mut info = parse_trace(&String::from_utf8_lossy(&data)).ok_or("Unknown exit country")?;
    info["latency_ms"] = serde_json::json!(start.elapsed().as_millis());
    if let Some(ip) = info.get("ip").and_then(Value::as_str).map(ToOwned::to_owned) {
        if let Some(geo) = geolocate(&client, &ip).await {
            for key in ["city", "country_name", "region"] {
                if let Some(value) = geo.get(key) {
                    info[key] = value.clone();
                }
            }
        }
    }
    Ok(info)
}

#[test]
fn validate_exit_location() {
    assert_eq!(
        parse_trace("ip=2001:db8::1\nloc=DE\n").unwrap()["country"],
        "DE"
    );
    assert!(parse_trace("loc=US").is_none());
    assert!(parse_trace("ip=192.0.2.1\nloc=XX").is_none());
    let geo = parse_geo(
        r#"{"ip":"192.0.2.7","success":true,"country":"Germany","country_code":"DE","region":"Berlin","city":"Berlin"}"#,
    )
    .unwrap();
    assert_eq!(geo["country"], "DE");
    assert_eq!(geo["city"], "Berlin");
    assert_eq!(geo["country_name"], "Germany");
    assert!(parse_geo(r#"{"ip":"192.0.2.7","success":false,"country_code":"DE"}"#).is_none());
    assert!(parse_geo(r#"{"ip":"bad","success":true,"country_code":"DE"}"#).is_none());
    assert!(parse_geo(r#"{"ip":"192.0.2.7","success":true,"country_code":"XX"}"#).is_none());
}

#[tauri::command]
pub async fn feedback(
    app: tauri::AppHandle,
    state: tauri::State<'_, super::AppState>,
    action: String,
    token: String,
) -> Result<Value, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    if action == "tick" && !dir.join("github-feedback.json").exists() {
        return Ok(serde_json::json!({"enabled":false}));
    }
    let cfg = if action == "disable" {
        duru_vpn::config::Config::default()
    } else {
        load_engine_config()?
    };
    let inner = state.inner.clone();
    let (logs, error, route) = if action == "disable" {
        (Vec::new(), None, None)
    } else {
        tauri::async_runtime::spawn_blocking(move || {
            let ui = super::build_state(&inner, true)?;
            Ok::<_, String>((ui.logs, ui.error, ui.snapshot.and_then(|s| s.auto_route)))
        })
        .await
        .map_err(|_| "Could not read diagnostic counters".to_owned())??
    };
    duru_vpn::engine::feedback::manage(
        &dir,
        &cfg,
        &action,
        token,
        &logs,
        error.as_deref(),
        route.as_deref(),
    )
    .await
    .map_err(|e| e.to_string())
}
