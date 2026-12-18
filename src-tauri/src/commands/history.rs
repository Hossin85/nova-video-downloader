//! History commands: search / filter / delete / clear.

use nova_core::database::repo::{self, SortOrder};
use tauri::Emitter;

use super::downloads::DownloadView;
use super::error::{CmdErr, CmdResult};
use crate::state::AppState;

#[tauri::command]
pub async fn get_history(
    state: tauri::State<'_, AppState>,
    query: Option<String>,
    status: Option<String>,
    sort: Option<String>,
    offset: Option<u32>,
    limit: Option<u32>,
) -> CmdResult<Vec<DownloadView>> {
    let st = status.as_deref().and_then(nova_core::database::repo::DownloadStatus::parse);
    let sort = match sort.as_deref() {
        Some("oldest") => SortOrder::Oldest,
        Some("name") => SortOrder::NameAsc,
        Some("size") => SortOrder::SizeDesc,
        _ => SortOrder::Newest,
    };
    let conn = state.db.conn();
    let records = repo::list_downloads(
        &conn,
        st,
        query.as_deref(),
        sort,
        limit.unwrap_or(200),
        offset.unwrap_or(0),
    )?;
    Ok(records
        .into_iter()
        .map(|record| DownloadView { record, live: None })
        .collect())
}

#[tauri::command]
pub async fn history_counts(state: tauri::State<'_, AppState>) -> CmdResult<Vec<(String, i64)>> {
    let conn = state.db.conn();
    Ok(repo::counts_by_status(&conn)?)
}

#[tauri::command]
pub async fn delete_history_record(
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
    id: String,
    delete_file: bool,
) -> CmdResult<bool> {
    let conn = state.db.conn();
    let record = repo::get_download(&conn, &id)?
        .ok_or_else(|| CmdErr::from(nova_core::NovaError::NotFound(id.clone())))?;
    repo::delete_download(&conn, &id)?;
    drop(conn);

    if delete_file {
        if let Some(p) = record.out_path.as_ref() {
            let _ = std::fs::remove_file(p);
        }
    }
    let _ = app.emit("nova://dl", serde_json::json!({
        "type": "removed",
        "id": id,
    }));
    Ok(true)
}

#[tauri::command]
pub async fn clear_history(state: tauri::State<'_, AppState>) -> CmdResult<bool> {
    let conn = state.db.conn();
    repo::clear_all(&conn)?;
    Ok(true)
}
