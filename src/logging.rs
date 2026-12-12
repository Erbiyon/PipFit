use std::path::{Path, PathBuf};

use tracing::Level;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::reload;
use tracing_subscriber::util::SubscriberInitExt;

use crate::error::PipFitError;

pub type LogFilterHandle = reload::Handle<LevelFilter, tracing_subscriber::Registry>;

/// Holds the non-blocking file appender guard and the dynamic level-filter handle
/// used by Gaming Mode to drop logging overhead to `ERROR` only.
pub struct LoggingGuard {
    _file_guard: WorkerGuard,
    filter_handle: LogFilterHandle,
    log_dir: PathBuf,
}

impl LoggingGuard {
    /// Dynamically switch the active log level (e.g., `Level::ERROR` in Gaming Mode,
    /// `Level::INFO` in normal mode).
    pub fn set_level(&self, level: Level) -> Result<(), PipFitError> {
        self.filter_handle
            .reload(LevelFilter::from_level(level))
            .map_err(|err| PipFitError::LoggingInit(format!("failed to reload log filter: {err}")))
    }

    pub fn log_dir(&self) -> &Path {
        &self.log_dir
    }
}

/// Initializes structured rolling-file logging under `<app_data_dir>/logs`.
pub fn init_logging(app_data_dir: &Path, initial_level: Level) -> Result<LoggingGuard, PipFitError> {
    let log_dir = app_data_dir.join("logs");
    std::fs::create_dir_all(&log_dir).map_err(|source| PipFitError::CreateDir {
        path: log_dir.clone(),
        source,
    })?;

    let file_appender = tracing_appender::rolling::daily(&log_dir, "pipfit.log");
    let (non_blocking, file_guard) = tracing_appender::non_blocking(file_appender);

    let (filter_layer, filter_handle) = reload::Layer::new(LevelFilter::from_level(initial_level));

    let file_layer = fmt::layer()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_target(true)
        .with_thread_ids(true);

    tracing_subscriber::registry()
        .with(filter_layer)
        .with(file_layer)
        .try_init()
        .map_err(|err| PipFitError::LoggingInit(err.to_string()))?;

    Ok(LoggingGuard {
        _file_guard: file_guard,
        filter_handle,
        log_dir,
    })
}
