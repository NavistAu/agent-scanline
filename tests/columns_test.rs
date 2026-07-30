use claude_scanline::color::{strip_ansi, visible_width};
use claude_scanline::columns::context::{
    autocompact_adjusted_usage, format_model_name, render_context_bar, render_model_line,
};
use claude_scanline::columns::vim_mode::render_vim_mode;
use claude_scanline::config::ColorConfig;

// ── vim_mode tests ────────────────────────────────────────────────────────────

#[test]
fn vim_mode_insert() {
    let (top, _bot) = render_vim_mode(Some("INSERT"), false);
    assert_eq!(strip_ansi(&top), "INSERT");
    assert!(visible_width(&top) > 0);
}

#[test]
fn vim_mode_normal() {
    let (top, _bot) = render_vim_mode(Some("NORMAL"), false);
    assert_eq!(strip_ansi(&top), "NORMAL");
}

#[test]
fn vim_mode_overage() {
    let (_top, bot) = render_vim_mode(Some("INSERT"), true);
    assert!(strip_ansi(&bot).contains("OVERAGE"));
}

#[test]
fn vim_mode_none() {
    // Should not panic and should return empty strings when no mode.
    let (top, bot) = render_vim_mode(None, false);
    assert_eq!(top, "");
    assert_eq!(bot, "");
}

// ── context_bar tests ─────────────────────────────────────────────────────────

#[test]
fn context_bar_low_usage() {
    let bar = render_context_bar(20.0, 10, &ColorConfig::default());
    let visible = strip_ansi(&bar);
    assert!(visible.contains("20%"), "expected '20%' in '{}'", visible);
}

#[test]
fn context_bar_high_usage() {
    let bar = render_context_bar(85.0, 10, &ColorConfig::default());
    let visible = strip_ansi(&bar);
    assert!(visible.contains("85%"), "expected '85%' in '{}'", visible);
}

// ── format_model_name tests ───────────────────────────────────────────────────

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

// ── render_model_line tests ───────────────────────────────────────────────────

#[test]
fn model_line_with_flags() {
    let line = render_model_line("Sonnet4.6-200K", true, false, None, None);
    assert!(line.contains('⚡'), "expected ⚡ in '{}'", line);
    assert!(!line.contains('💭'));
}

// ── context_bar narrow-width tests ───────────────────────────────────────────

#[test]
fn context_bar_narrow_width_100pct() {
    // total_width=3, pct_str="100% " is 5 chars — should not panic
    // output must be exactly 3 visible chars wide
    let bar = render_context_bar(100.0, 3, &ColorConfig::default());
    let visible = strip_ansi(&bar);
    assert_eq!(
        visible.chars().count(),
        3,
        "bar width must be exactly total_width=3, got: {:?}",
        visible
    );
}

#[test]
fn context_bar_narrow_width_75pct() {
    // total_width=5, pct_str="75% " is 4 chars — should fit and % must appear
    let bar = render_context_bar(75.0, 5, &ColorConfig::default());
    let visible = strip_ansi(&bar);
    assert!(
        visible.contains('%'),
        "percent sign must appear in bar of width >= pct_str.len(), got: {:?}",
        visible
    );
}

#[test]
fn context_bar_wide_no_regression() {
    // total_width=20 — normal wide bar, must contain the percentage
    let bar = render_context_bar(75.0, 20, &ColorConfig::default());
    let visible = strip_ansi(&bar);
    assert!(
        visible.contains("75%"),
        "expected '75%' in wide bar, got: {:?}",
        visible
    );
    assert_eq!(
        visible.chars().count(),
        20,
        "wide bar must be exactly 20 chars wide"
    );
}

#[test]
fn context_bar_zero_pct_no_panic() {
    // total_width=10, 0% — should return 10-char string without panic
    let bar = render_context_bar(0.0, 10, &ColorConfig::default());
    let visible = strip_ansi(&bar);
    assert_eq!(
        visible.chars().count(),
        10,
        "zero-pct bar must be exactly 10 chars wide"
    );
}

// ── autocompact_adjusted_usage tests ─────────────────────────────────────────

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

#[test]
fn git_bottom_shows_worktree_name() {
    use claude_scanline::columns::git_col::render_git_bottom;
    use claude_scanline::git::GitInfo;
    let colors = ColorConfig::default();
    let git = GitInfo {
        branch: Some("feat/x".to_string()),
        ..Default::default()
    };
    let bot = render_git_bottom(&git, Some("feat-x"), &colors);
    assert_eq!(strip_ansi(&bot), "\u{e0a0} feat/x \u{2325}feat-x");

    let bot_none = render_git_bottom(&git, None, &colors);
    assert_eq!(strip_ansi(&bot_none), "\u{e0a0} feat/x");
}
