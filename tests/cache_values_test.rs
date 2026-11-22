//! `collect::cache_values`: stdin first, the transcript's last usage as fallback.

use serde_json::json;

// ─── cache_values: stdin first, transcript as fallback ──────────────────────

fn stdin_json(v: serde_json::Value) -> claude_scanline::stdin::StdinData {
    serde_json::from_value(v).unwrap()
}

fn transcript_usage() -> claude_scanline::transcript::UsageStats {
    claude_scanline::transcript::UsageStats {
        hit_pct: 50.0,
        churn: 7,
    }
}

#[test]
fn cache_values_prefer_current_usage_and_session_hit_ratio() {
    let data = stdin_json(json!({
        "context_window": {"context_window_size": 1000000, "current_usage": {
            "input_tokens": 2, "output_tokens": 433,
            "cache_creation_input_tokens": 1113, "cache_read_input_tokens": 218861}},
        "prompt_cache": {"warm": true, "caching_observed": true, "ttl": "5m",
            "expires_at": 1795365171u64, "misses": 2, "hit_ratio": 0.9934,
            "last_miss_at": 1795365000u64,
            "last_miss_cause": {"causes": ["ttl_expired_5m", "tools_changed"]},
            "recache_tokens_if_cold": 219976}
    }));
    let c = claude_scanline::collect::cache_values(&data, Some(transcript_usage()));
    assert_eq!(c.churn, Some(1113));
    assert!((c.hit_pct.unwrap() - 99.34).abs() < 1e-9);
    let p = c.prompt.unwrap();
    assert_eq!(p.ttl_secs, 300);
    assert_eq!(p.miss_label.as_deref(), Some("ttl"));
    assert_eq!(p.cold_tokens, Some(219976));
}

#[test]
fn cache_values_per_call_hit_without_prompt_cache() {
    let data = stdin_json(json!({
        "context_window": {"context_window_size": 1000, "current_usage": {
            "input_tokens": 100, "cache_creation_input_tokens": 100,
            "cache_read_input_tokens": 800}}
    }));
    let c = claude_scanline::collect::cache_values(&data, None);
    assert_eq!(c.churn, Some(100));
    assert!((c.hit_pct.unwrap() - 80.0).abs() < 1e-9);
    assert!(c.prompt.is_none());
}

#[test]
fn cache_values_fall_back_to_transcript_on_null_or_zero_usage() {
    for usage in [
        json!(null),
        json!({"input_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}),
    ] {
        let data = stdin_json(json!({
            "context_window": {"context_window_size": 1000, "current_usage": usage}
        }));
        let c = claude_scanline::collect::cache_values(&data, Some(transcript_usage()));
        assert_eq!(c.churn, Some(7));
        assert_eq!(c.hit_pct, Some(50.0));
        // ...and with no transcript either, nothing seen yet.
        let c = claude_scanline::collect::cache_values(&data, None);
        assert_eq!((c.churn, c.hit_pct), (None, None));
    }
}

#[test]
fn cache_values_null_miss_cause_reads_miss() {
    let data = stdin_json(json!({
        "prompt_cache": {"misses": 1, "last_miss_at": 5, "last_miss_cause": null}
    }));
    let p = claude_scanline::collect::cache_values(&data, None)
        .prompt
        .unwrap();
    assert_eq!(p.miss_label, None);
}
