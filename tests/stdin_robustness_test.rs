//! The statusline must survive any stdin Claude Code sends: a missing,
//! null or wrong-typed field may blank its own widget, never the whole
//! statusline (empty stdout makes Claude Code hide the statusline).
//!
//! Mutates every path of a full payload and runs the real binary on each,
//! isolated from the user's config, cache and comb daemon.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn full_payload() -> Value {
    json!({
        "model": {"id": "claude-opus-5-5", "display_name": "Opus"},
        "session_id": "robustness-session",
        "version": "2.1.80",
        "vim": {"mode": "INSERT"},
        "context_window": {
            "context_window_size": 200000,
            "remaining_percentage": 58.0,
            "used_percentage": 42.0,
            "total_input_tokens": 50000,
            "total_output_tokens": 10000
        },
        "rate_limits": {
            "five_hour": {"used_percentage": 38.0, "resets_at": 4000000000u64},
            "seven_day": {"used_percentage": 42.0, "resets_at": 4000000000u64}
        },
        "cost": {"total_cost_usd": 1.42, "total_lines_added": 87, "total_lines_removed": 23},
        "workspace": {"current_dir": "/nonexistent/ws/proj", "project_dir": "/nonexistent/ws/proj"},
        "transcript_path": "/nonexistent/transcript.jsonl",
        "agent": {"name": "test-agent"},
        "worktree": {"name": "feat", "branch": "feat/auth"},
        "fast_mode": true,
        "effort": {"level": "high"},
        "thinking": {"enabled": true},
        "exceeds_200k_tokens": false,
        "pr": {"number": 7, "url": "https://example.invalid/pr/7", "review_state": "approved"}
    })
}

/// Every JSON pointer in `v` except the root.
fn paths(v: &Value, prefix: String, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, child) in m {
                let p = format!("{prefix}/{k}");
                out.push(p.clone());
                paths(child, p, out);
            }
        }
        Value::Array(a) => {
            for (i, child) in a.iter().enumerate() {
                let p = format!("{prefix}/{i}");
                out.push(p.clone());
                paths(child, p, out);
            }
        }
        _ => {}
    }
}

fn remove(v: &mut Value, pointer: &str) {
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    if let Some(Value::Object(m)) = v.pointer_mut(parent) {
        m.remove(key);
    }
}

fn run(dir: &std::path::Path, stdin: &str) -> (bool, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_claude-scanline"))
        .env_clear()
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("TMPDIR", dir)
        // No comb on PATH and a dead socket: exercise the native fallbacks.
        .env("PATH", "/usr/bin:/bin")
        .env("BEACHCOMBER_SOCKET", dir.join("no.sock"))
        .env("COLUMNS", "120")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn every_field_missing_null_or_wrong_typed_still_renders() {
    let dir = tempfile::tempdir().unwrap();
    let base = full_payload();
    let mut all = Vec::new();
    paths(&base, String::new(), &mut all);

    let wrong: [Value; 6] = [
        Value::Null,
        json!("x"),
        json!(-1),
        json!(1.5e300),
        json!([]),
        json!({}),
    ];
    let mut cases = Vec::new();
    for p in &all {
        let mut v = base.clone();
        remove(&mut v, p);
        cases.push((format!("{p} missing"), v));
        for w in &wrong {
            let mut v = base.clone();
            *v.pointer_mut(p).unwrap() = w.clone();
            cases.push((format!("{p} = {w}"), v));
        }
    }

    let path = dir.path();
    // Hundreds of process spawns: fan out across cores.
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = cases.len().div_ceil(workers);
    let failures: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = cases
            .chunks(chunk)
            .map(|batch| {
                s.spawn(move || {
                    let mut bad = Vec::new();
                    for (what, v) in batch {
                        let (ok, stdout, stderr) = run(path, &v.to_string());
                        // A status row is drawn, not the "unreadable status input" notice.
                        if !ok
                            || stdout.lines().count() < 2
                            || stdout.contains("unreadable status input")
                        {
                            bad.push(format!(
                                "{what}: exit_ok={ok} stdout={stdout:?} stderr={stderr:?}"
                            ));
                        }
                    }
                    bad
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    assert!(
        failures.is_empty(),
        "{} failing cases:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn degenerate_payloads_still_render() {
    let dir = tempfile::tempdir().unwrap();
    for stdin in [
        "{}",
        r#"{"rate_limits": {}}"#,
        r#"{"unknown_future_field": {"a": 1}}"#,
    ] {
        let (ok, stdout, stderr) = run(dir.path(), stdin);
        assert!(
            ok && stdout.lines().count() >= 2,
            "{stdin}: stdout={stdout:?} stderr={stderr:?}"
        );
    }
}

/// Not JSON at all: nothing to draw, but the failure is visible, not blank.
#[test]
fn garbage_stdin_prints_a_visible_notice() {
    let dir = tempfile::tempdir().unwrap();
    for stdin in ["", "not json", "[]"] {
        let (ok, stdout, _) = run(dir.path(), stdin);
        assert!(
            ok && !stdout.trim().is_empty(),
            "{stdin:?}: stdout={stdout:?}"
        );
    }
}
