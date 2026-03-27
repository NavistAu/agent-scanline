use fd_lock::RwLock;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheEntry {
    pub fetched_at: u64,
    pub ttl_secs: u64,
    pub data: serde_json::Value,
}

/// Returns the current unix timestamp in seconds.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Returns true if the cache entry is older than its TTL.
pub fn is_stale(entry: &CacheEntry) -> bool {
    let now = now_secs();
    now.saturating_sub(entry.fetched_at) > entry.ttl_secs
}

/// Reads and parses a cache file from disk. Returns None on any failure.
pub fn read_cache(path: &Path) -> Option<CacheEntry> {
    let contents = fs::read_to_string(path).ok()?;
    serde_json::from_str(&contents).ok()
}

/// Writes a cache entry atomically by writing to a .tmp file then renaming.
pub fn write_cache_atomic(path: &Path, entry: &CacheEntry) -> io::Result<()> {
    let tmp_path = path.with_extension("tmp");
    let serialized = serde_json::to_string(entry)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(serialized.as_bytes())?;
        file.flush()?;
    }

    fs::rename(&tmp_path, path)?;
    Ok(())
}

/// Attempts to acquire an advisory flock-style read-write lock on the given path.
/// Creates the file if it does not exist. Returns None on failure.
pub fn try_acquire_lock(path: &Path) -> Option<RwLock<File>> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ok()?;
    }
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()?;
    Some(RwLock::new(file))
}

/// Returns the XDG cache directory for this application.
pub fn cache_dir() -> Option<PathBuf> {
    xdg::BaseDirectories::with_prefix("claude-statusline").get_cache_home()
}

/// Re-invokes the current binary with `refresh <source>` as a detached subprocess.
pub fn spawn_refresh(source: &str) {
    let exe = match env::current_exe() {
        Ok(p) => p,
        Err(_) => return,
    };

    // Detach: redirect stdio to /dev/null and spawn without waiting.
    let _ = Command::new(exe)
        .arg("refresh")
        .arg(source)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Returns the current cache entry if one exists (even if stale), and spawns a
/// background refresh if the entry is absent or stale.
pub fn read_or_refresh(path: &Path, source: &str) -> Option<CacheEntry> {
    let entry = read_cache(path);
    match &entry {
        None => {
            spawn_refresh(source);
            None
        }
        Some(e) if is_stale(e) => {
            spawn_refresh(source);
            entry
        }
        Some(_) => entry,
    }
}
