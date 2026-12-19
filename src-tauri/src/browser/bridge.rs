//! Authenticated loopback bridge between the native messaging host and the
//! NOVA app.
//!
//! * Listens on `127.0.0.1` with an OS-assigned port and a random per-launch
//!   token written to `data_dir/browser/bridge.json` (atomic write).
//! * Every connection carries one length-prefixed JSON envelope
//!   `{ v, token, origin, message }`. The token is compared in constant time
//!   and `origin` must be one of the two allowed extension identities.
//! * Updates per-browser heartbeats (`ping` / `capture`) and routes capture
//!   requests to the UI as a Tauri event, waiting for the user's decision.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{Emitter, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use super::components::{self, ComponentCtx, CHROMIUM_ORIGIN, FIREFOX_EXT_ID};
use super::browsers::BrowserKind;

pub const EVENT_CAPTURE: &str = "nova://browser-capture";
pub const EVENT_CAPTURE_RESOLVED: &str = "nova://browser-capture-resolved";
/** A browser counts as connected while its last heartbeat is younger than this. */
pub const HEARTBEAT_TTL: Duration = Duration::from_secs(60);
/** How long the app waits for the user in the capture window before letting
 * the browser download normally. Kept below the native host's own wait. */
pub const CAPTURE_TIMEOUT: Duration = Duration::from_secs(115);

const MAX_FRAME: usize = 4 * 1024 * 1024;
const MAX_URL: usize = 8192;
const MAX_COOKIE: usize = 16_000;

/// Sanitized capture request kept inside the backend (cookies never leave the
/// Rust side; the UI only receives [`CaptureView`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureRequest {
    pub request_id: String,
    pub url: String,
    pub page_url: String,
    pub title: String,
    pub filename: String,
    pub link_text: String,
    pub referer: String,
    pub user_agent: String,
    pub cookies: String,
    pub source: String,
    pub browser: String,
    pub received_at: String,
}

/// Payload sent to the capture window (no session data).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureView {
    pub request_id: String,
    pub url: String,
    pub page_url: String,
    pub title: String,
    pub filename: String,
    pub link_text: String,
    pub referer: String,
    pub source: String,
    pub browser: String,
    pub received_at: String,
    pub has_session: bool,
}

impl From<&CaptureRequest> for CaptureView {
    fn from(r: &CaptureRequest) -> Self {
        Self {
            request_id: r.request_id.clone(),
            url: r.url.clone(),
            page_url: r.page_url.clone(),
            title: r.title.clone(),
            filename: r.filename.clone(),
            link_text: r.link_text.clone(),
            referer: r.referer.clone(),
            source: r.source.clone(),
            browser: r.browser.clone(),
            received_at: r.received_at.clone(),
            has_session: !r.cookies.is_empty(),
        }
    }
}

#[derive(Debug, Clone)]
struct Heartbeat {
    last_seen: Instant,
    version: Option<String>,
    origin: String,
    source: Option<String>,
    captures: u64,
}

/// Heartbeat snapshot exposed to the status builder.
#[derive(Debug, Clone)]
pub struct HeartbeatInfo {
    pub fresh: bool,
    pub last_seen_secs: u64,
    pub version: Option<String>,
    pub captures: u64,
}

struct Entry {
    request: CaptureRequest,
    url_key: String,
    tx: watch::Sender<Option<String>>,
}

#[derive(Default)]
struct PendingMaps {
    by_id: HashMap<String, Entry>,
    by_url: HashMap<String, String>,
}

/// A capture request that has been claimed for resolution (by the UI command
/// or by the timeout path). Exactly one claim can exist per request, so the
/// extension always receives exactly one decision.
pub struct ClaimedCapture {
    pub request: CaptureRequest,
    tx: watch::Sender<Option<String>>,
}

pub struct Bridge {
    port: u16,
    token: String,
    app: tauri::AppHandle,
    running: AtomicBool,
    heartbeats: Mutex<HashMap<String, Heartbeat>>,
    pending: Mutex<PendingMaps>,
}

