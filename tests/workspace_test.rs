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
    let result = render_workspace_bottom("~/ws/myproject", &colors());
    let stripped = strip_ansi(&result);
    assert!(
        stripped.contains("~/ws/myproject"),
        "expected dir in: {stripped}"
    );
}
