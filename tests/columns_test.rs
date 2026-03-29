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
