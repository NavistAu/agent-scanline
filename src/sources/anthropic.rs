use crate::cache::{is_stale, now_secs, read_cache, write_cache_atomic, CacheEntry};
use crate::config::AppConfig;
use super::cache_path;

/// Resolves the admin API key to use for Anthropic requests.
/// Checks auth cache first; if fresh, returns the cached key.
/// For literal keys (not cmd: prefixed), returns the key from config directly.
/// For cmd: keys, returns None (they require a separate auth refresh).
fn resolve_admin_key(config: &AppConfig) -> Option<String> {
    let key = &config.auth.anthropic_admin_key;

    if key.is_empty() {
        return None;
    }

    // For cmd: prefixed keys, try auth cache first
    if key.starts_with("cmd:") {
        let auth_path = cache_path("auth.json")?;
        let entry = read_cache(&auth_path)?;
        if !is_stale(&entry) {
            return entry.data.as_str().map(|s| s.to_string());
        }
        // Cache is stale or missing — caller must trigger auth refresh
        return None;
    }

    // Literal key — use as-is
    Some(key.clone())
}

pub fn refresh_credits(config: &AppConfig) {
    let Some(path) = cache_path("credits.json") else {
        eprintln!("refresh_credits: could not determine cache path");
        return;
    };

    let Some(api_key) = resolve_admin_key(config) else {
        eprintln!("refresh_credits: no admin API key available");
        return;
    };

    let url = "https://api.anthropic.com/v1/organizations/credit_balance";
    let response = match ureq::get(url)
        .header("x-api-key", &api_key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .call()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("refresh_credits: request failed: {e}");
            return;
        }
    };

    let body = match response.into_body().read_to_string() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("refresh_credits: failed to read body: {e}");
            return;
        }
    };

    let data: serde_json::Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("refresh_credits: failed to parse JSON: {e}");
            return;
        }
    };

    let entry = CacheEntry {
        fetched_at: now_secs(),
        ttl_secs: 60,
        data,
    };

    if let Err(e) = write_cache_atomic(&path, &entry) {
        eprintln!("refresh_credits: failed to write cache: {e}");
    }
}
