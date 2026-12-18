//! Queue controls: move up/down, pause/resume queue, start/cancel all.

use super::error::CmdResult;
use crate::state::AppState;

#[tauri::command]
pub async fn queue_move(
    state: tauri::State<'_, AppState>,
    id: String,
    direction: String,
) -> CmdResult<bool> {
    Ok(state.manager.move_in_queue(&id, direction == "up"))
}

#[tauri::command]
pub async fn queue_pause_all(state: tauri::State<'_, AppState>) -> CmdResult<bool> {
    state.manager.pause_queue();
    Ok(true)
}

#[tauri::command]
pub async fn queue_resume_all(state: tauri::State<'_, AppState>) -> CmdResult<bool> {
    state.manager.resume_queue();
    Ok(true)
}

#[tauri::command]
pub async fn queue_cancel_all(state: tauri::State<'_, AppState>) -> CmdResult<bool> {
    state.manager.cancel_all();
    Ok(true)
}

#[tauri::command]
pub async fn queue_start_all(state: tauri::State<'_, AppState>) -> CmdResult<bool> {
    state.manager.resume_queue();
    state.manager.tick();
    Ok(true)
}
