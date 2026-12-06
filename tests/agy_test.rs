use agent_scanline::bind::NativeBinder;
use agent_scanline::collect::{
    self, format_model_name, map_agy_quotas_to_windows, normalize_agy_quotas,
};
use agent_scanline::comb::{Memo, NoDaemon, Store};
use agent_scanline::config::{AppConfig, DEFAULT_AGY_LAYOUT, DEFAULT_STYLE};
use agent_scanline::layout::{AGY_STATUSLINE_INSET, CC_STATUSLINE_INSET, statusline_width_for};
use agent_scanline::render::{RenderInput, render};
use agent_scanline::stdin::{Host, StdinData};
use agent_scanline::transcript::parse_transcript_lines;

#[derive(Default)]
struct MemoryStore {
    puts: Vec<(String, serde_json::Value)>,
}
impl Store for MemoryStore {
    fn put(
        &mut self,
        key: &str,
        value: serde_json::Value,
        _ttl: Option<&str>,
        _dir: Option<&str>,
    ) -> bool {
        self.puts.push((key.to_string(), value));
        true
    }
}

const AGY_SAMPLE_JSON: &str = r#"{
    "cwd": "/tmp/my-project",
    "session_id": "12345678-abcd-ef01-2345-6789abcdef01",
    "conversation_id": "12345678-abcd-ef01-2345-6789abcdef01",
    "conversation_title": "Add agy statusline support",
    "model": {
        "id": "Gemini 4 Neon (Medium)",
        "display_name": "Gemini 4 Neon (Medium)",
        "effort": "medium"
    },
    "workspace": {
        "current_dir": "/tmp/my-project",
        "project_dir": "/tmp/my-project"
    },
    "version": "1.5.14",
    "context_window": {
        "total_input_tokens": 88244,
        "total_output_tokens": 61074,
        "context_window_size": 1048576,
        "used_percentage": 14.24,
        "remaining_percentage": 85.76,
        "current_usage": {
            "input_tokens": 20000,
            "output_tokens": 346,
            "cache_creation_input_tokens": 0,
            "cache_read_input_tokens": 80000
        }
    },
    "exceeds_200k_tokens": false,
    "product": "antigravity",
    "quota": {
        "gemini-weekly": {
            "remaining_fraction": 0.9378,
            "reset_time": "2026-07-06T07:50:32Z",
            "reset_in_seconds": 560580
        }
    },
    "agent_state": "tool_use",
    "vcs": { "type": "git" },
    "cycle_mode": "plan",
    "sandbox": { "enabled": true },
    "subagents": [
        { "name": "research", "role": "Codebase Researcher", "status": "running" },
        { "name": "self", "role": "Test Runner", "status": "completed" }
    ],
    "artifact_count": 2,
    "plan_tier": "Pro",
    "email": "developer@example.com",
    "pending_input_count": 1,
    "tool_confirmation_pending": true,
    "task_count": 3,
    "terminal_width": 170,
    "vim": { "mode": "INSERT" },
    "cost": {
        "total_usd": 0.4213,
        "subagent_usd": 0.08,
        "estimated": true
    }
}"#;

#[test]
fn parses_full_agy_stdin_and_detects_host() {
    let data: StdinData = serde_json::from_str(AGY_SAMPLE_JSON).expect("valid agy payload");
    assert_eq!(data.host(), Host::Antigravity);
    assert_eq!(
        data.effective_session_id(),
        "12345678-abcd-ef01-2345-6789abcdef01"
    );
    assert_eq!(data.terminal_width, Some(170));
    assert_eq!(data.model.effort.as_deref(), Some("medium"));
    assert_eq!(data.cycle_mode.as_deref(), Some("plan"));
    assert_eq!(data.subagents.as_ref().map(Vec::len), Some(2));
    assert_eq!(data.tool_confirmation_pending, Some(true));
    assert_eq!(
        data.cost.as_ref().map(|c| c.effective_total_usd()),
        Some(0.4213)
    );
}

