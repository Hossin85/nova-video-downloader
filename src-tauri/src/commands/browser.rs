//! Tauri commands for the browser integration: status, install/repair/
//! reinstall, connection check, extension update check, folder/store opening
//! and the capture window decisions.

use serde::Serialize;

use nova_core::database::repo;

use super::downloads::{create_browser_download, BrowserDownloadOptions, DownloadView};
use super::error::{CmdErr, CmdResult};
use crate::browser::{
    BrowserIntegrationStatus, BrowserKind, BrowserOpenResult, BrowserSetupReport,
    BrowserUpdateReport, CaptureView, SetupAllResult, SetupMode,
};
use crate::state::AppState;

fn kind_of(s: &str) -> CmdResult<BrowserKind> {
    BrowserKind::parse(s).ok_or_else(|| CmdErr {
        code: "invalid_browser".into(),
        message: format!("unknown browser: {s}"),
    })
}

fn mode_of(s: Option<&str>) -> SetupMode {
    s.and_then(SetupMode::parse).unwrap_or(SetupMode::Repair)
}

#[tauri::command]
pub async fn browser_status(
    state: tauri::State<'_, AppState>,
) -> CmdResult<Vec<BrowserIntegrationStatus>> {
    Ok(state.browser.statuses())
}

#[tauri::command]
pub async fn browser_last_setup(
    state: tauri::State<'_, AppState>,
) -> CmdResult<Option<SetupAllResult>> {
    Ok(state.browser.last_setup())
}

/// Fresh status for one browser ("connection check" + diagnostics).
#[tauri::command]
pub async fn browser_check_connection(
    state: tauri::State<'_, AppState>,
    browser: String,
) -> CmdResult<BrowserIntegrationStatus> {
    let kind = kind_of(&browser)?;
    Ok(state.browser.status(kind))
}

/// Install or repair the integration for one browser (prepares the shared
/// host, that browser's extension folder, manifest and registration).
#[tauri::command]
pub async fn browser_setup(
    state: tauri::State<'_, AppState>,
    browser: String,
    mode: Option<String>,
) -> CmdResult<BrowserSetupReport> {
    let kind = kind_of(&browser)?;
    let mode = mode.as_deref().and_then(SetupMode::parse).unwrap_or(SetupMode::Install);
    Ok(state.browser.setup_one(kind, mode))
}

/// Repair (`mode = "repair"`, default) or fully reinstall (`"reinstall"`) the
/// connection components for all four browsers. Each browser gets an
/// independent success/failure report.
#[tauri::command]
pub async fn browser_setup_all(
    state: tauri::State<'_, AppState>,
    mode: Option<String>,
) -> CmdResult<SetupAllResult> {
    Ok(state.browser.setup_all(mode_of(mode.as_deref())))
}

/// Re-sync prepared extension files with this app version and report which
/// browsers still run an older extension (needs a reload).
#[tauri::command]
pub async fn browser_check_updates(
    state: tauri::State<'_, AppState>,
) -> CmdResult<BrowserUpdateReport> {
    Ok(state.browser.check_updates())
}

/// Open the prepared extension folder (default), the native host folder or
/// the manifest folder in Explorer.
#[tauri::command]
pub async fn browser_open_folder(
    state: tauri::State<'_, AppState>,
    browser: String,
    which: Option<String>,
) -> CmdResult<String> {
    let kind = kind_of(&browser)?;
    state
        .browser
        .open_folder(kind, which.as_deref().unwrap_or("extension"))
        .map_err(CmdErr::from)
}

/// "Install extension" button: opens the store page when the extension is
/// published, otherwise opens the prepared project extension folder.
#[tauri::command]
pub async fn browser_open_store(
    state: tauri::State<'_, AppState>,
    browser: String,
) -> CmdResult<BrowserOpenResult> {
    let kind = kind_of(&browser)?;
    state.browser.open_store_or_folder(kind).map_err(CmdErr::from)
}

