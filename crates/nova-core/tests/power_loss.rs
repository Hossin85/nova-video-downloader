//! Practical power-loss test for the native HTTP engine.
//!
//! The parent test runs a local Range-capable server and spawns THIS test
//! binary as a child process that downloads a large file while checkpoints are
//! written. Mid-download the child is killed abruptly (TerminateProcess, no
//! cleanup code runs — the same state a power cut leaves behind).
//!
//! The parent then verifies that:
//!   * partial data files and a valid checkpoint survived the kill,
//!   * the checkpoint reports real progress (0 < downloaded < total),
//!   * a fresh process resumes from the kept parts using HTTP Range requests
//!     (far fewer bytes are served than the full file instead of starting
//!     from zero),
//!   * the final assembled file is byte-exact and no temp parts remain.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nova_core::downloader::checkpoint::{read_checkpoint, DownloadCheckpoint};
use nova_core::downloader::{CancelToken, HttpDownloadSpec, RateLimiter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SIZE: u64 = 8 * 1024 * 1024;

fn expected_byte(i: u64) -> u8 {
    ((i.wrapping_mul(7)).wrapping_add(31).wrapping_add(i / 256)) as u8
}

struct State {
    slow: AtomicBool,
    served: AtomicU64,
    range_requests: AtomicU64,
}

async fn spawn_server(state: Arc<State>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { break };
            let state = state.clone();
            tokio::spawn(handle_conn(stream, state));
        }
    });
    format!("http://{addr}")
}

async fn handle_conn(mut stream: TcpStream, state: Arc<State>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 16384 {
            break;
        }
    }
    let req = String::from_utf8_lossy(&buf);
    let mut lines = req.lines();
    let mut parts = lines.next().unwrap_or_default().split_whitespace();
    let _method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");
    let range = req
        .lines()
        .skip(1)
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("range").then(|| v.trim().to_string())
        })
        .unwrap_or_default();
    let size: u64 = path
        .split('/')
        .filter(|s| !s.is_empty())
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(SIZE);

    let (status, from, to) = if let Some(r) = range.strip_prefix("bytes=") {
        state.range_requests.fetch_add(1, Ordering::SeqCst);
        let mut it = r.split('-');
        let a: u64 = it.next().unwrap_or("0").parse().unwrap_or(0);
        let b: Option<u64> = it.next().and_then(|s| s.parse().ok());
        let to = b.unwrap_or(size - 1).min(size.saturating_sub(1));
        if a >= size {
            (
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */0\r\n".to_string(),
                0u64,
                0u64,
            )
        } else {
            (
                format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{to}/{size}\r\n"),
                a,
                to,
            )
        }
    } else {
        ("HTTP/1.1 200 OK\r\n".to_string(), 0, size.saturating_sub(1))
    };
    let is_416 = status.starts_with("HTTP/1.1 416");
    let len = if is_416 { 0 } else { to.saturating_sub(from) + 1 };
    let head = format!(
        "{status}Accept-Ranges: bytes\r\nContent-Length: {len}\r\nContent-Type: application/octet-stream\r\nETag: \"pl-v1\"\r\nLast-Modified: Mon, 01 Jan 2026 00:00:00 GMT\r\n\r\n"
    );
    if stream.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    if is_416 {
        return;
    }
    let slow = state.slow.load(Ordering::SeqCst);
    let mut out = Vec::with_capacity(32768);
    let mut i = from;
    while i <= to {
        out.push(expected_byte(i));
        if out.len() == 32768 {
            if stream.write_all(&out).await.is_err() {
                return;
            }
            state.served.fetch_add(out.len() as u64, Ordering::SeqCst);
            out.clear();
            if slow {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }
        i += 1;
    }
    if !out.is_empty() {
        if stream.write_all(&out).await.is_err() {
            return;
        }
        state.served.fetch_add(out.len() as u64, Ordering::SeqCst);
    }
}

fn spec(url: &str, dir: &std::path::Path, cp: &std::path::Path) -> HttpDownloadSpec {
    HttpDownloadSpec {
        url: url.to_string(),
        dest_path: dir.join("out.bin"),
        connections: 2,
        limiter: Arc::new(RateLimiter::new(0)),
        retries: 2,
        headers: Vec::new(),
        job_id: Some("power-loss-job".into()),
        filename: Some("out.bin".into()),
        checkpoint_file: Some(cp.to_path_buf()),
    }
}

/// Child entry point. Without the env var it is a no-op so normal test runs
/// of the whole suite never trigger a download here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn child_helper() {
    let Ok(dir) = std::env::var("NOVA_PL_DIR") else {
        return;
    };
    let ok = std::env::var("NOVA_PL_OK").ok();
    let url = std::env::var("NOVA_PL_URL").unwrap();
    let cp = std::env::var("NOVA_PL_CP").unwrap();
    let dirp = PathBuf::from(&dir);
    let cpp = PathBuf::from(&cp);
    let s = spec(&url, &dirp, &cpp);
    let res = nova_core::downloader::run_http_download(s, CancelToken::new(), |_| {})
        .await
        .expect("child download failed");
    // The DownloadManager removes the checkpoint once the engine reports
    // success; do the same here so the test mirrors the app lifecycle.
    nova_core::downloader::checkpoint::remove_checkpoint(&cpp);
    if let Some(marker) = ok {
        let _ = std::fs::write(&marker, format!("{}", res.total_bytes.unwrap_or(0)));
    }
    assert!(res.final_path.is_file());
}

