//! NOVA Download Capture — Native Messaging Host.
//!
//! This small stdio process is started by Chrome / Brave / Edge / Firefox
//! through the per-user native messaging manifest. It speaks the native
//! messaging wire format (4-byte little-endian length + UTF-8 JSON) on
//! stdin/stdout and relays messages to the running NOVA desktop app over a
//! local authenticated loopback bridge (descriptor written by the app in
//! `browser/bridge.json`).
//!
//! Rules:
//! * **Nothing** except framed protocol messages is ever written to stdout
//!   (diagnostics go to a log file).
//! * The invoking extension origin/ID (argv) is validated against the two
//!   allowed IDs before any message is processed.
//! * Incoming messages are validated and re-built field by field; the app
//!   never receives arbitrary JSON from a web page.
//! * If the app is not running, the host answers `bridge-error` and capture
//!   requests fall back to the browser (`action: "browser"`).

use std::fs::{self, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

/// Name registered in the browser native-messaging manifests.
pub const HOST_NAME: &str = "nova_downloader";
/// Deterministic Chromium extension ID (derived from the `key` in manifest.json).
pub const CHROMIUM_EXT_ID: &str = "bmbodmolnfbgdcpiflnccfladpfpefpj";
/// Firefox add-on ID (`browser_specific_settings.gecko.id`).
pub const FIREFOX_EXT_ID: &str = "nova-downloader@nova.app";
const CHROMIUM_ORIGIN: &str = "chrome-extension://bmbodmolnfbgdcpiflnccfladpfpefpj/";
const APP_IDENTIFIER: &str = "com.nova.videodownloader";

const MAX_INCOMING: usize = 1024 * 1024;
const MAX_BRIDGE_FRAME: usize = 4 * 1024 * 1024;
const MAX_URL: usize = 8192;
const MAX_SHORT: usize = 512;
const MAX_FILENAME: usize = 260;
const MAX_COOKIE: usize = 16_000;
const MAX_LOG_BYTES: u64 = 512 * 1024;
/// How long the app may take to answer a capture (the capture window waits
/// for the user). Slightly longer than the app-side timeout.
const CAPTURE_WAIT: Duration = Duration::from_secs(140);
const PING_WAIT: Duration = Duration::from_secs(8);

// ───────────────────────────── frame I/O ───────────────────────────────────

/// Read one native-messaging frame. `Ok(None)` means clean EOF.
fn read_frame<R: Read>(reader: &mut R, max: usize) -> io::Result<Option<Vec<u8>>> {
    let mut len_buf = [0u8; 4];
    match read_exact_or_eof(reader, &mut len_buf)? {
        false => return Ok(None),
        true => {}
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 {
        return Ok(Some(Vec::new()));
    }
    if len > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame too large: {len} bytes"),
        ));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(Some(buf))
}

fn read_exact_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> io::Result<bool> {
    let mut filled = 0usize;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => {
                if filled == 0 {
                    return Ok(false);
                }
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated frame header",
                ));
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

fn write_frame<W: Write>(writer: &mut W, payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "frame too large"))?;
    writer.write_all(&len.to_le_bytes())?;
    writer.write_all(payload)?;
    writer.flush()
}

// ───────────────────────────── validation ──────────────────────────────────

/// Extract the allowed extension identity from the browser-provided arguments.
///
/// * Chromium browsers pass the calling origin as `chrome-extension://<id>/`
///   (the parent-window handle may follow).
/// * Firefox passes the add-on ID and/or the path of the host manifest.
///
/// Anything that does not match the two compile-time IDs is rejected.
fn detect_origin(args: &[String]) -> Option<String> {
    for raw in args {
        let a = raw.trim();
        if a.is_empty() {
            continue;
        }
        let lower = a.trim_end_matches('/').to_ascii_lowercase();
        if lower == format!("chrome-extension://{CHROMIUM_EXT_ID}")
            || lower == format!("brave-extension://{CHROMIUM_EXT_ID}")
            || lower == format!("edge-extension://{CHROMIUM_EXT_ID}")
        {
            return Some(CHROMIUM_ORIGIN.to_string());
        }
        if lower == FIREFOX_EXT_ID {
            return Some(FIREFOX_EXT_ID.to_string());
        }
        // Firefox on Windows passes the full path of the host manifest.
        let file = lower
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("");
        if file == format!("{HOST_NAME}.json") || file == format!("{HOST_NAME}.firefox.json") {
            return Some(FIREFOX_EXT_ID.to_string());
        }
    }
    None
}

