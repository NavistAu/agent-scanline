use claude_scanline::publish::*;
use serde_json::{Value, json};
use tempfile::TempDir;

fn raw() -> Value {
    json!({
        "session_id": "abc",
        "cwd": "/x",
        "model": {"id": "m", "future_field": [1, 2]},
        "effort": "high",
        "vim": {"mode": "NORMAL"}
    })
}

fn read(dir: &TempDir) -> Value {
    let p = dir.path().join("state/claude-comb/abc.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn facts_subset() {
    let f = facts(&raw(), 42);
    assert_eq!(f["pid"], 42);
    assert_eq!(f["model"]["future_field"], json!([1, 2]));
    assert_eq!(f["effort"], "high");
    assert!(!f.contains_key("cwd") && !f.contains_key("session_id"));
    assert!(!f.contains_key("thinking") && !f.contains_key("rate_limits"));
}

#[test]
fn writes_then_skips_unchanged_then_rewrites_on_change() {
    let d = TempDir::new().unwrap();
    publish(&raw(), Some(d.path()), || Some(7), 100);
    let v = read(&d);
    assert_eq!(v["written_at"], 100);
    assert_eq!(v["pid"], 7);

    publish(&raw(), Some(d.path()), || Some(7), 200);
    assert_eq!(read(&d)["written_at"], 100, "unchanged content: no write");

    let mut r = raw();
    r["effort"] = json!("low");
    publish(&r, Some(d.path()), || Some(7), 300);
    let v = read(&d);
    assert_eq!(
        (v["written_at"].clone(), v["effort"].clone()),
        (json!(300), json!("low"))
    );

    // no stray temp files left behind
    let n = std::fs::read_dir(d.path().join("state/claude-comb"))
        .unwrap()
        .count();
    assert_eq!(n, 1);
}

#[test]
fn skips_without_pid_or_session() {
    let d = TempDir::new().unwrap();
    publish(&raw(), Some(d.path()), || None, 1);
    publish(&json!({"effort": "x"}), Some(d.path()), || Some(1), 1);
    publish(
        &json!({"session_id": "../evil"}),
        Some(d.path()),
        || Some(1),
        1,
    );
    assert!(!d.path().join("state").exists());
}

#[test]
fn config_dir_env_vs_default() {
    temp_env::with_vars(
        [("CLAUDE_CONFIG_DIR", Some("/c")), ("HOME", Some("/h"))],
        || {
            assert_eq!(config_dir().unwrap().to_str(), Some("/c"));
        },
    );
    temp_env::with_vars(
        [("CLAUDE_CONFIG_DIR", Some("")), ("HOME", Some("/h"))],
        || {
            assert_eq!(config_dir().unwrap().to_str(), Some("/h/.claude"));
        },
    );
    temp_env::with_vars([("CLAUDE_CONFIG_DIR", None), ("HOME", Some("/h"))], || {
        assert_eq!(config_dir().unwrap().to_str(), Some("/h/.claude"));
    });
}

#[test]
fn version_names() {
    for ok in ["2.1.330", "0.0.1"] {
        assert!(is_version_name(ok), "{ok}");
    }
    for bad in [
        "claude", "2.1", "2.1.3.4", "2..3", "2.1.x", "", "sh", "v2.1.3",
    ] {
        assert!(!is_version_name(bad), "{bad}");
    }
}

#[test]
fn pid_walk_up_to_three_levels() {
    let table = |p: u32| match p {
        10 => Some(("claude-scanline".to_string(), 20)),
        20 => Some(("sh".to_string(), 30)),
        30 => Some(("2.1.330".to_string(), 1)),
        _ => None,
    };
    assert_eq!(find_claude_pid(30, 3, table), Some(30));
    assert_eq!(find_claude_pid(20, 3, table), Some(30));
    assert_eq!(find_claude_pid(10, 3, table), Some(30));
    assert_eq!(find_claude_pid(10, 2, table), None, "depth limit");
    assert_eq!(find_claude_pid(99, 3, table), None);
}
