//! Resolved application folders.

use std::path::PathBuf;

use serde::Serialize;

/// All important locations, computed once at startup.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPaths {
    /// `%APPDATA%/com.nova.videodownloader` (Windows) or equivalent.
    pub data_dir: PathBuf,
    /// Per-job scratch space: `data_dir/temp/<job-id>/`.
    pub temp_dir: PathBuf,
    pub logs_dir: PathBuf,
    /// Writable engines folder (`data_dir/engines`) — in-app engine updates
    /// land here and take priority over bundled binaries.
    pub engines_dir: PathBuf,
    /// Power-loss-safe per-job resume checkpoints (`data_dir/resume`).
    pub resume_dir: PathBuf,
    /// Browser integration components: extensions, native host, manifests and
    /// the loopback bridge descriptor (`data_dir/browser`).
    pub browser_dir: PathBuf,
    /// Persistent caches: analysis results and yt-dlp's solved-player cache.
    pub cache_dir: PathBuf,
    pub db_path: PathBuf,
    /// `binaries/` next to the installed EXE (or inside resources) — read-only
    /// engines shipped with the installer.
    pub bundled_binaries: Option<PathBuf>,
}

pub fn resolve(app: &tauri::AppHandle) -> Result<AppPaths, String> {
    use tauri::Manager;

    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app data dir: {e}"))?;

    let temp_dir = data_dir.join("temp");
    let logs_dir = data_dir.join("logs");
    let engines_dir = data_dir.join("engines");
    let resume_dir = data_dir.join("resume");
    let browser_dir = data_dir.join("browser");
    let cache_dir = data_dir.join("cache");
    let db_path = data_dir.join("nova.db");

    // Engines shipped with the installer.
    let mut bundled_binaries = None;
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("binaries");
            if candidate.is_dir() {
                bundled_binaries = Some(candidate);
            }
        }
    }
    if bundled_binaries.is_none() {
        if let Ok(res) = app.path().resource_dir() {
            let candidate = res.join("binaries");
            if candidate.is_dir() {
                bundled_binaries = Some(candidate);
            }
        }
    }

    for dir in [&data_dir, &temp_dir, &logs_dir, &engines_dir, &resume_dir, &browser_dir, &cache_dir] {
        std::fs::create_dir_all(dir).map_err(|e| format!("create_dir_all {dir:?}: {e}"))?;
    }

    Ok(AppPaths {
        data_dir,
        temp_dir,
        logs_dir,
        engines_dir,
        resume_dir,
        browser_dir,
        cache_dir,
        db_path,
        bundled_binaries,
    })
}
