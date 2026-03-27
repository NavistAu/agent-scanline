use claude_statusline::stdin::StdinData;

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
        data.rate_limits.as_ref().unwrap().five_hour.used_percentage,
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