#[test]
fn claude_payload_defaults_to_claude_host() {
    let data: StdinData = serde_json::from_str(r#"{"session_id":"abc"}"#).unwrap();
    assert_eq!(data.host(), Host::ClaudeCode);
}

#[test]
fn formats_gemini_and_claude_model_names() {
    assert_eq!(
        format_model_name(
            "Gemini 4 Neon (Medium)",
            "Gemini 4 Neon (Medium)",
            1_048_576
        ),
        "G4-Neon-1M"
    );
    assert_eq!(
        format_model_name(
            "gemini-3.8-flash-high",
            "Gemini 3.8 Flash (High)",
            1_048_576
        ),
        "G3.8-Flash-1M"
    );
    assert_eq!(
        format_model_name("gemini-2.5-pro", "Gemini 2.5 Pro", 0),
        "G2.5-Pro"
    );
    // Claude Code format unchanged
    assert_eq!(
        format_model_name("claude-opus-4-6[1m]", "Opus 4.6 (1M context)", 1_000_000),
        "Opus4.6-1M"
    );
}

#[test]
fn normalizes_and_maps_agy_quotas() {
    let data: StdinData = serde_json::from_str(AGY_SAMPLE_JSON).unwrap();
    let quotas = normalize_agy_quotas(data.quota.as_ref(), 1_700_000_000);
    let weekly = quotas.get("gemini-weekly").expect("gemini-weekly bucket");
    assert!((weekly.used_pct - 6.22).abs() < 0.01);
    assert!((weekly.remaining_pct - 93.78).abs() < 0.01);

    let (fh, sd, mq) = map_agy_quotas_to_windows(&quotas, &data.model.id, &data.model.display_name);
    assert!(fh.is_none());
    let sd = sd.expect("mapped to 7d window");
    assert!((sd.used_pct - 6.22).abs() < 0.01);
    assert!(sd.resets_at > 0);
    assert!(mq.is_none());
}

#[test]
fn prefers_gemini_quota_buckets_over_3p_for_gemini_models() {
    let raw = r#"{
        "product": "antigravity",
        "model": { "id": "Gemini 4 Neon (Medium)", "display_name": "Gemini 4 Neon (Medium)" },
        "quota": {
            "3p-5h": { "remaining_fraction": 1, "reset_time": "1970-01-01T00:00:00Z", "reset_in_seconds": 0 },
            "3p-weekly": { "remaining_fraction": 1, "reset_time": "1970-01-01T00:00:00Z", "reset_in_seconds": 0 },
            "gemini-5h": { "remaining_fraction": 0.943766, "reset_time": "2026-12-05T22:05:27Z", "reset_in_seconds": 15407 },
            "gemini-weekly": { "remaining_fraction": 0.9534865, "reset_time": "2026-12-11T08:33:36Z", "reset_in_seconds": 485096 }
        }
    }"#;
    let data: StdinData = serde_json::from_str(raw).unwrap();
    let quotas = normalize_agy_quotas(data.quota.as_ref(), 1_764_960_000);
    let (fh, sd, _) = map_agy_quotas_to_windows(&quotas, &data.model.id, &data.model.display_name);

    let fh = fh.expect("gemini-5h mapped");
    let sd = sd.expect("gemini-weekly mapped");
    assert!((fh.used_pct - 5.6234).abs() < 0.01);
    assert!((sd.used_pct - 4.65135).abs() < 0.01);

    // And for a 3p (Claude) model on agy, prefers 3p-* buckets
    let (fh3, sd3, _) = map_agy_quotas_to_windows(&quotas, "claude-opus-4-6", "Claude Opus 4.6");
    assert!((fh3.unwrap().used_pct - 0.0).abs() < 0.01);
    assert!((sd3.unwrap().used_pct - 0.0).abs() < 0.01);
}

