//! Debug logging is intentionally loud on stderr — Claude Code captures a
//! statusline command's stderr, so that's the delivery mechanism, not a
//! side channel (spec §7). Use `--verbose` for a one-off run when you want
//! to see what a render decided without touching `config.toml`; leave
//! `debug = false` (the default) otherwise, since every enabled render logs
//! a line per widget plus timing, every time.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

static DEBUG_ENABLED: OnceLock<bool> = OnceLock::new();
static LOG_PATH: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();

/// Initialise debug from config and the `--verbose` CLI flag. Call once at
/// startup, before any `debug_log!`. The env var `CLAUDE_STATUSLINE_DEBUG`
/// still works as an override. When enabled by any of the three, every
/// `debug::log` line goes to both stderr (which Claude Code captures — spec
/// §7) and the file sink; there is no file-only mode.
pub fn init(config_debug: bool, verbose: bool) {
    let enabled = std::env::var("CLAUDE_STATUSLINE_DEBUG").is_ok() || config_debug || verbose;
    // The `.set()` call itself must always run — `debug_assert!` alone would
    // compile the whole expression out (side effect included) in release
    // builds. Only the "did it actually take" check is debug-only: a `false`
    // here means some `debug_log!` fired before `init()` (via
    // `is_enabled()`'s `get_or_init`) and pinned this to the env-var-only
    // default, silently making this `set` a no-op — loud in dev builds so
    // that ordering bug doesn't hide quietly in production.
    let was_unset = DEBUG_ENABLED.set(enabled).is_ok();
    debug_assert!(
        was_unset,
        "debug::init called after DEBUG_ENABLED was already read — an earlier debug_log! ran before init"
    );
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

/// Append a timestamped line to stderr and the debug log file.
/// No-op if debug is not enabled.
pub fn log(msg: &str) {
    if !is_enabled() {
        return;
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    eprintln!("{ts} {msg}");
    let Some(path) = log_path() else { return };
    let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let _ = writeln!(f, "{ts} {msg}");
}

/// Append the raw stdin payload to `<cache dir>/stdin-dump.jsonl` when the
/// env var `CLAUDE_STATUSLINE_DUMP_STDIN` is set (non-empty). Called right
/// after stdin is read, before it is parsed, so an unparseable payload is
/// still captured. This is a debug affordance — any failure (no cache dir,
/// can't create it, can't write) is silently ignored and must never break a
/// render.
pub fn dump_stdin(raw: &str) {
    // Deliberately non-empty-required rather than `CLAUDE_STATUSLINE_DEBUG`'s
    // `.is_ok()` idiom above: an empty value (e.g. `CLAUDE_STATUSLINE_DUMP_STDIN=`
    // left over in an exported shell env) should not silently turn dumping on.
    if std::env::var("CLAUDE_STATUSLINE_DUMP_STDIN")
        .unwrap_or_default()
        .is_empty()
    {
        return;
    }
    let Some(dir) = crate::cache::cache_dir() else {
        return;
    };
    // Unlike log_path()/log(), this can be the very first thing that ever
    // touches the cache dir (e.g. the payload fails to parse before any
    // cache read/write runs), so it can't assume the directory exists.
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("stdin-dump.jsonl"))
    else {
        return;
    };
    let _ = writeln!(f, "{raw}");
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
