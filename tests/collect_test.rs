use agent_scanline::cache::{CacheEntry, now_secs, write_cache_atomic};
use agent_scanline::collect::{
    autocompact_adjusted_usage, collect, find_model_meter, format_model_name, shorten_path,
    substitute_home,
};
use agent_scanline::comb::{MapDaemon, Memo, NoDaemon};
use agent_scanline::config::AppConfig;
use agent_scanline::stdin::StdinData;
use serde_json::json;
use std::path::Path;
use tempfile::TempDir;

/// Writes a fresh (non-stale) cache entry so `collect()`'s `read_or_refresh`
/// calls never spawn a background refresh subprocess during the test.
fn seed_cache(cache_home: &Path, name: &str, data: serde_json::Value) {
    let path = cache_home.join("agent-scanline").join(name);
    let entry = CacheEntry {
        fetched_at: now_secs(),
        ttl_secs: 4_000_000_000,
        data,
    };
    write_cache_atomic(&path, &entry).unwrap();
}

/// Pre-populates the four network-cache files `collect()` reads (so no
/// background refresh subprocess is spawned) with `oauth_usage` as the
/// per-model quota meter fixture, then runs `f` with
/// XDG_CACHE_HOME/XDG_CONFIG_HOME/BEACHCOMBER_SOCKET/TMPDIR scoped to a
/// throwaway directory. Env vars are process-global, so `temp_env`
/// serializes this against other tests in the binary.
fn with_collect_env<R>(oauth_usage: serde_json::Value, f: impl FnOnce() -> R) -> R {
    // Take the env lock before creating the dir: TempDir::new reads TMPDIR, and
    // outside the lock it can land inside a sibling test's TMPDIR and be deleted
    // when that test ends. The lock is reentrant, so the inner with_vars nests.
    temp_env::with_vars_unset(["TMPDIR"], || with_collect_env_locked(oauth_usage, f))
}

fn with_collect_env_locked<R>(oauth_usage: serde_json::Value, f: impl FnOnce() -> R) -> R {
    let dir = TempDir::new().unwrap();
    let cache_home = dir.path().join("cache");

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
    let values = with_collect_env(json!({"limits": []}), || {
        collect(&data, &config, &mut NoDaemon)
    });

    assert!(!values.rate.overage);
    assert!(values.rate.five_hour.is_none());
    assert!(values.rate.seven_day.is_none());
    assert_eq!(values.context.used_pct, 0.0);
    assert_eq!(values.context.remaining_pct, 100.0);
    assert_eq!(values.context.size, 200_000);
}

/// comb's `git` namespace and the daemon's `claude_status` reach the natives
/// through the render's comb reads — one read each, at the locus root, the
/// reads the templates make too.
#[test]
fn collect_reads_git_and_the_status_page_through_comb() {
    let data = minimal_stdin("collect-test-comb");
    let config = AppConfig::default();
    let mut daemon = MapDaemon::with(
        "git",
        json!({"branch": "feat/x", "ahead": 2, "dirty": true, "staged": 1, "unstaged": 2}),
    );
    daemon.data.insert(
        "gitstats".into(),
        json!({"dirty_subdirs": {"count": 1, "names": ["29c"]}}),
    );
    daemon.data.insert(
        "claude_status".into(),
        json!({
            "status": {"k8w3r06qmzrp": "major_outage"},
            "incidents": [{"impact": "minor", "start": 100}],
        }),
    );
    let mut comb = Memo::new(daemon);
    let values = with_collect_env(json!({"limits": []}), || collect(&data, &config, &mut comb));

    assert_eq!(values.git.branch.as_deref(), Some("feat/x"));
    assert_eq!((values.git.ahead, values.git.files_changed), (2, 3));
    assert!(values.git.dirty);
    assert_eq!(values.dirty_subdirs.count, 1);
    assert_eq!(values.dirty_subdirs.names, vec!["29c"]);
    assert_eq!(values.api_status.status["k8w3r06qmzrp"], "major_outage");
    assert_eq!(values.api_status.incidents[0].impact, "minor");
    assert_eq!(values.api_status.incidents[0].start, Some(100));
    assert_eq!(values.api_status.incidents[0].end, None);
    assert_eq!(
        comb.inner().gets,
        [
            "git",
            "gitstats.dirty_subdirs",
            "claude_status.status",
            "claude_status.incidents"
        ]
    );
    assert!(!values.workspace.root.is_empty(), "the locus root is known");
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
    let values = with_collect_env(json!({"limits": []}), || {
        collect(&data, &config, &mut NoDaemon)
    });

    let v = serde_json::to_value(&values).unwrap();
    assert_eq!(v["context"]["used_pct"], 40.0);
    assert!(v["session"]["color"].as_str().unwrap().starts_with('#'));
}

