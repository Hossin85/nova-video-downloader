//! Download CRUD commands: create / list / pause / resume / cancel / retry /
//! remove / resolve conflict.

use serde::{Deserialize, Serialize};

use nova_core::database::repo::{self, DownloadRecord, DownloadStatus, SortOrder};
use nova_core::downloader::plan::Engine;
use nova_core::formats::{custom_selector, QualityPreset};
use nova_core::security::url::normalize_url;
use nova_core::utils;

use super::error::{CmdErr, CmdResult};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateOptions {
    pub url: String,
    pub title: String,
    pub uploader: Option<String>,
    pub source_site: Option<String>,
    pub thumbnail: Option<String>,
    pub webpage_url: Option<String>,
    /// `best` | `4320` | … | `audio` | `custom`
    pub quality: String,
    pub video_format_id: Option<String>,
    pub audio_format_id: Option<String>,
    /// `original` | `mp4` | `mkv` | `webm`
    pub container: Option<String>,
    pub audio_lang: Option<String>,
    /// `none` | `embed` | `file`
    pub subtitle_mode: Option<String>,
    /// metadata of the selected format (from the analysis result)
    pub format_url: Option<String>,
    pub format_ext: Option<String>,
    pub format_protocol: Option<String>,
    pub format_has_audio: Option<bool>,
    pub format_has_video: Option<bool>,
    pub format_is_manifest: Option<bool>,
    pub out_dir: Option<String>,
}

/// Record plus live progress overlay for rendering.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadView {
    #[serde(flatten)]
    pub record: DownloadRecord,
    pub live: Option<crate::downloader::manager::LiveProgress>,
}

fn quality_label(quality: &str) -> String {
    match quality {
        "best" => "Best Available".into(),
        "audio" => "Audio".into(),
        "custom" => "Custom".into(),
        h => nova_core::formats::height_label(h.parse::<u32>().unwrap_or(0)),
    }
}

#[tauri::command]
pub async fn create_download(
    state: tauri::State<'_, AppState>,
    options: CreateOptions,
) -> CmdResult<DownloadView> {
    let url = normalize_url(&options.url)?;
    let settings = state.settings_snapshot();

    // Selector: preset chain or custom format-id pair (validated).
    let selector = if options.quality == "custom" {
        let vid = options
            .video_format_id
            .clone()
            .ok_or_else(|| CmdErr::from("custom quality requires a video format id"))?;
        custom_selector(&vid, options.audio_format_id.as_deref())?
    } else {
        let preset = QualityPreset::parse(&options.quality)
            .ok_or_else(|| CmdErr::from(format!("unknown quality preset: {}", options.quality)))?;
        preset.ytdlp_selector()
    };

    let is_native_candidate = options.quality == "custom"
        && options.audio_format_id.is_none()
        && options.format_url.as_deref().map(|u| u.starts_with("http")).unwrap_or(false)
        && options.format_has_audio.unwrap_or(false)
        && options.format_has_video.unwrap_or(false)
        && !options.format_is_manifest.unwrap_or(false)
        && options
            .format_protocol
            .as_deref()
            .map(|p| p == "https" || p == "http")
            .unwrap_or(false)
        && nova_core::security::url::is_direct_media_url(options.format_url.as_deref().unwrap_or(""));
    let engine = if is_native_candidate { Engine::NativeHttp } else { Engine::YtDlp };

    let container = options
        .container
        .clone()
        .filter(|c| !c.is_empty() && c != "original")
        .or_else(|| {
            let pref = settings.preferred_format.clone();
            (pref != "original").then_some(pref)
        });

    let id = utils::new_id();
    let temp_dir = state.paths.temp_dir.join(&id);
    std::fs::create_dir_all(&temp_dir)?;

    let ext = options.format_ext.clone().unwrap_or_else(|| {
        container.clone().unwrap_or_else(|| {
            if options.quality == "audio" { "m4a".into() } else { "mp4".into() }
        })
    });

    let record = DownloadRecord {
        id: id.clone(),
        webpage_url: url,
        download_url: if engine == Engine::NativeHttp {
            options.format_url.clone()
        } else {
            None
        },
        title: options.title.clone(),
        uploader: options.uploader.clone(),
        source_site: options.source_site.clone(),
        thumbnail: options.thumbnail.clone(),
        quality_label: Some(quality_label(&options.quality)),
        format_selector: Some(selector),
        format_id: options.video_format_id.clone(),
        container,
        ext: Some(ext.clone()),
        engine: if engine == Engine::NativeHttp { "native".into() } else { "ytdlp".into() },
        filename: None,
        out_dir: options.out_dir.clone(),
        out_path: None,
        temp_dir: Some(temp_dir.display().to_string()),
        total_bytes: None,
        downloaded_bytes: 0,
        status: DownloadStatus::Queued,
        error: None,
        error_code: None,
        priority: 0,
        queue_pos: 0,
        subtitle_mode: options
            .subtitle_mode
            .clone()
            .unwrap_or_else(|| settings.subtitle_mode.clone()),
        audio_lang: options.audio_lang.clone(),
        etag: None,
        last_modified: None,
        created_at: utils::now_iso(),
        updated_at: utils::now_iso(),
        completed_at: None,
    };

    {
        let conn = state.db.conn();
        repo::insert_download(&conn, &record)?;
    }
    state.manager.enqueue(&id);
    Ok(DownloadView { record, live: None })
}

