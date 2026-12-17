use tauri_plugin_http::reqwest;

use crate::state::AppState;

#[tauri::command]
pub async fn host_refresh_config(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let url = state.mcp_host.build_url("/api/plugins/oap-platform/config/refresh").map_err(|e| e.to_string())?;
    let token = state.mcp_host.auth_token().to_string();

    reqwest::Client::new()
        .get(url)
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn host_auth_token(state: tauri::State<'_, AppState>) -> String {
    state.mcp_host.auth_token().to_string()
}
