//! Native HTTP download engine.
//!
//! Direct progressive files are downloaded here instead of spawning yt-dlp:
//! resume via HTTP `Range` + `ETag`/`Last-Modified` validation, optional
//! parallel byte-range connections, a shared speed limiter, disk-space
//! checks, retries with back-off and cooperative cancellation.
//!
//! Partial state lives next to the destination file:
//! * `<name>.part`            — single-connection partial data
//! * `<name>.part<i>`         — per-connection partial data (multi-connection)
//! * `<name>.part.meta.json`  — validators + connection layout of the remote
//!
//! If the server reports a changed `ETag`/`Last-Modified` (or the stored meta
//! mismatches, including a changed connection layout), the partial files are
//! wiped and the download restarts from zero — a safe restart instead of a
//! corrupted file.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::cancel::CancelToken;
use super::rate_limit::RateLimiter;
use crate::Result;

const USER_AGENT: &str = "NOVA-Video-Downloader/1.0";
/// Minimum free disk head-room kept at all times (32 MiB).
const MIN_FREE_SPACE: u64 = 32 * 1024 * 1024;
/// Space-check interval (bytes of newly written data).
const SPACE_CHECK_INTERVAL: u64 = 64 * 1024 * 1024;
/// Multi-connection mode requires at least this many bytes per connection.
const MIN_BYTES_PER_CONNECTION: u64 = 1024 * 1024;
/// Maximum number of parallel connections (matches settings clamp).
const MAX_CONNECTIONS: usize = 8;
/// Progress callback cadence (5 Hz keeps the UI smooth without flooding IPC).
const REPORT_INTERVAL: Duration = Duration::from_millis(200);
/// Rolling window used to compute a stable real-time speed.
const SPEED_WINDOW: Duration = Duration::from_millis(1500);
/// Write buffer per connection.
const WRITE_BUFFER: usize = 512 * 1024;

/// A direct-URL download job description.
#[derive(Clone)]
pub struct HttpDownloadSpec {
    pub url: String,
    /// Final destination (must be inside the target folder; validated upstream).
    pub dest_path: PathBuf,
    /// 1–8 parallel connections.
    pub connections: u32,
    /// Shared limiter (may be unlimited).
    pub limiter: Arc<RateLimiter>,
    /// Total reconnect attempts per connection.
    pub retries: u32,
}

/// Progress sample delivered through the callback (~5 Hz).
#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: Option<f64>,
    pub eta_secs: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct HttpDownloadResult {
    pub final_path: PathBuf,
    pub total_bytes: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// Validators persisted between runs.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PartMeta {
    url: String,
    etag: Option<String>,
    last_modified: Option<String>,
    total: Option<u64>,
    /// `n` = multi-connection with `n` ranges, `1` = single stream, `0` = legacy.
    #[serde(default)]
    connections: u32,
}

