//! The download manager: queue scheduling, job lifecycle (pause / resume /
//! cancel / retry), filename-conflict resolution and engine dispatch.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;

use nova_core::database::repo::{self, DownloadRecord, DownloadStatus};
use nova_core::database::Db;
use nova_core::downloader::args::{build_ytdlp_args, SubtitleMode, YtDlpPlan};
use nova_core::downloader::checkpoint::{
    checkpoint_path, read_checkpoint, remove_checkpoint, write_checkpoint, DownloadCheckpoint,
};
use nova_core::downloader::{run_http_download, CancelToken, HttpDownloadSpec, RateLimiter};
use nova_core::security::filename;
use nova_core::settings::Settings;

use crate::downloader::ytdlp::{run_ytdlp, YtUpdate};
use crate::paths::AppPaths;
use crate::system::engines;

/// Event channel pushed to the frontend on `nova://dl`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DlEvent {
    State {
        id: String,
        status: DownloadStatus,
        error: Option<String>,
        error_code: Option<String>,
    },
    Progress {
        id: String,
        percent: f64,
        downloaded: u64,
        total: Option<u64>,
        speed_bps: Option<f64>,
        eta_secs: Option<u64>,
    },
    Conflict {
        id: String,
        new_path: String,
        existing_path: String,
    },
}

/// User's answer to a filename conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictChoice {
    Rename,
    Overwrite,
    Skip,
}

/// Latest progress snapshot per job (for UI rehydration).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveProgress {
    pub percent: f64,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: Option<f64>,
    pub eta_secs: Option<u64>,
}

pub struct JobHandle {
    pub id: String,
    pub token: CancelToken,
    pub running: AtomicBool,
    pub conflict_tx: Mutex<Option<oneshot::Sender<ConflictChoice>>>,
}

pub struct DownloadManager {
    app: AppHandle,
    db: Arc<Db>,
    settings: Arc<RwLock<Settings>>,
    paths: Arc<AppPaths>,
    self_weak: Weak<DownloadManager>,
    jobs: Mutex<HashMap<String, Arc<JobHandle>>>,
    live: Mutex<HashMap<String, LiveProgress>>,
    /// Shared rate limiter per running native download, so speed-limit changes
    /// in Settings apply to downloads that are already running.
    limiters: Mutex<HashMap<String, Arc<RateLimiter>>>,
    active: AtomicUsize,
    max_active: AtomicUsize,
    queue_paused: AtomicBool,
    queue_counter: AtomicI64,
}

/// Throttle DB progress writes to one update every second (the engine writes
/// its own power-loss-safe checkpoint file independently).
struct DbThrottle {
    last: Instant,
}

impl DbThrottle {
    fn new() -> Self {
        Self { last: Instant::now() - Duration::from_secs(10) }
    }
    fn due(&mut self) -> bool {
        if self.last.elapsed() >= Duration::from_secs(1) {
            self.last = Instant::now();
            true
        } else {
            false
        }
    }
}

impl DownloadManager {
    pub fn new(
        app: AppHandle,
        db: Arc<Db>,
        settings: Arc<RwLock<Settings>>,
        paths: Arc<AppPaths>,
    ) -> Arc<Self> {
        let max_active = settings.read().unwrap().max_concurrent_downloads as usize;
        Arc::new_cyclic(|weak| Self {
            app,
            db,
            settings,
            paths,
            self_weak: weak.clone(),
            jobs: Mutex::new(HashMap::new()),
            live: Mutex::new(HashMap::new()),
            limiters: Mutex::new(HashMap::new()),
            active: AtomicUsize::new(0),
            max_active: AtomicUsize::new(max_active),
            queue_paused: AtomicBool::new(false),
            queue_counter: AtomicI64::new(0),
        })
    }

    fn upgrade(&self) -> Option<Arc<Self>> {
        self.self_weak.upgrade()
    }

