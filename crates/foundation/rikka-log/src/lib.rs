use std::io::IsTerminal as _;

use tracing_subscriber::EnvFilter;
use tracing_subscriber::util::SubscriberInitExt as _;

#[cfg(windows)]
mod detached;

/// Makes a Windows process without stderr keep its log file beside its
/// executable, falling back to the person's local application data when that
/// folder cannot be written. Linux logs to stderr either way.
///
/// Call it before anything installs logging.
pub fn keep_beside_program() {
    #[cfg(windows)]
    detached::keep_beside_program();
}

fn filter(default_filter: &str) -> EnvFilter {
    EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter))
}

/// What [`install`] makes the default on Linux, for programs that have to wrap
/// it first.
///
/// A reader of stderr that goes away only ends the log: reporting that a line
/// could not be written would panic on the same stderr and take the program
/// down.
pub fn to_stderr(default_filter: &str) -> impl tracing::Subscriber + Send + Sync + 'static {
    tracing_subscriber::fmt()
        .with_env_filter(filter(default_filter))
        .log_internal_errors(false)
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .finish()
}

pub fn install(default_filter: &str) {
    #[cfg(windows)]
    if let Some(log) = detached::log_file() {
        let installed = tracing_subscriber::fmt()
            .with_env_filter(filter(default_filter))
            .log_internal_errors(false)
            .with_writer(std::sync::Mutex::new(log.file))
            .with_ansi(false)
            .try_init();
        if installed.is_ok()
            && let Some(error) = log.refused_beside_program
        {
            tracing::warn!("failed to open log beside program: {error}");
        }
        return;
    }
    let already_installed = to_stderr(default_filter).try_init();
    drop(already_installed);
}
