use claude_statusline::color::strip_ansi;
use claude_statusline::columns::rate_limits::{
    format_time_remaining, render_credit_bar, render_dual_bar,
};

#[test]
fn dual_bar_normal() {
    // 38% usage, label "5H", time 7200+840 = 8040s = 2h14m
    let result = render_dual_bar("5H", 38.0, 8040, 40);
    let stripped = strip_ansi(&result);
    assert!(stripped.contains("5H"), "expected '5H' in: {stripped}");
    assert!(stripped.contains("38%"), "expected '38%' in: {stripped}");
    assert!(
        stripped.contains("2h14m"),
        "expected '2h14m' in: {stripped}"
    );
}

#[test]
fn dual_bar_high_usage() {
    // 82% usage, label "7D"
    let result = render_dual_bar("7D", 82.0, 3600, 40);
    let stripped = strip_ansi(&result);
    assert!(stripped.contains("7D"), "expected '7D' in: {stripped}");
    assert!(stripped.contains("82%"), "expected '82%' in: {stripped}");
}

#[test]
fn dual_bar_zero_usage() {
    let result = render_dual_bar("5H", 0.0, 1800, 40);
    let stripped = strip_ansi(&result);
    assert!(stripped.contains("0%"), "expected '0%' in: {stripped}");
}

#[test]
fn credit_bar_renders() {
    let result = render_credit_bar(18.5, 48.0, "AUD", 40);
    let stripped = strip_ansi(&result);
    assert!(stripped.contains("$18"), "expected '$18' in: {stripped}");
    assert!(stripped.contains("$48"), "expected '$48' in: {stripped}");
    assert!(stripped.contains("AUD"), "expected 'AUD' in: {stripped}");
}

#[test]
fn format_time_hours_minutes() {
    // 7200 + 840 = 8040 seconds = 2h14m
    assert_eq!(format_time_remaining(8040), "2h14m");
}

#[test]
fn format_time_days() {
    // 4 days + 12 hours = 4*86400 + 12*3600 = 345600 + 43200 = 388800
    assert_eq!(format_time_remaining(388800), "4d12h");
}

#[test]
fn format_time_minutes_only() {
    // 2700 seconds = 45 minutes
    assert_eq!(format_time_remaining(2700), "45m");
}
