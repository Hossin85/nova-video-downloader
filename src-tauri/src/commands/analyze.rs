//! `analyze_url` — run yt-dlp -J and parse the payload.
//!
//! Results are cached in memory for a short time (re-analyzing the same link
//! is instant) and the network call is bounded by a shorter timeout so the UI
//! never hangs for minutes on a dead host.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use nova_core::extractor::{parse_video_info, VideoInfo};

use super::error::{CmdErr, CmdResult};
use crate::state::AppState;

const ANALYSIS_TIMEOUT_SECS: u64 = 60;
/// How long an analysis result stays valid in the in-memory cache.
const CACHE_TTL: Duration = Duration::from_secs(300);
/// Upper bound on cached entries (oldest entries are evicted).
const CACHE_MAX: usize = 48;

struct CacheEntry {
    at: Instant,
    info: VideoInfo,
}

fn cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_get(key: &str) -> Option<VideoInfo> {
    let mut guard = cache().lock().ok()?;
    let entry = guard.get(key)?;
    if entry.at.elapsed() > CACHE_TTL {
        guard.remove(key);
        return None;
    }
    Some(entry.info.clone())
}

fn cache_put(key: String, info: &VideoInfo) {
    let Ok(mut guard) = cache().lock() else { return };
    if guard.len() >= CACHE_MAX && !guard.contains_key(&key) {
        if let Some(oldest) = guard
            .iter()
            .min_by_key(|(_, e)| e.at)
            .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest);
        }
    }
    guard.insert(
        key,
        CacheEntry {
            at: Instant::now(),
            info: info.clone(),
        },
    );
}

#[tauri::command]
pub async fn analyze_url(
    state: tauri::State<'_, AppState>,
    url: String,
) -> CmdResult<VideoInfo> {
    let clean = nova_core::security::url::normalize_url(&url)?;

    if let Some(hit) = cache_get(&clean) {
        tracing::info!("analysis cache hit");
        return Ok(hit);
    }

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
    cache_put(clean, &info);
    Ok(info)
}
