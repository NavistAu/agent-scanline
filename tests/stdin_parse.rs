use claude_scanline::stdin::StdinData;

#[test]
fn parse_minimal_stdin() {
    let json = r#"{
        "model": {"id": "claude-opus-4-6", "display_name": "Opus"},
        "session_id": "abc123",
        "version": "2.1.80"
    }"#;
    let data: StdinData = serde_json::from_str(json).unwrap();
    assert_eq!(data.model.id, "claude-opus-4-6");
    assert_eq!(data.model.display_name, "Opus");
    assert_eq!(data.session_id, "abc123");
}

#[test]
fn parse_full_stdin() {
    let json = r#"{
        "model": {"id": "claude-opus-4-6", "display_name": "Opus"},
        "session_id": "abc123",
        "version": "2.1.80",
        "vim": {"mode": "INSERT"},
        "context_window": {
            "context_window_size": 1000000,
            "remaining_percentage": 72.5,
            "total_input_tokens": 50000,
            "total_output_tokens": 10000
        },
        "rate_limits": {
            "five_hour": {"used_percentage": 38.0, "resets_at": 1711530000},
            "seven_day": {"used_percentage": 42.0, "resets_at": 1712100000}
        },
        "cost": {
            "total_cost_usd": 1.42,
            "total_lines_added": 87,
            "total_lines_removed": 23
        },
        "workspace": {
            "current_dir": "/Users/test/ws/myproject",
            "project_dir": "/Users/test/ws/myproject"
        },
        "transcript_path": "/tmp/transcript.jsonl",
        "agent": {"name": "test-agent"},
        "worktree": {"name": "feat", "branch": "feat/auth"}
    }"#;
    let data: StdinData = serde_json::from_str(json).unwrap();
    assert_eq!(data.vim.as_ref().unwrap().mode, "INSERT");
    assert_eq!(
        data.context_window.as_ref().unwrap().context_window_size,
        1_000_000
    );
    assert_eq!(
        data.rate_limits
            .as_ref()
            .unwrap()
            .five_hour
            .as_ref()
            .unwrap()
            .used_percentage,
        38.0
    );
    assert_eq!(data.cost.as_ref().unwrap().total_lines_added, 87);
    assert_eq!(data.agent.as_ref().unwrap().name, "test-agent");
}

#[test]
fn parse_stdin_missing_optional_fields() {
    let json = r#"{
        "model": {"id": "claude-opus-4-6", "display_name": "Opus"},
        "session_id": "abc123",
        "version": "2.1.80"
    }"#;
    let data: StdinData = serde_json::from_str(json).unwrap();
    assert!(data.vim.is_none());
    assert!(data.context_window.is_none());
    assert!(data.rate_limits.is_none());
    assert!(data.cost.is_none());
    assert!(data.agent.is_none());
    assert!(data.worktree.is_none());
    assert!(data.transcript_path.is_none());
}

#[test]
fn parses_new_fields_when_present() {
    let json = r#"{
        "model": {"id": "claude-opus-4-6", "display_name": "Opus"},
        "session_id": "abc123",
        "version": "2.1.80",
        "fast_mode": true,
        "effort": {"level": "high"},
        "thinking": {"enabled": true},
        "exceeds_200k_tokens": true,
        "pr": {
            "number": 42,
            "url": "https://github.com/example/repo/pull/42",
            "review_state": "approved",
            "kind": null
        },
        "remote": {"session_id": "remote-abc"}
    }"#;
    let data: StdinData = serde_json::from_str(json).unwrap();
    assert_eq!(data.fast_mode, Some(true));
    assert_eq!(data.effort.as_ref().unwrap().level.as_deref(), Some("high"));
    assert_eq!(data.thinking.as_ref().unwrap().enabled, Some(true));
    assert_eq!(data.exceeds_200k_tokens, Some(true));
    let pr = data.pr.as_ref().unwrap();
    assert_eq!(pr.number, Some(42));
    assert_eq!(
        pr.url.as_deref(),
        Some("https://github.com/example/repo/pull/42")
    );
    assert_eq!(pr.review_state.as_deref(), Some("approved"));
    assert_eq!(pr.kind, None);
    assert_eq!(
        data.remote.as_ref().unwrap().session_id.as_deref(),
        Some("remote-abc")
    );
}

