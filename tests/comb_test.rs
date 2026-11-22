use claude_scanline::collect::{global_payload, publish_scanline, put_payload, session_payload};
use claude_scanline::comb::{Daemon, Lookup, MapDaemon, Memo, NoDaemon, Store, read};
use claude_scanline::values::ScanlineValues;
use libbeachcomber::CombError;
use libbeachcomber::resolve::{Fetch, FetchError, Got};
use serde_json::json;
use std::collections::BTreeSet;
use std::time::Instant;

fn get(fetch: &mut dyn Fetch, key: &str) -> Result<Option<Got>, FetchError> {
    fetch.get(key, Some("/repo"), false, claude_scanline::comb::WAIT)
}

// ─── MapDaemon ──────────────────────────────────────────────────────────────

#[test]
fn map_daemon_walks_nested_data_and_null_is_absent() {
    let mut daemon = MapDaemon::with(
        "clockplug",
        json!({"widgets": {"clock": "12:00", "x": null}}),
    );
    assert_eq!(
        read(&mut daemon, "clockplug.widgets.clock", None),
        Some(json!("12:00"))
    );
    assert_eq!(
        read(&mut daemon, "clockplug.widgets", None),
        Some(json!({"clock": "12:00"}))
    );
    assert_eq!(read(&mut daemon, "clockplug.widgets.x", None), None);
    assert!(
        get(&mut daemon, "clockplug.widgets.nonesuch")
            .unwrap()
            .is_none()
    );
    assert!(get(&mut daemon, "nosuchprovider.a").unwrap().is_none());
}

/// A template answers as the daemon's: the leaf at the address, or the
/// string leaf met on the way with the rest of the address; the facets are
/// the trees as data.
#[test]
fn map_daemon_answers_templates_as_the_daemon_does() {
    let mut daemon = MapDaemon::default();
    daemon
        .templates
        .insert("p".into(), json!({"a": "{{ 1 }}", "g": {"b": "{{ 2 }}"}}));
    daemon
        .macros
        .insert("p".into(), json!({"m": "{% macro m() %}{% endmacro %}"}));

    let leaf = get(&mut daemon, "p.a").unwrap().unwrap();
    assert_eq!(leaf.template, Some(json!("{{ 1 }}")));
    assert_eq!(leaf.data, None);
    let past = get(&mut daemon, "p.a.x").unwrap().unwrap();
    assert_eq!(past.rest.as_deref(), Some("x"));
    let group = get(&mut daemon, "p.g").unwrap().unwrap();
    assert_eq!(group.template, Some(json!({"b": "{{ 2 }}"})));

    assert_eq!(
        read(&mut daemon, "p:template.g.b", None),
        Some(json!("{{ 2 }}"))
    );
    assert_eq!(
        read(&mut daemon, "p:macro.m", None),
        Some(json!("{% macro m() %}{% endmacro %}"))
    );
}

#[test]
fn map_daemon_records_puts_with_their_paths() {
    let mut daemon = MapDaemon::default();
    assert!(daemon.put("scanline", json!({"a": 1}), Some("5s"), Some("/repo")));
    assert!(daemon.put("scanline", json!({"b": 2}), Some("5s"), None));
    assert_eq!(
        daemon.puts,
        vec![
            (
                "scanline".to_string(),
                json!({"a": 1}),
                Some("/repo".to_string())
            ),
            ("scanline".to_string(), json!({"b": 2}), None),
        ]
    );
}

// ─── Memo ───────────────────────────────────────────────────────────────────

/// Each distinct key and path is asked once for the whole render, a miss
/// included.
#[test]
fn memo_asks_each_key_once() {
    let mut memo = Memo::new(MapDaemon::with("git", json!({"branch": "main"})));
    for _ in 0..3 {
        assert_eq!(
            read(&mut memo, "git.branch", Some("/repo")),
            Some(json!("main"))
        );
        assert_eq!(read(&mut memo, "git.nonesuch", Some("/repo")), None);
    }
    assert_eq!(memo.inner().gets, ["git.branch", "git.nonesuch"]);
    assert_eq!(memo.asked(), 2);
    read(&mut memo, "git.branch", Some("/elsewhere"));
    assert_eq!(memo.asked(), 3, "another path is another node");
}

/// A provider's data is sanitised on the way in — no escape sequence reaches
/// a widget from data — and a facet's text (a template) is kept as written.
#[test]
fn memo_sanitises_data_and_keeps_templates() {
    let mut daemon = MapDaemon::with("git", json!({"branch": "ma\u{1b}[31min\n"}));
    daemon
        .templates
        .insert("x".into(), json!({"t": "{%- set a = 1 -%}\n{{ a }}"}));
    let mut memo = Memo::new(daemon);
    assert_eq!(read(&mut memo, "git.branch", None), Some(json!("ma[31min")));
    assert_eq!(
        read(&mut memo, "x:template.t", None),
        Some(json!("{%- set a = 1 -%}\n{{ a }}"))
    );
}

/// A transport failure is not an answer: nothing is kept, and the next read
/// asks again.
#[test]
fn memo_keeps_no_transport_failure() {
    let mut memo = Memo::new(NoDaemon);
    for _ in 0..2 {
        assert!(matches!(
            get(&mut memo, "git"),
            Err(FetchError::Transport(CombError::DaemonNotRunning))
        ));
    }
    assert_eq!(memo.asked(), 0);
    assert!(!memo.put("scanline", json!({}), None, None));
}

