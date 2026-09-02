use claude_scanline::collect::{global_payload, publish_scanline, put_payload, session_payload};
use claude_scanline::comb::{CombSource, Fetch, MapSource, Source, fetch_of_error};
use claude_scanline::config::AppConfig;
use claude_scanline::values::ScanlineValues;
use libbeachcomber::CombError;
use serde_json::json;
use std::time::Instant;

// ─── MapSource ──────────────────────────────────────────────────────────────

#[test]
fn map_source_walks_nested_path() {
    let mut src = MapSource::with("clockplug", json!({"widgets": {"clock": "12:00"}}));
    let (value, fetch) = src.get("clockplug.widgets.clock");
    assert_eq!(value, Some(json!("12:00")));
    assert_eq!(
        fetch,
        Fetch::Hit {
            stale: false,
            age_ms: 0
        }
    );
}

#[test]
fn map_source_put_replaces_provider() {
    let mut src = MapSource::default();
    src.insert("clockplug", json!({"a": 1}));
    assert!(src.put("clockplug", json!({"a": 2, "b": 3}), None, None));
    let (value, _) = src.get("clockplug.a");
    assert_eq!(value, Some(json!(2)));
    let (value, _) = src.get("clockplug.b");
    assert_eq!(value, Some(json!(3)));
}

#[test]
fn map_source_put_records_key_data_and_path() {
    let mut src = MapSource::default();
    assert!(src.put(
        "scanline",
        json!({"a": 1}),
        Some("5s"),
        Some("/repo#sess-1")
    ));
    assert!(src.put("scanline", json!({"a": 1}), Some("5s"), None));

    assert_eq!(
        src.puts,
        vec![
            (
                "scanline".to_string(),
                json!({"a": 1}),
                Some("/repo#sess-1".to_string())
            ),
            ("scanline".to_string(), json!({"a": 1}), None),
        ]
    );
}

#[test]
fn map_source_miss_on_absent() {
    let mut src = MapSource::with("clockplug", json!({"widgets": {"clock": "12:00"}}));
    let (value, fetch) = src.get("clockplug.widgets.nonesuch");
    assert_eq!(value, None);
    assert_eq!(fetch, Fetch::Miss);

    let (value, fetch) = src.get("nosuchprovider.a");
    assert_eq!(value, None);
    assert_eq!(fetch, Fetch::Miss);
}

// ─── fetch_of_error ─────────────────────────────────────────────────────────

#[test]
fn unknown_field_and_unknown_provider_server_errors_are_miss_other_errors_unavailable() {
    assert_eq!(
        fetch_of_error(&CombError::ServerError("unknown field: nonesuch".into())),
        Fetch::Miss
    );
    assert_eq!(
        fetch_of_error(&CombError::ServerError("unknown provider: nonesuch".into())),
        Fetch::Miss
    );
    assert_eq!(
        fetch_of_error(&CombError::ServerError("something else broke".into())),
        Fetch::Unavailable
    );
    assert_eq!(
        fetch_of_error(&CombError::DaemonNotRunning),
        Fetch::Unavailable
    );
    assert_eq!(fetch_of_error(&CombError::Timeout), Fetch::Unavailable);
    assert_eq!(
        fetch_of_error(&CombError::ParseError("bad json".into())),
        Fetch::Unavailable
    );
    assert_eq!(
        fetch_of_error(&CombError::IoError(std::io::Error::other("boom"))),
        Fetch::Unavailable
    );
    assert_eq!(
        fetch_of_error(&CombError::ConnectionFailed(std::io::Error::other("boom"))),
        Fetch::Unavailable
    );
}

// ─── put_payload ────────────────────────────────────────────────────────────

#[test]
fn put_payload_has_stdin_string_and_nested_values() {
    let mut values = ScanlineValues::default();
    values.context.used_pct = 42.5;
    let raw_stdin = r#"{"session_id": "abc"}"#;
    let config = AppConfig::default();

    let payload = put_payload(&values, raw_stdin, &config);

    assert_eq!(payload["stdin"], json!(raw_stdin));
    assert!(payload["stdin"].is_string());
    assert_eq!(payload["context"]["used_pct"], json!(42.5));
}

/// spec §3.3 / plan Task 7: `theme` carries the `[colors]` palette plus the
/// session colour pair, each as a `#rrggbb` string — config-default only,
/// independent of any per-node CSS palette override.
#[test]
fn put_payload_theme_has_expected_hex_values() {
    let mut values = ScanlineValues::default();
    values.session.color = claude_scanline::color::Rgb(0x10, 0x20, 0x30);
    let mut config = AppConfig::default();
    config.colors.green = claude_scanline::color::Rgb(0x11, 0x22, 0x33);
    config.colors.bar_label_fg = claude_scanline::color::Rgb(0x44, 0x55, 0x66);

    let payload = put_payload(&values, "{}", &config);

    assert_eq!(payload["theme"]["green"], json!("#112233"));
    assert_eq!(payload["theme"]["yellow"], json!("#e6db74"));
    assert_eq!(payload["theme"]["bar_label_fg"], json!("#445566"));
    assert_eq!(payload["theme"]["session_color"], json!("#102030"));
    assert_eq!(payload["theme"]["session_color_dim"], json!("#081018"));
}

