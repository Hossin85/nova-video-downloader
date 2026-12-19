//! `analyze_url` — run yt-dlp -J and parse the payload.
//!
//! Speed layers, fastest first:
//! 1. in-memory cache (instant)
//! 2. on-disk cache (survives restarts, instant)
//! 3. in-flight de-duplication: the clipboard pre-fetch and the user's click
//!    on the same link share ONE yt-dlp process instead of running two
//! 4. a tuned yt-dlp invocation with a persistent cache folder
//!
//! `quick_preview` additionally returns the title/thumbnail of a YouTube link
//! in a few hundred milliseconds, while the full format list is still loading.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use nova_core::extractor::{parse_video_info, VideoInfo};
use serde::{Deserialize, Serialize};

use super::error::{CmdErr, CmdResult};
use crate::state::AppState;

const ANALYSIS_TIMEOUT_SECS: u64 = 60;
/// How long an analysis stays valid (signed stream URLs live for hours, and
/// the download path re-extracts through yt-dlp when one has expired).
const CACHE_TTL: Duration = Duration::from_secs(30 * 60);
/// Upper bound on cached entries (oldest entries are evicted).
const CACHE_MAX: usize = 64;

struct CacheEntry {
    at: Instant,
    info: VideoInfo,
}

fn cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// One async lock per URL being analyzed right now.
fn inflight() -> &'static Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>> {
    static INFLIGHT: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    INFLIGHT.get_or_init(|| Mutex::new(HashMap::new()))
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

// ── on-disk cache ───────────────────────────────────────────────────────