fn part_name(dest: &Path) -> String {
    dest.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn meta_path(dest: &Path) -> PathBuf {
    dest.with_file_name(format!("{}.part.meta.json", part_name(dest)))
}

fn part_path(dest: &Path, idx: usize) -> PathBuf {
    dest.with_file_name(format!("{}.part{idx}", part_name(dest)))
}

fn single_part_path(dest: &Path) -> PathBuf {
    dest.with_file_name(format!("{}.part", part_name(dest)))
}

fn wipe_parts(dest: &Path) {
    let _ = std::fs::remove_file(meta_path(dest));
    let _ = std::fs::remove_file(single_part_path(dest));
    for i in 0..MAX_CONNECTIONS {
        let _ = std::fs::remove_file(part_path(dest, i));
    }
}

fn part_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Truncate a part file to `max_len` if a previous run left trailing bytes
/// (e.g. layout/size changed). Returns the resulting length.
fn truncate_part(path: &Path, max_len: u64) -> u64 {
    let len = part_len(path);
    if len > max_len {
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(path) {
            if f.set_len(max_len).is_ok() {
                return max_len;
            }
        }
    }
    len.min(max_len)
}

/// Run the download. Returns `NovaError::Cancelled` when the token fires —
/// partial files are kept in that case so a later run can resume.
pub async fn run_http_download<F>(
    spec: HttpDownloadSpec,
    token: CancelToken,
    on_progress: F,
) -> Result<HttpDownloadResult>
where
    F: FnMut(HttpProgress) + Send + 'static,
{
    let mut default_headers = reqwest::header::HeaderMap::new();
    // Ask for raw bytes so byte offsets and Content-Length stay truthful.
    default_headers.insert(
        reqwest::header::ACCEPT_ENCODING,
        reqwest::header::HeaderValue::from_static("identity"),
    );
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .default_headers(default_headers)
        .connect_timeout(Duration::from_secs(20))
        // Fail a stalled body instead of hanging forever; a healthy retry then
        // resumes from the last written byte.
        .read_timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::limited(10))
        // Raw bytes only: transparent decompression would make range offsets
        // and content lengths disagree with what is written to disk.
        .no_gzip()
        .tcp_nodelay(true)
        .pool_max_idle_per_host(MAX_CONNECTIONS)
        .build()
        .map_err(|e| crate::NovaError::Http(e.to_string()))?;

    let dest = spec.dest_path.clone();
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
        let avail = crate::utils::available_space(parent).unwrap_or(u64::MAX);
        if avail < MIN_FREE_SPACE {
            return Err(crate::NovaError::DiskFull { needed: MIN_FREE_SPACE, available: avail });
        }
    }

    // ── 1. probe: range support, size, validators ────────────────────────────
    let (range_ok, total, etag, last_modified) = probe(&client, &spec.url).await?;

    // Empty resource: nothing to stream, just create the (empty) file.
    if total == Some(0) {
        wipe_parts(&dest);
        tokio::fs::write(&dest, b"").await?;
        return Ok(HttpDownloadResult {
            final_path: dest,
            total_bytes: Some(0),
            etag,
            last_modified,
        });
    }

    let n_conns = (spec.connections as usize).clamp(1, MAX_CONNECTIONS);
    let multi_ok = range_ok
        && total.is_some()
        && n_conns > 1
        && total.unwrap() >= n_conns as u64 * MIN_BYTES_PER_CONNECTION;
    // The persisted layout must match, otherwise byte ranges would no longer
    // line up with the part files and the assembled file would be corrupt.
    let layout: u32 = if multi_ok { n_conns as u32 } else { 1 };

    let existing_meta: Option<PartMeta> = std::fs::read_to_string(meta_path(&dest))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());

    let mut resume_ok = existing_meta
        .as_ref()
        .map(|m| {
            m.url == spec.url
                && m.etag == etag
                && m.last_modified == last_modified
                && m.total == total
                && m.connections == layout
        })
        .unwrap_or(false);

    let mut initial = if resume_ok {
        if multi_ok {
            let t = total.unwrap();
            let chunk = t.div_ceil(n_conns as u64);
            let mut sum = 0u64;
            for i in 0..n_conns {
                let start0 = (i as u64) * chunk;
                let end0 = ((i as u64 + 1) * chunk).saturating_sub(1).min(t - 1);
                if start0 > end0 {
                    continue;
                }
                let seg_len = end0 - start0 + 1;
                sum += truncate_part(&part_path(&dest, i), seg_len).min(seg_len);
            }
            sum
        } else {
            part_len(&single_part_path(&dest))
        }
    } else {
        0
    };
    if let Some(t) = total {
        if initial > t {
            resume_ok = false;
            initial = 0;
        }
    }

    if !resume_ok {
        // Resource changed (or first run / layout changed): a safe restart,
        // never a corrupt file.
        wipe_parts(&dest);
        initial = 0;
        let meta = PartMeta {
            url: spec.url.clone(),
            etag: etag.clone(),
            last_modified: last_modified.clone(),
            total,
            connections: layout,
        };
        std::fs::write(meta_path(&dest), serde_json::to_string(&meta)?)?;
    }

    // ── 2. run the engine, with a 5 Hz progress reporter ────────────────────
    let counter = Arc::new(AtomicU64::new(initial));
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let reporter = tokio::spawn(progress_reporter(
        counter.clone(),
        total,
        token.clone(),
        stop_rx,
        on_progress,
    ));

    let run_res = if multi_ok {
        run_multi(&client, &spec, &token, total.unwrap(), &counter, n_conns).await
    } else {
        run_single(&client, &spec, &token, total, &counter).await
    };
    // Let the reporter publish one last real sample (100% on success) even for
    // downloads so fast that they finish before the first 200 ms tick.
    let _ = stop_tx.send(true);
    let _ = reporter.await;

    let result_total = run_res?;

    // ── 3. assemble the final file ───────────────────────────────────────────
    assemble(&dest, multi_ok, result_total).await?;

    tracing::info!(
        "native download complete: {} bytes → {}",
        result_total,
        dest.display()
    );

    Ok(HttpDownloadResult {
        final_path: dest,
        total_bytes: Some(result_total),
        etag,
        last_modified,
    })
}

