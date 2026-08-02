use claude_scanline::color::strip_ansi;
use claude_scanline::columns::workspace::{
    render_workspace_bottom, render_workspace_top, shorten_path,
};
use claude_scanline::config::ColorConfig;

fn colors() -> ColorConfig {
    ColorConfig::default()
}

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
    let result = shorten_path("/var/lib/some/deep/path", "/Users/alice");
    assert_eq!(result, "/\u{2026}/deep/path");
}

// --- render_workspace_top tests ---

#[test]
fn workspace_top_lines_and_tools() {
    let result = render_workspace_top(42, 7, Some("bash"), 3, &colors());
    let stripped = strip_ansi(&result);
    assert!(stripped.contains("+42"), "expected +42 in: {stripped}");
    assert!(stripped.contains("-7"), "expected -7 in: {stripped}");
    assert!(stripped.contains("bash"), "expected 'bash' in: {stripped}");
    assert!(
        stripped.contains('3'),
        "expected agent count in: {stripped}"
    );
    assert!(stripped.contains('\u{23f3}'), "expected ⏳ in: {stripped}");
}

#[test]
fn workspace_top_no_agents() {
    let result = render_workspace_top(10, 5, None, 0, &colors());
    let stripped = strip_ansi(&result);
    assert!(
        !stripped.contains('\u{23f3}'),
        "should not contain ⏳ when agents=0: {stripped}"
    );
    assert!(stripped.contains("+10"), "expected +10 in: {stripped}");
    assert!(stripped.contains("-5"), "expected -5 in: {stripped}");
}

// --- render_workspace_bottom tests ---

#[test]
fn workspace_bottom_shows_dir() {
    let result = render_workspace_bottom("~/ws/myproject", None, false, &colors());
    let stripped = strip_ansi(&result);
    assert!(
        stripped.contains("~/ws/myproject"),
        "expected dir in: {stripped}"
    );
}

#[test]
fn workspace_bottom_appends_subdir() {
    let result = render_workspace_bottom("~/ws/myproject", Some("src/columns"), false, &colors());
    let stripped = strip_ansi(&result);
    assert_eq!(stripped, "~/ws/myproject/src/columns");
}

#[test]
fn workspace_bottom_empty_subdir_is_plain() {
    let result = render_workspace_bottom("~/ws/myproject", Some(""), true, &colors());
    let stripped = strip_ansi(&result);
    assert_eq!(stripped, "~/ws/myproject");
}

#[test]
fn workspace_bottom_worktree_subdir_is_cyan() {
    let c = colors();
    let result = render_workspace_bottom("~/ws/myproject", Some("src"), true, &c);
    let cyan = claude_scanline::color::fg_rgb(c.cyan);
    assert!(
        result.contains(&format!("{cyan}/src")),
        "expected cyan subdir in: {result:?}"
    );
    assert_eq!(strip_ansi(&result), "~/ws/myproject/src");
}

#[test]
fn workspace_bottom_long_subdir_shortened() {
    let result = render_workspace_bottom("~/p", Some("a/b/c/d"), false, &colors());
    let stripped = strip_ansi(&result);
    assert_eq!(stripped, "~/p/\u{2026}/c/d");
}
