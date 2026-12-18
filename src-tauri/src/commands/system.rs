//! System info, dialogs, file opening, clipboard access and update check.

use serde::Serialize;

use super::error::{CmdErr, CmdResult};
use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub app_name: String,
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub data_dir: String,
    pub temp_dir: String,
    pub logs_dir: String,
    pub db_path: String,
    pub db_size: u64,
    pub log_size: u64,
    pub log_tail: Vec<String>,
    pub disk_free: Option<u64>,
    pub download_dir: String,
}

#[tauri::command]
pub async fn system_info(state: tauri::State<'_, AppState>) -> CmdResult<SystemInfo> {
    let settings = state.settings_snapshot();
    let db_path = state.paths.db_path.display().to_string();
    let log_path = state.paths.logs_dir.join("nova.log");

    let disk_free = settings
        .default_dir
        .as_ref()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| state.paths.data_dir.clone());
    let disk_free = nova_core::utils::available_space(&disk_free).ok();

    Ok(SystemInfo {
        app_name: "NOVA Video Downloader".into(),
        app_version: app_version(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        data_dir: state.paths.data_dir.display().to_string(),
        temp_dir: state.paths.temp_dir.display().to_string(),
        logs_dir: state.paths.logs_dir.display().to_string(),
        db_path: db_path.clone(),
        db_size: crate::logging::file_size(std::path::Path::new(&db_path)),
        log_size: crate::logging::file_size(&log_path),
        log_tail: crate::logging::tail(&log_path, 60),
        disk_free,
        download_dir: settings.default_dir.unwrap_or_else(|| {
            state.paths.data_dir.join("downloads").display().to_string()
        }),
    })
}

fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Pick a folder via the native dialog (runs on a blocking thread).
#[tauri::command]
pub async fn choose_folder(
    app: tauri::AppHandle,
) -> CmdResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;

    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .blocking_pick_folder()
            .map(|p| p.to_string())
    })
    .await
    .map_err(|e| CmdErr::from(format!("dialog: {e}")))?;

    Ok(picked)
}

/// Reveal a file (or folder) in Explorer and select it.
#[tauri::command]
pub async fn open_file_location(path: String) -> CmdResult<bool> {
    // Basic sanity: must exist.
    let p = std::path::PathBuf::from(&path);
    if !p.exists() {
        return Err(CmdErr::from(nova_core::NovaError::NotFound(path)));
    }
    #[cfg(windows)]
    {
        // explorer /select,<path> — works for files and directories.
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", p.display()))
            .spawn()
            .map_err(|e| CmdErr::from(nova_core::NovaError::Io(e)))?;
    }
    #[cfg(not(windows))]
    {
        let target = if p.is_dir() { p } else { p.parent().map(|d| d.to_path_buf()).unwrap_or(p) };
        std::process::Command::new("xdg-open")
            .arg(target.display().to_string())
            .spawn()
            .map_err(|e| CmdErr::from(nova_core::NovaError::Io(e)))?;
    }
    Ok(true)
}

/// Open a file with its default player.
#[tauri::command]
pub async fn open_file(path: String) -> CmdResult<bool> {
    let p = std::path::PathBuf::from(&path);
    if !p.is_file() {
        return Err(CmdErr::from(nova_core::NovaError::NotFound(path)));
    }
    #[cfg(windows)]
    {
        // `cmd /c start` requires shell semantics; use `start` via ShellExecuteW
        // instead: the simplest safe equivalent is `explorer.exe <path>` which
        // opens the default association without a shell string.
        std::process::Command::new("explorer")
            .arg(p.display().to_string())
            .spawn()
            .map_err(|e| CmdErr::from(nova_core::NovaError::Io(e)))?;
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open")
            .arg(p.display().to_string())
            .spawn()
            .map_err(|e| CmdErr::from(nova_core::NovaError::Io(e)))?;
    }
    Ok(true)
}