/// HEAD-less probe with a 1-byte ranged GET.
async fn probe(
    client: &reqwest::Client,
    url: &str,
) -> Result<(bool, Option<u64>, Option<String>, Option<String>)> {
    let resp = client
        .get(url)
        .header("Range", "bytes=0-0")
        .send()
        .await
        .map_err(|e| crate::NovaError::Http(e.to_string()))?;

    let headers = resp.headers().clone();
    let etag = headers.get("etag").and_then(|v| v.to_str().ok()).map(String::from);
    let last_modified =
        headers.get("last-modified").and_then(|v| v.to_str().ok()).map(String::from);

    if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // Usually a zero-byte resource: "bytes */0".
        let total = headers
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('/').next())
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0);
        return Ok((false, Some(total), etag, last_modified));
    }

    if !resp.status().is_success() {
        // 403/404/410… fail fast so the manager can fall back to yt-dlp.
        return Err(crate::NovaError::Http(format!("probe status {}", resp.status())));
    }

    let range_ok = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    let total: Option<u64> = if range_ok {
        headers
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('/').next())
            .and_then(|t| t.trim().parse().ok())
            .filter(|t| *t > 0)
    } else {
        headers
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok())
            .filter(|t| *t > 0)
    };
    Ok((range_ok, total, etag, last_modified))
}

#[allow(clippy::too_many_arguments)]
async fn run_multi(
    client: &reqwest::Client,
    spec: &HttpDownloadSpec,
    token: &CancelToken,
    total: u64,
    counter: &Arc<AtomicU64>,
    n_conns: usize,
) -> Result<u64> {
    let chunk = total.div_ceil(n_conns as u64);

    let mut handles = Vec::with_capacity(n_conns);
    for i in 0..n_conns {
        let start0 = (i as u64) * chunk;
        let end0 = ((i as u64 + 1) * chunk).saturating_sub(1).min(total - 1);
        if start0 > end0 {
            continue;
        }
        let client = client.clone();
        let spec = spec.clone();
        let token = token.clone();
        let counter = counter.clone();
        handles.push(tokio::spawn(async move {
            let part = part_path(&spec.dest_path, i);
            let mut attempt = 0u32;
            loop {
                if token.is_cancelled() {
                    return Err(crate::NovaError::Cancelled);
                }
                let have = part_len(&part).min(end0 - start0 + 1);
                let from = start0 + have;
                if from > end0 {
                    return Ok(());
                }
                match stream_range(&client, &spec.url, from, end0, &part, &spec.limiter, &token, &counter).await {
                    Ok(()) => return Ok(()),
                    Err(crate::NovaError::Cancelled) => return Err(crate::NovaError::Cancelled),
                    Err(e) => {
                        // Progress made during the failed attempt resets the
                        // retry budget, so long downloads survive rare drops.
                        if part_len(&part) > have {
                            attempt = 0;
                        }
                        attempt += 1;
                        if attempt > spec.retries {
                            return Err(e);
                        }
                        tracing::warn!("connection retry {attempt} ({n_conns} total): {e}");
                        tokio::select! {
                            _ = token.cancelled() => return Err(crate::NovaError::Cancelled),
                            _ = tokio::time::sleep(crate::utils::backoff_delay(attempt - 1)) => {}
                        }
                    }
                }
            }
        }));
    }

    let mut first_err: Option<crate::NovaError> = None;
    for h in handles {
        match h.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(join_err) => {
                if first_err.is_none() {
                    first_err = Some(crate::NovaError::Other(format!("task: {join_err}")));
                }
            }
        }
    }
    if let Some(e) = first_err {
        return Err(e);
    }
    Ok(total)
}

