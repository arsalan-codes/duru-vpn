use super::load_engine_config;
use serde_json::Value;

#[tauri::command]
pub async fn server_library(
    kind: String,
    action: String,
    input: String,
    at: [usize; 2],
) -> Result<Value, String> {
    torbor::engine::proxy::manage(load_engine_config()?, &kind, &action, input, at)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn default_psiphon() -> Result<(), String> {
    torbor::engine::psiphon::use_builtin(&load_engine_config()?).map_err(|e| e.to_string())
}

use tauri::Manager;
use torbor::engine::{account, support};

#[tauri::command]
pub async fn proton_account(action: String, index: usize) -> Result<Value, String> {
    account::account(&load_engine_config()?, &action, index)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn open_page(app: tauri::AppHandle, page: String, body: String) -> Result<(), String> {
    let url = support::page(&page, &body).map_err(|e| e.to_string())?;
    #[cfg(target_os = "android")]
    return super::mobile::vpn::open(&app, "page", &url).await;
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|_| "Could not open your browser".to_owned())?;
        Ok(())
    }
}
#[tauri::command]
pub async fn check_update() -> Result<Value, String> {
    support::check().await.map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn install_update(app: tauri::AppHandle, tag: String) -> Result<(), String> {
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("updates");
    let path = support::download(&tag, &dir)
        .await
        .map_err(|_| "Download or verification failed. Check for updates again.".to_string())?;
    #[cfg(target_os = "android")]
    return super::mobile::vpn::open(&app, "apk", path.to_str().ok_or("Invalid path")?).await;
    #[cfg(not(target_os = "android"))]
    {
        let status = tauri::async_runtime::spawn_blocking(move || {
            std::process::Command::new("/usr/bin/pkexec")
                .args(["/usr/bin/pacman", "-U", "--noconfirm"])
                .arg(path)
                .status()
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|_| "Install polkit or use the Releases page.".to_owned())?;
        if !status.success() {
            return Err("Installation cancelled or failed.".into());
        }
        Ok(())
    }
}
#[tauri::command]
pub async fn google_check() -> Result<[u16; 2], String> {
    let (client, _) = super::proxy_client()?;
    let mut codes = [0, 0];
    for (i, url) in [
        "https://www.google.com/generate_204",
        "https://gemini.google.com/",
    ]
    .iter()
    .enumerate()
    {
        if let Ok(resp) = client
            .get(*url)
            .timeout(std::time::Duration::from_secs(12))
            .send()
            .await
        {
            codes[i] = resp.status().as_u16();
        }
    }
    Ok(codes)
}
