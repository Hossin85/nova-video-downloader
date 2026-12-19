//! Process-level tests for the native messaging host executable.
//!
//! These spawn the real `nova-native-host` binary, talk to it with the native
//! messaging wire format (4-byte little-endian length + JSON) and check:
//!   * the host validates the browser-provided origin argument,
//!   * a ping is forwarded to the app bridge and the `pong` comes back framed,
//!   * a capture still gets a `browser` decision when the app is not running,
//!   * only protocol frames ever appear on stdout (diagnostics never do).

use std::io::{BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const CHROMIUM_ORIGIN: &str = "chrome-extension://bmbodmolnfbgdcpiflnccfladpfpefpj/";
const FIREFOX_ID: &str = "nova-downloader@nova.app";

fn host_exe() -> &'static str {
    env!("CARGO_BIN_EXE_nova-native-host")
}

fn write_frame(w: &mut impl Write, payload: &[u8]) {
    w.write_all(&(payload.len() as u32).to_le_bytes()).unwrap();
    w.write_all(payload).unwrap();
    w.flush().unwrap();
}

fn read_frame(r: &mut impl Read) -> Option<Value> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).ok()?;
    let n = u32::from_le_bytes(len) as usize;
    assert!(n > 0 && n < 1024 * 1024, "bogus frame length {n}");
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf).ok()?;
    Some(serde_json::from_slice(&buf).expect("stdout frame must be JSON"))
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nova-host-proc-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn spawn_host(origin: &str, bridge_file: &PathBuf, appdata: &PathBuf) -> Child {
    Command::new(host_exe())
        .arg(origin)
        .arg("--parent-window=0")
        .env("NOVA_BRIDGE_FILE", bridge_file)
        .env("APPDATA", appdata)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn native host")
}

#[test]
fn rejects_unknown_origin_without_stdout() {
    let dir = temp_dir("reject");
    let child = spawn_host(
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/",
        &dir.join("missing.json"),
        &dir,
    );
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success(), "host must refuse an unknown origin");
    assert!(out.stdout.is_empty(), "nothing may be written to stdout: {:?}", out.stdout);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ping_roundtrips_through_bridge_and_stdout_is_frames_only() {
    let dir = temp_dir("ping");
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = "0123456789abcdef0123456789abcdef";
    let bridge = dir.join("bridge.json");
    std::fs::write(
        &bridge,
        json!({"version": 1, "port": port, "token": token}).to_string(),
    )
    .unwrap();

    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut r = BufReader::new(sock.try_clone().unwrap());
        let mut len = [0u8; 4];
        r.read_exact(&mut len).unwrap();
        let mut buf = vec![0u8; u32::from_le_bytes(len) as usize];
        r.read_exact(&mut buf).unwrap();
        let env: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(env["token"], token);
        assert_eq!(env["origin"], CHROMIUM_ORIGIN);
        assert_eq!(env["message"]["type"], "ping");
        assert_eq!(env["message"]["browser"], "edge");
        assert_eq!(env["message"]["version"], "1.0.1");
        let resp = serde_json::to_vec(&json!({"type": "pong", "app": "1.0.1"})).unwrap();
        write_frame(&mut sock, &resp);
    });

    let mut child = spawn_host(CHROMIUM_ORIGIN, &bridge, &dir);
    let mut stdin = child.stdin.take().unwrap();
    write_frame(
        &mut stdin,
        br#"{"type":"ping","browser":"edge","version":"1.0.1"}"#,
    );
    let mut stdout = child.stdout.take().unwrap();
    let reply = read_frame(&mut stdout).expect("host must answer with a framed pong");
    assert_eq!(reply["type"], "pong");
    // Close stdin so the host finishes its read loop and exits; only then does
    // stdout reach EOF.
    drop(stdin);
    assert!(read_frame(&mut stdout).is_none(), "no extra bytes on stdout");
    let status = child.wait().unwrap();
    assert!(status.success(), "host must exit cleanly on stdin EOF");
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn capture_without_app_falls_back_to_browser_and_keeps_running() {
    let dir = temp_dir("noapp");
    let mut child = spawn_host(FIREFOX_ID, &dir.join("missing.json"), &dir);
    let mut stdin = child.stdin.take().unwrap();
    write_frame(
        &mut stdin,
        br#"{"type":"capture","requestId":"c1_9","url":"https://example.com/setup.exe","browser":"firefox","source":"click"}"#,
    );
    let mut stdout = child.stdout.take().unwrap();
    let first = read_frame(&mut stdout).expect("first frame");
    let second = read_frame(&mut stdout).expect("second frame");
    assert_eq!(first["type"], "bridge-error");
    assert_eq!(second["type"], "capture-decision");
    assert_eq!(second["requestId"], "c1_9");
    assert_eq!(second["action"], "browser");
    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invalid_capture_is_rejected_locally() {
    let dir = temp_dir("invalid");
    let mut child = spawn_host(CHROMIUM_ORIGIN, &dir.join("missing.json"), &dir);
    let mut stdin = child.stdin.take().unwrap();
    write_frame(
        &mut stdin,
        br#"{"type":"capture","requestId":"c2","url":"javascript:alert(1)"}"#,
    );
    let mut stdout = child.stdout.take().unwrap();
    let first = read_frame(&mut stdout).expect("first frame");
    let second = read_frame(&mut stdout).expect("second frame");
    assert_eq!(first["type"], "bridge-error");
    assert_eq!(first["error"], "invalid_capture");
    assert_eq!(second["type"], "capture-decision");
    assert_eq!(second["action"], "browser");
    drop(stdin);
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "host did not exit after stdin EOF");
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