    pub fn settings_snapshot(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    pub fn set_max_active(&self, n: u32) {
        self.max_active.store(n as usize, Ordering::Relaxed);
        self.tick();
    }

    /// Apply a new global speed limit (KB/s, 0 = unlimited) to every running
    /// native download immediately.
    pub fn set_speed_limit_kbps(&self, kbps: u32) {
        let rate = kbps as u64 * 1024;
        let limiters = self.limiters.lock().unwrap();
        for lim in limiters.values() {
            lim.set_rate(rate);
        }
    }

    pub fn is_queue_paused(&self) -> bool {
        self.queue_paused.load(Ordering::Relaxed)
    }

    fn emit(&self, ev: DlEvent) {
        let _ = self.app.emit("nova://dl", &ev);
    }

    /// Update lifecycle status in the DB and push a State event.
    pub fn set_status(
        &self,
        id: &str,
        status: DownloadStatus,
        error: Option<&str>,
        code: Option<&str>,
    ) {
        {
            let conn = self.db.conn();
            if let Err(e) = repo::update_status(&conn, id, status, error, code) {
                tracing::error!("db update_status: {e}");
            }
        }
        if matches!(
            status,
            DownloadStatus::Completed
                | DownloadStatus::Failed
                | DownloadStatus::Cancelled
                | DownloadStatus::Paused
        ) {
            self.live.lock().unwrap().remove(id);
        }
        if status == DownloadStatus::Completed {
            // The finished file no longer needs browser session headers or a
            // resume checkpoint: remove both so no cookies linger on disk.
            {
                let conn = self.db.conn();
                let _ = repo::delete_download_auth(&conn, id);
            }
            remove_checkpoint(&checkpoint_path(&self.paths.resume_dir, id));
        }
        self.emit(DlEvent::State {
            id: id.to_string(),
            status,
            error: error.map(|e| nova_core::utils::scrub_secrets(e)),
            error_code: code.map(String::from),
        });
    }

    pub fn get_live(&self, id: &str) -> Option<LiveProgress> {
        self.live.lock().unwrap().get(id).cloned()
    }

    fn store_live(&self, id: &str, lp: LiveProgress) {
        self.live.lock().unwrap().insert(id.to_string(), lp);
    }

    // ── queue ────────────────────────────────────────────────────────────

    /// Put a record into the queue (or back into it) and try to start it.
    pub fn enqueue(&self, id: &str) {
        let pos = self.queue_counter.fetch_add(1, Ordering::Relaxed);
        {
            let conn = self.db.conn();
            // Keep the priority chosen by the user (retry/resume must not reset it).
            let _ = repo::update_queue_pos_only(&conn, id, pos);
        }
        self.set_status(id, DownloadStatus::Queued, None, None);
        self.tick();
    }

    /// Start queued downloads while slots are free.
    pub fn tick(&self) {
        if self.queue_paused.load(Ordering::Relaxed) {
            return;
        }
        loop {
            if self.active.load(Ordering::Relaxed) >= self.max_active.load(Ordering::Relaxed) {
                return;
            }
            let next = {
                let conn = self.db.conn();
                conn.query_row(
                    "SELECT id FROM downloads WHERE status='queued' \
                     ORDER BY priority DESC, queue_pos ASC LIMIT 1",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
            };
            let Some(id) = next else { return };
            if !self.start_job(&id) {
                return;
            }
        }
    }

    fn start_job(&self, id: &str) -> bool {
        {
            let mut jobs = self.jobs.lock().unwrap();
            if let Some(existing) = jobs.get(id) {
                if existing.running.load(Ordering::Relaxed) {
                    return false; // already running; stop ticking to avoid a loop
                }
            }
            let job = Arc::new(JobHandle {
                id: id.to_string(),
                token: CancelToken::new(),
                running: AtomicBool::new(true),
                conflict_tx: Mutex::new(None),
            });
            jobs.insert(id.to_string(), job);
        }

        self.active.fetch_add(1, Ordering::Relaxed);
        self.set_status(id, DownloadStatus::Downloading, None, None);

        let mgr = self.upgrade();
        let id = id.to_string();
        tauri::async_runtime::spawn(async move {
            if let Some(mgr) = mgr {
                mgr.runner(id).await;
            }
        });
        true
    }

    fn finish_job(&self, id: &str) {
        if let Some(job) = self.jobs.lock().unwrap().remove(id) {
            job.running.store(false, Ordering::Relaxed);
        }
        self.limiters.lock().unwrap().remove(id);
        if self.active.load(Ordering::Relaxed) > 0 {
            self.active.fetch_sub(1, Ordering::Relaxed);
        }
        self.tick();
    }

    // ── user actions ─────────────────────────────────────────────────────

    pub fn pause(&self, id: &str) -> bool {
        if let Some(job) = self.jobs.lock().unwrap().get(id).cloned() {
            if job.running.load(Ordering::Relaxed) {
                self.set_status(id, DownloadStatus::Paused, None, None);
                job.token.cancel();
                return true;
            }
        }
        if let Ok(Some(r)) = repo::get_download(&self.db.conn(), id) {
            if matches!(
                r.status,
                DownloadStatus::Queued | DownloadStatus::Conflict
            ) {
                self.set_status(id, DownloadStatus::Paused, None, None);
                return true;
            }
        }
        false
    }

    pub fn resume(&self, id: &str) -> bool {
        if let Ok(Some(r)) = repo::get_download(&self.db.conn(), id) {
            if matches!(r.status, DownloadStatus::Paused) {
                self.enqueue(id);
                return true;
            }
        }
        false
    }

    pub fn cancel(&self, id: &str) -> bool {
        let running = self
            .jobs
            .lock()
            .unwrap()
            .get(id)
            .map(|j| j.running.load(Ordering::Relaxed))
            .unwrap_or(false);
        if running {
            self.set_status(id, DownloadStatus::Cancelled, None, None);
            if let Some(job) = self.jobs.lock().unwrap().get(id).cloned() {
                job.token.cancel();
            }
            return true;
        }
        if let Ok(Some(r)) = repo::get_download(&self.db.conn(), id) {
            if matches!(
                r.status,
                DownloadStatus::Queued | DownloadStatus::Paused | DownloadStatus::Conflict
            ) {
                self.set_status(id, DownloadStatus::Cancelled, None, None);
                return true;
            }
        }
        false
    }

    pub fn retry(&self, id: &str) -> bool {
        if let Ok(Some(r)) = repo::get_download(&self.db.conn(), id) {
            if matches!(r.status, DownloadStatus::Failed | DownloadStatus::Cancelled) {
                // An explicit retry after a "resume impossible" error is the
                // user's consent to discard the incompatible partial data and
                // restart this job safely from zero.
                if r.error_code.as_deref() == Some("resume_impossible") {
                    self.wipe_job_partials(&r);
                }
                self.enqueue(id);
                return true;
            }
        }
        false
    }

    /// Delete the partial artifacts belonging to one job (parts + metadata +
    /// checkpoint). The finished destination file is never touched.
    fn wipe_job_partials(&self, record: &DownloadRecord) {
        let cp_path = checkpoint_path(&self.paths.resume_dir, &record.id);
        if let Some(cp) = read_checkpoint(&cp_path) {
            if !cp.dest_path.is_empty() {
                wipe_partials_for_dest(Path::new(&cp.dest_path));
            }
        }
        cleanup_partial(record);
        remove_checkpoint(&cp_path);
    }

    /// Remove the record (and optionally the file). Running jobs are stopped
    /// and their partial data deleted.
    pub fn remove(&self, id: &str, delete_file: bool) -> bool {
        let record = repo::get_download(&self.db.conn(), id).ok().flatten();
        self.cancel(id);
        {
            let conn = self.db.conn();
            let _ = repo::delete_download_auth(&conn, id);
        }
        remove_checkpoint(&checkpoint_path(&self.paths.resume_dir, id));
        let _ = repo::delete_download(&self.db.conn(), id);
        self.live.lock().unwrap().remove(id);
        self.limiters.lock().unwrap().remove(id);
        self.jobs.lock().unwrap().remove(id);

        if let Some(r) = record {
            cleanup_partial(&r);
            if delete_file {
                if let Some(p) = r.out_path.as_ref() {
                    let _ = std::fs::remove_file(p);
                }
                if let Some(t) = r.temp_dir.as_ref() {
                    let _ = std::fs::remove_dir_all(t);
                }
            }
        }
        self.tick();
        true
    }

    pub fn resolve_conflict(&self, id: &str, choice: ConflictChoice) -> bool {
        let tx = {
            let jobs = self.jobs.lock().unwrap();
            jobs.get(id).and_then(|j| j.conflict_tx.lock().unwrap().take())
        };
        match tx {
            Some(tx) => tx.send(choice).is_ok(),
            None => false,
        }
    }

    // ── bulk queue ops ───────────────────────────────────────────────────

    pub fn pause_queue(&self) {
        self.queue_paused.store(true, Ordering::Relaxed);
    }

    pub fn resume_queue(&self) {
        self.queue_paused.store(false, Ordering::Relaxed);
        self.tick();
    }

    /// Resume every paused download (used by the "resume all paused" action
    /// and after power-loss recovery). Returns how many jobs were queued.
    pub fn resume_all_paused(&self) -> usize {
        let ids: Vec<String> = {
            let conn = self.db.conn();
            let mut stmt = match conn.prepare("SELECT id FROM downloads WHERE status='paused' ORDER BY queue_pos ASC") {
                Ok(s) => s,
                Err(_) => return 0,
            };
            let rows = stmt.query_map([], |r| r.get::<_, String>(0));
            match rows {
                Ok(rows) => rows.filter_map(Result::ok).collect(),
                Err(_) => return 0,
            }
        };
        self.queue_paused.store(false, Ordering::Relaxed);
        let mut count = 0usize;
        for id in ids {
            self.enqueue(&id);
            count += 1;
        }
        count
    }

    pub fn cancel_all(&self) {
        let queued: Vec<String> = {
            let conn = self.db.conn();
            let mut stmt = match conn.prepare("SELECT id FROM downloads WHERE status='queued'") {
                Ok(s) => s,
                Err(_) => return,
            };
            let rows = stmt.query_map([], |r| r.get::<_, String>(0));
            match rows {
                Ok(rows) => rows.filter_map(Result::ok).collect(),
                Err(_) => return,
            }
        };
        for id in queued {
            self.set_status(&id, DownloadStatus::Cancelled, None, None);
        }
        let running: Vec<String> = self.jobs.lock().unwrap().keys().cloned().collect();
        for id in running {
            self.set_status(&id, DownloadStatus::Cancelled, None, None);
            if let Some(job) = self.jobs.lock().unwrap().get(&id).cloned() {
                job.token.cancel();
            }
        }
    }

    /// Set a record's scheduling priority (`1` high, `0` normal, `-1` low).
    pub fn set_priority(&self, id: &str, priority: i64) -> bool {
        let priority = priority.clamp(-1, 1);
        let conn = self.db.conn();
        if repo::update_priority(&conn, id, priority).is_err() {
            return false;
        }
        drop(conn);
        self.tick();
        true
    }

    pub fn move_in_queue(&self, id: &str, up: bool) -> bool {
        let conn = self.db.conn();
        let ordered: Vec<(String, i64, i64)> = {
            let mut stmt = match conn.prepare(
                "SELECT id, queue_pos, priority FROM downloads WHERE status='queued' \
                 ORDER BY priority DESC, queue_pos ASC",
            ) {
                Ok(s) => s,
                Err(_) => return false,
            };
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
            match rows {
                Ok(rows) => rows.filter_map(Result::ok).collect(),
                Err(_) => return false,
            }
        };
        let Some(idx) = ordered.iter().position(|(x, _, _)| x == id) else {
            return false;
        };
        let target = if up { idx.checked_sub(1) } else { Some(idx + 1) };
        let Some(t) = target else { return false };
        if t >= ordered.len() {
            return false;
        }
        let (a_id, a_pos, a_pri) = &ordered[idx];
        let (b_id, b_pos, b_pri) = &ordered[t];
        let _ = repo::update_queue_pos(&conn, a_id, *b_pos, *a_pri);
        let _ = repo::update_queue_pos(&conn, b_id, *a_pos, *b_pri);
        true
    }

    // ── startup restore & shutdown ───────────────────────────────────────

    /// Restore records left in-flight by a previous session.
    ///
    /// * `unclean` is true when the previous session did not shut down
    ///   gracefully (power loss, crash, process kill). In that case every
    ///   interrupted job is restored to **Paused** with its last safe
    ///   checkpoint (bytes, total, percentage) so the UI shows the previous
    ///   progress and a Resume button.
    /// * After a graceful shutdown the existing `resume_on_start` setting is
    ///   honoured as before (auto-enqueue when enabled, paused otherwise).
    pub fn restore_on_startup(&self, unclean: bool) -> usize {
        let records = repo::active_status_records(&self.db.conn()).unwrap_or_default();
        let resume = self.settings_snapshot().resume_on_start;
        let mut restored = 0;
        for mut r in records {
            let cp_path = checkpoint_path(&self.paths.resume_dir, &r.id);
            let cp = read_checkpoint(&cp_path);
            if let Some(cp) = &cp {
                // Crash during/after final assembly: the complete destination
                // file is already safely on disk → finish the job instead of
                // downloading it again.
                if cp.status == "finalizing" {
                    if let (Some(total), Ok(md)) = (cp.total_bytes, std::fs::metadata(&cp.dest_path)) {
                        if md.len() == total {
                            {
                                let conn = self.db.conn();
                                let _ = repo::update_progress(
                                    &conn,
                                    &r.id,
                                    total,
                                    Some(total),
                                    cp.etag.as_deref(),
                                    cp.last_modified.as_deref(),
                                );
                                let _ = repo::update_outcome(&conn, &r.id, &cp.dest_path, Some(total));
                            }
                            self.set_status(&r.id, DownloadStatus::Completed, None, None);
                            continue;
                        }
                    }
                }
                let total = cp.total_bytes.or(r.total_bytes);
                {
                    let conn = self.db.conn();
                    let _ = repo::update_progress(
                        &conn,
                        &r.id,
                        cp.downloaded_bytes,
                        total,
                        cp.etag.as_deref(),
                        cp.last_modified.as_deref(),
                    );
                }
                r.downloaded_bytes = cp.downloaded_bytes;
                r.total_bytes = total;
            }
            if unclean || !resume || r.status == DownloadStatus::Conflict {
                let code = if unclean { Some("interrupted") } else { None };
                self.set_status(&r.id, DownloadStatus::Paused, None, code);
            } else {
                self.enqueue(&r.id);
                restored += 1;
            }
        }
        if restored > 0 {
            tracing::info!("restored {restored} download(s) from the previous session");
        }
        restored
    }

    /// Graceful shutdown: pause everything and drop the session lock so the
    /// next start knows the shutdown was clean.
    pub fn mark_graceful_shutdown(&self) {
        let lock = self.paths.resume_dir.join("session.lock");
        let _ = std::fs::remove_file(lock);
    }

    /// Pause everything on app shutdown, keeping partial files for resume.
    pub fn pause_all_for_shutdown(&self) {
        let running: Vec<(String, Arc<JobHandle>)> = self
            .jobs
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, j)| j.running.load(Ordering::Relaxed))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (id, job) in running {
            self.set_status(&id, DownloadStatus::Paused, None, None);
            job.token.cancel();
        }
    }