#[test]
fn collect_maps_new_stdin_fields() {
    let json_str = r#"{
        "model": {"id": "claude-opus-4-6", "display_name": "Opus"},
        "session_id": "collect-test-new-inputs",
        "version": "2.1.80",
        "fast_mode": true,
        "thinking": {"enabled": true},
        "effort": {"level": "HIGH"},
        "exceeds_200k_tokens": true,
        "pr": {
            "number": 42,
            "url": "https://github.com/example/repo/pull/42",
            "review_state": "approved",
            "kind": null
        },
        "remote": {"session_id": "remote-abc"}
    }"#;
    let data: StdinData = serde_json::from_str(json_str).unwrap();
    let config = AppConfig::default();
    let values = with_collect_env(json!({"limits": []}), || {
        collect(&data, &config, &mut NoDaemon)
    });

    assert!(values.model.fast);
    assert!(values.model.thinking);
    // "HIGH" arrives lowercased.
    assert_eq!(values.model.effort.as_deref(), Some("high"));
    assert!(values.context.exceeds_200k);

    let pr = values.pr.expect("pr should be Some");
    assert_eq!(pr.number, Some(42));
    assert_eq!(
        pr.url.as_deref(),
        Some("https://github.com/example/repo/pull/42")
    );
    assert_eq!(pr.review_state.as_deref(), Some("approved"));
    assert_eq!(pr.kind, None);

    assert_eq!(values.remote_session_id.as_deref(), Some("remote-abc"));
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
    let values = with_collect_env(oauth_usage, || collect(&data, &config, &mut NoDaemon));

    assert!(values.model.quota.is_some());
    assert_eq!(values.model.quota.unwrap().pct, 11.0);
}