#[tauri::command]
pub async fn list_downloads(
    state: tauri::State<'_, AppState>,
    status: Option<String>,
    query: Option<String>,
    sort: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> CmdResult<Vec<DownloadView>> {
    let st = status.as_deref().and_then(DownloadStatus::parse);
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
    let mut out = Vec::with_capacity(records.len());
    for r in records {
        let live = state.manager.get_live(&r.id);
        out.push(DownloadView { record: r, live });
    }
    Ok(out)
}

#[tauri::command]
pub async fn get_download(
    state: tauri::State<'_, AppState>,
    id: String,
) -> CmdResult<DownloadView> {
    let conn = state.db.conn();
    let record = repo::get_download(&conn, &id)?
        .ok_or_else(|| CmdErr::from(nova_core::NovaError::NotFound(id.clone())))?;
    let live = state.manager.get_live(&id);
    Ok(DownloadView { record, live })
}

#[tauri::command]
pub async fn pause_download(state: tauri::State<'_, AppState>, id: String) -> CmdResult<bool> {
    Ok(state.manager.pause(&id))
}

#[tauri::command]
pub async fn resume_download(state: tauri::State<'_, AppState>, id: String) -> CmdResult<bool> {
    Ok(state.manager.resume(&id))
}

#[tauri::command]
pub async fn cancel_download(state: tauri::State<'_, AppState>, id: String) -> CmdResult<bool> {
    Ok(state.manager.cancel(&id))
}

#[tauri::command]
pub async fn retry_download(state: tauri::State<'_, AppState>, id: String) -> CmdResult<bool> {
    Ok(state.manager.retry(&id))
}

#[tauri::command]
pub async fn remove_download(
    state: tauri::State<'_, AppState>,
    id: String,
    delete_file: bool,
) -> CmdResult<bool> {
    Ok(state.manager.remove(&id, delete_file))
}

#[tauri::command]
pub async fn resolve_filename_conflict(
    state: tauri::State<'_, AppState>,
    id: String,
    choice: String,
) -> CmdResult<bool> {
    use crate::downloader::manager::ConflictChoice;
    let c = match choice.as_str() {
        "rename" => ConflictChoice::Rename,
        "overwrite" => ConflictChoice::Overwrite,
        "skip" => ConflictChoice::Skip,
        other => return Err(CmdErr::from(format!("unknown conflict choice: {other}"))),
    };
    Ok(state.manager.resolve_conflict(&id, c))
}
