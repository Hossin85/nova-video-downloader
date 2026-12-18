//! Settings commands.

use serde_json::Value;
use tauri::AppHandle;

use nova_core::settings::Settings;

use super::error::{CmdErr, CmdResult};
use crate::state::AppState;

#[tauri::command]
pub async fn get_settings(state: tauri::State<'_, AppState>) -> CmdResult<Settings> {
    Ok(state.settings_snapshot())
}

#[tauri::command]
pub async fn update_settings(
    state: tauri::State<'_, AppState>,
    _app: AppHandle,
    patch: Value,
) -> CmdResult<Settings> {
    // Max concurrency first so the manager picks it up.
    let new_max = patch.get("maxConcurrentDownloads").and_then(|v| v.as_u64());
    let autostart = patch.get("autostart").and_then(|v| v.as_bool());

    {
        let mut s = state.settings.write().unwrap();
        s.apply_patch(&patch).map_err(CmdErr::from)?;
        s.save(&state.kv).map_err(CmdErr::from)?;
    }

    if let Some(n) = new_max {
        state.manager.set_max_active(n as u32);
    }
    // Apply speed-limit changes to downloads already running.
    state
        .manager
        .set_speed_limit_kbps(state.settings_snapshot().max_speed_kbps);

    if let Some(enable) = autostart {
        use tauri_plugin_autostart::ManagerExt as _;
        let auto = _app.autolaunch();
        match enable {
            true => {
                let _ = auto.enable();
            }
            false => {
                let _ = auto.disable();
            }
        }
    }

    Ok(state.settings_snapshot())
}