#[test]
fn values_round_trip_serde() {
    use agent_scanline::color::Rgb;
    use agent_scanline::values::*;

    let values = ScanlineValues {
        now: 1_700_000_000,
        context: ContextValues {
            used_pct: 12.5,
            remaining_pct: 87.5,
            size: 200_000,
            exceeds_200k: false,
        },
        model: ModelValues {
            id: "claude-opus-4-6".to_string(),
            display_name: "Opus".to_string(),
            short: "Opus6-200K".to_string(),
            quota: Some(QuotaValues {
                pct: 11.0,
                resets_at: Some(1_712_000_000),
            }),
            fast: false,
            thinking: false,
            effort: None,
            output_style: None,
        },
        session: SessionValues {
            id: "sess-1".to_string(),
            name: Some("my session".to_string()),
            agent: None,
            color: Rgb(0x33, 0xaa, 0xff),
            color_name: None,
            color_source: SessionColorSource::Hash,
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
        cache: CacheValues::default(),
        pr: None,
        remote_session_id: None,
        host: Default::default(),
        agy: None,
        dirty_subdirs: DirtySubdirsValues::default(),
    };

    let json = serde_json::to_string(&values).unwrap();
    let round_tripped: ScanlineValues = serde_json::from_str(&json).unwrap();

    assert_eq!(round_tripped.context.used_pct, values.context.used_pct);
    assert_eq!(round_tripped.session.color, values.session.color);
    assert_eq!(round_tripped.model.quota.unwrap().pct, 11.0);

    // The documented Rgb serde contract is "#rrggbb" — bare hex without the
    // leading `#` must be rejected, not silently accepted.
    let bare_hex = r#""33aaff""#;
    assert!(serde_json::from_str::<agent_scanline::color::Rgb>(bare_hex).is_err());
}

// ─── pure collect-phase helpers ─────────────────────────────────────────────
// Ported from tests/columns_test.rs and tests/workspace_test.rs (deleted in
// Task 13): the only assertions there that widgets_test.rs doesn't cover,
// since these helpers run entirely inside `collect()` — no widget ever calls
// them directly.

// ── format_model_name ───────────────────────────────────────────────────────

#[test]
fn model_name_opus_1m() {
    let result = format_model_name("claude-opus-4-6", "Opus", 1_000_000);
    assert_eq!(result, "Opus4.6-1M");
}

#[test]
fn model_name_sonnet_200k() {
    let result = format_model_name("claude-sonnet-4-6", "Sonnet", 200_000);
    assert_eq!(result, "Sonnet4.6-200K");
}

#[test]
fn model_name_haiku() {
    // "claude-haiku-4-5-20251001": the date segment "20251001" has more than 2
    // digits, so it must be excluded; version should be "4.5".
    let result = format_model_name("claude-haiku-4-5-20251001", "Haiku", 200_000);
    assert_eq!(result, "Haiku4.5-200K");
}

// ── autocompact_adjusted_usage ───────────────────────────────────────────────

#[test]
fn autocompact_low_raw_usage() {
    // remaining=97 → raw_used=3 which is below the 5% ramp start → scale=0 → adjusted=0
    let adjusted = autocompact_adjusted_usage(97.0);
    assert!(adjusted < 5.0, "expected adjusted < 5, got {}", adjusted);
}

#[test]
fn autocompact_high_raw_usage() {
    // remaining=30 → raw_used=70 → well above 50% ramp end → scale=1
    // adjusted = 70 / 83.5 * 100 ≈ 83.8 → rounded to 84
    let adjusted = autocompact_adjusted_usage(30.0);
    assert!(adjusted > 75.0, "expected adjusted > 75, got {}", adjusted);
}

// ── find_model_meter / ModelMeter ────────────────────────────────────────────

fn usage_fixture() -> serde_json::Value {
    json!({
        "limits": [
            {"kind": "session", "percent": 8, "resets_at": "2026-07-30T12:40:00+00:00", "scope": null},
            {"kind": "weekly_all", "percent": 18, "resets_at": "2026-08-01T08:00:00+00:00", "scope": null},
            {"kind": "weekly_scoped", "percent": 11, "resets_at": "2026-08-01T07:59:59+00:00",
             "scope": {"model": {"id": null, "display_name": "Fable"}, "surface": null}}
        ]
    })
}

#[test]
fn find_model_meter_matches_by_id() {
    let meter = find_model_meter(&usage_fixture(), "claude-fable-5", "Fable 5").unwrap();
    assert_eq!(meter.pct, 11.0);
    assert!(meter.resets_at_secs.is_some());
}

#[test]
fn find_model_meter_no_match_for_unmetered_model() {
    assert_eq!(
        find_model_meter(&usage_fixture(), "claude-opus-5", "Opus 5"),
        None
    );
}

#[test]
fn find_model_meter_ignores_unscoped_limits() {
    // weekly_all/session must never match even though they have no scope
    let usage = json!({"limits": [
        {"kind": "weekly_all", "percent": 50, "resets_at": null, "scope": null}
    ]});
    assert_eq!(find_model_meter(&usage, "claude-fable-5", "Fable 5"), None);
}

#[test]
fn find_model_meter_null_data() {
    assert_eq!(
        find_model_meter(&serde_json::Value::Null, "claude-fable-5", "Fable 5"),
        None
    );
}

// ── shorten_path ─────────────────────────────────────────────────────────────

#[test]
fn shorten_path_home() {
    let result = shorten_path("/Users/alice/ws/myproject", "/Users/alice");
    assert_eq!(result, "~/ws/myproject");
}

#[test]
fn shorten_path_deep() {
    let result = shorten_path("/Users/alice/ws/deep/nested/project", "/Users/alice");
    assert_eq!(result, "~/\u{2026}/nested/project");
}

#[test]
fn shorten_path_no_home() {
    let result = shorten_path("/var/lib/some/deep/path", "/Users/alice");
    assert_eq!(result, "/\u{2026}/deep/path");
}

// ── substitute_home ─────────────────────────────────────────────────────────
// `WorkspaceValues::path_full` (Change A, operator decision 2026-09-02) is
// `substitute_home(project_root, $HOME)` — the same `~` substitution
// `shorten_path` does, without its last-two-components truncation.

#[test]
fn substitute_home_deep_path_stays_unshortened() {
    // Unlike `shorten_path_deep` above, no last-two-components truncation:
    // this is `path_full`'s job, not `path`'s.
    let result = substitute_home("/Users/alice/ws/deep/nested/project", "/Users/alice");
    assert_eq!(result, "~/ws/deep/nested/project");
}

#[test]
fn substitute_home_no_match_returns_path_unchanged() {
    let result = substitute_home("/var/lib/some/deep/path", "/Users/alice");
    assert_eq!(result, "/var/lib/some/deep/path");
}

#[test]
fn substitute_home_exact_match_is_tilde() {
    let result = substitute_home("/Users/alice", "/Users/alice");
    assert_eq!(result, "~");
}

// ─── /color persistence (Plan 3, Task 2) ────────────────────────────────────

fn stdin_with_transcript(session_id: &str, transcript_path: &Path) -> StdinData {
    let json = format!(
        r#"{{
            "model": {{"id": "claude-opus-4-6", "display_name": "Opus"}},
            "session_id": "{session_id}",
            "version": "2.1.80",
            "transcript_path": {}
        }}"#,
        serde_json::to_string(transcript_path.to_str().unwrap()).unwrap()
    );
    serde_json::from_str(&json).unwrap()
}

