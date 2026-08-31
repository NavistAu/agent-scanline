use claude_scanline::collect::put_payload;
use claude_scanline::comb::{CombSource, Fetch, MapSource, Source, fetch_of_error};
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
    assert!(src.put("clockplug", json!({"a": 2, "b": 3}), None));
    let (value, _) = src.get("clockplug.a");
    assert_eq!(value, Some(json!(2)));
    let (value, _) = src.get("clockplug.b");
    assert_eq!(value, Some(json!(3)));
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

    let payload = put_payload(&values, raw_stdin);

    assert_eq!(payload["stdin"], json!(raw_stdin));
    assert!(payload["stdin"].is_string());
    assert_eq!(payload["context"]["used_pct"], json!(42.5));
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
