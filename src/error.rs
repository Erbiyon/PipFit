use std::path::PathBuf;
use thiserror::Error;

/// Top-level typed error for PipFit operations.
#[derive(Debug, Error)]
pub enum PipFitError {
    #[error("unable to resolve LOCALAPPDATA directory")]
    LocalAppDataUnavailable,

    #[error("failed to create application directory {path}: {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to read state file {path}: {source}")]
    ReadState {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to write state file {path}: {source}")]
    WriteState {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to serialize/deserialize state: {0}")]
    StateJson(#[from] serde_json::Error),

    #[error("invalid URL '{url}': {reason}")]
    InvalidUrl { url: String, reason: String },

    #[error("logging initialization failed: {0}")]
    LoggingInit(String),

    #[error("window operation failed: {0}")]
    WindowOp(String),

    #[error("global hotkey error: {0}")]
    Hotkey(String),

    #[error("Tauri runtime error: {0}")]
    Tauri(#[from] tauri::Error),
}
