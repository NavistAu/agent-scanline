use claude_scanline::cache::{CacheEntry, now_secs, write_cache_atomic};
use claude_scanline::collect::collect;
use claude_scanline::config::AppConfig;
use claude_scanline::stdin::StdinData;
use serde_json::json;
use std::path::Path;
use tempfile::TempDir;

/// Writes a fresh (non-stale) cache entry so `collect()`'s `read_or_refresh`
/// calls never spawn a background refresh subprocess during the test.
fn seed_cache(cache_home: &Path, name: &str, data: serde_json::Value) {
    let path = cache_home.join("claude-scanline").join(name);
    let entry = CacheEntry {
        fetched_at: now_secs(),
        ttl_secs: 4_000_000_000,
        data,
    };
    write_cache_atomic(&path, &entry).unwrap();
}

/// Pre-populates all six network-cache files `collect()` reads (so no
/// background refresh subprocess is spawned) with `oauth_usage` as the
/// per-model quota meter fixture, then runs `f` with
/// XDG_CACHE_HOME/XDG_CONFIG_HOME/BEACHCOMBER_SOCKET/TMPDIR scoped to a
/// throwaway directory. Env vars are process-global, so `temp_env`
/// serializes this against other tests in the binary.
fn with_collect_env<R>(oauth_usage: serde_json::Value, f: impl FnOnce() -> R) -> R {
    let dir = TempDir::new().unwrap();
    let cache_home = dir.path().join("cache");

    seed_cache(&cache_home, "status.json", json!({"components": []}));
    seed_cache(&cache_home, "incidents.json", json!([]));
    seed_cache(&cache_home, "exchange.json", json!({"rate": 1.55}));
    seed_cache(&cache_home, "auth.json", serde_json::Value::Null);
    seed_cache(&cache_home, "claude-usage.json", serde_json::Value::Null);
    seed_cache(&cache_home, "oauth-usage.json", oauth_usage);

    // A socket path over 104 bytes is rejected up front by libbeachcomber
    // instead of trying to auto-start a daemon and wait — see
    // tests/golden/legacy/capture.sh for the same trick.
    let long_sock = format!("/tmp/{}/sock", "x".repeat(120));

    temp_env::with_vars(
        [
            ("XDG_CACHE_HOME", Some(cache_home.to_str().unwrap())),
            (
                "XDG_CONFIG_HOME",
                Some(dir.path().join("config").to_str().unwrap()),
            ),
            ("TMPDIR", Some(dir.path().to_str().unwrap())),
            ("BEACHCOMBER_SOCKET", Some(long_sock.as_str())),
        ],
        f,
    )
}

fn minimal_stdin(session_id: &str) -> StdinData {
    let json = format!(
        r#"{{
            "model": {{"id": "claude-opus-4-6", "display_name": "Opus"}},
            "session_id": "{session_id}",
            "version": "2.1.80"
        }}"#
    );
    serde_json::from_str(&json).unwrap()
}

#[test]
fn collect_with_minimal_stdin_gives_defaults() {
    let data = minimal_stdin("collect-test-minimal");
    let config = AppConfig::default();
    let values = with_collect_env(json!({"limits": []}), || collect(&data, &config));

    assert!(!values.rate.overage);
    assert!(values.rate.five_hour.is_none());
    assert!(values.rate.seven_day.is_none());
    assert_eq!(values.context.used_pct, 0.0);
    assert_eq!(values.context.remaining_pct, 100.0);
    assert_eq!(values.context.size, 200_000);
}

#[test]
fn collect_serialises_to_nested_json() {
    let json_str = r#"{
        "model": {"id": "claude-opus-4-6", "display_name": "Opus"},
        "session_id": "collect-test-nested",
        "version": "2.1.80",
        "context_window": {
            "context_window_size": 200000,
            "remaining_percentage": 60.0,
            "used_percentage": 40.0
        },
        "rate_limits": {
            "five_hour": {"used_percentage": 38.0, "resets_at": 1711530000},
            "seven_day": {"used_percentage": 42.0, "resets_at": 1712100000}
        }
    }"#;
    let data: StdinData = serde_json::from_str(json_str).unwrap();
    let config = AppConfig::default();
    let values = with_collect_env(json!({"limits": []}), || collect(&data, &config));

    let v = serde_json::to_value(&values).unwrap();
    assert_eq!(v["context"]["used_pct"], 40.0);
    assert!(v["session"]["color"].as_str().unwrap().starts_with('#'));
}

#[test]
fn collect_quota_from_oauth_usage_cache() {
    let json_str = r#"{
        "model": {"id": "claude-fable-5", "display_name": "Fable 5"},
        "session_id": "collect-test-quota",
        "version": "2.1.80"
    }"#;
    let data: StdinData = serde_json::from_str(json_str).unwrap();
    let config = AppConfig::default();

    let oauth_usage = json!({
        "limits": [
            {"kind": "weekly_scoped", "percent": 11, "resets_at": "2026-08-01T07:59:59+00:00",
             "scope": {"model": {"id": null, "display_name": "Fable"}, "surface": null}}
        ]
    });
    let values = with_collect_env(oauth_usage, || collect(&data, &config));

    assert!(values.model.quota.is_some());
    assert_eq!(values.model.quota.unwrap().pct, 11.0);
}

#[test]
fn values_round_trip_serde() {
    use claude_scanline::color::Rgb;
    use claude_scanline::values::*;

    let values = ScanlineValues {
        now: 1_700_000_000,
        context: ContextValues {
            used_pct: 12.5,
            remaining_pct: 87.5,
            size: 200_000,
        },
        model: ModelValues {
            id: "claude-opus-4-6".to_string(),
            display_name: "Opus".to_string(),
            short: "Opus6-200K".to_string(),
            quota: Some(QuotaValues {
                pct: 11.0,
                resets_at: Some(1_712_000_000),
            }),
        },
        session: SessionValues {
            id: "sess-1".to_string(),
            name: Some("my session".to_string()),
            agent: None,
            color: Rgb(0x33, 0xaa, 0xff),
        },
        rate: RateValues {
            five_hour: Some(WindowValues {
                used_pct: 38.0,
                resets_at: 1_711_530_000,
            }),
            seven_day: None,
            overage: false,
            overage_amount: None,
        },
        git: GitValues::default(),
        workspace: WorkspaceValues::default(),
        api_status: ApiStatusValues::default(),
        vim_mode: None,
        messages: vec![],
    };

    let json = serde_json::to_string(&values).unwrap();
    let round_tripped: ScanlineValues = serde_json::from_str(&json).unwrap();

    assert_eq!(round_tripped.context.used_pct, values.context.used_pct);
    assert_eq!(round_tripped.session.color, values.session.color);
    assert_eq!(round_tripped.model.quota.unwrap().pct, 11.0);

    // The documented Rgb serde contract is "#rrggbb" — bare hex without the
    // leading `#` must be rejected, not silently accepted.
    let bare_hex = r#""33aaff""#;
    assert!(serde_json::from_str::<claude_scanline::color::Rgb>(bare_hex).is_err());
}
