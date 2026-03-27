use claude_statusline::color::strip_ansi;
use claude_statusline::columns::workspace::{
    render_workspace_bottom, render_workspace_top, shorten_path,
};
use claude_statusline::git::GitInfo;

// --- shorten_path tests ---

#[test]
fn shorten_path_home() {
    let result = shorten_path("/Users/alice/ws/myproject", "/Users/alice");
    assert_eq!(result, "~/ws/myproject");
}

#[test]
fn shorten_path_deep() {
    let result = shorten_path(
        "/Users/alice/ws/deep/nested/project",
        "/Users/alice",
    );
    assert_eq!(result, "~/\u{2026}/nested/project");
}

#[test]
fn shorten_path_no_home() {
    // A non-home path with more than 3 components should be truncated with …
    let result = shorten_path("/var/lib/some/deep/path", "/Users/alice");
    assert_eq!(result, "/\u{2026}/deep/path");
}

// --- render_workspace_top tests ---

#[test]
fn workspace_top_lines_and_tools() {
    let result = render_workspace_top(42, 7, true, Some("bash"), 3);
    let stripped = strip_ansi(&result);
    // Lines added/removed
    assert!(stripped.contains("+42"), "expected +42 in: {stripped}");
    assert!(stripped.contains("-7"), "expected -7 in: {stripped}");
    // Dirty indicator
    assert!(stripped.contains('●'), "expected ● in: {stripped}");
    // Tool name
    assert!(stripped.contains("bash"), "expected 'bash' in: {stripped}");
    // Agent count
    assert!(
        stripped.contains('3'),
        "expected agent count in: {stripped}"
    );
    assert!(stripped.contains('\u{23f3}'), "expected ⏳ in: {stripped}");
}

#[test]
fn workspace_top_no_agents() {
    let result = render_workspace_top(10, 5, false, None, 0);
    let stripped = strip_ansi(&result);
    // No ⏳ symbol when agents == 0
    assert!(
        !stripped.contains('\u{23f3}'),
        "should not contain ⏳ when agents=0: {stripped}"
    );
    // Lines should still be present
    assert!(stripped.contains("+10"), "expected +10 in: {stripped}");
    assert!(stripped.contains("-5"), "expected -5 in: {stripped}");
}

// --- render_workspace_bottom tests ---

#[test]
fn workspace_bottom_with_git() {
    let git = GitInfo {
        branch: Some("main".to_string()),
        ahead: 3,
        behind: 0,
        ..Default::default()
    };
    let result = render_workspace_bottom("~/ws/myproject", &git, None);
    let stripped = strip_ansi(&result);
    // Directory present
    assert!(
        stripped.contains("~/ws/myproject"),
        "expected dir in: {stripped}"
    );
    // Branch present
    assert!(stripped.contains("main"), "expected branch in: {stripped}");
    // Ahead indicator (+3↑)
    assert!(
        stripped.contains("+3"),
        "expected ahead count in: {stripped}"
    );
    assert!(stripped.contains('\u{2191}'), "expected ↑ in: {stripped}");
}

#[test]
fn workspace_bottom_with_worktree() {
    let git = GitInfo {
        branch: Some("feature-x".to_string()),
        ..Default::default()
    };
    let result = render_workspace_bottom("~/ws/repo", &git, Some("main"));
    let stripped = strip_ansi(&result);
    // Worktree indicator present
    assert!(
        stripped.contains("\u{2325}wt"),
        "expected ⌥wt in: {stripped}"
    );
    // Branch present
    assert!(
        stripped.contains("feature-x"),
        "expected branch in: {stripped}"
    );
}
