//! Crash-safe panic hook and `tracing` file logging to `%LOCALAPPDATA%\MACORA\logs\macora.log`.

use macora_config::default_log_dir;
use std::fs;
use std::path::PathBuf;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::prelude::*;

/// Keep alive for the duration of `main()` so buffered file logs flush cleanly on exit.
pub struct LogGuard {
    _file_guard: Option<WorkerGuard>,
    pub log_dir: Option<PathBuf>,
}

/// Initialize structured tracing logs + a crash-safe panic hook.
///
/// Logs roll daily inside `%LOCALAPPDATA%\MACORA\logs\` (default file prefix `macora.log`).
/// If the log directory cannot be created, initialization degrades cleanly to stderr/no-op
/// without panicking.
pub fn init_logging(default_filter: &str) -> LogGuard {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(default_filter));

    let log_dir = default_log_dir().filter(|dir| fs::create_dir_all(dir).is_ok());

    let file_guard = if let Some(ref dir) = log_dir {
        let file_appender = tracing_appender::rolling::daily(dir, "macora.log");
        let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

        let file_layer = fmt::layer()
            .with_ansi(false)
            .with_target(true)
            .with_thread_names(true)
            .with_writer(non_blocking);

        #[cfg(debug_assertions)]
        let stderr_layer = fmt::layer().with_target(false).with_writer(std::io::stderr);

        #[cfg(debug_assertions)]
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(file_layer)
            .with(stderr_layer)
            .try_init();

        #[cfg(not(debug_assertions))]
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(file_layer)
            .try_init();

        Some(guard)
    } else {
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(fmt::layer().with_writer(std::io::stderr))
            .try_init();
        None
    };

    install_panic_hook();

    LogGuard {
        _file_guard: file_guard,
        log_dir,
    }
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        tracing::error!(location = %location, panic = %payload, "unhandled panic captured");
        previous(info);
    }));
}