impl Bridge {
    /// Bind the loopback listener, write `bridge.json` and start accepting
    /// connections. Returns the shared bridge handle.
    pub fn start(app: tauri::AppHandle, ctx: &ComponentCtx) -> Result<Arc<Bridge>, String> {
        let std_listener = std::net::TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| format!("bind browser bridge: {e}"))?;
        let port = std_listener
            .local_addr()
            .map_err(|e| format!("browser bridge address: {e}"))?
            .port();
        std_listener
            .set_nonblocking(true)
            .map_err(|e| format!("browser bridge nonblocking: {e}"))?;

        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let descriptor = json!({
            "version": 1,
            "port": port,
            "token": token,
            "pid": std::process::id(),
            "startedAt": nova_core::utils::now_iso(),
        });
        let bytes = serde_json::to_vec_pretty(&descriptor).map_err(|e| e.to_string())?;
        let bridge_file = ctx.bridge_file();
        if let Some(parent) = bridge_file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
        nova_core::utils::atomic_write(&bridge_file, &bytes)
            .map_err(|e| format!("write {}: {e}", bridge_file.display()))?;

        let bridge = Arc::new(Bridge {
            port,
            token,
            app,
            running: AtomicBool::new(true),
            heartbeats: Mutex::new(HashMap::new()),
            pending: Mutex::new(PendingMaps::default()),
        });
        let accept_bridge = bridge.clone();
        tauri::async_runtime::spawn(async move {
            let listener = match TcpListener::from_std(std_listener) {
                Ok(l) => l,
                Err(e) => {
                    tracing::error!("browser bridge listener: {e}");
                    accept_bridge.running.store(false, Ordering::Relaxed);
                    return;
                }
            };
            accept_loop(listener, accept_bridge).await;
        });
        Ok(bridge)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    fn record_heartbeat(&self, browser: &str, version: Option<String>, origin: &str, source: Option<&str>) {
        if BrowserKind::parse(browser).is_none() {
            return;
        }
        let mut hb = self.heartbeats.lock().unwrap_or_else(|e| e.into_inner());
        let entry = hb.entry(browser.to_string()).or_insert_with(|| Heartbeat {
            last_seen: Instant::now(),
            version: None,
            origin: origin.to_string(),
            source: None,
            captures: 0,
        });
        entry.last_seen = Instant::now();
        entry.origin = origin.to_string();
        if let Some(v) = version {
            if !v.is_empty() {
                entry.version = Some(v);
            }
        }
        if let Some(src) = source {
            entry.source = Some(src.to_string());
            entry.captures = entry.captures.saturating_add(1);
        }
    }

    pub fn heartbeat(&self, browser: &str) -> Option<HeartbeatInfo> {
        let hb = self.heartbeats.lock().unwrap_or_else(|e| e.into_inner());
        hb.get(browser).map(|h| {
            let elapsed = h.last_seen.elapsed();
            HeartbeatInfo {
                fresh: elapsed < HEARTBEAT_TTL,
                last_seen_secs: elapsed.as_secs(),
                version: h.version.clone(),
                captures: h.captures,
            }
        })
    }

    pub fn first_pending(&self) -> Option<CaptureView> {
        let p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        p.by_id.values().next().map(|e| CaptureView::from(&e.request))
    }

    pub fn get_request(&self, request_id: &str) -> Option<CaptureRequest> {
        let p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        p.by_id.get(request_id).map(|e| e.request.clone())
    }

    /// Atomically remove a pending request from the maps so only one caller
    /// can resolve it. The watch sender stays alive in the claim.
    pub fn claim(&self, request_id: &str) -> Option<ClaimedCapture> {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let entry = p.by_id.remove(request_id)?;
        if p.by_url.get(&entry.url_key).map(|x| x == request_id).unwrap_or(false) {
            p.by_url.remove(&entry.url_key);
        }
        Some(ClaimedCapture {
            request: entry.request,
            tx: entry.tx,
        })
    }

    /// Deliver the decision to every waiter and notify the UI that the
    /// capture request is no longer pending.
    pub fn finish_claim(&self, claim: ClaimedCapture, action: &str) {
        let _ = claim.tx.send(Some(action.to_string()));
        let _ = self.app.emit(
            EVENT_CAPTURE_RESOLVED,
            json!({ "requestId": claim.request.request_id, "action": action }),
        );
    }

