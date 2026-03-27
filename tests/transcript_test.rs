use claude_statusline::transcript::parse_transcript_lines;

fn lines(raw: &[&str]) -> Vec<String> {
    raw.iter().map(|s| s.to_string()).collect()
}

#[test]
fn extract_active_tool() {
    let input = lines(&[
        r#"{"type":"tool_use","id":"t1","name":"Bash","status":"started"}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert_eq!(info.active_tool.as_deref(), Some("Bash"));
}

#[test]
fn tool_completed_clears_active() {
    let input = lines(&[
        r#"{"type":"tool_use","id":"t1","name":"Bash","status":"started"}"#,
        r#"{"type":"tool_result","id":"t1"}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert!(info.active_tool.is_none(), "active_tool should be None after tool_result");
}

#[test]
fn count_running_agents() {
    let input = lines(&[
        r#"{"type":"agent_launch","agent_id":"a1"}"#,
        r#"{"type":"agent_launch","agent_id":"a2"}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert_eq!(info.running_agents, 2);
}

#[test]
fn agent_complete_decrements_count() {
    let input = lines(&[
        r#"{"type":"agent_launch","agent_id":"a1"}"#,
        r#"{"type":"agent_launch","agent_id":"a2"}"#,
        r#"{"type":"agent_complete","agent_id":"a1"}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert_eq!(info.running_agents, 1);
}

#[test]
fn extract_session_name() {
    let input = lines(&[
        r#"{"type":"custom-title","title":"My Session"}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert_eq!(info.session_name.as_deref(), Some("My Session"));
}

#[test]
fn handles_malformed_lines() {
    let input = lines(&[
        "not json at all",
        r#"{"broken":"#,
        r#"{"type":"custom-title","title":"Valid Session"}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert_eq!(
        info.session_name.as_deref(),
        Some("Valid Session"),
        "valid lines after malformed ones should still parse"
    );
}