#[test]
fn collects_agy_values_with_full_parity_and_extras() {
    let data: StdinData = serde_json::from_str(AGY_SAMPLE_JSON).unwrap();
    let mut fetch = Memo::new(NoDaemon);
    let values = collect::collect(&data, &AppConfig::default(), &mut fetch);

    assert_eq!(values.host, Host::Antigravity);
    assert_eq!(values.model.short, "G4-Neon-1M");
    assert_eq!(values.model.effort.as_deref(), Some("medium"));
    assert_eq!(values.model.output_style.as_deref(), Some("plan"));
    assert_eq!(
        values.session.name.as_deref(),
        Some("Add agy statusline support")
    );
    assert_eq!(values.vim_mode.as_deref(), Some("INSERT"));
    assert_eq!(values.workspace.active_tool.as_deref(), Some("tool"));
    assert_eq!(values.workspace.running_agents, 1);
    assert!(values.api_status.status.is_empty());
    assert!(values.rate.seven_day.is_some());

    // Prompt cache computed directly from stdin current_usage (80k / 100k = 80%)
    assert!((values.cache.hit_pct.unwrap() - 80.0).abs() < 0.01);

    let agy = values.agy.as_ref().expect("agy values populated");
    assert!(agy.sandbox_enabled);
    assert!(agy.tool_confirmation_pending);
    assert_eq!(agy.artifact_count, 2);
    assert_eq!(agy.task_count, 3);
    assert_eq!(agy.pending_input_count, 1);
    assert_eq!(agy.subagents_running, 1);
    assert_eq!(agy.subagents_total, 2);
    assert_eq!(agy.plan_tier.as_deref(), Some("Pro"));
    assert_eq!(agy.cost_usd, Some(0.4213));
    assert_eq!(agy.subagent_cost_usd, Some(0.08));
    assert!(agy.cost_estimated);
}

#[test]
fn parses_agy_transcript_for_activity_locus_and_usage() {
    let lines = vec![
        r#"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","input_tokens":2000,"cache_read_tokens":8000,"tool_calls":[{"name":"edit_file","args":{"Path":"\"/tmp/repo/src/lib.rs\""}},{"name":"write_file","args":{"Path":"/tmp/repo/src/new.rs"}}]}"#.to_string(),
    ];
    let info = parse_transcript_lines(&lines, Some("sid-1"));
    assert_eq!(
        info.touched_files,
        vec!["/tmp/repo/src/lib.rs", "/tmp/repo/src/new.rs"]
    );
    let usage = info.last_usage.expect("usage extracted");
    assert!((usage.hit_pct - 80.0).abs() < 0.01);
}

#[test]
fn host_aware_statusline_width_insets() {
    assert_eq!(
        statusline_width_for(120, Host::ClaudeCode),
        120 - CC_STATUSLINE_INSET
    );
    assert_eq!(
        statusline_width_for(120, Host::Antigravity),
        120 - AGY_STATUSLINE_INSET
    );
}

#[test]
fn publish_statusline_namespaces_agy_separately() {
    let raw: serde_json::Value = serde_json::from_str(AGY_SAMPLE_JSON).unwrap();
    let mut store = MemoryStore::default();
    assert!(collect::publish_statusline(&mut store, &raw));
    assert_eq!(store.puts.len(), 1);
    assert!(store.puts[0].0.starts_with("agy_statusline."));
}

#[test]
fn renders_default_agy_layout_across_breakpoints() {
    let data: StdinData = serde_json::from_str(AGY_SAMPLE_JSON).unwrap();
    let mut fetch = Memo::new(NoDaemon);
    let values = collect::collect(&data, &AppConfig::default(), &mut fetch);

    for width in [170usize, 150, 110] {
        let mut binder = NativeBinder { values: &values };
        let mut input = RenderInput {
            layout_src: DEFAULT_AGY_LAYOUT,
            style_src: DEFAULT_STYLE,
            defaults: &[],
            width,
            binder: &mut binder,
        };
        let out = render(&mut input).expect("agy layout renders cleanly");
        assert_eq!(out.rows.len(), 2, "two rows at width {width}");
        let joined = out.rows.join("\n");
        assert!(
            joined.contains("G4-Neon-1M"),
            "model name rendered at width {width}"
        );
        if width >= 160 {
            assert!(
                joined.contains("CONFIRM"),
                "confirmation badge rendered at wide width"
            );
            assert!(
                joined.contains("PLAN"),
                "cycle_mode badge rendered at wide width"
            );
            assert!(joined.contains("~$0.42"), "cost rendered at wide width");
            assert!(joined.contains("Pro"), "plan tier rendered at wide width");
        }
    }
}