    // ── the job runner ───────────────────────────────────────────────────

    async fn runner(self: Arc<Self>, id: String) {
        let job = match self.jobs.lock().unwrap().get(&id).cloned() {
            Some(j) => j,
            None => {
                self.finish_job(&id);
                return;
            }
        };
        let record = match repo::get_download(&self.db.conn(), &id) {
            Ok(Some(r)) => r,
            _ => {
                self.finish_job(&id);
                return;
            }
        };
        let settings = self.settings_snapshot();

        tracing::info!("job {id}: starting engine={}", record.engine);

        // 1. destination + conflict policy
        let dest = match self.prepare_destination(&record, &settings, &job).await {
            DestOutcome::Planned(plan) => plan,
            DestOutcome::WaitConflict(plan, rx) => {
                tokio::select! {
                    _ = job.token.cancelled() => {
                        self.set_status(&id, DownloadStatus::Cancelled, None, None);
                        self.finish_job(&id);
                        return;
                    }
                    choice = rx => {
                        match choice {
                            Ok(ConflictChoice::Overwrite) => {
                                let _ = std::fs::remove_file(&plan.dest);
                                plan
                            }
                            Ok(ConflictChoice::Rename) => {
                                let unique = filename::ensure_unique(&plan.dest);
                                let stem = unique
                                    .file_stem()
                                    .map(|s| s.to_string_lossy().to_string())
                                    .unwrap_or_else(|| "video".into());
                                let stem_path = plan.out_dir.join(stem);
                                DestPlan {
                                    out_dir: plan.out_dir,
                                    dest: unique,
                                    stem: stem_path,
                                }
                            }
                            _ => {
                                self.set_status(&id, DownloadStatus::Cancelled, None, None);
                                self.finish_job(&id);
                                return;
                            }
                        }
                    }
                }
            }
            DestOutcome::Skipped(reason) => {
                self.set_status(&id, DownloadStatus::Failed, Some(&reason), Some("duplicate"));
                self.finish_job(&id);
                return;
            }
            DestOutcome::Cancelled => {
                self.set_status(&id, DownloadStatus::Cancelled, None, None);
                self.finish_job(&id);
                return;
            }
        };

        // 2. run the engine (with automatic retry on transient network errors)
        let max_auto_retries = settings.retries.min(4);
        let mut auto_retry = 0u32;
        let result = loop {
            let is_browser_capture = record.format_selector.as_deref() == Some("browser");
            let attempt = if record.engine == "native" {
                match self.run_native(&record, &dest, &job, &settings).await {
                    Ok(outcome) => Ok(outcome),
                    Err(e) if matches!(e, nova_core::NovaError::Cancelled) => Err(e),
                    Err(e) if matches!(e, nova_core::NovaError::ResumeImpossible(_)) => Err(e),
                    Err(e) if matches!(e, nova_core::NovaError::DiskFull { .. }) => Err(e),
                    // Browser-captured links come from a webpage, so yt-dlp
                    // must never be pointed at the page as a fallback.
                    Err(e) if is_browser_capture => Err(e),
                    Err(e) => {
                        // A stale / expired direct URL is re-extracted by yt-dlp.
                        tracing::warn!(
                            "job {id}: native engine failed ({}), falling back to yt-dlp",
                            e.code()
                        );
                        self.run_ytdlp(&record, &dest, &job, &settings).await
                    }
                }
            } else {
                self.run_ytdlp(&record, &dest, &job, &settings).await
            };
            match attempt {
                Err(e)
                    if is_transient(&e)
                        && !job.token.is_cancelled()
                        && (auto_retry < max_auto_retries || is_connectivity_error(&e)) =>
                {
                    auto_retry += 1;
                    tracing::warn!(
                        "job {id}: transient error ({}), automatic retry {auto_retry} (connectivity={})",
                        e.code(),
                        is_connectivity_error(&e)
                    );
                    // Publish a zero-speed live sample so the UI shows that the
                    // job is reconnecting instead of freezing on the last speed.
                    let prev = self.get_live(&id);
                    let lp = LiveProgress {
                        percent: prev.as_ref().map(|l| l.percent).unwrap_or(0.0),
                        downloaded: prev.as_ref().map(|l| l.downloaded).unwrap_or(0),
                        total: prev.as_ref().and_then(|l| l.total),
                        speed_bps: Some(0.0),
                        eta_secs: None,
                    };
                    self.store_live(&id, lp.clone());
                    self.emit(DlEvent::Progress {
                        id: id.clone(),
                        percent: lp.percent,
                        downloaded: lp.downloaded,
                        total: lp.total,
                        speed_bps: lp.speed_bps,
                        eta_secs: lp.eta_secs,
                    });
                    self.set_status(&id, DownloadStatus::Downloading, None, None);
                    tokio::select! {
                        _ = job.token.cancelled() => break Err(nova_core::NovaError::Cancelled),
                        _ = tokio::time::sleep(nova_core::utils::backoff_delay(auto_retry - 1)) => {}
                    }
                }
                other => break other,
            }
        };

        // 3. finalize
        match result {
            Ok(outcome) => {
                let final_path = outcome.final_path.display().to_string();
                {
                    let conn = self.db.conn();
                    let _ = repo::update_outcome(&conn, &id, &final_path, outcome.total_bytes);
                }
                tracing::info!("job {id}: completed → {final_path}");
                self.set_status(&id, DownloadStatus::Completed, None, None);
            }
            Err(e) if matches!(e, nova_core::NovaError::Cancelled) => {
                // Was the user pausing or cancelling? The status was written
                // before the token fired.
                let status = repo::get_download(&self.db.conn(), &id)
                    .ok()
                    .flatten()
                    .map(|r| r.status)
                    .unwrap_or(DownloadStatus::Cancelled);
                if status == DownloadStatus::Paused {
                    tracing::info!("job {id}: paused, partial data kept");
                } else {
                    if !self.settings_snapshot().keep_temp_on_cancel {
                        self.wipe_job_partials(&record);
                    }
                    self.set_status(&id, DownloadStatus::Cancelled, None, None);
                }
            }
            Err(e) => {
                let msg = nova_core::utils::scrub_secrets(&e.to_string());
                tracing::error!("job {id}: failed: {msg}");
                self.set_status(&id, DownloadStatus::Failed, Some(&msg), Some(e.code()));
            }
        }
        self.finish_job(&id);
    }

