use super::cache_path;
use crate::cache::{CacheEntry, now_secs, write_cache_atomic};

pub fn refresh_status() {
    let Some(path) = cache_path("status.json") else {
        eprintln!("refresh_status: could not determine cache path");
        return;
    };

    let url = "https://status.claude.com/api/v2/summary.json";
    let response = match ureq::get(url).call() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("refresh_status: request failed: {e}");
            return;
        }
    };

    let body = match response.into_body().read_to_string() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("refresh_status: failed to read body: {e}");
            return;
        }
    };

    let data: serde_json::Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("refresh_status: failed to parse JSON: {e}");
            return;
        }
    };

    let entry = CacheEntry {
        fetched_at: now_secs(),
        ttl_secs: 60,
        data,
    };

    if let Err(e) = write_cache_atomic(&path, &entry) {
        eprintln!("refresh_status: failed to write cache: {e}");
    }
}

pub fn refresh_incidents() {
    let Some(path) = cache_path("incidents.json") else {
        eprintln!("refresh_incidents: could not determine cache path");
        return;
    };

    let url = "https://status.claude.com/api/v2/incidents.json";
    let response = match ureq::get(url).call() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("refresh_incidents: request failed: {e}");
            return;
        }
    };

    let body = match response.into_body().read_to_string() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("refresh_incidents: failed to read body: {e}");
            return;
        }
    };

    let data: serde_json::Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("refresh_incidents: failed to parse JSON: {e}");
            return;
        }
    };

    let entry = CacheEntry {
        fetched_at: now_secs(),
        ttl_secs: 900,
        data,
    };

    if let Err(e) = write_cache_atomic(&path, &entry) {
        eprintln!("refresh_incidents: failed to write cache: {e}");
    }
}
