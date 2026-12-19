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
