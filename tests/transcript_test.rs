use claude_scanline::transcript::parse_transcript_lines;

fn lines(raw: &[&str]) -> Vec<String> {
    raw.iter().map(|s| s.to_string()).collect()
}

#[test]
fn extract_active_tool() {
    let input = lines(&[r#"{"type":"tool_use","id":"t1","name":"Bash","status":"started"}"#]);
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
    assert!(
        info.active_tool.is_none(),
        "active_tool should be None after tool_result"
    );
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
    let input = lines(&[r#"{"type":"custom-title","title":"My Session"}"#]);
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

// --- last_touched_file tests ---

#[test]
fn extract_last_touched_file_from_edit() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/repo/src/a.rs","old_string":"x","new_string":"y"}}]}}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert_eq!(info.touched_files, vec!["/repo/src/a.rs"]);
}

#[test]
fn touched_files_in_order() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Write","input":{"file_path":"/repo/one.rs"}}]}}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/repo/two.rs"}}]}}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert_eq!(info.touched_files, vec!["/repo/one.rs", "/repo/two.rs"]);
}

#[test]
fn last_touched_ignores_read_and_bash() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/elsewhere/x.rs"}},{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert!(info.touched_files.is_empty());
}

#[test]
fn last_touched_notebook_path() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"NotebookEdit","input":{"notebook_path":"/repo/nb.ipynb"}}]}}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert_eq!(info.touched_files, vec!["/repo/nb.ipynb"]);
}

#[test]
fn touched_files_within_one_message() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/repo/first.rs"}},{"type":"tool_use","name":"Edit","input":{"file_path":"/repo/second.rs"}}]}}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert_eq!(
        info.touched_files,
        vec!["/repo/first.rs", "/repo/second.rs"]
    );
}

#[test]
fn touched_files_dedupe_consecutive() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/repo/a.rs"}},{"type":"tool_use","name":"Edit","input":{"file_path":"/repo/a.rs"}}]}}"#,
    ]);
    let info = parse_transcript_lines(&input);
    assert_eq!(info.touched_files, vec!["/repo/a.rs"]);
}

// --- scan_agent_touches tests ---

use claude_scanline::transcript::scan_agent_touches;
use std::collections::HashMap;

#[test]
fn scan_agents_missing_dir_is_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let mut offsets = HashMap::new();
    let touched = scan_agent_touches(&tmp.path().join("subagents"), &mut offsets);
    assert!(touched.is_empty());
    assert!(offsets.is_empty());
}

#[test]
fn scan_agents_collects_and_advances_offsets() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("subagents");
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("agent-1.jsonl");
    std::fs::write(
        &f,
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/repo/a.rs"}}]}}
"#,
    )
    .unwrap();

    let mut offsets = HashMap::new();
    let touched = scan_agent_touches(&dir, &mut offsets);
    assert_eq!(touched, vec!["/repo/a.rs"]);
    let off = *offsets.get("agent-1.jsonl").unwrap();
    assert!(off > 0);

    // second scan from stored offset: nothing new
    let touched2 = scan_agent_touches(&dir, &mut offsets);
    assert!(touched2.is_empty());

    // append a new line; only the delta is returned
    use std::io::Write;
    let mut fh = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
    writeln!(
        fh,
        r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","name":"Write","input":{{"file_path":"/repo/b.rs"}}}}]}}}}"#
    )
    .unwrap();
    let touched3 = scan_agent_touches(&dir, &mut offsets);
    assert_eq!(touched3, vec!["/repo/b.rs"]);
}

#[test]
fn scan_agents_ignores_non_jsonl() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("subagents");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("agent-1.meta.json"), "{}").unwrap();
    let mut offsets = HashMap::new();
    assert!(scan_agent_touches(&dir, &mut offsets).is_empty());
}
