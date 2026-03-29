use claude_scanline::color::{Rgb, fg_rgb, reset, session_color, strip_ansi, visible_width};
use claude_scanline::config::ColorConfig;

#[test]
fn session_color_deterministic() {
    let a = session_color("my-session");
    let b = session_color("my-session");
    assert_eq!(a, b);
}

#[test]
fn session_color_varies() {
    let a = session_color("session-alpha");
    let b = session_color("session-beta");
    assert_ne!(a, b);
}

#[test]
fn threshold_color_green_below_50() {
    let colors = ColorConfig::default();
    assert_eq!(colors.threshold(30.0), colors.green);
}

#[test]
fn threshold_color_yellow_50_to_80() {
    let colors = ColorConfig::default();
    assert_eq!(colors.threshold(65.0), colors.orange);
}

#[test]
fn threshold_color_red_above_80() {
    let colors = ColorConfig::default();
    assert_eq!(colors.threshold(90.0), colors.red);
}

#[test]
fn strip_ansi_removes_codes() {
    let input = "\x1b[32mhello\x1b[0m world";
    assert_eq!(strip_ansi(input), "hello world");
}

#[test]
fn visible_width_ignores_ansi() {
    let colored = "\x1b[38;2;255;128;0mtest\x1b[0m";
    assert_eq!(visible_width(colored), 4);
}

#[test]
fn visible_width_handles_cjk() {
    assert_eq!(visible_width("AB日本"), 6);
}

#[test]
fn fg_rgb_produces_truecolor_escape() {
    assert_eq!(fg_rgb(Rgb(255, 128, 0)), "\x1b[38;2;255;128;0m");
}

#[test]
fn reset_code() {
    assert_eq!(reset(), "\x1b[0m");
}
