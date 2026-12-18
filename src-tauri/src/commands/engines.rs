//! Engine management commands: info + in-app updates.

use serde::Serialize;

use super::error::CmdResult;
use crate::state::AppState;

#[tauri::command]
pub async fn engines_info(state: tauri::State<'_, AppState>) -> CmdResult<Vec<crate::system::engines::EngineInfo>> {
    let settings = state.settings_snapshot();
    Ok(crate::system::engines::engines_info(&settings, &state.paths).await)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOutcome {
    pub name: String,
    pub ok: bool,
    pub message: String,
    pub version: Option<String>,
}

#[tauri::command]
pub async fn update_engine(
    state: tauri::State<'_, AppState>,
    name: String,
) -> CmdResult<UpdateOutcome> {
    let settings = state.settings_snapshot();
    let result = match name.as_str() {
        "yt-dlp" => crate::system::engines::update_ytdlp(&settings, &state.paths).await,
        "ffmpeg" => crate::system::engines::update_ffmpeg(&settings, &state.paths).await,
        other => {
            return Err(super::error::CmdErr::from(format!("unknown engine: {other}")));
        }
    };
    // remember the version snapshot
    if result.ok {
        if let Some(v) = result.version.as_deref() {
            let _ = state.kv.upsert_engine(&result.name, v, "");
        }
    }
    Ok(UpdateOutcome {
        name: result.name,
        ok: result.ok,
        message: result.message,
        version: result.version,
    })
}