    /// Wait for the decision on a request. Returns `"browser"` if the request
    /// was resolved as a fallback or the channel closed.
    async fn handle_capture(self: &Arc<Self>, msg: &Value, origin: &str) -> Value {
        let Some(request) = parse_capture(msg, origin) else {
            return json!({ "type": "capture-result", "action": "browser", "error": "invalid_capture" });
        };
        let version = clean_str(msg.get("version"), 32);
        self.record_heartbeat(
            &request.browser,
            if version.is_empty() { None } else { Some(version) },
            origin,
            Some(&request.source),
        );
        let url_key = normalize_url_key(&request.url).unwrap_or_else(|| request.url.clone());

        // Duplicate (same URL already waiting in the capture window): wait for
        // the same decision instead of opening a second window.
        let existing_rx: Option<watch::Receiver<Option<String>>> = {
            let p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            p.by_url
                .get(&url_key)
                .and_then(|id| p.by_id.get(id))
                .map(|e| e.tx.subscribe())
        };
        if let Some(mut rx) = existing_rx {
            let action = tokio::time::timeout(CAPTURE_TIMEOUT, wait_decision(&mut rx))
                .await
                .unwrap_or_else(|_| "browser".to_string());
            return json!({
                "type": "capture-result",
                "action": action,
                "requestId": request.request_id,
                "deduplicated": true,
            });
        }

        let (tx, mut rx) = watch::channel(None::<String>);
        {
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            p.by_id.insert(
                request.request_id.clone(),
                Entry {
                    request: request.clone(),
                    url_key: url_key.clone(),
                    tx,
                },
            );
            p.by_url.insert(url_key.clone(), request.request_id.clone());
        }

        // Bring the window to the front and show the capture dialog.
        if let Some(win) = self.app.get_webview_window("main") {
            let _ = win.show();
            let _ = win.unminimize();
            let _ = win.set_focus();
        }
        let _ = self.app.emit(EVENT_CAPTURE, &CaptureView::from(&request));

        let action = match tokio::time::timeout(CAPTURE_TIMEOUT, wait_decision(&mut rx)).await {
            Ok(a) => a,
            Err(_) => {
                // Timed out: if the UI did not claim it yet, claim it here
                // and fall back to the browser. If the UI did claim it, wait
                // for its decision so both sides always agree.
                if let Some(claim) = self.claim(&request.request_id) {
                    self.finish_claim(claim, "browser");
                }
                match tokio::time::timeout(Duration::from_secs(20), wait_decision(&mut rx)).await {
                    Ok(a) => a,
                    Err(_) => "browser".to_string(),
                }
            }
        };
        json!({
            "type": "capture-result",
            "action": action,
            "requestId": request.request_id,
        })
    }
}

