//! Integration tests for the native HTTP engine against a small local test
//! server that supports Range requests, ETags and resume semantics.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use nova_core::downloader::{CancelToken, HttpDownloadSpec, RateLimiter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Deterministic payload byte: depends on the etag version so a stale resume
/// attempt produces visibly different content.
fn expected_byte(i: u64, version: u64) -> u8 {
    ((i.wrapping_mul(7)).wrapping_add(version.wrapping_mul(31)).wrapping_add(i / 256)) as u8
}

struct ServerState {
    version: AtomicU64,
    requests: AtomicU64,
}

async fn spawn_server(state: Arc<ServerState>) -> String {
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

async fn handle_conn(mut stream: TcpStream, state: Arc<ServerState>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    // Read until end of headers.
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
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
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

    // Path grammar: /size/<bytes>?version=<n>
    let path_q = path.split('?').collect::<Vec<_>>();
    let segs: Vec<&str> = path_q[0].split('/').filter(|s| !s.is_empty()).collect();
    let size: u64 = segs.get(1).and_then(|s| s.parse().ok()).unwrap_or(1024 * 1024);
    let version = state.version.load(Ordering::SeqCst);
    state.requests.fetch_add(1, Ordering::SeqCst);

    let (status, body_from, body_to) = if let Some(r) = range.strip_prefix("bytes=") {
        let mut it = r.split('-');
        let a: u64 = it.next().unwrap_or("0").parse().unwrap_or(0);
        let b: Option<u64> = it.next().and_then(|s| s.parse().ok());
        let to = b.unwrap_or(size - 1).min(size.saturating_sub(1));
        if a >= size {
            (
                "HTTP/1.1 416 Requested Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\n".to_string(),
                0,
                0,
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

    let len = if status.starts_with("HTTP/1.1 416") {
        0
    } else {
        body_to.saturating_sub(body_from) + 1
    };
    let mut resp = format!(
        "{status}Accept-Ranges: bytes\r\nContent-Length: {len}\r\nETag: \"v{version}\"\r\nLast-Modified: Mon, 01 Jan 2026 00:00:00 GMT\r\n\r\n"
    );
    stream.write_all(resp.as_bytes()).await.unwrap();
    // Write the body in 64 KiB chunks — byte-per-call syscalls are far too slow.
    let mut buf = Vec::with_capacity(65536);
    let mut i = body_from;
    while i <= body_to {
        buf.push(expected_byte(i, version));
        if buf.len() == 65536 {
            // The client may cancel mid-stream (resume tests): that is expected.
            if stream.write_all(&buf).await.is_err() {
                return;
            }
            buf.clear();
        }
        i += 1;
    }
    if !buf.is_empty() && stream.write_all(&buf).await.is_err() {
        return;
    }
    let _ = stream.flush().await;
    resp.clear();
}

fn spec(url: &str, dir: &std::path::Path, conns: u32) -> HttpDownloadSpec {
    HttpDownloadSpec {
        url: url.to_string(),
        dest_path: dir.join("out.bin"),
        connections: conns,
        limiter: Arc::new(RateLimiter::new(0)),
        retries: 3,
        headers: Vec::new(),
        job_id: None,
        filename: None,
        checkpoint_file: None,
    }
}

fn assert_content(path: &std::path::Path, size: u64, version: u64) {
    let data = std::fs::read(path).unwrap();
    assert_eq!(data.len() as u64, size);
    for (i, b) in data.iter().take(4096).enumerate() {
        assert_eq!(*b, expected_byte(i as u64, version), "byte {i} mismatch");
    }
    // also check the tail
    for i in (size - 1024)..size {
        assert_eq!(data[i as usize], expected_byte(i, version), "byte {i} mismatch");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_with_parallel_connections() {
    let state = Arc::new(ServerState { version: AtomicU64::new(1), requests: AtomicU64::new(0) });
    let url = spawn_server(state).await;
    let dir = tempfile::tempdir().unwrap();
    let spec = spec(&format!("{url}/size/1048576"), dir.path(), 4);

    let res = nova_core::downloader::run_http_download(spec, CancelToken::new(), |_| {}).await.unwrap();
    assert_eq!(res.total_bytes, Some(1048576));
    assert_content(&res.final_path, 1048576, 1);
    // parts cleaned up
    assert!(dir.path().read_dir().unwrap().count() == 1, "only out.bin must remain");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resumes_after_cancel() {
    let state = Arc::new(ServerState { version: AtomicU64::new(1), requests: AtomicU64::new(0) });
    let url = spawn_server(state).await;
    let dir = tempfile::tempdir().unwrap();
    // 8 MiB so the first run cannot finish before we cancel.
    let size = 8 * 1024 * 1024;

    // First run: throttled to 1 MB/s so it is guaranteed to still be running
    // when we cancel at ~300 ms (~300 KB downloaded).
    let token = CancelToken::new();
    let mut spec = spec(&format!("{url}/size/{size}"), dir.path(), 3);
    spec.limiter = Arc::new(RateLimiter::new(1_000_000));
    let run = {
        let token = token.clone();
        let spec = spec.clone();
        tokio::spawn(async move { nova_core::downloader::run_http_download(spec, token, |_| {}).await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    token.cancel();
    let res = run.await.unwrap();
    assert!(matches!(res, Err(nova_core::NovaError::Cancelled)), "expected Cancelled, got {:?}", res.map(|r| r.total_bytes));

    // Part files must exist (partial data kept for resume).
    let leftovers: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert!(!leftovers.is_empty(), "partial files must be kept");

    // Second run: unlimited speed, resumes from the kept parts and completes.
    spec.limiter = Arc::new(RateLimiter::new(0));
    let res2 = nova_core::downloader::run_http_download(spec, CancelToken::new(), |_| {}).await.unwrap();
    assert_eq!(res2.total_bytes, Some(size));
    assert_content(&res2.final_path, size, 1);
    assert!(dir.path().read_dir().unwrap().count() == 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restarts_when_server_changes() {
    let state = Arc::new(ServerState { version: AtomicU64::new(1), requests: AtomicU64::new(0) });
    let url = spawn_server(state.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let size = 6 * 1024 * 1024;

    // Throttled first run so the cancel lands mid-download.
    let token = CancelToken::new();
    let mut spec = spec(&format!("{url}/size/{size}"), dir.path(), 2);
    spec.limiter = Arc::new(RateLimiter::new(1_000_000));
    let run = {
        let token = token.clone();
        let spec = spec.clone();
        tokio::spawn(async move { nova_core::downloader::run_http_download(spec, token, |_| {}).await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    token.cancel();
    let _ = run.await.unwrap();

    // The remote resource changes between runs.
    state.version.store(2, Ordering::SeqCst);

    // Resuming must refuse to merge parts from different versions: the
    // partial data is kept untouched and a clear ResumeImpossible error is
    // returned (the app's Retry button is the explicit user decision that
    // clears the stale parts and starts over).
    spec.limiter = Arc::new(RateLimiter::new(0));
    let res = nova_core::downloader::run_http_download(spec.clone(), CancelToken::new(), |_| {}).await;
    assert!(
        matches!(res, Err(nova_core::NovaError::ResumeImpossible(_))),
        "expected ResumeImpossible, got {:?}",
        res.map(|r| r.total_bytes)
    );
    assert!(
        !dir.path().read_dir().unwrap().all(|e| e.unwrap().file_name() == "out.bin"),
        "partial data must be kept after ResumeImpossible"
    );

    // Explicit retry: clear the incompatible parts, then download fresh.
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let p = entry.unwrap().path();
        if p.file_name().map(|n| n != "out.bin").unwrap_or(false) {
            std::fs::remove_file(p).unwrap();
        }
    }
    let res = nova_core::downloader::run_http_download(spec, CancelToken::new(), |_| {}).await.unwrap();
    // Content must match the NEW version (proves the stale parts were wiped).
    assert_content(&res.final_path, size, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn single_connection_fallback_works() {
    let state = Arc::new(ServerState { version: AtomicU64::new(1), requests: AtomicU64::new(0) });
    let url = spawn_server(state).await;
    let dir = tempfile::tempdir().unwrap();
    // 512 KiB → below the multi-connection threshold (1 MiB per connection).
    let spec = spec(&format!("{url}/size/524288"), dir.path(), 4);
    let res = nova_core::downloader::run_http_download(spec, CancelToken::new(), |_| {}).await.unwrap();
    assert_content(&res.final_path, 524288, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn progress_callback_fires() {
    let state = Arc::new(ServerState { version: AtomicU64::new(1), requests: AtomicU64::new(0) });
    let url = spawn_server(state).await;
    let dir = tempfile::tempdir().unwrap();
    let spec = spec(&format!("{url}/size/2097152"), dir.path(), 2);
    let hits = Arc::new(AtomicU64::new(0));
    let hits2 = hits.clone();
    let res = nova_core::downloader::run_http_download(spec, CancelToken::new(), move |p| {
        hits2.fetch_add(1, Ordering::Relaxed);
        assert!(p.speed_bps.unwrap_or(0.0) >= 0.0);
    })
    .await
    .unwrap();
    assert!(hits.load(Ordering::Relaxed) >= 1, "progress callback must fire");
    assert_content(&res.final_path, 2097152, 1);
}
