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
    // Name not a substring of the branch: icon in the reserved slot + name appended
    let bot = render_git_bottom(&git, Some("feat-x"), &colors);
    assert_eq!(strip_ansi(&bot), "\u{e0a0}\u{2325}feat/x feat-x");

    // No worktree: the icon slot stays as a space so the branch doesn't shift
    let bot_none = render_git_bottom(&git, None, &colors);
    assert_eq!(strip_ansi(&bot_none), "\u{e0a0} feat/x");
}

#[test]
fn git_bottom_compacts_worktree_substring_of_branch() {
    use claude_scanline::color::fg_rgb;
    use claude_scanline::columns::git_col::render_git_bottom;
    use claude_scanline::git::GitInfo;
    let colors = ColorConfig::default();
    let git = GitInfo {
        branch: Some("feat/worktree-display".to_string()),
        ..Default::default()
    };
    let bot = render_git_bottom(&git, Some("worktree-display"), &colors);
    // No repeated name — just the branch with the substring recoloured
    assert_eq!(strip_ansi(&bot), "\u{e0a0}\u{2325}feat/worktree-display");
    // The matched substring is preceded by the cyan escape
    let cyan_name = format!("{}worktree-display", fg_rgb(colors.cyan));
    assert!(
        bot.contains(&cyan_name),
        "substring not recoloured: {bot:?}"
    );
}

#[test]
fn git_bottom_worktree_without_branch() {
    use claude_scanline::columns::git_col::render_git_bottom;
    use claude_scanline::git::GitInfo;
    let colors = ColorConfig::default();
    let bot = render_git_bottom(&GitInfo::default(), Some("demo"), &colors);
    assert_eq!(strip_ansi(&bot), "\u{2325}demo");
}

// ─── model quota bar ─────────────────────────────────────────────────────────

use claude_scanline::columns::context::{ModelMeter, find_model_meter, render_model_quota_bar};

fn usage_fixture() -> serde_json::Value {
    serde_json::json!({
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
    let usage = serde_json::json!({"limits": [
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

#[test]
fn model_quota_bar_shows_name_and_pct() {
    let colors = ColorConfig::default();
    // 3.5 days remaining of the 7-day window
    let bar = render_model_quota_bar("Fable5-200K", 42.0, Some(302400), 28, &colors);
    let visible = strip_ansi(&bar);
    assert_eq!(visible_width(&bar), 28);
    assert!(visible.contains("Fable5-200K"));
    assert!(visible.contains("42%"));
    // pace marker at ~50% of width
    assert!(visible.contains('▏'));
}

#[test]
fn model_quota_bar_no_marker_without_reset() {
    let colors = ColorConfig::default();
    let bar = render_model_quota_bar("Fable5-200K", 42.0, None, 28, &colors);
    let visible = strip_ansi(&bar);
    assert!(!visible.contains('▏'));
    assert!(visible.contains("42%"));
}

#[test]
fn model_quota_bar_marker_collision_moves_pct() {
    let colors = ColorConfig::default();
    // ~89% of the window elapsed: marker index 25 lands inside the
    // right-aligned pct region (24..27), so the pct must move next to the name.
    let bar = render_model_quota_bar("Fable5-200K", 42.0, Some(64_700), 28, &colors);
    let visible = strip_ansi(&bar);
    let name_end = visible.find("Fable5-200K").unwrap() + "Fable5-200K".len();
    let pct_pos = visible.find("42%").unwrap();
    assert!(
        pct_pos <= name_end + 2,
        "pct should sit next to the name: {visible:?}"
    );
}

#[test]
fn model_quota_bar_zero_width() {
    let colors = ColorConfig::default();
    assert_eq!(
        render_model_quota_bar("Fable5-200K", 42.0, Some(1), 0, &colors),
        ""
    );
}

#[test]
fn model_quota_bar_meter_type_is_public() {
    // ModelMeter fields are part of the public API used by main.rs
    let m = ModelMeter {
        pct: 1.0,
        resets_at_secs: None,
    };
    assert_eq!(m.pct, 1.0);
}

// --- color survival through column truncation ---
// The git and workspace columns render multi-color content; when the layout
// hands them less width than their content, colors must survive the cut
// (regression: fit_to_width used to strip all ANSI on overflow).

use claude_scanline::color::{fg_rgb as fg_esc, strip_ansi as strip2, visible_width as vis2};
use claude_scanline::layout::fit_to_width as fit;

#[test]
fn worktree_branch_keeps_colors_when_truncated() {
    let colors = claude_scanline::config::ColorConfig::default();
    let git = claude_scanline::git::GitInfo {
        branch: Some("feat/some-long-worktree-branch".to_string()),
        ahead: 2,
        ..Default::default()
    };
    let bottom = claude_scanline::columns::git_col::render_git_bottom(
        &git,
        Some("some-long-worktree-branch"),
        &colors,
    );
    assert!(vis2(&bottom) > 18, "fixture must actually overflow");
    let fitted = fit(&bottom, 18);
    assert_eq!(vis2(&fitted), 18);
    assert!(
        fitted.contains(&fg_esc(colors.purple)),
        "branch purple must survive: {fitted:?}"
    );
    assert!(
        fitted.contains(&fg_esc(colors.cyan)),
        "worktree cyan must survive: {fitted:?}"
    );
    assert!(fitted.ends_with("\x1b[0m"));
}

#[test]
fn workspace_path_keeps_colors_when_truncated() {
    let colors = claude_scanline::config::ColorConfig::default();
    let bottom = claude_scanline::columns::workspace::render_workspace_bottom(
        "~/ws/some/longish/project",
        Some("src/columns"),
        true,
        &colors,
    );
    let fitted = fit(&bottom, 20);
    assert_eq!(vis2(&fitted), 20);
    assert!(
        fitted.contains(&fg_esc(colors.dir)),
        "dir color must survive: {fitted:?}"
    );
    assert_eq!(strip2(&fitted), "~/ws/some/longish/pr");
}
