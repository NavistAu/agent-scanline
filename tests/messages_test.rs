use claude_scanline::color::strip_ansi;
use claude_scanline::columns::messages::render_messages;
use claude_scanline::config::ColorConfig;

#[test]
fn no_messages_empty() {
    let (top, bot) = render_messages(&[], &ColorConfig::default());
    assert_eq!(top, "");
    assert_eq!(bot, "");
}

#[test]
fn single_message() {
    let msgs = vec!["Update available".to_string()];
    let (top, bot) = render_messages(&msgs, &ColorConfig::default());
    assert_eq!(strip_ansi(&top), "Update available");
    assert_eq!(bot, "");
}

#[test]
fn two_messages() {
    let msgs = vec!["First message".to_string(), "Second message".to_string()];
    let (top, bot) = render_messages(&msgs, &ColorConfig::default());
    assert_eq!(strip_ansi(&top), "First message");
    assert_eq!(strip_ansi(&bot), "Second message");
}