#[test]
fn new_fields_absent_is_ok() {
    let json = r#"{
        "model": {"id": "claude-opus-4-6", "display_name": "Opus"},
        "session_id": "abc123",
        "version": "2.1.80"
    }"#;
    let data: StdinData = serde_json::from_str(json).unwrap();
    assert!(data.fast_mode.is_none());
    assert!(data.effort.is_none());
    assert!(data.thinking.is_none());
    assert!(data.exceeds_200k_tokens.is_none());
    assert!(data.pr.is_none());
    assert!(data.remote.is_none());
}

#[test]
fn wrong_shape_new_fields_parse_as_none() {
    let cases = [
        r#"{"fast_mode": "yes"}"#,
        r#"{"effort": "high"}"#,
        r#"{"thinking": true}"#,
        r#"{"exceeds_200k_tokens": 1}"#,
        r#"{"pr": "none"}"#,
        r#"{"remote": []}"#,
    ];
    for extra in cases {
        // Each case is a standalone `{"field": ...}` object; strip its outer
        // braces so it can be spliced in as extra fields alongside the base
        // payload below.
        let extra_body = &extra[1..extra.len() - 1];
        let json = format!(
            r#"{{
                "model": {{"id": "claude-opus-4-6", "display_name": "Opus"}},
                "session_id": "abc123",
                "version": "2.1.80",
                {extra_body}
            }}"#
        );
        let data: StdinData = serde_json::from_str(&json)
            .unwrap_or_else(|e| panic!("expected parse to succeed for {extra}: {e}"));
        assert_eq!(data.model.id, "claude-opus-4-6");
        assert_eq!(data.session_id, "abc123");
        assert!(data.fast_mode.is_none());
        assert!(data.effort.is_none());
        assert!(data.thinking.is_none());
        assert!(data.exceeds_200k_tokens.is_none());
        assert!(data.pr.is_none());
        assert!(data.remote.is_none());
    }
}

/// One malformed sub-object used to fail the whole parse, and an empty
/// statusline output makes Claude Code hide the statusline entirely.
#[test]
fn malformed_older_fields_do_not_fail_the_payload() {
    let cases = [
        r#""rate_limits": {"five_hour": null}"#,
        r#""rate_limits": {"five_hour": {"used_percentage": 1.0, "resets_at": 1.5e9}}"#,
        r#""context_window": {"context_window_size": null}"#,
        r#""cost": {"total_cost_usd": null}"#,
        r#""vim": {}"#,
        r#""agent": {}"#,
        r#""workspace": "x""#,
        r#""worktree": 1"#,
        r#""transcript_path": null"#,
    ];
    for extra in cases {
        let json = format!(
            r#"{{"model": {{"id": "m", "display_name": "M"}}, "session_id": "s", "version": "v", {extra}}}"#
        );
        serde_json::from_str::<StdinData>(&json)
            .unwrap_or_else(|e| panic!("expected parse to succeed for {extra}: {e}"));
    }
}

#[test]
fn rate_limits_without_five_hour_parse() {
    let json = r#"{"model": {"id": "m", "display_name": "M"}, "session_id": "s", "version": "v",
        "rate_limits": {"seven_day": {"used_percentage": 12.0, "resets_at": 1793000000}}}"#;
    let data: StdinData = serde_json::from_str(json).unwrap();
    let rl = data.rate_limits.unwrap();
    assert!(rl.five_hour.is_none());
    assert_eq!(rl.seven_day.unwrap().used_percentage, 12.0);
}
