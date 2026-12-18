//! File logging setup and log reading for the diagnostics page.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing_subscriber::prelude::*;

/// Simple append-only file writer used as a `tracing` target.
struct FileSink {
    file: Mutex<Option<std::fs::File>>,
}

impl Write for FileSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut guard = self.file.lock().unwrap();
        if guard.is_none() {
            return Ok(buf.len()); // sink closed
        }
        guard.as_mut().unwrap().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self.file.lock().unwrap().as_mut() {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }
}

/// Initialize file + console logging. Rotates `nova.log` to `nova.log.1`
/// when it exceeds 5 MB. Returns the log file path.
pub fn init(logs_dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(logs_dir).map_err(|e| e.to_string())?;
    let log_path = logs_dir.join("nova.log");

    // Rotate once at startup.
    if let Ok(meta) = std::fs::metadata(&log_path) {
        if meta.len() > 5 * 1024 * 1024 {
            let _ = std::fs::rename(&log_path, logs_dir.join("nova.log.1"));
        }
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| e.to_string())?;

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));

    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(Mutex::new(FileSink { file: Mutex::new(Some(file)) }))
        .with_ansi(false)
        .with_target(false);
    let console_layer = tracing_subscriber::fmt::layer().with_ansi(false);

    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(console_layer)
        .init();

    tracing::info!("NOVA Video Downloader starting — logs at {}", log_path.display());
    Ok(log_path)
}

/// Read the last `lines` lines of a text file (for the diagnostics view).
pub fn tail(path: &Path, lines: usize) -> Vec<String> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let all: Vec<&str> = content.lines().collect();
    let start = all.len().saturating_sub(lines);
    all[start..]
        .iter()
        .map(|l| nova_core::utils::scrub_secrets(l))
        .collect()
}

/// Size of a file in bytes (0 when missing).
pub fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}