/// Read the clipboard as text (paste button).
#[tauri::command]
pub async fn read_clipboard(app: tauri::AppHandle) -> CmdResult<Option<String>> {
    use tauri_plugin_clipboard_manager::ClipboardExt as _;
    match app.clipboard().read_text() {
        Ok(t) => Ok(Some(t)),
        Err(_) => Ok(None),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    pub current: String,
    pub latest: Option<String>,
    pub update_available: bool,
    pub url: Option<String>,
    pub error: Option<String>,
}

/// Default update endpoint: the official GitHub repository's latest release.
const DEFAULT_UPDATE_URL: &str =
    "https://api.github.com/repos/Hossin85/nova-video-downloader/releases/latest";

/// Check the configured update endpoint (GitHub API `releases/latest`).
/// Falls back to the published releases list when no release exists yet.
#[tauri::command]
pub async fn check_app_update(state: tauri::State<'_, AppState>) -> CmdResult<AppUpdateInfo> {
    let settings = state.settings_snapshot();
    let custom = settings
        .update_url
        .as_deref()
        .map(str::trim)
        .filter(|u| u.starts_with("https://"))
        .map(String::from);
    let url = custom.clone().unwrap_or_else(|| DEFAULT_UPDATE_URL.to_string());

    let client = reqwest::Client::builder()
        .user_agent("NOVA-Video-Downloader")
        .build()
        .map_err(|e| CmdErr::from(e.to_string()))?;

    let fetch = |target: String| {
        let client = client.clone();
        async move {
            client
                .get(&target)
                .header("Accept", "application/vnd.github+json")
                .timeout(std::time::Duration::from_secs(15))
                .send()
                .await
        }
    };

    let current = env!("CARGO_PKG_VERSION").to_string();
    let mut resp = match fetch(url.clone()).await {
        Ok(r) => r,
        Err(_) => {
            return Ok(AppUpdateInfo {
                current,
                latest: None,
                update_available: false,
                url: None,
                error: Some("network unreachable".into()),
            });
        }
    };

    // No release published yet (or a custom URL that 404s): try the releases
    // list of the official repository so the user still gets a real answer.
    if !resp.status().is_success() && resp.status() == reqwest::StatusCode::NOT_FOUND && custom.is_none() {
        let list_url = "https://api.github.com/repos/Hossin85/nova-video-downloader/releases?per_page=1";
        if let Ok(r2) = fetch(list_url.to_string()).await {
            if r2.status().is_success() {
                resp = r2;
            }
        }
    }

    if !resp.status().is_success() {
        let status = resp.status();
        let hint = if status == reqwest::StatusCode::FORBIDDEN {
            "HTTP 403 (GitHub API rate limit — try again later)".to_string()
        } else {
            format!("HTTP {status}")
        };
        return Ok(AppUpdateInfo {
            current,
            latest: None,
            update_available: false,
            url: None,
            error: Some(hint),
        });
    }

    let json: serde_json::Value = resp.json().await.unwrap_or(serde_json::Value::Null);
    // `releases/latest` returns an object; `releases` returns an array.
    let release = if json.is_array() {
        json.as_array().and_then(|a| a.first()).cloned().unwrap_or(serde_json::Value::Null)
    } else {
        json
    };
    let latest = release
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim_start_matches('v').to_string());
    let html_url = release
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(String::from)
        .or_else(|| {
            Some("https://github.com/Hossin85/nova-video-downloader/releases".into())
        });

    let update_available = latest
        .as_ref()
        .map(|l| version_gt(l, &current))
        .unwrap_or(false);

    Ok(AppUpdateInfo {
        current,
        latest,
        update_available,
        url: html_url,
        error: None,
    })
}

/// Minimal dotted-numeric semver comparison (`1.2.10` > `1.2.9`).
fn version_gt(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.split('.')
            .map(|p| p.trim().parse().unwrap_or(0))
            .collect()
    };
    let (a, b) = (parse(a), parse(b));
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}
