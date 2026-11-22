//! Publishes a subset of the statusline stdin JSON to
//! `<claude config dir>/state/claude-comb/<session_id>.json`, where the
//! claude-comb plugin's `claude.statusline` Source reads it. Best effort:
//! every failure is logged and ignored, nothing here can affect the render.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::debug_log;

const FIELDS: [&str; 9] = [
    "prompt_cache",
    "rate_limits",
    "context_window",
    "model",
    "effort",
    "output_style",
    "thinking",
    "fast_mode",
    "vim",
];

/// `$CLAUDE_CONFIG_DIR` when set and non-empty, else `~/.claude`.
pub fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) if !d.is_empty() => Some(d.into()),
        _ => std::env::var_os("HOME").map(|h| Path::new(&h).join(".claude")),
    }
}

/// Claude Code names its processes after their version, e.g. `2.1.330`.
pub fn is_version_name(name: &str) -> bool {
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Walks up from `start` (at most `levels` processes) to the first whose name
/// is a version. `info(pid)` returns `(name, parent pid)`.
pub fn find_claude_pid(
    start: u32,
    levels: usize,
    info: impl Fn(u32) -> Option<(String, u32)>,
) -> Option<u32> {
    let mut pid = start;
    for _ in 0..levels {
        if pid <= 1 {
            return None;
        }
        let (name, parent) = info(pid)?;
        if is_version_name(&name) {
            return Some(pid);
        }
        pid = parent;
    }
    None
}

#[cfg(target_os = "macos")]
fn proc_info(pid: u32) -> Option<(String, u32)> {
    let mut name = [0u8; 256];
    // SAFETY: buffers are valid for the sizes passed; the kernel fills them.
    let n = unsafe { libc::proc_name(pid as i32, name.as_mut_ptr().cast(), name.len() as u32) };
    if n <= 0 {
        return None;
    }
    let name = String::from_utf8_lossy(&name[..n as usize]).into_owned();
    let mut bsd: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let got = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            (&raw mut bsd).cast(),
            size,
        )
    };
    (got == size).then_some((name, bsd.pbi_ppid))
}

#[cfg(target_os = "linux")]
fn proc_info(pid: u32) -> Option<(String, u32)> {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Fields after the parenthesised comm: state, ppid, ...
    let ppid = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some((name.trim_end().to_string(), ppid))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn proc_info(_pid: u32) -> Option<(String, u32)> {
    None
}

/// The Claude Code process: scanline's parent, or the shell's parent when
/// `sh -c` kept a pipeline.
pub fn claude_pid() -> Option<u32> {
    // SAFETY: getppid has no preconditions.
    let ppid = unsafe { libc::getppid() } as u32;
    find_claude_pid(ppid, 3, proc_info)
}

/// The facts object, without `written_at`.
pub fn facts(raw: &Value, pid: u32) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("pid".into(), pid.into());
    for k in FIELDS {
        if let Some(v) = raw.get(k) {
            m.insert(k.into(), v.clone());
        }
    }
    m
}

/// Writes the file unless its content (ignoring `written_at`) is unchanged.
/// Returns whether it wrote.
pub fn write_if_changed(
    path: &Path,
    mut obj: Map<String, Value>,
    now: u64,
) -> std::io::Result<bool> {
    if let Ok(text) = std::fs::read_to_string(path)
        && let Ok(Value::Object(mut old)) = serde_json::from_str(&text)
    {
        old.remove("written_at");
        if old == obj {
            return Ok(false);
        }
    }
    obj.insert("written_at".into(), now.into());
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.{}.tmp", std::process::id(), now));
    std::fs::write(&tmp, serde_json::to_vec(&Value::Object(obj))?)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(true)
}

/// One call per render. `pid` is injectable for tests.
pub fn publish(
    raw: &Value,
    config_dir: Option<&Path>,
    pid: impl FnOnce() -> Option<u32>,
    now: u64,
) {
    let Some(session) = raw.get("session_id").and_then(Value::as_str) else {
        debug_log!("publish: no session_id");
        return;
    };
    // The id becomes a file name; refuse anything that could escape the dir.
    if session.is_empty() || session.contains(['/', '\\']) || session.starts_with('.') {
        debug_log!("publish: unusable session_id");
        return;
    }
    let Some(dir) = config_dir else {
        debug_log!("publish: no config dir");
        return;
    };
    let Some(pid) = pid() else {
        debug_log!("publish: no claude pid found");
        return;
    };
    let path = dir
        .join("state/claude-comb")
        .join(format!("{session}.json"));
    match write_if_changed(&path, facts(raw, pid), now) {
        Ok(wrote) => debug_log!("publish: {} (wrote={wrote})", path.display()),
        Err(e) => debug_log!("publish: {}: {e}", path.display()),
    }
}