fn spawn_child(dir: &std::path::Path, url: &str, cp: &std::path::Path, ok: Option<&std::path::Path>) -> std::process::Child {
    let exe = std::env::current_exe().unwrap();
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", "child_helper", "--nocapture", "--test-threads=1"])
        .env("NOVA_PL_DIR", dir)
        .env("NOVA_PL_URL", url)
        .env("NOVA_PL_CP", cp)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(marker) = ok {
        cmd.env("NOVA_PL_OK", marker);
    } else {
        cmd.env_remove("NOVA_PL_OK");
    }
    cmd.spawn().expect("spawn child test process")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abrupt_kill_resumes_from_checkpoint_without_restarting() {
    let state = Arc::new(State {
        slow: AtomicBool::new(true),
        served: AtomicU64::new(0),
        range_requests: AtomicU64::new(0),
    });
    let url = spawn_server(state.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let cp_path = dir.path().join("power-loss-job.json");

    // First process: slow download, then abruptly killed mid-transfer.
    let mut child = spawn_child(dir.path(), &url, &cp_path, None);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut mid: Option<DownloadCheckpoint> = None;
    while Instant::now() < deadline {
        if let Some(cp) = read_checkpoint(&cp_path) {
            if cp.downloaded_bytes >= 128 * 1024 && cp.downloaded_bytes < SIZE {
                mid = Some(cp);
                break;
            }
        }
        if let Ok(Some(status)) = child.try_wait() {
            panic!("child exited before it could be killed mid-download: {status}");
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    let mid = mid.expect("checkpoint never reported in-flight progress");
    // Abrupt termination: no destructors, no cancel handler, no cleanup.
    child.kill().expect("kill child");
    let _ = child.wait();

    // Partial data + valid checkpoint survive and report real progress.
    let cp = read_checkpoint(&cp_path).expect("checkpoint must survive the kill");
    assert_eq!(cp.status, "downloading");
    assert_eq!(cp.total_bytes, Some(SIZE));
    assert!(cp.downloaded_bytes > 0 && cp.downloaded_bytes < SIZE, "progress {}", cp.downloaded_bytes);
    assert!(mid.downloaded_bytes > 0);
    let entries: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        entries.iter().any(|n| n.contains(".part")),
        "partial part files must remain after the kill: {entries:?}"
    );
    assert!(!dir.path().join("out.bin").exists(), "final file must not exist yet");

    // Second process (= app restart): resume from the last safe byte offset.
    state.slow.store(false, Ordering::SeqCst);
    let served_before = state.served.load(Ordering::SeqCst);
    let ranges_before = state.range_requests.load(Ordering::SeqCst);
    let marker = tempfile::tempdir().unwrap();
    let marker_file = marker.path().join("ok.txt");
    let mut child2 = spawn_child(dir.path(), &url, &cp_path, Some(&marker_file));
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(st) = child2.try_wait().unwrap() {
            break st;
        }
        if Instant::now() > deadline {
            let _ = child2.kill();
            panic!("resume child timed out");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(status.success(), "resume child failed: {status}");
    assert!(marker_file.is_file(), "resume child did not reach completion");

    let served_resume = state.served.load(Ordering::SeqCst) - served_before;
    let ranges_resume = state.range_requests.load(Ordering::SeqCst) - ranges_before;
    assert!(ranges_resume >= 1, "resume must use Range requests");
    assert!(
        served_resume < SIZE,
        "resume must not start from zero: served {served_resume} of {SIZE} bytes"
    );
    assert!(
        served_resume <= SIZE - cp.downloaded_bytes + 1024 * 1024,
        "resume fetched much more than the remaining bytes (served {served_resume}, checkpoint {})",
        cp.downloaded_bytes
    );

    // Final file is complete and byte-exact; no part files or checkpoint remain.
    let final_path = dir.path().join("out.bin");
    let data = std::fs::read(&final_path).expect("final file must exist");
    assert_eq!(data.len() as u64, SIZE);
    for (i, b) in data.iter().enumerate() {
        if *b != expected_byte(i as u64) {
            panic!("byte {i} corrupted: got {b}, expected {}", expected_byte(i as u64));
        }
    }
    let leftovers: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n != "out.bin" && n != "power-loss-job.json")
        .collect();
    assert!(leftovers.is_empty(), "temp files left behind: {leftovers:?}");
    assert!(read_checkpoint(&cp_path).is_none(), "checkpoint must be removed on completion");
}
