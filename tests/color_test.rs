use claude_statusline::color::{
    fg_rgb, reset, session_color, strip_ansi, threshold_color, visible_width, Rgb,
};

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
    // Different inputs should (almost certainly) map to different palette entries.
    assert_ne!(a, b);
}

#[test]
fn threshold_color_green_below_50() {
    assert_eq!(threshold_color(30.0), Rgb(0x4e, 0xc9, 0xb0));
}

#[test]
fn threshold_color_yellow_50_to_80() {
    assert_eq!(threshold_color(65.0), Rgb(0xd1, 0x9a, 0x66));
}

#[test]
fn threshold_color_red_above_80() {
    assert_eq!(threshold_color(90.0), Rgb(0xf4, 0x47, 0x47));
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
    // ASCII 'A' and 'B' have width 1 each; '日' and '本' have width 2 each → total 6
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
