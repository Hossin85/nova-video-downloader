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
//! * `<name>.part.meta.json`  — validators of the remote resource
//!
//! If the server reports a changed `ETag`/`Last-Modified` (or the stored meta
//! mismatches), the partial files are wiped and the download restarts from
//! zero — a safe restart instead of a corrupted file.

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

/// Progress sample delivered through the callback (~3 Hz).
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
    for i in 0..8 {
        let _ = std::fs::remove_file(part_path(dest, i));
    }
}

fn sum_part_sizes(dest: &Path) -> u64 {
    let mut total = 0u64;
    for i in 0..8 {
        if let Ok(m) = std::fs::metadata(part_path(dest, i)) {
            total += m.len();
        }
    }
    total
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
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(8))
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

    let existing_meta: Option<PartMeta> = std::fs::read_to_string(meta_path(&dest))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());

    let resume_valid = existing_meta
        .as_ref()
        .map(|m| {
            m.url == spec.url && m.etag == etag && m.last_modified == last_modified && m.total == total
        })
        .unwrap_or(false);

    if !resume_valid {
        // Resource changed (or first run): a safe restart, never a corrupt file.
        wipe_parts(&dest);
        let meta = PartMeta {
            url: spec.url.clone(),
            etag: etag.clone(),
            last_modified: last_modified.clone(),
            total,
        };
        std::fs::write(meta_path(&dest), serde_json::to_string(&meta)?)?;
    }

    let n_conns = spec.connections.min(8) as usize;
    let multi_ok = range_ok
        && total.is_some()
        && spec.connections > 1
        && total.unwrap() >= spec.connections as u64 * MIN_BYTES_PER_CONNECTION;

    let mut initial = if resume_valid {
        if multi_ok {
            sum_part_sizes(&dest)
        } else {
            std::fs::metadata(single_part_path(&dest)).map(|m| m.len()).unwrap_or(0)
        }
    } else {
        0
    };
    if let Some(t) = total {
        if initial > t {
            initial = 0;
            wipe_parts(&dest);
        }
    }

    // ── 2. run the engine, with a 3 Hz progress reporter ────────────────────
    let counter = Arc::new(AtomicU64::new(initial));
    let reporter = tokio::spawn(progress_reporter(
        counter.clone(),
        total,
        token.clone(),
        on_progress,
    ));

    let run_res = if multi_ok {
        run_multi(&client, &spec, &token, total.unwrap(), &counter, n_conns).await
    } else {
        run_single(&client, &spec, &token, total, &counter).await
    };
    reporter.abort();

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
                let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                let from = start0 + have.min(end0 - start0 + 1);
                if from > end0 {
                    return Ok(());
                }
                match stream_range(&client, &spec.url, from, end0, &part, &spec.limiter, &token, &counter).await {
                    Ok(()) => return Ok(()),
                    Err(crate::NovaError::Cancelled) => return Err(crate::NovaError::Cancelled),
                    Err(e) => {
                        attempt += 1;
                        if attempt > spec.retries.max(1) {
                            return Err(e);
                        }
                        tracing::warn!("connection retry {attempt} ({n_conns} total): {e}");
                        tokio::time::sleep(crate::utils::backoff_delay(attempt - 1)).await;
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

/// Stream one byte range into a part file.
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
    if !resp.status().is_success() {
        return Err(crate::NovaError::Http(format!("status {}", resp.status())));
    }

    let cur = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    // Server ignored Range → the body restarts from byte 0: truncate the part
    // and correct the shared counter so totals stay accurate.
    let restart = resp.status() == reqwest::StatusCode::OK;
    if restart {
        counter.fetch_sub(cur.min(counter.load(Ordering::Relaxed)), Ordering::Relaxed);
        std::fs::remove_file(part).ok();
    }

    let file = tokio::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .append(!restart)
        .open(part)
        .await?;
    let mut writer = tokio::io::BufWriter::with_capacity(1 << 20, file);

    let mut stream = resp.bytes_stream();
    let mut since_space_check = 0u64;

    loop {
        tokio::select! {
            _ = token.cancelled() => {
                writer.flush().await?;
                return Err(crate::NovaError::Cancelled);
            }
            chunk = stream.next() => {
                match chunk {
                    None => break,
                    Some(Err(e)) => return Err(crate::NovaError::Http(e.to_string())),
                    Some(Ok(bytes)) => {
                        limiter.acquire(bytes.len() as u64).await;
                        writer.write_all(&bytes).await?;
                        counter.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                        since_space_check += bytes.len() as u64;
                        if since_space_check >= SPACE_CHECK_INTERVAL {
                            since_space_check = 0;
                            check_space(part)?;
                        }
                    }
                }
            }
        }
    }
    writer.flush().await?;
    Ok(())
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
    let mut last_err: Option<crate::NovaError> = None;

    loop {
        if token.is_cancelled() {
            return Err(crate::NovaError::Cancelled);
        }
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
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
                last_err = Some(crate::NovaError::Http(e.to_string()));
                attempt += 1;
                if attempt > spec.retries.max(1) {
                    return Err(last_err.unwrap());
                }
                tokio::time::sleep(crate::utils::backoff_delay(attempt - 1)).await;
                continue;
            }
        };
        if !resp.status().is_success() {
            last_err = Some(crate::NovaError::Http(format!("status {}", resp.status())));
            attempt += 1;
            if attempt > spec.retries.max(1) {
                return Err(last_err.unwrap());
            }
            tokio::time::sleep(crate::utils::backoff_delay(attempt - 1)).await;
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
            .append(!restart)
            .open(&part)
            .await?;
        let mut writer = tokio::io::BufWriter::with_capacity(1 << 20, file);
        let mut stream = resp.bytes_stream();
        let mut since_space_check = 0u64;
        last_err = None;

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
                                last_err = Some(crate::NovaError::Io(e));
                                break;
                            }
                            counter.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                            since_space_check += bytes.len() as u64;
                            if since_space_check >= SPACE_CHECK_INTERVAL {
                                since_space_check = 0;
                                if let Err(e) = check_space(&part) {
                                    return Err(e);
                                }
                            }
                        }
                    }
                }
            }
        }
        writer.flush().await?;

        if last_err.is_none() {
            let done = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            match total {
                Some(t) if done >= t => return Ok(t),
                Some(_) => {
                    // Stream ended early without an error: retry the remainder.
                    last_err = Some(crate::NovaError::Incomplete);
                }
                None => return Ok(done),
            }
        }

        attempt += 1;
        if attempt > spec.retries.max(1) {
            return Err(last_err.unwrap());
        }
        tokio::time::sleep(crate::utils::backoff_delay(attempt - 1)).await;
    }
}

