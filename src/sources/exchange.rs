use super::cache_path;
use crate::cache::{CacheEntry, now_secs, write_cache_atomic};
use crate::config::AppConfig;

pub fn refresh_exchange(config: &AppConfig) {
    let Some(path) = cache_path("exchange.json") else {
        eprintln!("refresh_exchange: could not determine cache path");
        return;
    };

    // If a fixed rate is configured, cache it directly without a network call
    if let Some(fixed_rate) = config.currency.fixed_rate {
        let entry = CacheEntry {
            fetched_at: now_secs(),
            ttl_secs: 86400,
            data: serde_json::json!(fixed_rate),
        };
        if let Err(e) = write_cache_atomic(&path, &entry) {
            eprintln!("refresh_exchange: failed to write cache: {e}");
        }
        return;
    }

    let url = "https://open.er-api.com/v6/latest/USD";
    let response = match ureq::get(url).call() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("refresh_exchange: request failed: {e}");
            return;
        }
    };

    let body = match response.into_body().read_to_string() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("refresh_exchange: failed to read body: {e}");
            return;
        }
    };

    let parsed: serde_json::Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("refresh_exchange: failed to parse JSON: {e}");
            return;
        }
    };

    let rate = match parsed
        .get("rates")
        .and_then(|r| r.get(&config.currency.code))
    {
        Some(v) => v.clone(),
        None => {
            eprintln!(
                "refresh_exchange: rate for {} not found in response",
                config.currency.code
            );
            return;
        }
    };

    let entry = CacheEntry {
        fetched_at: now_secs(),
        ttl_secs: 86400,
        data: rate,
    };

    if let Err(e) = write_cache_atomic(&path, &entry) {
        eprintln!("refresh_exchange: failed to write cache: {e}");
    }
}