/// Copy the extension folder path (or host / manifest folder) to the
/// clipboard and return it.
#[tauri::command]
pub async fn browser_copy_path(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    browser: String,
    which: Option<String>,
) -> CmdResult<String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    let kind = kind_of(&browser)?;
    let path = match which.as_deref().unwrap_or("extension") {
        "host" => state.browser.host_dir(),
        "manifest" => state.browser.manifest_dir(kind),
        _ => state.browser.extension_dir(kind),
    };
    let text = path.display().to_string();
    app.clipboard()
        .write_text(text.clone())
        .map_err(|e| CmdErr::from(format!("clipboard: {e}")))?;
    Ok(text)
}

/// Remove the prepared extension folder and registration for one browser.
#[tauri::command]
pub async fn browser_remove(
    state: tauri::State<'_, AppState>,
    browser: String,
) -> CmdResult<BrowserSetupReport> {
    let kind = kind_of(&browser)?;
    Ok(state.browser.remove_browser(kind))
}

// ───────────────────────────── capture window ───────────────────────────────

/// A capture request still waiting for the user (used by the frontend after a
/// reload so an event emitted before listeners were ready is not lost).
#[tauri::command]
pub async fn browser_pending_capture(
    state: tauri::State<'_, AppState>,
) -> CmdResult<Option<CaptureView>> {
    Ok(state.browser.bridge().first_pending())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureProbe {
    pub size: Option<u64>,
    pub mime: Option<String>,
    pub filename: Option<String>,
    pub accepts_ranges: bool,
    pub final_url: Option<String>,
    pub status: Option<u16>,
    pub error: Option<String>,
}

fn header_value(map: &reqwest::header::HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    map.get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Percent-decode an RFC 5987 `filename*` value (UTF-8).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn sanitize_filename(raw: &str) -> Option<String> {
    let no_path = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('"')
        .trim();
    let cleaned: String = no_path.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim().trim_matches('.').trim().to_string();
    if cleaned.is_empty() || cleaned.len() > 200 || cleaned == "." || cleaned == ".." {
        return None;
    }
    Some(cleaned)
}

/// Extract a filename from a `Content-Disposition` header.
pub fn parse_content_disposition_filename(header: &str) -> Option<String> {
    let lower = header.to_ascii_lowercase();
    // RFC 5987 `filename*=UTF-8''name.ext` takes precedence.
    if let Some(pos) = lower.find("filename*=") {
        let rest = &header[pos + "filename*=".len()..];
        let value = rest.split(';').next().unwrap_or("").trim().trim_matches('"');
        let encoded = match value.match_indices('\'').nth(1) {
            Some((idx, _)) => &value[idx + 1..],
            None => value,
        };
        if let Some(name) = sanitize_filename(&percent_decode(encoded)) {
            return Some(name);
        }
    }
    if let Some(pos) = lower.find("filename=") {
        // Make sure this is not the tail of "filename*=".
        if pos == 0 || lower.as_bytes()[pos - 1] != b'*' {
            let rest = header[pos + "filename=".len()..].trim();
            let value = if let Some(stripped) = rest.strip_prefix('"') {
                // Quoted value: up to the closing quote (honouring backslash escapes).
                let mut out = String::new();
                let mut chars = stripped.chars();
                while let Some(c) = chars.next() {
                    if c == '\\' {
                        if let Some(n) = chars.next() {
                            out.push(n);
                        }
                    } else if c == '"' {
                        break;
                    } else {
                        out.push(c);
                    }
                }
                out
            } else {
                rest.split(';').next().unwrap_or("").trim().to_string()
            };
            if let Some(name) = sanitize_filename(&value) {
                return Some(name);
            }
        }
    }
    None
}

/// Probe the captured URL with a 1-byte ranged GET using the captured browser
/// session headers, to fill the capture window with the real size, MIME type
/// and server-suggested filename. Read-only; never blocks starting the
/// download if the server does not answer.
#[tauri::command]
pub async fn browser_probe_capture(
    state: tauri::State<'_, AppState>,
    request_id: String,
) -> CmdResult<CaptureProbe> {
    use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT_ENCODING, RANGE};

    let Some(req) = state.browser.bridge().get_request(&request_id) else {
        return Err(CmdErr {
            code: "capture_expired".into(),
            message: "capture request expired or already handled".into(),
        });
    };
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(8))
        .timeout(std::time::Duration::from_secs(18))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .map_err(|e| CmdErr::from(format!("http client: {e}")))?;
    let mut headers = HeaderMap::new();
    let mut add = |name: &str, value: &str| {
        if value.is_empty() {
            return;
        }
        if let (Ok(n), Ok(v)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            headers.insert(n, v);
        }
    };
    add("User-Agent", &req.user_agent);
    add("Referer", &req.referer);
    add("Cookie", &req.cookies);
    add("Accept", "*/*");
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    headers.insert(RANGE, HeaderValue::from_static("bytes=0-0"));

    let resp = match client.get(&req.url).headers(headers).send().await {
        Ok(r) => r,
        Err(e) => {
            return Ok(CaptureProbe {
                size: None,
                mime: None,
                filename: None,
                accepts_ranges: false,
                final_url: None,
                status: None,
                error: Some(e.to_string()),
            });
        }
    };
    let status = resp.status();
    let code = status.as_u16();
    let final_url = resp.url().to_string();
    let content_range = header_value(resp.headers(), reqwest::header::CONTENT_RANGE);
    let content_length = header_value(resp.headers(), reqwest::header::CONTENT_LENGTH);
    let accept_ranges_hdr = header_value(resp.headers(), reqwest::header::ACCEPT_RANGES);
    let content_type = header_value(resp.headers(), reqwest::header::CONTENT_TYPE);
    let content_disposition = header_value(resp.headers(), reqwest::header::CONTENT_DISPOSITION);
    // Dropping the response here closes the connection without reading the body.
    drop(resp);

    let mut size: Option<u64> = None;
    let mut accepts_ranges = false;
    if code == 206 {
        accepts_ranges = true;
        if let Some(cr) = content_range {
            if let Some((_, total)) = cr.rsplit_once('/') {
                size = total.trim().parse::<u64>().ok();
            }
        }
    } else if code == 200 {
        size = content_length.and_then(|v| v.parse::<u64>().ok());
        accepts_ranges = accept_ranges_hdr
            .map(|v| v.to_ascii_lowercase().contains("bytes"))
            .unwrap_or(false);
    }

    let mime = content_type
        .map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty());
    let mut filename = content_disposition.and_then(|v| parse_content_disposition_filename(&v));
    if filename.is_none() {
        if let Ok(u) = reqwest::Url::parse(&final_url) {
            if let Some(seg) = u.path_segments().and_then(|mut s| s.next_back()) {
                let decoded = percent_decode(seg);
                if decoded.contains('.') {
                    filename = sanitize_filename(&decoded);
                }
            }
        }
    }
    let error = if status.is_success() {
        None
    } else {
        Some(format!("HTTP {code}"))
    };
    Ok(CaptureProbe {
        size,
        mime,
        filename,
        accepts_ranges,
        final_url: Some(final_url),
        status: Some(code),
        error,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserCaptureResult {
    pub request_id: String,
    pub action: String,
    pub download: Option<DownloadView>,
    pub duplicate: bool,
}

fn non_empty(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// Resolve the capture window:
/// * `action = "app"` – create the download through the existing engine and
///   only then tell the extension to suppress its own browser download. If
///   creating the download fails the browser is allowed to proceed instead.
/// * `action = "cancel"` – the user cancelled; nothing is downloaded.
/// * `action = "browser"` – let the browser download normally.
///
/// `save_dir` and `filename` are optional overrides from the capture window.
#[tauri::command]
pub async fn browser_capture_decide(
    state: tauri::State<'_, AppState>,
    request_id: String,
    action: String,
    save_dir: Option<String>,
    filename: Option<String>,
) -> CmdResult<BrowserCaptureResult> {
    let bridge = state.browser.bridge();
    let claim = bridge.claim(&request_id).ok_or_else(|| CmdErr {
        code: "capture_expired".into(),
        message: "capture request expired or already handled".into(),
    })?;

    let act = action.trim().to_ascii_lowercase();
    if act != "app" {
        let final_action = if act == "cancel" { "cancel" } else { "browser" };
        bridge.finish_claim(claim, final_action);
        return Ok(BrowserCaptureResult {
            request_id,
            action: final_action.to_string(),
            download: None,
            duplicate: false,
        });
    }

    let req = claim.request.clone();

    // Save folder override: must be an absolute path; created if missing.
    let out_dir = match save_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(dir) => {
            let p = std::path::PathBuf::from(dir);
            if !p.is_absolute() {
                bridge.finish_claim(claim, "browser");
                return Err(CmdErr {
                    code: "invalid_dir".into(),
                    message: "the save folder must be an absolute path".into(),
                });
            }
            if !p.is_dir() {
                if let Err(e) = std::fs::create_dir_all(&p) {
                    bridge.finish_claim(claim, "browser");
                    return Err(CmdErr {
                        code: "invalid_dir".into(),
                        message: format!("cannot create save folder {}: {e}", p.display()),
                    });
                }
            }
            Some(p.display().to_string())
        }
        None => None,
    };

    // Filename override: keep only the final path component.
    let override_name = filename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            std::path::Path::new(s)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty());
    let final_name = override_name.unwrap_or_else(|| req.filename.clone());

    let title = if !req.title.trim().is_empty() {
        req.title.trim().to_string()
    } else if !req.link_text.trim().is_empty() {
        req.link_text.trim().to_string()
    } else {
        "download".to_string()
    };

    let auth = repo::DownloadAuth {
        referer: non_empty(&req.referer),
        user_agent: non_empty(&req.user_agent),
        cookie: non_empty(&req.cookies),
        headers: Vec::new(),
    };

    let opts = BrowserDownloadOptions {
        url: req.url.clone(),
        page_url: non_empty(&req.page_url),
        title,
        filename: final_name,
        ext: None,
        mime: None,
        total_bytes_hint: None,
        out_dir,
        auth,
    };

    match create_browser_download(&state, opts) {
        Ok((view, duplicate)) => {
            bridge.finish_claim(claim, "app");
            Ok(BrowserCaptureResult {
                request_id,
                action: "app".to_string(),
                download: Some(view),
                duplicate,
            })
        }
        Err(e) => {
            // The engine could not accept the job: let the browser download
            // normally rather than losing the file.
            bridge.finish_claim(claim, "browser");
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_disposition_filenames() {
        assert_eq!(
            parse_content_disposition_filename("attachment; filename=\"Report final.pdf\""),
            Some("Report final.pdf".to_string())
        );
        assert_eq!(
            parse_content_disposition_filename("attachment; filename=setup.exe"),
            Some("setup.exe".to_string())
        );
        assert_eq!(
            parse_content_disposition_filename("attachment; filename*=UTF-8''%D8%AA%D9%82%D8%B1%D9%8A%D8%B1.pdf"),
            Some("تقرير.pdf".to_string())
        );
        assert_eq!(
            parse_content_disposition_filename("attachment; filename=\"..\\..\\evil.exe\""),
            Some("evil.exe".to_string())
        );
        assert_eq!(
            parse_content_disposition_filename("attachment; filename=\"a/b/c.zip\"; size=2"),
            Some("c.zip".to_string())
        );
        assert_eq!(parse_content_disposition_filename("inline"), None);
        assert_eq!(parse_content_disposition_filename("attachment; filename=\"..\""), None);
    }
}