#[test]
fn a_lookup_names_what_a_read_found() {
    let hit = Ok(Some(Got {
        data: Some(json!(1)),
        age_ms: Some(1500),
        ..Got::default()
    }));
    assert_eq!(Lookup::of(&hit), Lookup::Hit { age_ms: 1500 });
    let template_only = Ok(Some(Got {
        template: Some(json!("{{ 1 }}")),
        ..Got::default()
    }));
    assert_eq!(Lookup::of(&template_only), Lookup::Miss);
    assert_eq!(Lookup::of(&Ok(None)), Lookup::Miss);
    assert_eq!(
        Lookup::of(&Err(FetchError::Rejected("no".into()))),
        Lookup::Miss
    );
    assert_eq!(
        Lookup::of(&Err(FetchError::Transport(CombError::Timeout))),
        Lookup::Unavailable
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

/// What is not scanline's to publish is left out: comb's git provider owns
/// git, templates read `now()`, the status page is the daemon's, and the
/// locus root is where the payload goes rather than part of it.
#[test]
fn put_payload_leaves_out_git_now_status_and_root() {
    let mut values = ScanlineValues::default();
    values.git.branch = Some("main".into());
    values.now = 5;
    values.workspace.root = "/repo".into();
    let payload = put_payload(&values, "{}");
    for key in ["git", "now", "api_status"] {
        assert!(payload.get(key).is_none(), "{key} is left out");
    }
    assert!(payload["workspace"].get("root").is_none());
    assert!(payload["workspace"].get("project_root").is_some());
}

/// `theme` is the session colour pair alone; the palette is the drop-in's.
#[test]
fn put_payload_theme_is_the_session_colour_pair() {
    let mut values = ScanlineValues::default();
    values.session.color = claude_scanline::color::Rgb(0x10, 0x20, 0x30);

    let payload = put_payload(&values, "{}");

    assert_eq!(
        payload["theme"],
        json!({"session_color": "#102030", "session_color_dim": "#081018"})
    );
}

// ─── session_payload / global_payload ──────────────────────────────────────

#[test]
fn global_payload_is_rate_and_theme_and_session_payload_the_rest() {
    let mut values = ScanlineValues::default();
    values.context.used_pct = 42.5;
    let local = put_payload(&values, "{}");
    let keys = |v: &serde_json::Value| -> BTreeSet<String> {
        v.as_object().unwrap().keys().cloned().collect()
    };

    let session = keys(&session_payload(&local));
    let global = keys(&global_payload(&local));

    assert_eq!(
        global,
        BTreeSet::from(["rate".to_string(), "theme".to_string()])
    );
    assert!(session.contains("context") && session.contains("stdin"));
    assert!(session.is_disjoint(&global));
    assert_eq!(
        session.union(&global).cloned().collect::<BTreeSet<_>>(),
        keys(&local),
        "the two puts partition the payload"
    );
}

// ─── publish_scanline ───────────────────────────────────────────────────────

/// The session's facts go to the locus root — a real directory, so a read
/// from inside the project sees them — and the global ones to the global
/// entry.
#[test]
fn publish_scanline_puts_the_session_at_the_root_and_the_rest_globally() {
    let local = put_payload(&ScanlineValues::default(), "{}");
    let session = session_payload(&local);
    let global = global_payload(&local);

    let mut daemon = MapDaemon::default();
    let (session_ok, global_ok) = publish_scanline(&mut daemon, &session, &global, "/repo/root");

    assert!(session_ok && global_ok);
    assert_eq!(
        daemon.puts,
        vec![
            (
                "scanline".to_string(),
                session,
                Some("/repo/root".to_string())
            ),
            ("scanline".to_string(), global, None),
        ]
    );
}

// ─── Daemon ─────────────────────────────────────────────────────────────────

#[test]
fn daemon_unavailable_on_rejected_socket_path() {
    // A path over 104 bytes is rejected by libbeachcomber before any retry
    // or daemon-spawn attempt — this must stay fast (plan 1 Task 0's
    // fast-fail contract) so this test asserts it completes in < 100ms.
    let long_path = format!("/tmp/{}/sock", "a".repeat(120));
    let start = Instant::now();
    temp_env::with_var("BEACHCOMBER_SOCKET", Some(long_path.as_str()), || {
        let mut daemon = Daemon::connect();
        assert!(daemon.down().is_some());
        assert!(matches!(
            get(&mut daemon, "git.branch"),
            Err(FetchError::Transport(_))
        ));
        assert!(!daemon.put("scanline", json!({}), None, None));
    });
    assert!(
        start.elapsed().as_millis() < 100,
        "took {:?}",
        start.elapsed()
    );
}

// ─── publish_statusline ─────────────────────────────────────────────────────

#[test]
fn publish_statusline_puts_the_facts_globally_under_the_session() {
    let raw = serde_json::json!({
        "session_id": "abc-1", "cwd": "/x", "model": {"id": "m", "future": [1]},
        "effort": {"level": "high"}, "vim": {"mode": "NORMAL"}
    });
    let mut daemon = MapDaemon::default();
    assert!(claude_scanline::collect::publish_statusline(
        &mut daemon,
        &raw
    ));
    assert_eq!(
        daemon.puts,
        vec![(
            "claude_statusline.abc-1".to_string(),
            serde_json::json!({
                "model": {"id": "m", "future": [1]},
                "effort": {"level": "high"}, "vim": {"mode": "NORMAL"}
            }),
            None
        )]
    );
}

#[test]
fn publish_statusline_skips_without_a_session_id() {
    let mut daemon = MapDaemon::default();
    for raw in [
        serde_json::json!({"effort": "x"}),
        serde_json::json!({"session_id": ""}),
    ] {
        assert!(!claude_scanline::collect::publish_statusline(
            &mut daemon,
            &raw
        ));
    }
    assert!(daemon.puts.is_empty());
}
