use super::cache_path;
use crate::cache::{CacheEntry, now_secs, write_cache_atomic};
use std::path::Path;

const SCRIPT_PATH: &str = ".claude/fetch-claude-usage.swift";

/// Extracts the session key and org ID from the Claude Usage swift script.
/// The script has these injected as string literals by the Claude Usage app.
fn read_credentials() -> Option<(String, String)> {
    let home = std::env::var("HOME").ok()?;
    let path = Path::new(&home).join(SCRIPT_PATH);
    let contents = std::fs::read_to_string(&path).ok()?;

    let session_key = extract_injected_value(&contents, "injectedKey")?;
    let org_id = extract_injected_value(&contents, "injectedOrgId")?;

    if session_key.is_empty() || org_id.is_empty() {
        return None;
    }

    Some((session_key, org_id))
}

/// Parses `let <name> = "value"` from Swift source.
fn extract_injected_value(source: &str, var_name: &str) -> Option<String> {
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.contains(var_name) && trimmed.contains('=') {
            // Find the quoted string value
            if let Some(start) = trimmed.find('"') {
                if let Some(end) = trimmed[start + 1..].find('"') {
                    let value = &trimmed[start + 1..start + 1 + end];
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

/// Whether the Claude Usage credentials are available.
pub fn is_available() -> bool {
    read_credentials().is_some()
}

/// Fetch prepaid credit balance from claude.ai and cache it.
///
/// Response: `{"amount": 4323, "currency": "USD", ...}`
/// where amount is in cents.
pub fn refresh_credits() {
    let Some((session_key, org_id)) = read_credentials() else {
        return;
    };
    let Some(path) = cache_path("claude-usage.json") else {
        return;
    };

    // Validate org_id is a UUID (no path traversal)
    if org_id.contains("..") || org_id.contains('/') {
        eprintln!("refresh_claude_usage: invalid org ID");
        return;
    }

    let url = format!(
        "https://claude.ai/api/organizations/{}/prepaid/credits",
        org_id
    );

    let cookie = format!("sessionKey={}", session_key);
    let response = match ureq::get(&url)
        .header("Cookie", &cookie)
        .header("Accept", "application/json")
        .call()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("refresh_claude_usage: request failed: {e}");
            return;
        }
    };

    let body = match response.into_body().read_to_string() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("refresh_claude_usage: failed to read body: {e}");
            return;
        }
    };

    let data: serde_json::Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("refresh_claude_usage: failed to parse JSON: {e}");
            return;
        }
    };

    let entry = CacheEntry {
        fetched_at: now_secs(),
        ttl_secs: 120,
        data,
    };

    if let Err(e) = write_cache_atomic(&path, &entry) {
        eprintln!("refresh_claude_usage: failed to write cache: {e}");
    }
}