#[test]
fn collect_persists_color_across_renders() {
    let session_id = "collect-color-persist";
    with_collect_env(json!({"limits": []}), || {
        let tmp = TempDir::new().unwrap();
        let transcript_path = tmp.path().join("transcript.jsonl");
        std::fs::write(
            &transcript_path,
            format!(
                "{}\n",
                json!({"type": "agent-color", "agentColor": "purple", "sessionId": session_id})
            ),
        )
        .unwrap();

        let data = stdin_with_transcript(session_id, &transcript_path);
        let config = AppConfig::default();

        let cache_home = std::env::var("XDG_CACHE_HOME").unwrap();
        let color_path = Path::new(&cache_home)
            .join("agent-scanline")
            .join(format!("session-color-{session_id}.json"));

        let _ = collect(&data, &config, &mut NoDaemon);
        let entry: CacheEntry =
            serde_json::from_str(&std::fs::read_to_string(&color_path).unwrap()).unwrap();
        assert_eq!(entry.data, json!("purple"));

        // Second render: transcript unchanged, delta is empty. The colour
        // must still be reported from the persisted cache entry.
        let _ = collect(&data, &config, &mut NoDaemon);
        let entry2: CacheEntry =
            serde_json::from_str(&std::fs::read_to_string(&color_path).unwrap()).unwrap();
        assert_eq!(entry2.data, json!("purple"));
    });
}

