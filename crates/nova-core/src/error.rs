//! Central error type for the whole application.

use thiserror::Error;

/// All recoverable errors produced by NOVA Video Downloader.
///
/// Every variant has a stable machine code (see [`NovaError::code`]) that the
/// frontend translates through the i18n layer; the human string is only a
/// fallback for log files.
#[derive(Debug, Error)]
pub enum NovaError {
    #[error("invalid url: {0}")]
    InvalidUrl(String),
    #[error("unsupported or unreachable url")]
    UnsupportedUrl,
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("network error: {0}")]
    Http(String),
    #[error("external engine error: {0}")]
    Engine(String),
    #[error("engine missing: {0}")]
    EngineMissing(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("operation cancelled")]
    Cancelled,
    #[error("resume impossible: remote resource changed")]
    ResourceChanged,
    #[error("resume impossible: {0}")]
    ResumeImpossible(String),
    #[error("disk full: needed {needed} bytes, available {available} bytes")]
    DiskFull { needed: u64, available: u64 },
    #[error("filename became empty after sanitization: {0}")]
    EmptyFilename(String),
    #[error("unsafe path outside of the allowed directory: {0}")]
    UnsafePath(String),
    #[error("download incomplete")]
    Incomplete,
    #[error("payload too large")]
    TooLarge,
    #[error("{0}")]
    Other(String),
}

impl NovaError {
    /// Stable code used by the frontend i18n layer (`errors.<code>`).
    pub fn code(&self) -> &'static str {
        match self {
            NovaError::InvalidUrl(_) => "invalid_url",
            NovaError::UnsupportedUrl => "unsupported_url",
            NovaError::Io(_) => "io",
            NovaError::Database(_) => "database",
            NovaError::Json(_) => "json",
            NovaError::Http(_) => "http",
            NovaError::Engine(_) => "engine",
            NovaError::EngineMissing(_) => "engine_missing",
            NovaError::NotFound(_) => "not_found",
            NovaError::Cancelled => "cancelled",
            NovaError::ResourceChanged => "resource_changed",
            NovaError::ResumeImpossible(_) => "resume_impossible",
            NovaError::DiskFull { .. } => "disk_full",
            NovaError::EmptyFilename(_) => "empty_filename",
            NovaError::UnsafePath(_) => "unsafe_path",
            NovaError::Incomplete => "incomplete",
            NovaError::TooLarge => "too_large",
            NovaError::Other(_) => "other",
        }
    }
}

/// Convenience alias used across the workspace.
pub type Result<T> = std::result::Result<T, NovaError>;

/// Map a raw engine/network error string to a [`NovaError`], recognising the
/// common fatal cases (disk full, unsupported URL, ...).
pub fn map_engine_error(raw: &str) -> NovaError {
    let lower = raw.to_lowercase();
    if lower.contains("no space left")
        || lower.contains("disk full")
        || lower.contains("os error 112")
        || lower.contains("there is not enough space")
    {
        NovaError::DiskFull { needed: 0, available: 0 }
    } else if lower.contains("unsupported url") {
        NovaError::UnsupportedUrl
    } else {
        NovaError::Engine(raw.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_stable() {
        assert_eq!(NovaError::Cancelled.code(), "cancelled");
        assert_eq!(NovaError::InvalidUrl("x".into()).code(), "invalid_url");
    }

    #[test]
    fn maps_disk_full() {
        let e = map_engine_error("[download] error: unable to write: No space left on device");
        assert!(matches!(e, NovaError::DiskFull { .. }));
    }

    #[test]
    fn maps_unsupported() {
        let e = map_engine_error("ERROR: Unsupported URL: https://example.invalid/x");
        assert!(matches!(e, NovaError::UnsupportedUrl));
    }

    #[test]
    fn maps_generic() {
        let e = map_engine_error("something weird");
        assert!(matches!(e, NovaError::Engine(_)));
    }
}