    async fn prepare_destination(
        &self,
        record: &DownloadRecord,
        settings: &Settings,
        job: &Arc<JobHandle>,
    ) -> DestOutcome {
        let out_dir = record
            .out_dir
            .as_ref()
            .and_then(|s| if s.trim().is_empty() { None } else { Some(PathBuf::from(s)) })
            .or_else(|| settings.default_dir.as_ref().map(PathBuf::from))
            .unwrap_or_else(|| self.paths.data_dir.join("downloads"));

        let out_dir = if settings.use_site_subfolder {
            match record.source_site.as_deref().filter(|s| !s.trim().is_empty()) {
                Some(site) => match filename::safe_join(&out_dir, site) {
                    Ok(p) => p,
                    Err(_) => out_dir,
                },
                None => out_dir,
            }
        } else {
            out_dir
        };

        if let Err(e) = std::fs::create_dir_all(&out_dir) {
            return DestOutcome::Skipped(format!("cannot create output folder: {e}"));
        }

        let ext = record
            .container
            .as_deref()
            .filter(|c| !c.is_empty() && *c != "original")
            .or(record.ext.as_deref())
            .unwrap_or("mp4");

        let base = match filename::build_download_filename(
            &record.title,
            record.quality_label.as_deref().unwrap_or(""),
            ext,
        ) {
            Ok(b) => b,
            Err(e) => return DestOutcome::Skipped(e.to_string()),
        };

        let candidate = match filename::safe_join(&out_dir, &base) {
            Ok(p) => p,
            Err(e) => return DestOutcome::Skipped(e.to_string()),
        };

        // The stem (no extension) is what yt-dlp receives in `-o`.
        let stem = out_dir.join(
            candidate
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "video".into()),
        );