#[derive(Serialize, Deserialize)]
struct DiskEntry {
    /// unix seconds when the analysis was made
    at: u64,
    /// the normalized URL (guards against a hash collision)
    url: String,
    info: VideoInfo,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn disk_path(dir: &Path, url: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(url.as_bytes());
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    dir.join(format!("analysis-{hex}.json"))
}

fn disk_get(dir: &Path, url: &str) -> Option<VideoInfo> {
    let raw = std::fs::read(disk_path(dir, url)).ok()?;
    let entry: DiskEntry = serde_json::from_slice(&raw).ok()?;
    if entry.url != url || now_secs().saturating_sub(entry.at) > CACHE_TTL.as_secs() {
        let _ = std::fs::remove_file(disk_path(dir, url));
        return None;
    }
    Some(entry.info)
}

fn disk_put(dir: &Path, url: &str, info: &VideoInfo) {
    let entry = DiskEntry { at: now_secs(), url: url.to_string(), info: info.clone() };
    let Ok(bytes) = serde_json::to_vec(&entry) else { return };
    let path = disk_path(dir, url);
    // write-then-rename so a crash never leaves a half-written cache file
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Delete expired cache files and keep at most [`CACHE_MAX`] of the newest.
pub fn prune_disk_cache(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.starts_with("analysis-") && (n.ends_with(".json") || n.ends_with(".tmp"))
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (i, (mtime, path)) in files.iter().enumerate() {
        let expired = mtime.elapsed().map(|d| d > CACHE_TTL).unwrap_or(false);
        if expired || i >= CACHE_MAX {
            let _ = std::fs::remove_file(path);
        }
    }
}

async fn analyze_cached(state: &AppState, clean: &str) -> CmdResult<VideoInfo> {
    if let Some(hit) = cache_get(clean) {
        tracing::info!("analysis cache hit (memory)");
        return Ok(hit);
    }
    let cache_dir = state.paths.cache_dir.clone();
    if let Some(hit) = disk_get(&cache_dir, clean) {
        tracing::info!("analysis cache hit (disk)");
        cache_put(clean.to_string(), &hit);
        return Ok(hit);
    }

    // De-duplicate concurrent analyses of the same link.
    let lock = {
        let mut map = inflight().lock().unwrap();
        map.entry(clean.to_string()).or_default().clone()
    };
    let _guard = lock.lock().await;
    let result = async {
        // Someone else may have finished while we waited for the lock.
        if let Some(hit) = cache_get(clean) {
            return Ok(hit);
        }
        let info = analyze_fresh(state, clean).await?;
        cache_put(clean.to_string(), &info);
        disk_put(&cache_dir, clean, &info);
        Ok(info)
    }
    .await;
    {
        let mut map = inflight().lock().unwrap();
        // Drop the entry once nobody else is queued on it.
        if map.get(clean).map(|l| Arc::strong_count(l) <= 2).unwrap_or(false) {
            map.remove(clean);
        }
    }
    result
}

async fn analyze_fresh(state: &AppState, clean: &str) -> CmdResult<VideoInfo> {
    let settings = state.settings_snapshot();
    let engine = crate::system::engines::find_engine(&settings, &state.paths, "yt-dlp")
        .ok_or_else(|| CmdErr {
            code: "engine_missing".into(),
            message: "yt-dlp was not found — open Settings → Engines to install it".into(),
        })?;

    tracing::info!("analyzing {}", &clean[..clean.len().min(120)]);
    let started = Instant::now();

    let json_text = crate::downloader::ytdlp::analyze_with_ytdlp(
        &engine,
        clean,
        ANALYSIS_TIMEOUT_SECS,
        crate::system::engines::find_js_runtime(&settings, &state.paths).as_deref(),
        Some(&state.paths.cache_dir.join("yt-dlp")),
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
        "analyzed in {} ms: {} formats, best height {:?}",
        started.elapsed().as_millis(),
        info.formats.len(),
        info.best_height
    );
    Ok(info)
}

#[tauri::command]
pub async fn analyze_url(
    state: tauri::State<'_, AppState>,
    url: String,
) -> CmdResult<VideoInfo> {
    let clean = nova_core::security::url::normalize_url(&url)?;
    analyze_cached(&state, &clean).await
}

/// Warm the cache for a link (clipboard pre-fetch). Never reports errors —
/// a failed pre-fetch must not bother the user; the real click retries.
#[tauri::command]
pub async fn prefetch_analysis(state: tauri::State<'_, AppState>, url: String) -> CmdResult<bool> {
    if !state.settings_snapshot().prefetch_clipboard {
        return Ok(false);
    }
    let Ok(clean) = nova_core::security::url::normalize_url(&url) else {
        return Ok(false);
    };
    Ok(analyze_cached(&state, &clean).await.is_ok())
}

/// Title + thumbnail shown immediately while the format list loads.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickPreview {
    pub title: String,
    pub uploader: Option<String>,
    pub thumbnail: Option<String>,
}

/// Very fast metadata lookup via YouTube's public oEmbed endpoint. Returns
/// `None` for other sites or on any failure (the preview is best-effort).
#[tauri::command]
pub async fn quick_preview(url: String) -> CmdResult<Option<QuickPreview>> {
    let Ok(clean) = nova_core::security::url::normalize_url(&url) else {
        return Ok(None);
    };
    if !nova_core::downloader::args::is_throttled_host(&clean) || clean.contains("googlevideo.com")
    {
        return Ok(None);
    }
    let client = match reqwest::Client::builder()
        .user_agent("NOVA-Video-Downloader/1.1")
        .timeout(Duration::from_secs(5))
        .build()
    {
        Ok(c) => c,
        Err(_) => return Ok(None),
    };
    let resp = client
        .get("https://www.youtube.com/oembed")
        .query(&[("url", clean.as_str()), ("format", "json")])
        .send()
        .await;
    let Ok(resp) = resp else { return Ok(None) };
    if !resp.status().is_success() {
        return Ok(None);
    }
    let Ok(v) = resp.json::<serde_json::Value>().await else { return Ok(None) };
    let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    if title.is_empty() {
        return Ok(None);
    }
    Ok(Some(QuickPreview {
        title,
        uploader: v.get("author_name").and_then(|x| x.as_str()).map(String::from),
        thumbnail: v
            .get("thumbnail_url")
            .and_then(|x| x.as_str())
            .filter(|u| u.starts_with("https://"))
            .map(String::from),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> VideoInfo {
        let json = serde_json::json!({
            "id": "abc", "title": "T", "webpage_url": "https://example.com/v",
            "extractor_key": "Generic",
            "formats": [{
                "format_id": "18", "ext": "mp4", "vcodec": "avc1", "acodec": "mp4a",
                "height": 360, "protocol": "https", "url": "https://cdn.example.com/a.mp4"
            }]
        });
        parse_video_info(&json).unwrap()
    }

    #[test]
    fn disk_cache_roundtrip_and_ttl() {
        let dir = std::env::temp_dir().join(format!("nova-cache-test-{}", now_secs()));
        std::fs::create_dir_all(&dir).unwrap();
        let info = sample();
        disk_put(&dir, "https://example.com/v", &info);
        let hit = disk_get(&dir, "https://example.com/v").expect("fresh entry is returned");
        assert_eq!(hit.title, "T");
        assert_eq!(hit.formats.len(), 1);
        assert!(disk_get(&dir, "https://example.com/other").is_none());

        // an expired entry is rejected and removed
        let stale = DiskEntry { at: 1, url: "https://example.com/old".into(), info };
        std::fs::write(disk_path(&dir, "https://example.com/old"), serde_json::to_vec(&stale).unwrap())
            .unwrap();
        assert!(disk_get(&dir, "https://example.com/old").is_none());
        assert!(!disk_path(&dir, "https://example.com/old").exists());

        // a corrupt file is ignored, never a panic
        std::fs::write(disk_path(&dir, "https://example.com/bad"), b"{not json").unwrap();
        assert!(disk_get(&dir, "https://example.com/bad").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_keeps_the_newest_entries() {
        let dir = std::env::temp_dir().join(format!("nova-prune-test-{}", now_secs()));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..(CACHE_MAX + 5) {
            std::fs::write(dir.join(format!("analysis-{i:04}.json")), b"{}").unwrap();
        }
        std::fs::write(dir.join("keep.txt"), b"x").unwrap();
        prune_disk_cache(&dir);
        let n = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("analysis-"))
            .count();
        assert_eq!(n, CACHE_MAX);
        assert!(dir.join("keep.txt").exists(), "unrelated files are untouched");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