// ─── session_payload / global_payload (comb-model-correction plan Task 1) ──

/// Session-relevant fields land in `session_payload`; the global fields
/// (`rate`, `api_status`, `theme`) are excluded — and `git`, which
/// `put_payload` drops from its output entirely (comb's own git provider
/// owns path-keyed git facts), was never there to begin with.
#[test]
fn session_payload_excludes_global_fields_and_git() {
    let mut values = ScanlineValues::default();
    values.context.used_pct = 42.5;
    values.git.branch = Some("main".to_string());
    let config = AppConfig::default();
    let local = put_payload(&values, r#"{"a":1}"#, &config);

    let session = session_payload(&local);

    assert_eq!(session["context"]["used_pct"], json!(42.5));
    assert_eq!(session["stdin"], json!(r#"{"a":1}"#));
    assert!(local.get("git").is_none());
    assert!(session.get("git").is_none());
    assert!(session.get("rate").is_none());
    assert!(session.get("api_status").is_none());
    assert!(session.get("theme").is_none());
}

/// `global_payload` carries exactly `rate`, `api_status`, and `theme` —
/// nothing session-relevant, and not `git` either.
#[test]
fn global_payload_includes_only_rate_api_status_and_theme() {
    let mut values = ScanlineValues::default();
    values.context.used_pct = 42.5;
    values.git.branch = Some("main".to_string());
    let config = AppConfig::default();
    let local = put_payload(&values, "{}", &config);

    let global = global_payload(&local);

    let mut keys: Vec<&str> = global
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(keys, vec!["api_status", "rate", "theme"]);
    assert!(global.get("context").is_none());
    assert!(global.get("git").is_none());
    assert!(global.get("stdin").is_none());
}

/// `session_payload` and `global_payload` partition `put_payload`'s output
/// with no overlap and nothing dropped — `git` is already gone from `local`
/// itself (`put_payload` strips it), so there is no third bucket to account
/// for here.
#[test]
fn session_and_global_payloads_partition_the_local_payload() {
    let mut values = ScanlineValues::default();
    values.git.branch = Some("main".to_string());
    let config = AppConfig::default();
    let local = put_payload(&values, "{}", &config);

    let session = session_payload(&local);
    let global = global_payload(&local);

    let local_keys: std::collections::BTreeSet<&str> = local
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let session_keys: std::collections::BTreeSet<&str> = session
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let global_keys: std::collections::BTreeSet<&str> = global
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();

    assert!(session_keys.is_disjoint(&global_keys));
    let reunited: std::collections::BTreeSet<&str> =
        session_keys.union(&global_keys).copied().collect();
    assert_eq!(reunited, local_keys);
}

// ─── publish_scanline (session-keyed session put + pathless global put) ────

/// comb-model-correction plan Task 1: a render publishes two DIFFERENT
/// payloads — the session-filtered one at the session-keyed path, the
/// global-filtered one pathless. A path-keyed put and a pathless put on the
/// same provider name land in different slots, so the two payloads need not
/// (and here, do not) match.
#[test]
fn publish_scanline_puts_session_and_global_payloads_at_distinct_slots() {
    let mut values = ScanlineValues::default();
    values.context.used_pct = 42.5;
    let config = AppConfig::default();
    let local = put_payload(&values, "{}", &config);
    let session = session_payload(&local);
    let global = global_payload(&local);

    let mut src = MapSource::default();
    let (session_ok, global_ok) =
        publish_scanline(&mut src, &session, &global, "/repo/root", "sess-42");

    assert!(session_ok);
    assert!(global_ok);
    assert_eq!(
        src.puts,
        vec![
            (
                "scanline".to_string(),
                session,
                Some("/repo/root#sess-42".to_string())
            ),
            ("scanline".to_string(), global, None),
        ]
    );
}

// ─── CombSource ─────────────────────────────────────────────────────────────

#[test]
fn comb_source_unavailable_on_rejected_socket_path() {
    // A path over 104 bytes is rejected by libbeachcomber before any retry
    // or daemon-spawn attempt — this must stay fast (plan 1 Task 0's
    // fast-fail contract) so this test asserts it completes in < 100ms.
    let long_path = format!("/tmp/{}/sock", "a".repeat(120));
    let start = Instant::now();
    temp_env::with_var("BEACHCOMBER_SOCKET", Some(long_path.as_str()), || {
        let mut src = CombSource::connect(None);
        assert!(!src.available());
        let (value, fetch) = src.get("git.branch");
        assert_eq!(value, None);
        assert_eq!(fetch, Fetch::Unavailable);
    });
    assert!(
        start.elapsed().as_millis() < 100,
        "took {:?}",
        start.elapsed()
    );
}