        if !candidate.exists() {
            return DestOutcome::Planned(DestPlan { out_dir, dest: candidate, stem });
        }

        match settings.duplicate_policy.as_str() {
            "overwrite" => {
                let _ = std::fs::remove_file(&candidate);
                DestOutcome::Planned(DestPlan { out_dir, dest: candidate, stem })
            }
            "skip" => {
                DestOutcome::Skipped(format!("file already exists: {}", candidate.display()))
            }
            "ask" => {
                let (tx, rx) = oneshot::channel();
                *job.conflict_tx.lock().unwrap() = Some(tx);
                self.set_status(&record.id, DownloadStatus::Conflict, None, None);
                self.emit(DlEvent::Conflict {
                    id: record.id.clone(),
                    new_path: candidate.display().to_string(),
                    existing_path: candidate.display().to_string(),
                });
                DestOutcome::WaitConflict(DestPlan { out_dir, dest: candidate, stem }, rx)
            }
            // "rename" and anything unknown
            _ => {
                let unique = filename::ensure_unique(&candidate);
                let stem = out_dir.join(
                    unique
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "video".into()),
                );
                DestOutcome::Planned(DestPlan { out_dir, dest: unique, stem })
            }
        }
    }

    /// Run yt-dlp, preferring the aria2c accelerator (many connections per
    /// file). If the accelerated attempt fails for a reason that can be the
    /// accelerator's fault, the same job is retried once with yt-dlp's own
    /// downloader — resume files are shared, so no progress is lost.
    async fn run_ytdlp(
        &self,
        record: &DownloadRecord,
        dest: &DestPlan,
        job: &Arc<JobHandle>,
        settings: &Settings,
    ) -> Result<EngineOutcome, nova_core::NovaError> {
        let accel = engines::find_accelerator(&self.settings_snapshot(), &self.paths).is_some();
        if !accel {
            return self.run_ytdlp_with(record, dest, job, settings, false).await;
        }
        match self.run_ytdlp_with(record, dest, job, settings, true).await {
            Err(e) if !job.token.is_cancelled() && accelerator_fallback_worthy(&e) => {
                tracing::warn!(
                    "job {}: accelerated download failed ({e}); retrying with the built-in downloader",
                    record.id
                );
                self.run_ytdlp_with(record, dest, job, settings, false).await
            }
            other => other,
        }
    }

    async fn run_ytdlp_with(
        &self,
        record: &DownloadRecord,
        dest: &DestPlan,
        job: &Arc<JobHandle>,
        settings: &Settings,
        use_accelerator: bool,
    ) -> Result<EngineOutcome, nova_core::NovaError> {
        let engine = engines::find_engine(&self.settings_snapshot(), &self.paths, "yt-dlp")
            .ok_or_else(|| nova_core::NovaError::EngineMissing("yt-dlp".into()))?;
        let ffmpeg_dir = engines::find_engine(&self.settings_snapshot(), &self.paths, "ffmpeg")
            .and_then(|p| p.parent().map(Path::to_path_buf));

        let container = record
            .container
            .as_deref()
            .filter(|c| !c.is_empty() && *c != "original")
            .map(String::from);

        let plan = YtDlpPlan {
            selector: record
                .format_selector
                .clone()
                .unwrap_or_else(|| "bv*+ba/b".into()),
            container,
            needs_merge: record
                .format_selector
                .as_deref()
                .map(|s| s.contains('+'))
                .unwrap_or(false),
            subtitle_mode: SubtitleMode::parse(&record.subtitle_mode),
            subtitle_langs: None,
            audio_lang: record.audio_lang.clone(),
            rate_limit_kbps: settings.max_speed_kbps,
            fragment_concurrency: settings.fragment_concurrency,
            retries: settings.retries,
            js_runtime: engines::find_js_runtime(&self.settings_snapshot(), &self.paths)
                .map(|p| p.display().to_string()),
            accelerator: if use_accelerator {
                engines::find_accelerator(&self.settings_snapshot(), &self.paths).map(|p| {
                    nova_core::downloader::args::Accelerator {
                        path: p.display().to_string(),
                        connections: settings.accelerator_connections,
                    }
                })
            } else {
                None
            },
            cache_dir: Some(self.paths.cache_dir.join("yt-dlp").display().to_string()),
        };

        let args = build_ytdlp_args(&plan, &dest.stem, ffmpeg_dir.as_deref(), &record.webpage_url);

        // Event plumbing: progress → live map + event bus (+ throttled DB).
        let mgr_id = record.id.clone();
        let manager = self.upgrade().ok_or_else(|| {
            nova_core::NovaError::Other("app is shutting down".into())
        })?;
        let mut throttle = DbThrottle::new();
        let db = self.db.clone();
        // yt-dlp downloads separate video and audio streams one after the
        // other, resetting its counters for the second stream. Keep the
        // displayed progress monotonic so the bar never jumps back to 0%.
        let mut shown_percent = 0.0f64;
        let mut shown_downloaded = 0u64;
        let mut shown_total: Option<u64> = None;
        let cp_path = checkpoint_path(&self.paths.resume_dir, &record.id);
        let mut cp_base = DownloadCheckpoint::new(
            &record.id,
            "ytdlp",
            &record.webpage_url,
            &record.title,
            &dest.dest.display().to_string(),
        );
        cp_base.total_bytes = record.total_bytes;
        let mut on_update = move |update: YtUpdate| {
            match update {
                YtUpdate::Progress(s) => {
                    shown_percent = shown_percent.max(s.percent);
                    shown_downloaded = shown_downloaded.max(s.downloaded);
                    if let Some(t) = s.total {
                        shown_total = Some(shown_total.map_or(t, |cur| cur.max(t)));
                    }
                    let percent = shown_percent;
                    let downloaded = shown_downloaded;
                    let total = shown_total;
                    let lp = LiveProgress {
                        percent,
                        downloaded,
                        total,
                        speed_bps: s.speed_bps,
                        eta_secs: s.eta_secs,
                    };
                    manager.store_live(&mgr_id, lp.clone());
                    manager.emit(DlEvent::Progress {
                        id: mgr_id.clone(),
                        percent,
                        downloaded,
                        total,
                        speed_bps: s.speed_bps,
                        eta_secs: s.eta_secs,
                    });
                    if throttle.due() {
                        let conn = db.conn();
                        let _ =
                            repo::update_progress(&conn, &mgr_id, downloaded, total, None, None);
                        drop(conn);
                        let mut cp = cp_base.clone();
                        cp.status = "downloading".into();
                        cp.set_progress(downloaded, total);
                        let _ = write_checkpoint(&cp_path, &cp);
                    }
                }
                YtUpdate::Phase(p) => {
                    let st = match p {
                        nova_core::progress::Phase::Merging => DownloadStatus::Merging,
                        nova_core::progress::Phase::Converting => DownloadStatus::Converting,
                        nova_core::progress::Phase::Downloading => DownloadStatus::Downloading,
                    };
                    if !matches!(st, DownloadStatus::Downloading) {
                        manager.set_status(&mgr_id, st, None, None);
                    }
                    if matches!(st, DownloadStatus::Merging | DownloadStatus::Converting) {
                        cp_base.status = "finalizing".into();
                        cp_base.set_progress(cp_base.downloaded_bytes, cp_base.total_bytes);
                        let _ = write_checkpoint(&cp_path, &cp_base);
                    }
                }
            }
        };

        let res = run_ytdlp(&engine, &args, job.token.clone(), &mut on_update).await?;

        let final_path = res.final_path.unwrap_or_else(|| dest.dest.clone());
        let total = std::fs::metadata(&final_path).map(|m| m.len()).ok();
        Ok(EngineOutcome { final_path, total_bytes: total })
    }

    async fn run_native(
        &self,
        record: &DownloadRecord,
        dest: &DestPlan,
        job: &Arc<JobHandle>,
        settings: &Settings,
    ) -> Result<EngineOutcome, nova_core::NovaError> {
        let url = record
            .download_url
            .as_deref()
            .filter(|u| u.starts_with("http"))
            .ok_or_else(|| {
                nova_core::NovaError::Engine("no direct url for native engine".into())
            })?;

        let limiter = Arc::new(RateLimiter::new(settings.max_speed_kbps as u64 * 1024));
        self.limiters
            .lock()
            .unwrap()
            .insert(record.id.clone(), limiter.clone());

        // Browser-session headers (Referer / User-Agent / Cookie) captured for
        // authenticated downloads. Absent for ordinary links.
        let auth = {
            let conn = self.db.conn();
            repo::get_download_auth(&conn, &record.id).ok().flatten()
        };
        let headers = auth.as_ref().map(|a| a.to_header_list()).unwrap_or_default();
        let cp_path = checkpoint_path(&self.paths.resume_dir, &record.id);
        let filename = dest
            .dest
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| record.title.clone());

        let spec = HttpDownloadSpec {
            url: url.to_string(),
            dest_path: dest.dest.clone(),
            connections: settings.connections_per_download,
            limiter: limiter.clone(),
            retries: settings.retries,
            headers,
            job_id: Some(record.id.clone()),
            filename: Some(filename),
            checkpoint_file: Some(cp_path),
        };

        let mgr_id = record.id.clone();
        let manager = self.upgrade().ok_or_else(|| {
            nova_core::NovaError::Other("app is shutting down".into())
        })?;
        let mut throttle = DbThrottle::new();
        let db = self.db.clone();

        let res = run_http_download(spec, job.token.clone(), move |p| {
            // A resumed download starts from a non-zero byte offset; percent is
            // derived from the absolute byte counters reported by the engine.
            let percent = p
                .total
                .map(|t| {
                    if t > 0 {
                        (p.downloaded as f64 / t as f64 * 100.0).clamp(0.0, 100.0)
                    } else {
                        0.0
                    }
                })
                .unwrap_or(0.0);
            let lp = LiveProgress {
                percent,
                downloaded: p.downloaded,
                total: p.total,
                speed_bps: p.speed_bps,
                eta_secs: p.eta_secs,
            };
            manager.store_live(&mgr_id, lp.clone());
            manager.emit(DlEvent::Progress {
                id: mgr_id.clone(),
                percent: lp.percent,
                downloaded: p.downloaded,
                total: p.total,
                speed_bps: p.speed_bps,
                eta_secs: p.eta_secs,
            });
            if throttle.due() {
                let conn = db.conn();
                let _ = repo::update_progress(&conn, &mgr_id, p.downloaded, p.total, None, None);
            }
        })
        .await;
        self.limiters.lock().unwrap().remove(&record.id);
        let res = res?;

        let total = std::fs::metadata(&res.final_path).map(|m| m.len()).ok();
        Ok(EngineOutcome { final_path: res.final_path, total_bytes: total })
    }
}