/// Stream one byte range into a part file (append-only; the caller resumes
/// from the current file length).
#[allow(clippy::too_many_arguments)]
async fn stream_range(
    client: &reqwest::Client,
    url: &str,
    from: u64,
    to: u64,
    part: &Path,
    limiter: &RateLimiter,
    token: &CancelToken,
    counter: &Arc<AtomicU64>,
) -> Result<()> {
    let resp = client
        .get(url)
        .header("Range", format!("bytes={from}-{to}"))
        .send()
        .await
        .map_err(|e| crate::NovaError::Http(e.to_string()))?;

    if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        return Ok(()); // slice already complete
    }
    if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        if resp.status().is_success() {
            // A 200 here would stream the whole file into one slice.
            return Err(crate::NovaError::Http("server ignored range request".into()));
        }
        return Err(crate::NovaError::Http(format!("status {}", resp.status())));
    }

    let file = tokio::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .append(true)
        .open(part)
        .await?;
    let mut writer = tokio::io::BufWriter::with_capacity(WRITE_BUFFER, file);

    let mut stream = resp.bytes_stream();
    let mut since_space_check = 0u64;
    let mut stream_err: Option<crate::NovaError> = None;

    loop {
        tokio::select! {
            _ = token.cancelled() => {
                writer.flush().await?;
                return Err(crate::NovaError::Cancelled);
            }
            chunk = stream.next() => {
                match chunk {
                    None => break,
                    Some(Err(e)) => {
                        stream_err = Some(crate::NovaError::Http(e.to_string()));
                        break;
                    }
                    Some(Ok(bytes)) => {
                        limiter.acquire(bytes.len() as u64).await;
                        if let Err(e) = writer.write_all(&bytes).await {
                            let _ = writer.flush().await;
                            return Err(crate::NovaError::Io(e));
                        }
                        counter.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                        since_space_check += bytes.len() as u64;
                        if since_space_check >= SPACE_CHECK_INTERVAL {
                            since_space_check = 0;
                            writer.flush().await?;
                            check_space(part)?;
                        }
                    }
                }
            }
        }
    }
    // Always flush buffered bytes so an error never loses counted progress
    // and the next resume starts from the exact file length.
    writer.flush().await?;
    if let Some(e) = stream_err {
        return Err(e);
    }
    Ok(())
}

fn retryable_status(status: reqwest::StatusCode) -> bool {
    status.is_server_error()
        || status == reqwest::StatusCode::REQUEST_TIMEOUT
        || status == reqwest::StatusCode::TOO_MANY_REQUESTS
}

