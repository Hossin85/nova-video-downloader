//! `analyze_url` — run yt-dlp -J and parse the payload.

use nova_core::extractor::{parse_video_info, VideoInfo};

use super::error::{CmdErr, CmdResult};
use crate::state::AppState;

const ANALYSIS_TIMEOUT_SECS: u64 = 120;

#[tauri::command]
pub async fn analyze_url(
    state: tauri::State<'_, AppState>,
    url: String,
) -> CmdResult<VideoInfo> {
    let clean = nova_core::security::url::normalize_url(&url)?;

    let settings = state.settings_snapshot();
    let engine = crate::system::engines::find_engine(&settings, &state.paths, "yt-dlp")
        .ok_or_else(|| CmdErr {
            code: "engine_missing".into(),
            message: "yt-dlp was not found — open Settings → Engines to install it".into(),
        })?;

    tracing::info!("analyzing {}", &clean[..clean.len().min(120)]);

    let json_text = crate::downloader::ytdlp::analyze_with_ytdlp(
        &engine,
        &clean,
        ANALYSIS_TIMEOUT_SECS,
        crate::system::engines::find_js_runtime(&settings, &state.paths).as_deref(),
    )
    .await
    .map_err(CmdErr::from)?;

    let value: serde_json::Value =
        serde_json::from_str(&json_text).map_err(|e| CmdErr::from(nova_core::NovaError::Json(e)))?;

    // yt-dlp wraps playlist errors differently; a bare non-object result is
    // an unsupported URL in practice.
    if !value.is_object() {
        return Err(CmdErr::from(nova_core::NovaError::UnsupportedUrl));
    }

    let info = parse_video_info(&value).map_err(CmdErr::from)?;
    if info.formats.is_empty() {
        return Err(CmdErr {
            code: "no_formats".into(),
            message: "no downloadable formats were found for this link".into(),
        });
    }
    tracing::info!(
        "analyzed: {} formats, best height {:?}",
        info.formats.len(),
        info.best_height
    );
    Ok(info)
}