/// Should a failed accelerated yt-dlp run be retried without aria2c? Content
/// errors (private/unavailable/login/unsupported) would fail identically, so
/// they are not retried; everything else might be the accelerator's fault.
fn accelerator_fallback_worthy(e: &nova_core::NovaError) -> bool {
    use nova_core::NovaError as E;
    match e {
        E::Cancelled | E::DiskFull { .. } | E::UnsupportedUrl | E::EngineMissing(_) => false,
        E::Engine(msg) => {
            let m = msg.to_lowercase();
            const CONTENT: [&str; 9] = [
                "private video",
                "unavailable",
                "sign in",
                "log in",
                "login",
                "members-only",
                "age-restricted",
                "copyright",
                "not available in your country",
            ];
            !CONTENT.iter().any(|c| m.contains(c))
        }
        E::Http(_) | E::Io(_) | E::Incomplete | E::Other(_) => true,
        _ => false,
    }
}

/// Extract an HTTP status code from the engine's `status NNN` / `probe status
/// NNN` error strings.
fn http_status_of(msg: &str) -> Option<u16> {
    let lower = msg.to_ascii_lowercase();
    let idx = lower.find("status ")? + "status ".len();
    let digits: String = lower[idx..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u16>().ok()
}

/// Connection-level failures that are worth retrying automatically without
/// asking the user (dropped socket, timeout, truncated body, 5xx, 408, 429).
/// Client errors such as 403/404/410 are permanent and fail immediately.
fn is_transient(e: &nova_core::NovaError) -> bool {
    match e {
        nova_core::NovaError::Incomplete => true,
        nova_core::NovaError::Http(msg) => match http_status_of(msg) {
            Some(code) => code >= 500 || code == 408 || code == 429,
            None => true,
        },
        _ => false,
    }
}

/// Connectivity-level failures are retried indefinitely with gradual backoff
/// (capped at 30 s) so a download resumes by itself once the network returns.
fn is_connectivity_error(e: &nova_core::NovaError) -> bool {
    match e {
        nova_core::NovaError::Incomplete => true,
        nova_core::NovaError::Http(msg) => match http_status_of(msg) {
            Some(code) => code == 408 || code == 429 || code >= 500,
            None => true,
        },
        _ => false,
    }
}

/// Remove every native-engine partial artifact belonging to `dest` (parts,
/// metadata, assembling temp). The destination file itself is never touched.
fn wipe_partials_for_dest(dest: &Path) {
    let Some(name) = dest.file_name().map(|n| n.to_string_lossy().to_string()) else { return };
    let Some(dir) = dest.parent() else { return };
    let _ = std::fs::remove_file(dir.join(format!("{name}.part")));
    let _ = std::fs::remove_file(dir.join(format!("{name}.part.meta.json")));
    let _ = std::fs::remove_file(dir.join(format!("{name}.nova-assembling")));
    for i in 0..8 {
        let _ = std::fs::remove_file(dir.join(format!("{name}.part{i}")));
    }
}

struct EngineOutcome {
    final_path: PathBuf,
    total_bytes: Option<u64>,
}

struct DestPlan {
    out_dir: PathBuf,
    dest: PathBuf,
    stem: PathBuf,
}

enum DestOutcome {
    Planned(DestPlan),
    WaitConflict(DestPlan, oneshot::Receiver<ConflictChoice>),
    Skipped(String),
    Cancelled,
}

/// Remove partial artifacts (`*.part`, `*.part*`, `*.meta.json`, `*.ytdl`)
/// belonging to this record's output stem. Finished files are never touched,
/// and files of other downloads in the same folder are left alone.
fn cleanup_partial(record: &DownloadRecord) {
    // The stem recorded at creation time identifies our own files.
    let prefix = record
        .filename
        .as_deref()
        .map(Path::new)
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().to_string());
    let Some(prefix) = prefix else { return };

    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = record.out_dir.as_deref() {
        dirs.push(PathBuf::from(d));
    }
    if let Some(d) = record.temp_dir.as_deref() {
        dirs.push(PathBuf::from(d));
    }

    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_partial = name.contains(".part")
                || name.ends_with(".ytdl")
                || name.ends_with(".part.meta.json");
            if is_partial && name.starts_with(&prefix) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod accel_tests {
    use super::accelerator_fallback_worthy as worthy;
    use nova_core::NovaError as E;

    #[test]
    fn fallback_only_for_accelerator_like_failures() {
        assert!(worthy(&E::Engine("aria2c exited with code 1".into())));
        assert!(worthy(&E::Engine("unable to download video data: HTTP Error 403".into())));
        assert!(worthy(&E::Incomplete));
        assert!(!worthy(&E::Cancelled));
        assert!(!worthy(&E::DiskFull { needed: 0, available: 0 }));
        assert!(!worthy(&E::UnsupportedUrl));
        assert!(!worthy(&E::Engine("Video unavailable. This video is private".into())));
        assert!(!worthy(&E::Engine("Sign in to confirm your age".into())));
    }
}
