use claude_scanline::transcript::parse_transcript_lines;

fn lines(raw: &[&str]) -> Vec<String> {
    raw.iter().map(|s| s.to_string()).collect()
}

#[test]
fn extract_active_tool() {
    let input = lines(&[r#"{"type":"tool_use","id":"t1","name":"Bash","status":"started"}"#]);
    let info = parse_transcript_lines(&input, None);
    assert_eq!(info.active_tool.as_deref(), Some("Bash"));
}

#[test]
fn tool_completed_clears_active() {
    let input = lines(&[
        r#"{"type":"tool_use","id":"t1","name":"Bash","status":"started"}"#,
        r#"{"type":"tool_result","id":"t1"}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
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
    let info = parse_transcript_lines(&input, None);
    assert_eq!(info.running_agents, 2);
}

#[test]
fn agent_complete_decrements_count() {
    let input = lines(&[
        r#"{"type":"agent_launch","agent_id":"a1"}"#,
        r#"{"type":"agent_launch","agent_id":"a2"}"#,
        r#"{"type":"agent_complete","agent_id":"a1"}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
    assert_eq!(info.running_agents, 1);
}

#[test]
fn extract_session_name() {
    let input = lines(&[r#"{"type":"custom-title","title":"My Session"}"#]);
    let info = parse_transcript_lines(&input, None);
    assert_eq!(info.session_name.as_deref(), Some("My Session"));
}

#[test]
fn handles_malformed_lines() {
    let input = lines(&[
        "not json at all",
        r#"{"broken":"#,
        r#"{"type":"custom-title","title":"Valid Session"}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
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
    let info = parse_transcript_lines(&input, None);
    assert_eq!(info.touched_files, vec!["/repo/src/a.rs"]);
}

#[test]
fn touched_files_in_order() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Write","input":{"file_path":"/repo/one.rs"}}]}}"#,
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/repo/two.rs"}}]}}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
    assert_eq!(info.touched_files, vec!["/repo/one.rs", "/repo/two.rs"]);
}

#[test]
fn last_touched_ignores_read_and_bash() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/elsewhere/x.rs"}},{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
    assert!(info.touched_files.is_empty());
}

#[test]
fn last_touched_notebook_path() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"NotebookEdit","input":{"notebook_path":"/repo/nb.ipynb"}}]}}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
    assert_eq!(info.touched_files, vec!["/repo/nb.ipynb"]);
}

#[test]
fn touched_files_within_one_message() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/repo/first.rs"}},{"type":"tool_use","name":"Edit","input":{"file_path":"/repo/second.rs"}}]}}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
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
    let info = parse_transcript_lines(&input, None);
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

// --- agent-color (/color) tests ---

use claude_scanline::transcript::read_transcript;

#[test]
fn agent_color_record_parsed_last_wins() {
    let input = lines(&[
        r#"{"type":"agent-color","agentColor":"purple","sessionId":"sess-1"}"#,
        r#"{"type":"agent-color","agentColor":"blue","sessionId":"sess-1"}"#,
    ]);
    let info = parse_transcript_lines(&input, Some("sess-1"));
    assert_eq!(info.agent_color.as_deref(), Some("blue"));
}

#[test]
fn agent_color_other_session_ignored() {
    let input =
        lines(&[r#"{"type":"agent-color","agentColor":"purple","sessionId":"sess-other"}"#]);
    let info = parse_transcript_lines(&input, Some("sess-1"));
    assert!(info.agent_color.is_none());
}

#[test]
fn agent_color_without_session_id_ignored() {
    let input = lines(&[r#"{"type":"agent-color","agentColor":"purple"}"#]);
    let info = parse_transcript_lines(&input, Some("sess-1"));
    assert!(info.agent_color.is_none());
}

#[test]
fn agent_color_ignored_when_no_session_given() {
    let input = lines(&[r#"{"type":"agent-color","agentColor":"purple","sessionId":"sess-1"}"#]);
    let info = parse_transcript_lines(&input, None);
    assert!(info.agent_color.is_none());
}

#[test]
fn agent_color_absent_is_none() {
    let input = lines(&[r#"{"type":"custom-title","title":"Valid Session"}"#]);
    let info = parse_transcript_lines(&input, Some("sess-1"));
    assert!(info.agent_color.is_none());
}

// --- cache-usage (scanline.cache) tests ---

#[test]
fn extract_usage_from_assistant_message() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"usage":{"input_tokens":2,"cache_creation_input_tokens":1184,"cache_read_input_tokens":588187}}}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
    let usage = info.last_usage.expect("usage should be captured");
    assert_eq!(usage.churn, 1184);
    // 588187 / (588187 + 1184 + 2) * 100
    assert!(
        (usage.hit_pct - 99.79953).abs() < 0.001,
        "{}",
        usage.hit_pct
    );
}

#[test]
fn usage_absent_leaves_last_usage_unset() {
    let input = lines(&[r#"{"type":"assistant","message":{"content":[]}}"#]);
    let info = parse_transcript_lines(&input, None);
    assert!(info.last_usage.is_none());
}

#[test]
fn usage_absent_line_does_not_clear_a_prior_usage() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"usage":{"input_tokens":0,"cache_creation_input_tokens":100,"cache_read_input_tokens":900}}}"#,
        r#"{"type":"assistant","message":{"content":[]}}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
    let usage = info
        .last_usage
        .expect("earlier usage should still be reported");
    assert_eq!(usage.churn, 100);
}

#[test]
fn last_usage_block_wins_out_of_order() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"usage":{"input_tokens":0,"cache_creation_input_tokens":100,"cache_read_input_tokens":100}}}"#,
        r#"{"type":"custom-title","title":"unrelated"}"#,
        r#"{"type":"assistant","message":{"usage":{"input_tokens":0,"cache_creation_input_tokens":9,"cache_read_input_tokens":1}}}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
    let usage = info.last_usage.expect("usage should be captured");
    assert_eq!(
        usage.churn, 9,
        "the LAST usage block must win, not the first"
    );
}

#[test]
fn usage_denominator_zero_is_zero_hit_pct() {
    let input = lines(&[
        r#"{"type":"assistant","message":{"usage":{"input_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#,
    ]);
    let info = parse_transcript_lines(&input, None);
    let usage = info.last_usage.expect("usage should be captured");
    assert_eq!(usage.hit_pct, 0.0);
    assert_eq!(usage.churn, 0);
}

#[test]
fn read_transcript_passes_session_id_through() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("transcript.jsonl");
    std::fs::write(
        &path,
        format!(
            "{}\n",
            r#"{"type":"agent-color","agentColor":"orange","sessionId":"sess-1"}"#
        ),
    )
    .unwrap();

    let (info, _offset) = read_transcript(&path, 0, Some("sess-1"));
    assert_eq!(info.agent_color.as_deref(), Some("orange"));

    let (info_none, _offset) = read_transcript(&path, 0, None);
    assert!(info_none.agent_color.is_none());
}
