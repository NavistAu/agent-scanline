use claude_scanline::color::strip_ansi;
use claude_scanline::columns::rate_limits::{
    OverageAmount, TextAlign, format_time_remaining, render_dual_bar, render_overage_bar,
};
use claude_scanline::config::ColorConfig;

fn colors() -> ColorConfig {
    ColorConfig::default()
}

#[test]
fn dual_bar_normal() {
    let result = render_dual_bar("5H", 38.0, 8040, 40, &colors(), TextAlign::Right);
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
    let result = render_dual_bar("7D", 82.0, 3600, 40, &colors(), TextAlign::Right);
    let stripped = strip_ansi(&result);
    assert!(stripped.contains("7D"), "expected '7D' in: {stripped}");
    assert!(stripped.contains("82%"), "expected '82%' in: {stripped}");
}

#[test]
fn dual_bar_zero_usage() {
    let result = render_dual_bar("5H", 0.0, 1800, 40, &colors(), TextAlign::Right);
    let stripped = strip_ansi(&result);
    assert!(stripped.contains("0%"), "expected '0%' in: {stripped}");
}

#[test]
fn overage_bar_balance() {
    let result = render_overage_bar(&OverageAmount::Balance(49.37), "AUD", 3600, 40, &colors());
    let stripped = strip_ansi(&result);
    assert!(stripped.contains("OVER"), "expected 'OVER' in: {stripped}");
    assert!(
        stripped.contains("$49.37"),
        "expected '$49.37' in: {stripped}"
    );
    assert!(stripped.contains("AUD"), "expected currency in: {stripped}");
}

#[test]
fn overage_bar_spent() {
    let result = render_overage_bar(&OverageAmount::Spent(12.50), "AUD", 3600, 40, &colors());
    let stripped = strip_ansi(&result);
    assert!(stripped.contains("OVER"), "expected 'OVER' in: {stripped}");
    assert!(
        stripped.contains("$12.50"),
        "expected '$12.50' in: {stripped}"
    );
    assert!(
        stripped.contains("spent"),
        "expected 'spent' in: {stripped}"
    );
}

#[test]
fn overage_bar_no_amount() {
    let result = render_overage_bar(&OverageAmount::None, "USD", 1800, 40, &colors());
    let stripped = strip_ansi(&result);
    assert!(stripped.contains("OVER"), "expected 'OVER' in: {stripped}");
    assert!(
        !stripped.contains("$"),
        "no dollar amount expected: {stripped}"
    );
}

#[test]
fn format_time_hours_minutes() {
    assert_eq!(format_time_remaining(8040), "2h14m");
}

#[test]
fn format_time_days() {
    assert_eq!(format_time_remaining(388800), "4d12h");
}

#[test]
fn format_time_minutes_only() {
    assert_eq!(format_time_remaining(2700), "45m");
}