async fn accept_loop(listener: TcpListener, bridge: Arc<Bridge>) {
    loop {
        match listener.accept().await {
            Ok((stream, _peer)) => {
                let b = bridge.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = handle_conn(stream, b).await {
                        tracing::debug!("browser bridge connection ended: {e}");
                    }
                });
            }
            Err(e) => {
                tracing::debug!("browser bridge accept error: {e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

async fn wait_decision(rx: &mut watch::Receiver<Option<String>>) -> String {
    loop {
        if let Some(action) = rx.borrow().clone() {
            return action;
        }
        if rx.changed().await.is_err() {
            return "browser".to_string();
        }
    }
}

async fn read_frame_async(stream: &mut TcpStream, max: usize) -> Result<Option<Vec<u8>>, String> {
    let mut len_buf = [0u8; 4];
    match stream.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.to_string()),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 {
        return Ok(Some(Vec::new()));
    }
    if len > max {
        return Err(format!("frame too large ({len} bytes)"));
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await.map_err(|e| e.to_string())?;
    Ok(Some(buf))
}

async fn write_frame_async(stream: &mut TcpStream, payload: &[u8]) -> Result<(), String> {
    let len = u32::try_from(payload.len()).map_err(|_| "frame too large".to_string())?;
    stream.write_all(&len.to_le_bytes()).await.map_err(|e| e.to_string())?;
    stream.write_all(payload).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Constant-time byte comparison for the bridge token.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn clean_str(v: Option<&Value>, max: usize) -> String {
    let s = v.and_then(|x| x.as_str()).unwrap_or("");
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    let s = s.trim();
    if s.chars().count() > max {
        s.chars().take(max).collect()
    } else {
        s.to_string()
    }
}

fn valid_http_url(u: &str) -> bool {
    if u.is_empty() || u.len() > MAX_URL {
        return false;
    }
    match reqwest::Url::parse(u) {
        Ok(url) => matches!(url.scheme(), "http" | "https") && url.host_str().is_some(),
        Err(_) => false,
    }
}

fn valid_request_id(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn browser_from(msg: &Value, origin: &str) -> String {
    if let Some(b) = msg.get("browser").and_then(|v| v.as_str()) {
        if BrowserKind::parse(b).is_some() {
            return b.to_ascii_lowercase();
        }
    }
    if origin == FIREFOX_EXT_ID {
        "firefox".to_string()
    } else {
        "chrome".to_string()
    }
}

/// Normalize the URL used as the duplicate-key: parsed, fragment removed.
pub fn normalize_url_key(raw: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

/// Validate and rebuild a capture request from the (already host-sanitized)
/// message. Unknown fields are dropped.
fn parse_capture(msg: &Value, origin: &str) -> Option<CaptureRequest> {
    let request_id = msg.get("requestId").and_then(|v| v.as_str()).unwrap_or("");
    if !valid_request_id(request_id) {
        return None;
    }
    let raw_url = clean_str(msg.get("url"), MAX_URL);
    if !valid_http_url(&raw_url) {
        return None;
    }
    let url = normalize_url_key(&raw_url)?;
    let mut referer = clean_str(msg.get("referer"), MAX_URL);
    if !valid_http_url(&referer) {
        referer.clear();
    }
    let mut page_url = clean_str(msg.get("pageUrl"), MAX_URL);
    if !valid_http_url(&page_url) {
        page_url.clear();
    }
    if referer.is_empty() {
        referer = page_url.clone();
    }
    let source = clean_str(msg.get("source"), 32);
    let source = if matches!(source.as_str(), "click" | "button-click" | "context-menu" | "downloads-api") {
        source
    } else {
        "click".to_string()
    };
    let cookies = clean_str(msg.get("cookies"), MAX_COOKIE);
    let user_agent = clean_str(msg.get("userAgent"), 512);
    Some(CaptureRequest {
        request_id: request_id.to_string(),
        url,
        page_url,
        title: clean_str(msg.get("title"), 300),
        filename: clean_str(msg.get("filename"), 260),
        link_text: clean_str(msg.get("linkText"), 300),
        referer,
        user_agent,
        cookies,
        source,
        browser: browser_from(msg, origin),
        received_at: nova_core::utils::now_iso(),
    })
}

async fn handle_conn(mut stream: TcpStream, bridge: Arc<Bridge>) -> Result<(), String> {
    let _ = stream.set_nodelay(true);
    let frame = match tokio::time::timeout(Duration::from_secs(6), read_frame_async(&mut stream, MAX_FRAME)).await {
        Ok(Ok(Some(f))) => f,
        _ => return Ok(()),
    };
    let env: Value = serde_json::from_slice(&frame).map_err(|_| "bridge envelope is not JSON".to_string())?;
    let token = env.get("token").and_then(|v| v.as_str()).unwrap_or("");
    if !ct_eq(token.as_bytes(), bridge.token.as_bytes()) {
        tracing::warn!("browser bridge: rejected connection with invalid token");
        return Ok(());
    }
    let origin = env.get("origin").and_then(|v| v.as_str()).unwrap_or("");
    if origin != CHROMIUM_ORIGIN && origin != FIREFOX_EXT_ID {
        tracing::warn!("browser bridge: rejected connection from unexpected origin");
        return Ok(());
    }
    let msg = env.get("message").cloned().unwrap_or(Value::Null);
    let kind = msg.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let response: Value = match kind {
        "ping" => {
            let browser = browser_from(&msg, origin);
            let version = clean_str(msg.get("version"), 32);
            bridge.record_heartbeat(
                &browser,
                if version.is_empty() { None } else { Some(version) },
                origin,
                None,
            );
            json!({ "type": "pong", "app": env!("CARGO_PKG_VERSION") })
        }
        "capture" => bridge.handle_capture(&msg, origin).await,
        _ => json!({ "type": "error", "error": "unsupported" }),
    };
    if let Ok(bytes) = serde_json::to_vec(&response) {
        let _ = tokio::time::timeout(Duration::from_secs(10), write_frame_async(&mut stream, &bytes)).await;
    }
    Ok(())
}

/// Small helper used by tests and callers that need a capture source label.
pub fn is_known_source(s: &str) -> bool {
    matches!(s, "click" | "button-click" | "context-menu" | "downloads-api")
}

/// Re-exported for callers building manifests/issues.
pub fn component_issue_codes() -> (&'static [&'static str], &'static [&'static str]) {
    (&components::COMPONENT_ISSUES, &components::REGISTRATION_ISSUES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(ct_eq(b"", b""));
    }

    #[test]
    fn url_keys_are_normalized() {
        assert_eq!(
            normalize_url_key("https://Example.com/file.zip#frag").unwrap(),
            "https://example.com/file.zip"
        );
        assert_eq!(
            normalize_url_key("https://example.com/dl?id=5#x").unwrap(),
            "https://example.com/dl?id=5"
        );
        assert!(normalize_url_key("javascript:alert(1)").is_none());
        assert!(normalize_url_key("file:///C:/x").is_none());
    }

    #[test]
    fn capture_parsing_drops_unknown_fields_and_sanitizes() {
        let msg = json!({
            "type": "capture",
            "requestId": "c1_2",
            "url": "https://example.com/setup.exe#frag",
            "pageUrl": "https://example.com/page",
            "title": "My\n<title>",
            "filename": "setup.exe",
            "linkText": "Download",
            "referer": "javascript:alert(1)",
            "userAgent": "UA",
            "cookies": "sid=abc; theme=dark",
            "source": "evil-source",
            "browser": "brave",
            "evil": {"exec": "calc"},
        });
        let req = parse_capture(&msg, CHROMIUM_ORIGIN).unwrap();
        assert_eq!(req.request_id, "c1_2");
        assert_eq!(req.url, "https://example.com/setup.exe");
        assert_eq!(req.browser, "brave");
        assert_eq!(req.source, "click");
        // Non-http referer is replaced by the page URL.
        assert_eq!(req.referer, "https://example.com/page");
        assert_eq!(req.cookies, "sid=abc; theme=dark");
        assert!(req.title.contains('\n') == false);
        let view = CaptureView::from(&req);
        assert!(view.has_session);
        let view_json = serde_json::to_string(&view).unwrap();
        assert!(!view_json.contains("sid=abc"), "cookies must not leak to the UI payload");
    }

    #[test]
    fn capture_parsing_rejects_bad_input() {
        let base = |url: &str, id: &str| json!({"type": "capture", "requestId": id, "url": url});
        assert!(parse_capture(&base("https://example.com/a.exe", "c1"), CHROMIUM_ORIGIN).is_some());
        assert!(parse_capture(&base("javascript:alert(1)", "c1"), CHROMIUM_ORIGIN).is_none());
        assert!(parse_capture(&base("file:///C:/Windows/win.ini", "c1"), CHROMIUM_ORIGIN).is_none());
        assert!(parse_capture(&base("https://example.com/a.exe", "../bad id"), CHROMIUM_ORIGIN).is_none());
        assert!(parse_capture(&base("https://example.com/a.exe", &"x".repeat(65)), CHROMIUM_ORIGIN).is_none());
        // Firefox origin without a browser field is recognized as Firefox.
        let r = parse_capture(&base("https://example.com/a.exe", "c2"), FIREFOX_EXT_ID).unwrap();
        assert_eq!(r.browser, "firefox");
    }
}