#[allow(unused_assignments)]
async fn run_single(
    client: &reqwest::Client,
    spec: &HttpDownloadSpec,
    token: &CancelToken,
    total: Option<u64>,
    counter: &Arc<AtomicU64>,
) -> Result<u64> {
    let dest = &spec.dest_path;
    let part = single_part_path(dest);
    let mut attempt = 0u32;

    loop {
        if token.is_cancelled() {
            return Err(crate::NovaError::Cancelled);
        }
        let have = part_len(&part);
        if let Some(t) = total {
            if have >= t {
                return Ok(t);
            }
        }

        let mut request = client.get(spec.url.as_str());
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let resp = match request.send().await {
            Ok(r) => r,
            Err(e) => {
                let err = crate::NovaError::Http(e.to_string());
                attempt += 1;
                if attempt > spec.retries {
                    return Err(err);
                }
                tokio::select! {
                    _ = token.cancelled() => return Err(crate::NovaError::Cancelled),
                    _ = tokio::time::sleep(crate::utils::backoff_delay(attempt - 1)) => {}
                }
                continue;
            }
        };

        if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            if let Some(t) = total {
                if have >= t {
                    return Ok(t);
                }
            }
            return Err(crate::NovaError::Http(format!("status {}", resp.status())));
        }
        if !resp.status().is_success() {
            let err = crate::NovaError::Http(format!("status {}", resp.status()));
            if !retryable_status(resp.status()) {
                return Err(err);
            }
            attempt += 1;
            if attempt > spec.retries {
                return Err(err);
            }
            tokio::select! {
                _ = token.cancelled() => return Err(crate::NovaError::Cancelled),
                _ = tokio::time::sleep(crate::utils::backoff_delay(attempt - 1)) => {}
            }
            continue;
        }

        // Server ignored Range while we asked for a resume → restart safely.
        let restart = resp.status() == reqwest::StatusCode::OK && have > 0;
        if restart {
            counter.fetch_sub(have.min(counter.load(Ordering::Relaxed)), Ordering::Relaxed);
            std::fs::remove_file(&part).ok();
        }

        let file = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .append(!restart && have > 0)
            .open(&part)
            .await?;
        let mut writer = tokio::io::BufWriter::with_capacity(WRITE_BUFFER, file);
        let mut stream = resp.bytes_stream();
        let mut since_space_check = 0u64;
        let mut last_err: Option<crate::NovaError> = None;

        loop {
            tokio::select! {
                _ = token.cancelled() => {
                    writer.flush().await?;
                    return Err(crate::NovaError::Cancelled);
                }
                chunk = stream.next() => {
                    match chunk {
                        None => break,
                        Some(Err(e)) => {
                            last_err = Some(crate::NovaError::Http(e.to_string()));
                            break;
                        }
                        Some(Ok(bytes)) => {
                            spec.limiter.acquire(bytes.len() as u64).await;
                            if let Err(e) = writer.write_all(&bytes).await {
                                let _ = writer.flush().await;
                                last_err = Some(crate::NovaError::Io(e));
                                break;
                            }
                            counter.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                            since_space_check += bytes.len() as u64;
                            if since_space_check >= SPACE_CHECK_INTERVAL {
                                since_space_check = 0;
                                writer.flush().await?;
                                check_space(&part)?;
                            }
                        }
                    }
                }
            }
        }
        // Flush before inspecting the outcome so resume lengths and progress
        // counters always match what is actually on disk.
        writer.flush().await?;

        if last_err.is_none() {
            let done = part_len(&part);
            match total {
                Some(t) if done >= t => return Ok(t),
                Some(_) => {
                    // Stream ended early without an error: retry the remainder.
                    last_err = Some(crate::NovaError::Incomplete);
                }
                None => return Ok(done),
            }
        }

        // Progress made during this attempt resets the retry budget.
        if part_len(&part) > have {
            attempt = 0;
        }
        attempt += 1;
        if attempt > spec.retries {
            return Err(last_err.unwrap_or(crate::NovaError::Incomplete));
        }
        tokio::select! {
            _ = token.cancelled() => return Err(crate::NovaError::Cancelled),
            _ = tokio::time::sleep(crate::utils::backoff_delay(attempt - 1)) => {}
        }
    }
}