#[test]
fn collect_seeds_color_without_touching_activity() {
    let session_id = "collect-color-seed";
    with_collect_env(json!({"limits": []}), || {
        let tmp = TempDir::new().unwrap();
        let transcript_path = tmp.path().join("transcript.jsonl");

        // The /color record sits before the cached transcript-pos offset, so
        // the normal incremental delta scan can't see it — only the
        // independent seed-color rescan (from offset 0) can.
        let color_line =
            json!({"type": "agent-color", "agentColor": "orange", "sessionId": session_id})
                .to_string();
        let after_line = json!({"type": "custom-title", "title": "hi"}).to_string();
        std::fs::write(&transcript_path, format!("{color_line}\n{after_line}\n")).unwrap();
        let offset_past_color = (color_line.len() + 1) as u64;

        let cache_home = std::env::var("XDG_CACHE_HOME").unwrap();
        let cache_dir = Path::new(&cache_home).join("agent-scanline");

        seed_cache(
            Path::new(&cache_home),
            &format!("transcript-pos-{session_id}.json"),
            json!(offset_past_color),
        );
        // Activity entry + agent-pos already present, so activity seeding
        // (the unrelated `seeding` flag in `collect`) must stay off.
        seed_cache(
            Path::new(&cache_home),
            &format!("activity-{session_id}.json"),
            serde_json::Value::Null,
        );
        seed_cache(
            Path::new(&cache_home),
            &format!("agent-pos-{session_id}.json"),
            json!({}),
        );

        let agent_pos_path = cache_dir.join(format!("agent-pos-{session_id}.json"));
        let before_bytes = std::fs::read(&agent_pos_path).unwrap();

        let data = stdin_with_transcript(session_id, &transcript_path);
        let config = AppConfig::default();
        let _ = collect(&data, &config, &mut NoDaemon);

        let color_path = cache_dir.join(format!("session-color-{session_id}.json"));
        let entry: CacheEntry =
            serde_json::from_str(&std::fs::read_to_string(&color_path).unwrap()).unwrap();
        assert_eq!(entry.data, json!("orange"));

        let after_bytes = std::fs::read(&agent_pos_path).unwrap();
        assert_eq!(
            before_bytes, after_bytes,
            "agent-pos file must be untouched by color seeding"
        );
    });
}

// ─── prompt-cache stats persistence (comb-model-correction plan Task 4) ────

#[test]
fn collect_persists_cache_usage_across_renders() {
    let session_id = "collect-cache-persist";
    with_collect_env(json!({"limits": []}), || {
        let tmp = TempDir::new().unwrap();
        let transcript_path = tmp.path().join("transcript.jsonl");
        std::fs::write(
            &transcript_path,
            format!(
                "{}\n",
                json!({
                    "type": "assistant",
                    "message": {
                        "usage": {
                            "input_tokens": 2,
                            "cache_creation_input_tokens": 1184,
                            "cache_read_input_tokens": 588187
                        }
                    }
                })
            ),
        )
        .unwrap();

        let data = stdin_with_transcript(session_id, &transcript_path);
        let config = AppConfig::default();

        let values = collect(&data, &config, &mut NoDaemon);
        assert_eq!(values.cache.churn, Some(1184));
        assert!(values.cache.hit_pct.unwrap() > 99.0);

        let cache_home = std::env::var("XDG_CACHE_HOME").unwrap();
        let usage_path = Path::new(&cache_home)
            .join("agent-scanline")
            .join(format!("cache-usage-{session_id}.json"));
        assert!(usage_path.exists());

        // Second render: the transcript delta is empty (nothing new since
        // the last offset). The stats must still come from the persisted
        // cache entry, not silently go blank.
        let values2 = collect(&data, &config, &mut NoDaemon);
        assert_eq!(values2.cache.churn, Some(1184));
    });
}

#[test]
fn collect_cache_blank_when_no_usage_seen() {
    let session_id = "collect-cache-blank";
    with_collect_env(json!({"limits": []}), || {
        let tmp = TempDir::new().unwrap();
        let transcript_path = tmp.path().join("transcript.jsonl");
        std::fs::write(
            &transcript_path,
            format!("{}\n", json!({"type": "custom-title", "title": "hi"})),
        )
        .unwrap();

        let data = stdin_with_transcript(session_id, &transcript_path);
        let config = AppConfig::default();
        let values = collect(&data, &config, &mut NoDaemon);

        assert!(values.cache.hit_pct.is_none());
        assert!(values.cache.churn.is_none());
    });
}