fn clean_str(v: Option<&Value>, max: usize) -> String {
    let s = v.and_then(|x| x.as_str()).unwrap_or("");
    let s: String = s.chars().filter(|c| !c.is_control() || *c == ' ').collect();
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
    if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let lower = u.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return false;
    }
    // Must contain a host after the scheme.
    let rest = &u[u.find("://").map(|i| i + 3).unwrap_or(u.len())..];
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty()
}

fn valid_browser(v: &str) -> bool {
    matches!(v, "chrome" | "brave" | "edge" | "firefox")
}

fn valid_source(v: &str) -> bool {
    matches!(
        v,
        "click" | "button-click" | "context-menu" | "downloads-api"
    )
}

fn valid_request_id(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Rebuild a capture request from untrusted extension input, allowing only
/// known fields with bounded sizes. Returns `None` when the URL/request id is
/// invalid.
fn sanitize_capture(msg: &Value) -> Option<Value> {
    let request_id = msg.get("requestId").and_then(|v| v.as_str()).unwrap_or("");
    if !valid_request_id(request_id) {
        return None;
    }
    let url = clean_str(msg.get("url"), MAX_URL);
    if !valid_http_url(&url) {
        return None;
    }
    let page_url = clean_str(msg.get("pageUrl"), MAX_URL);
    let referer = clean_str(msg.get("referer"), MAX_URL);
    let source = clean_str(msg.get("source"), 32);
    let browser = clean_str(msg.get("browser"), 16);
    Some(json!({
        "type": "capture",
        "requestId": request_id,
        "url": url,
        "pageUrl": if valid_http_url(&page_url) { page_url } else { String::new() },
        "title": clean_str(msg.get("title"), 300),
        "filename": clean_str(msg.get("filename"), MAX_FILENAME),
        "linkText": clean_str(msg.get("linkText"), 300),
        "referer": if valid_http_url(&referer) { referer } else { String::new() },
        "userAgent": clean_str(msg.get("userAgent"), MAX_SHORT),
        "cookies": clean_str(msg.get("cookies"), MAX_COOKIE),
        "source": if valid_source(&source) { source } else { "click".to_string() },
        "browser": if valid_browser(&browser) { browser } else { "chrome".to_string() },
        "version": clean_str(msg.get("version"), 32),
    }))
}

// ───────────────────────────── bridge IPC ──────────────────────────────────

#[derive(Debug, Clone)]
struct BridgeDescriptor {
    port: u16,
    token: String,
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

/// Candidate locations of the app's bridge descriptor, most specific first.
fn bridge_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(p) = std::env::var("NOVA_BRIDGE_FILE") {
        if !p.trim().is_empty() {
            out.push(PathBuf::from(p));
        }
    }
    if let Some(dir) = exe_dir() {
        // Written next to the host executable by the app at install time.
        if let Ok(raw) = fs::read_to_string(dir.join("host-config.json")) {
            if let Ok(cfg) = serde_json::from_str::<Value>(&raw) {
                if let Some(p) = cfg.get("bridgeFile").and_then(|v| v.as_str()) {
                    if !p.trim().is_empty() {
                        out.push(PathBuf::from(p));
                    }
                }
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        out.push(
            PathBuf::from(appdata)
                .join(APP_IDENTIFIER)
                .join("browser")
                .join("bridge.json"),
        );
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        out.push(
            PathBuf::from(local)
                .join(APP_IDENTIFIER)
                .join("browser")
                .join("bridge.json"),
        );
    }
    out
}

fn read_bridge_descriptor() -> Option<BridgeDescriptor> {
    for path in bridge_candidates() {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let port = v.get("port").and_then(|p| p.as_u64()).unwrap_or(0);
        let token = v.get("token").and_then(|t| t.as_str()).unwrap_or("");
        if port > 0 && port <= 65535 && token.len() >= 16 {
            return Some(BridgeDescriptor {
                port: port as u16,
                token: token.to_string(),
            });
        }
    }
    None
}

/// One request/response round trip with the running app.
fn talk_to_app(origin: &str, msg: &Value) -> Result<Value, String> {
    let Some(desc) = read_bridge_descriptor() else {
        return Err("app_not_running".into());
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], desc.port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|_| "app_not_running".to_string())?;
    let is_capture = msg.get("type").and_then(|v| v.as_str()) == Some("capture");
    let timeout = if is_capture { CAPTURE_WAIT } else { PING_WAIT };
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_read_timeout(Some(timeout));

    let request = json!({
        "v": 1,
        "token": desc.token,
        "origin": origin,
        "message": msg,
    });
    let bytes = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    {
        let mut writer = BufWriter::new(&mut stream);
        write_frame(&mut writer, &bytes).map_err(|_| "app_not_running".to_string())?;
    }
    let mut reader = BufReader::new(&mut stream);
    let frame = match read_frame(&mut reader, MAX_BRIDGE_FRAME) {
        Ok(Some(f)) => f,
        _ => return Err("app_no_response".into()),
    };
    serde_json::from_slice::<Value>(&frame).map_err(|_| "app_bad_response".into())
}

// ───────────────────────────── message handling ────────────────────────────

/// Handle one incoming extension message and return the messages to send
/// back to the browser (possibly none).
fn handle_message(bytes: &[u8], origin: &str) -> Vec<Value> {
    let msg: Value = match serde_json::from_slice(bytes) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let Some(kind) = msg.get("type").and_then(|v| v.as_str()) else {
        return Vec::new();
    };
    match kind {
        "ping" => {
            let browser = clean_str(msg.get("browser"), 16);
            let version = clean_str(msg.get("version"), 32);
            let req = json!({ "type": "ping", "browser": browser, "version": version });
            match talk_to_app(origin, &req) {
                Ok(resp) if resp.get("type").and_then(|v| v.as_str()) == Some("pong") => {
                    vec![json!({ "type": "pong" })]
                }
                Ok(resp) => vec![bridge_error(&resp)],
                Err(e) => vec![json!({ "type": "bridge-error", "error": e })],
            }
        }
        "capture" => {
            let Some(req) = sanitize_capture(&msg) else {
                // Invalid capture request: never forward it; tell the
                // extension to let the browser handle the download.
                let request_id = msg
                    .get("requestId")
                    .and_then(|v| v.as_str())
                    .filter(|s| valid_request_id(s))
                    .unwrap_or("");
                return vec![
                    json!({ "type": "bridge-error", "error": "invalid_capture" }),
                    json!({ "type": "capture-decision", "requestId": request_id, "action": "browser" }),
                ];
            };
            let request_id = req["requestId"].as_str().unwrap_or("").to_string();
            match talk_to_app(origin, &req) {
                Ok(resp) if resp.get("type").and_then(|v| v.as_str()) == Some("capture-result") => {
                    let action = resp
                        .get("action")
                        .and_then(|v| v.as_str())
                        .filter(|a| matches!(*a, "app" | "cancel" | "browser" | "replay"))
                        .unwrap_or("browser");
                    vec![json!({
                        "type": "capture-decision",
                        "requestId": request_id,
                        "action": action,
                    })]
                }
                Ok(resp) => vec![
                    bridge_error(&resp),
                    json!({ "type": "capture-decision", "requestId": request_id, "action": "browser" }),
                ],
                Err(e) => vec![
                    json!({ "type": "bridge-error", "error": e }),
                    json!({ "type": "capture-decision", "requestId": request_id, "action": "browser" }),
                ],
            }
        }
        // Unknown message types are ignored (the host never crashes on bad
        // extension input).
        _ => Vec::new(),
    }
}

fn bridge_error(resp: &Value) -> Value {
    let err = resp
        .get("error")
        .and_then(|v| v.as_str())
        .unwrap_or("bridge_error");
    json!({ "type": "bridge-error", "error": err })
}

// ───────────────────────────── logging ─────────────────────────────────────

fn log_file() -> Option<PathBuf> {
    let dir = exe_dir()?;
    if let Ok(raw) = fs::read_to_string(dir.join("host-config.json")) {
        if let Ok(cfg) = serde_json::from_str::<Value>(&raw) {
            if let Some(p) = cfg.get("logFile").and_then(|v| v.as_str()) {
                if !p.trim().is_empty() {
                    return Some(PathBuf::from(p));
                }
            }
        }
    }
    Some(dir.join("nova-native-host.log"))
}

fn log_line(msg: &str) {
    let Some(path) = log_file() else { return };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(md) = fs::metadata(&path) {
        if md.len() > MAX_LOG_BYTES {
            let _ = fs::write(&path, b"");
        }
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[{secs}] {msg}");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(origin) = detect_origin(&args) else {
        log_line(&format!(
            "rejected launch: origin not allowed (args: {:?})",
            args.iter().take(3).collect::<Vec<_>>()
        ));
        // Never write diagnostics to stdout.
        std::process::exit(1);
    };

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());

    loop {
        match read_frame(&mut reader, MAX_INCOMING) {
            Ok(None) => break, // browser closed the port
            Ok(Some(bytes)) => {
                let replies = handle_message(&bytes, &origin);
                for reply in replies {
                    if let Ok(payload) = serde_json::to_vec(&reply) {
                        if write_frame(&mut writer, &payload).is_err() {
                            return;
                        }
                    }
                }
            }
            Err(e) => {
                log_line(&format!("stdin closed: {e}"));
                break;
            }
        }
    }
}

// ───────────────────────────── tests ───────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::Mutex;

    /// Tests that change `NOVA_BRIDGE_FILE` must not run concurrently.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn frames_roundtrip_and_eof() {
        let mut buf = Vec::new();
        write_frame(&mut buf, br#"{"type":"ping"}"#).unwrap();
        write_frame(&mut buf, br#"{"type":"x"}"#).unwrap();
        assert_eq!(&buf[..4], &15u32.to_le_bytes());
        let mut cur = Cursor::new(buf);
        let first = read_frame(&mut cur, 1024).unwrap().unwrap();
        assert_eq!(first, br#"{"type":"ping"}"#);
        let second = read_frame(&mut cur, 1024).unwrap().unwrap();
        assert_eq!(second, br#"{"type":"x"}"#);
        assert!(read_frame(&mut cur, 1024).unwrap().is_none());
    }

    #[test]
    fn oversized_frame_is_rejected() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&(u32::MAX).to_le_bytes());
        let mut cur = Cursor::new(buf);
        assert!(read_frame(&mut cur, 1024).is_err());
    }

    #[test]
    fn truncated_frame_is_an_error() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&10u32.to_le_bytes());
        buf.extend_from_slice(b"abc");
        let mut cur = Cursor::new(buf);
        assert!(read_frame(&mut cur, 1024).is_err());
    }

    #[test]
    fn origin_validation_accepts_only_allowed_ids() {
        let a = |s: &str| vec![s.to_string()];
        assert_eq!(
            detect_origin(&a("chrome-extension://bmbodmolnfbgdcpiflnccfladpfpefpj/")),
            Some(CHROMIUM_ORIGIN.to_string())
        );
        assert_eq!(
            detect_origin(&a("chrome-extension://bmbodmolnfbgdcpiflnccfladpfpefpj")),
            Some(CHROMIUM_ORIGIN.to_string())
        );
        assert_eq!(
            detect_origin(&a("nova-downloader@nova.app")),
            Some(FIREFOX_EXT_ID.to_string())
        );
        assert_eq!(
            detect_origin(&a(r"C:\Users\X\AppData\Roaming\com.nova.videodownloader\browser\manifests\nova_downloader.firefox.json")),
            Some(FIREFOX_EXT_ID.to_string())
        );
        assert_eq!(
            detect_origin(&a("chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/")),
            None
        );
        assert_eq!(detect_origin(&a("--parent-window=12345")), None);
        assert_eq!(detect_origin(&[]), None);
    }

    #[test]
    fn capture_sanitization_rebuilds_only_known_fields() {
        let raw = json!({
            "type": "capture",
            "requestId": "c1_2",
            "url": "https://example.com/file.zip?x=1",
            "pageUrl": "https://example.com/page",
            "title": "My <page>\n title",
            "filename": "file.zip",
            "linkText": "Download",
            "referer": "https://example.com/page",
            "userAgent": "UA",
            "cookies": "a=b",
            "source": "click",
            "browser": "brave",
            "evil": {"exec": "calc"},
        });
        let out = sanitize_capture(&raw).unwrap();
        assert_eq!(out["requestId"], "c1_2");
        assert_eq!(out["browser"], "brave");
        assert!(out.get("evil").is_none());
        assert!(out["title"].as_str().unwrap().find('\n').is_none());
    }

    #[test]
    fn capture_rejects_bad_urls_and_ids() {
        let base = |url: &str, id: &str| {
            json!({"type":"capture","requestId": id, "url": url})
        };
        assert!(sanitize_capture(&base("https://example.com/a.exe", "c1")).is_some());
        assert!(sanitize_capture(&base("javascript:alert(1)", "c1")).is_none());
        assert!(sanitize_capture(&base("file:///C:/Windows/win.ini", "c1")).is_none());
        assert!(sanitize_capture(&base("https://exa mple.com", "c1")).is_none());
        assert!(sanitize_capture(&base("https://example.com/a.exe", "../bad id")).is_none());
        assert!(sanitize_capture(&base("https://example.com/a.exe", "x".repeat(65).as_str())).is_none());
    }

    #[test]
    fn talk_to_app_roundtrip_over_fake_bridge() {
        use std::net::TcpListener;
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let dir = std::env::temp_dir().join(format!("nova-host-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let bridge_file = dir.join("bridge.json");
        fs::write(
            &bridge_file,
            json!({"version":1,"port":port,"token":"0123456789abcdef0123456789abcdef"}).to_string(),
        )
        .unwrap();
        std::env::set_var("NOVA_BRIDGE_FILE", &bridge_file);

        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let body = read_frame(&mut reader, 1 << 20).unwrap().unwrap();
            let req: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(req["token"], "0123456789abcdef0123456789abcdef");
            assert_eq!(req["origin"], CHROMIUM_ORIGIN);
            assert_eq!(req["message"]["type"], "ping");
            let resp = serde_json::to_vec(&json!({"type":"pong"})).unwrap();
            write_frame(&mut sock, &resp).unwrap();
        });

        let replies = handle_message(br#"{"type":"ping","browser":"edge"}"#, CHROMIUM_ORIGIN);
        server.join().unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0]["type"], "pong");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_app_falls_back_to_browser() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var(
            "NOVA_BRIDGE_FILE",
            std::env::temp_dir().join("nova-host-test-missing-bridge.json"),
        );
        let replies = handle_message(
            br#"{"type":"capture","requestId":"c9","url":"https://example.com/setup.exe","browser":"firefox"}"#,
            FIREFOX_EXT_ID,
        );
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0]["type"], "bridge-error");
        assert_eq!(replies[1]["type"], "capture-decision");
        assert_eq!(replies[1]["action"], "browser");
    }
}