async fn progress_reporter<F: FnMut(HttpProgress) + Send + 'static>(
    counter: Arc<AtomicU64>,
    total: Option<u64>,
    token: CancelToken,
    mut stop: tokio::sync::watch::Receiver<bool>,
    mut cb: F,
) {
    let mut window: VecDeque<(Instant, u64)> = VecDeque::with_capacity(16);
    let mut smoothed = 0.0f64;
    // Skip the immediate first tick (speed would be meaningless with dt=0)
    // and report 5 times per second afterwards.
    let start = tokio::time::Instant::now() + REPORT_INTERVAL;
    let mut tick = tokio::time::interval_at(start, REPORT_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            // Cancelled: the manager has already switched the job to paused /
            // cancelled and dropped its live sample, so stay silent.
            _ = token.cancelled() => {
                return;
            }
            // Engine finished (success or failure): publish the final counters.
            _ = stop.changed() => {
                cb(sample(&counter, total, &mut window, &mut smoothed));
                return;
            }
            _ = tick.tick() => {
                cb(sample(&counter, total, &mut window, &mut smoothed));
            }
        }
    }
}

/// Compute a stable real-time speed over a rolling window (then lightly
/// smoothed) instead of the jittery delta of a single 200 ms sample.
fn sample(
    counter: &Arc<AtomicU64>,
    total: Option<u64>,
    window: &mut VecDeque<(Instant, u64)>,
    smoothed: &mut f64,
) -> HttpProgress {
    let now_bytes = counter.load(Ordering::Relaxed);
    let now = Instant::now();
    window.push_back((now, now_bytes));
    while window.len() > 2 {
        match window.front() {
            Some((t0, _)) if now.duration_since(*t0) > SPEED_WINDOW => {
                window.pop_front();
            }
            _ => break,
        }
    }
    let (t0, b0) = window.front().copied().unwrap_or((now, now_bytes));
    let span = now.duration_since(t0).as_secs_f64();
    let raw = if span >= 0.15 {
        now_bytes.saturating_sub(b0) as f64 / span
    } else {
        *smoothed
    };
    let speed = if *smoothed <= 0.0 {
        raw
    } else {
        *smoothed * 0.65 + raw * 0.35
    };
    *smoothed = speed.max(0.0);
    let eta = if *smoothed > 1.0 {
        total.and_then(|t| {
            if t > now_bytes {
                Some(((t - now_bytes) as f64 / *smoothed).ceil() as u64)
            } else {
                Some(0)
            }
        })
    } else {
        None
    };
    HttpProgress {
        downloaded: now_bytes,
        total,
        speed_bps: Some(*smoothed),
        eta_secs: eta,
    }
}

fn check_space(path: &Path) -> Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    let avail = crate::utils::available_space(parent).unwrap_or(u64::MAX);
    if avail < MIN_FREE_SPACE {
        return Err(crate::NovaError::DiskFull { needed: MIN_FREE_SPACE, available: avail });
    }
    Ok(())
}

/// Concatenate parts into the destination file and clean up.
async fn assemble(dest: &Path, multi: bool, total: u64) -> Result<()> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let mut out = tokio::fs::File::create(dest).await?;
    let mut written = 0u64;

    let sources: Vec<PathBuf> = if multi {
        (0..MAX_CONNECTIONS).map(|i| part_path(dest, i)).filter(|p| p.exists()).collect()
    } else {
        vec![single_part_path(dest)]
    };

    let mut buf = vec![0u8; 1 << 20];
    for src in sources {
        let mut f = tokio::fs::File::open(&src).await?;
        loop {
            let n = f.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).await?;
            written += n as u64;
        }
    }
    out.flush().await?;
    out.sync_all().await?;
    drop(out);

    if written != total {
        tracing::error!("assemble mismatch: wrote {written}, expected {total}");
        // Keep partial files so a later resume can repair the data.
        let _ = std::fs::remove_file(dest);
        return Err(crate::NovaError::Incomplete);
    }

    let _ = std::fs::remove_file(meta_path(dest));
    let _ = std::fs::remove_file(single_part_path(dest));
    for i in 0..MAX_CONNECTIONS {
        let _ = std::fs::remove_file(part_path(dest, i));
    }
    Ok(())
}
