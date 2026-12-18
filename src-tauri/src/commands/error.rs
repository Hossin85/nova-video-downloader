//! Command error type shared by all Tauri commands.

use serde::Serialize;

use nova_core::NovaError;

/// Structured error returned to the frontend: stable `code` for i18n plus a
/// human-readable (secrets-scrubbed) message.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CmdErr {
    pub code: String,
    pub message: String,
}

impl From<NovaError> for CmdErr {
    fn from(e: NovaError) -> Self {
        Self {
            code: e.code().to_string(),
            message: nova_core::utils::scrub_secrets(&e.to_string()),
        }
    }
}

impl From<String> for CmdErr {
    fn from(message: String) -> Self {
        Self { code: "other".into(), message: nova_core::utils::scrub_secrets(&message) }
    }
}

impl From<&str> for CmdErr {
    fn from(message: &str) -> Self {
        Self::from(message.to_string())
    }
}

impl From<std::io::Error> for CmdErr {
    fn from(e: std::io::Error) -> Self {
        Self::from(NovaError::Io(e))
    }
}

impl From<rusqlite::Error> for CmdErr {
    fn from(e: rusqlite::Error) -> Self {
        Self::from(NovaError::Database(e))
    }
}

pub type CmdResult<T> = Result<T, CmdErr>;
