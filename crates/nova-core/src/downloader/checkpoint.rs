//! Power-loss-safe per-job checkpoints.
//!
//! Every download writes a small JSON checkpoint atomically and durably
//! (`temp file + fsync + rename`) while it is running. On the next start the
//! manager uses it to restore the exact progress of interrupted downloads,
//! show them paused with their previous percentage and resume from the last
//! safe byte offset instead of starting over.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::utils;

/// Bump when the on-disk layout changes incompatibly.
pub const CHECKPOINT_VERSION: u32 = 1;

/// Persisted state of one in-flight download.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadCheckpoint {
    pub version: u32,
    pub job_id: String,
    pub engine: String,
    pub url: String,
    pub filename: String,
    /// Final destination path chosen when the job started.
    pub dest_path: String,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub percent: Option<f64>,
    /// `downloading` | `paused` | `finalizing` | `failed`
    pub status: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// HTTP range/connection layout from the native engine (0 for yt-dlp).
    pub connections: u32,
    pub updated_at: String,
    /// Unix epoch milliseconds — handy for sorting/diagnostics.
    pub updated_at_ms: u64,
}

impl DownloadCheckpoint {
    pub fn new(job_id: &str, engine: &str, url: &str, filename: &str, dest_path: &str) -> Self {
        Self {
            version: CHECKPOINT_VERSION,
            job_id: job_id.to_string(),
            engine: engine.to_string(),
            url: url.to_string(),
            filename: filename.to_string(),
            dest_path: dest_path.to_string(),
            total_bytes: None,
            downloaded_bytes: 0,
            percent: Some(0.0),
            status: "downloading".into(),
            etag: None,
            last_modified: None,
            connections: 0,
            updated_at: utils::now_iso(),
            updated_at_ms: now_ms(),
        }
    }

    pub fn set_progress(&mut self, downloaded: u64, total: Option<u64>) {
        self.downloaded_bytes = downloaded;
        if total.is_some() {
            self.total_bytes = total;
        }
        self.percent = match self.total_bytes {
            Some(t) if t > 0 => Some((downloaded as f64 / t as f64 * 100.0).clamp(0.0, 100.0)),
            _ => self.percent,
        };
        self.updated_at = utils::now_iso();
        self.updated_at_ms = now_ms();
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Checkpoint file for a job inside the app's `resume/` folder.
pub fn checkpoint_path(resume_dir: &Path, job_id: &str) -> PathBuf {
    let clean: String = job_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let clean = if clean.is_empty() { "job".to_string() } else { clean };
    resume_dir.join(format!("{clean}.json"))
}

/// Atomically persist a checkpoint (temp file + fsync + rename).
pub fn write_checkpoint(path: &Path, cp: &DownloadCheckpoint) -> crate::Result<()> {
    let bytes = serde_json::to_vec(cp)?;
    utils::atomic_write(path, &bytes)
}

/// Read a checkpoint; corrupt/missing files return `None` (never panic).
pub fn read_checkpoint(path: &Path) -> Option<DownloadCheckpoint> {
    let raw = std::fs::read_to_string(path).ok()?;
    let cp: DownloadCheckpoint = serde_json::from_str(&raw).ok()?;
    if cp.version != CHECKPOINT_VERSION {
        return None;
    }
    Some(cp)
}

/// Remove a checkpoint, ignoring a missing file.
pub fn remove_checkpoint(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::debug!("remove checkpoint {}: {e}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_progress() {
        let dir = tempfile::tempdir().unwrap();
        let p = checkpoint_path(dir.path(), "job-123");
        let mut cp = DownloadCheckpoint::new(
            "job-123",
            "native",
            "https://example.com/a.bin",
            "a.bin",
            "C:\\Downloads\\a.bin",
        );
        cp.set_progress(250, Some(1000));
        write_checkpoint(&p, &cp).unwrap();
        let got = read_checkpoint(&p).unwrap();
        assert_eq!(got.downloaded_bytes, 250);
        assert_eq!(got.total_bytes, Some(1000));
        assert_eq!(got.percent, Some(25.0));
        assert_eq!(got.job_id, "job-123");

        // No temp files left behind.
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
        remove_checkpoint(&p);
        assert!(read_checkpoint(&p).is_none());
    }

    #[test]
    fn corrupt_checkpoint_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let p = checkpoint_path(dir.path(), "x");
        std::fs::write(&p, b"{not json").unwrap();
        assert!(read_checkpoint(&p).is_none());
    }

    #[test]
    fn job_id_is_sanitized() {
        let p = checkpoint_path(Path::new("r"), "../evil id");
        assert_eq!(p.file_name().unwrap().to_string_lossy(), "___evil_id.json");
    }
}
