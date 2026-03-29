use std::fs::OpenOptions;
use std::io::Write;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

static DEBUG_ENABLED: OnceLock<bool> = OnceLock::new();
static LOG_PATH: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();

/// Initialise debug from config. Call once at startup, before any `debug_log!`.
/// The env var `CLAUDE_STATUSLINE_DEBUG` still works as an override.
pub fn init(config_debug: bool) {
    let enabled = std::env::var("CLAUDE_STATUSLINE_DEBUG").is_ok() || config_debug;
    let _ = DEBUG_ENABLED.set(enabled);
}

/// Check whether debug logging is active.
pub fn is_enabled() -> bool {
    *DEBUG_ENABLED.get_or_init(|| std::env::var("CLAUDE_STATUSLINE_DEBUG").is_ok())
}

fn log_path() -> Option<&'static std::path::PathBuf> {
    LOG_PATH
        .get_or_init(|| crate::cache::cache_dir().map(|d| d.join("debug.log")))
        .as_ref()
}

/// Append a timestamped line to the debug log file.
/// No-op if debug is not enabled or the log path can't be resolved.
pub fn log(msg: &str) {
    if !is_enabled() {
        return;
    }
    let Some(path) = log_path() else { return };
    let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let _ = writeln!(f, "{ts} {msg}");
}

/// Convenience macro for formatted debug logging.
#[macro_export]
macro_rules! debug_log {
    ($($arg:tt)*) => {
        if $crate::debug::is_enabled() {
            $crate::debug::log(&format!($($arg)*));
        }
    };
}
