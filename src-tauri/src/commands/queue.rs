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
pub async fn set_priority(
    state: tauri::State<'_, AppState>,
    id: String,
    priority: i64,
) -> CmdResult<bool> {
    Ok(state.manager.set_priority(&id, priority))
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

/// Resume every paused download (including downloads restored after a
/// power loss / crash).
#[tauri::command]
pub async fn queue_resume_paused(state: tauri::State<'_, AppState>) -> CmdResult<u32> {
    Ok(state.manager.resume_all_paused() as u32)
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
