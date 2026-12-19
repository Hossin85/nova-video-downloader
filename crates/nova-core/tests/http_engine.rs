//! Integration tests for the native HTTP engine against a local test server:
//! multi-connection byte-range download, real progress reporting, assembled
//! file integrity and cleanup.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nova_core::downloader::cancel::CancelToken;
use nova_core::downloader::http::{run_http_download, HttpDownloadSpec, HttpProgress};
use nova_core::downloader::rate_limit::RateLimiter;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn test_body(len: usize) -> Vec<u8> {
    // Deterministic, non-repeating-enough payload to catch mis-assembled ranges.
    (0..len).map(|i| ((i * 31 + 17) % 251) as u8).collect()
}

/// Minimal HTTP/1.1 server supporting `Range: bytes=a-b` (and `a-`).
async fn spawn_server(body: Vec<u8>) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let body = Arc::new(body);
    let requests = Arc::new(AtomicUsize::new(0));
    let req_counter = requests.clone();

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { break };
            let body = body.clone();
            let req_counter = req_counter.clone();
            tokio::spawn(async move {
                let _ = handle_conn(stream, body, req_counter).await;
            });
        }
    });
    (addr, requests)
}

async fn handle_conn(
    mut stream: TcpStream,
    body: Arc<Vec<u8>>,
    requests: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 512];
    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    requests.fetch_add(1, Ordering::Relaxed);
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.lines();
    let method = lines
        .next()
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or("GET")
        .to_string();
    let mut range: Option<(usize, usize)> = None;
    for line in lines {
        let lower = line.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("range:") {
            let v = v.trim();
            if let Some(spec) = v.strip_prefix("bytes=") {
                let mut parts = spec.split('-');
                let start = parts.next().and_then(|s| s.trim().parse::<usize>().ok());
                let end = parts
                    .next()
                    .and_then(|s| s.trim().parse::<usize>().ok());
                if let Some(s) = start {
                    range = Some((s, end.unwrap_or(body.len() - 1)));
                }
            }
        }
    }

    let total = body.len();
    if method == "HEAD" {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await?;
        return Ok(());
    }

    let (status, start, end) = match range {
        Some((s, e)) => {
            let e = e.min(total - 1);
            if s >= total {
                let resp = format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                stream.write_all(resp.as_bytes()).await?;
                return Ok(());
            }
            ("206 Partial Content", s, e)
        }
        None => ("200 OK", 0, total - 1),
    };
    let len = end - start + 1;
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {len}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n"
    );
    if status.starts_with("206") {
        head.push_str(&format!("Content-Range: bytes {start}-{end}/{total}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;

    // Pace the body so the progress reporter gets several real samples.
    let slice = &body[start..=end];
    for chunk in slice.chunks(16 * 1024) {
        stream.write_all(chunk).await?;
        tokio::time::sleep(Duration::from_millis(4)).await;
    }
    let _ = stream.shutdown().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multi_connection_download_reports_real_progress() {
    let body = test_body(8 * 1024 * 1024);
    let (addr, requests) = spawn_server(body.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("clip.mp4");

    let spec = HttpDownloadSpec {
        url: format!("http://{addr}/file.mp4"),
        dest_path: dest.clone(),
        connections: 4,
        limiter: Arc::new(RateLimiter::new(0)),
        retries: 2,
        headers: Vec::new(),
        job_id: None,
        filename: None,
        checkpoint_file: None,
    };

    let samples: Arc<Mutex<Vec<HttpProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = samples.clone();
    let result = run_http_download(spec, CancelToken::new(), move |p| {
        sink.lock().unwrap().push(p);
    })
    .await
    .expect("download should succeed");

    assert_eq!(result.total_bytes, Some(body.len() as u64));
    let written = std::fs::read(&dest).unwrap();
    assert_eq!(written.len(), body.len());
    assert!(written == body, "assembled file must match the source bytes");

    // probe + one ranged request per connection.
    assert!(
        requests.load(Ordering::Relaxed) >= 5,
        "expected parallel range requests, got {}",
        requests.load(Ordering::Relaxed)
    );

    let samples = samples.lock().unwrap().clone();
    assert!(!samples.is_empty(), "progress callback must fire");
    let mut prev = 0u64;
    let mut saw_speed = false;
    for s in &samples {
        assert!(s.downloaded >= prev, "downloaded bytes must be monotonic");
        prev = s.downloaded;
        assert_eq!(s.total, Some(body.len() as u64));
        if s.speed_bps.unwrap_or(0.0) > 0.0 {
            saw_speed = true;
        }
    }
    assert!(saw_speed, "a real positive speed must be reported");

    // No partial artifacts left behind after assembly.
    let leftovers: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n != "clip.mp4")
        .collect();
    assert!(leftovers.is_empty(), "partial files left: {leftovers:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn single_connection_reports_percent_from_bytes() {
    let body = test_body(1024 * 1024);
    let (addr, _) = spawn_server(body.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("small.mp4");

    let spec = HttpDownloadSpec {
        url: format!("http://{addr}/small.mp4"),
        dest_path: dest.clone(),
        connections: 1,
        limiter: Arc::new(RateLimiter::new(0)),
        retries: 1,
        headers: Vec::new(),
        job_id: None,
        filename: None,
        checkpoint_file: None,
    };

    let last: Arc<Mutex<Option<HttpProgress>>> = Arc::new(Mutex::new(None));
    let sink = last.clone();
    run_http_download(spec, CancelToken::new(), move |p| {
        *sink.lock().unwrap() = Some(p);
    })
    .await
    .unwrap();

    assert_eq!(std::fs::read(&dest).unwrap(), body);
    let last = last.lock().unwrap().unwrap();
    assert!(last.downloaded > 0);
    assert_eq!(last.total, Some(body.len() as u64));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn speed_limit_caps_real_throughput_and_reports_real_speed() {
    // 768 KiB served over one connection with a 384 KiB/s limit: the download
    // must take about two seconds and the reported speed must stay near the cap.
    let body = test_body(768 * 1024);
    let (addr, _) = spawn_server(body.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("limited.mp4");
    let limit_bps: u64 = 384 * 1024;

    let spec = HttpDownloadSpec {
        url: format!("http://{addr}/limited.mp4"),
        dest_path: dest.clone(),
        connections: 1,
        limiter: Arc::new(RateLimiter::new(limit_bps)),
        retries: 1,
        headers: Vec::new(),
        job_id: None,
        filename: None,
        checkpoint_file: None,
    };

    let peak = Arc::new(AtomicU64::new(0));
    let peak_sink = peak.clone();
    let started = std::time::Instant::now();
    run_http_download(spec, CancelToken::new(), move |p| {
        let speed = p.speed_bps.unwrap_or(0.0) as u64;
        peak_sink.fetch_max(speed, Ordering::Relaxed);
    })
    .await
    .unwrap();
    let elapsed = started.elapsed();

    assert_eq!(std::fs::read(&dest).unwrap(), body);
    // ~2 s expected; allow generous slack for startup/scheduling.
    assert!(
        elapsed >= Duration::from_millis(1500),
        "limit was not enforced: finished in {elapsed:?}"
    );
    let peak = peak.load(Ordering::Relaxed) as f64;
    assert!(
        peak > limit_bps as f64 * 0.5 && peak < limit_bps as f64 * 1.8,
        "reported speed {peak:.0} B/s should be close to the {limit_bps} B/s cap"
    );
}
