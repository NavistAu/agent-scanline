use super::cache_path;
use crate::cache::{CacheEntry, now_secs, write_cache_atomic};
use std::path::Path;
use std::process::Command;

const KEYCHAIN_SERVICE: &str = "Claude Code-credentials";
const CREDENTIALS_FILE: &str = ".claude/.credentials.json";
const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// TTL for a successful fetch.
const OK_TTL_SECS: u64 = 120;
/// Backoff TTL written before/after failed attempts, so a missing token or a
/// denied keychain prompt doesn't retrigger on every render.
const FAIL_TTL_SECS: u64 = 900;

/// Extracts `claudeAiOauth.accessToken` from a credentials JSON blob.
fn token_from_json(raw: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    v["claudeAiOauth"]["accessToken"].as_str().map(String::from)
}

/// Reads the Claude Code OAuth access token: credentials file first, then the
/// macOS Keychain (may show a permission dialog the first time).
fn read_token() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let cred_path = Path::new(&home).join(CREDENTIALS_FILE);
    if let Ok(raw) = std::fs::read_to_string(&cred_path)
        && let Some(token) = token_from_json(&raw)
    {
        return Some(token);
    }

    let user = std::env::var("USER").ok()?;
    let output = Command::new("security")
        .args([
            "find-generic-password",
            "-a",
            &user,
            "-s",
            KEYCHAIN_SERVICE,
            "-w",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    token_from_json(String::from_utf8_lossy(&output.stdout).trim())
}

/// Fetch rate-limit utilization (including per-model meters) from the
/// Claude Code OAuth usage endpoint and cache it.
///
/// A backoff entry (`data: null`) is written *before* the token read: the
/// keychain access can block on a user dialog, and this stops concurrent
/// renders from spawning more prompts while one is pending. It is overwritten
/// on success.
pub fn refresh_usage() {
    let Some(path) = cache_path("oauth-usage.json") else {
        return;
    };

    let backoff = CacheEntry {
        fetched_at: now_secs(),
        ttl_secs: FAIL_TTL_SECS,
        data: serde_json::Value::Null,
    };
    let _ = write_cache_atomic(&path, &backoff);

    let Some(token) = read_token() else {
        eprintln!("refresh_oauth_usage: no OAuth token available");
        return;
    };

    let auth = format!("Bearer {}", token);
    let response = match ureq::get(USAGE_URL)
        .header("Authorization", &auth)
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("Content-Type", "application/json")
        .call()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("refresh_oauth_usage: request failed: {e}");
            return;
        }
    };

    let body = match response.into_body().read_to_string() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("refresh_oauth_usage: failed to read body: {e}");
            return;
        }
    };

    let data: serde_json::Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("refresh_oauth_usage: failed to parse JSON: {e}");
            return;
        }
    };

    let entry = CacheEntry {
        fetched_at: now_secs(),
        ttl_secs: OK_TTL_SECS,
        data,
    };

    if let Err(e) = write_cache_atomic(&path, &entry) {
        eprintln!("refresh_oauth_usage: failed to write cache: {e}");
    }
}