async fn progress_reporter<F: FnMut(HttpProgress) + Send + 'static>(
    counter: Arc<AtomicU64>,
    total: Option<u64>,
    token: CancelToken,
    mut cb: F,
) {
    let mut last = 0u64;
    let mut last_t = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(300));
    loop {
        tokio::select! {
            _ = token.cancelled() => {
                cb(sample(&counter, total, &mut last, &mut last_t));
                return;
            }
            _ = tick.tick() => {
                cb(sample(&counter, total, &mut last, &mut last_t));
            }
        }
    }
}

fn sample(
    counter: &Arc<AtomicU64>,
    total: Option<u64>,
    last: &mut u64,
    last_t: &mut Instant,
) -> HttpProgress {
    let now = counter.load(Ordering::Relaxed);
    let dt = last_t.elapsed().as_secs_f64().max(0.001);
    let speed = (now.saturating_sub(*last)) as f64 / dt;
    *last = now;
    *last_t = Instant::now();
    let eta = if speed > 1.0 {
        total.map(|t| ((t - now.min(t)) as f64 / speed).ceil() as u64)
    } else {
        None
    };
    HttpProgress {
        downloaded: now,
        total,
        speed_bps: Some(speed),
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
        (0..8).map(|i| part_path(dest, i)).filter(|p| p.exists()).collect()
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
        return Err(crate::NovaError::Incomplete);
    }

    let _ = std::fs::remove_file(meta_path(dest));
    let _ = std::fs::remove_file(single_part_path(dest));
    for i in 0..8 {
        let _ = std::fs::remove_file(part_path(dest, i));
    }
    Ok(())
}
