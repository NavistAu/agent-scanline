use std::process::Command;

use super::cache_path;
use crate::cache::{CacheEntry, now_secs, write_cache_atomic};
use crate::config::AppConfig;

pub fn refresh_auth(config: &AppConfig) {
    let Some(path) = cache_path("auth.json") else {
        eprintln!("refresh_auth: could not determine cache path");
        return;
    };

    let key = &config.auth.anthropic_admin_key;

    if key.is_empty() {
        eprintln!("refresh_auth: no key configured");
        return;
    }

    let resolved = if let Some(cmd) = key.strip_prefix("cmd:") {
        // Execute the shell command and capture stdout as the key
        let output = match Command::new("sh").args(["-c", cmd]).output() {
            Ok(o) => o,
            Err(e) => {
                eprintln!("refresh_auth: failed to run command: {e}");
                return;
            }
        };

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            eprintln!("refresh_auth: command exited with error: {stderr}");
            return;
        }

        String::from_utf8_lossy(&output.stdout).trim().to_string()
    } else {
        // Literal key — cache as-is
        key.clone()
    };

    if resolved.is_empty() {
        eprintln!("refresh_auth: resolved key is empty");
        return;
    }

    let entry = CacheEntry {
        fetched_at: now_secs(),
        ttl_secs: 3600,
        data: serde_json::Value::String(resolved),
    };

    if let Err(e) = write_cache_atomic(&path, &entry) {
        eprintln!("refresh_auth: failed to write cache: {e}");
    }
}
