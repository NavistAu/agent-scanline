use crate::color::{Rgb, fg_rgb, reset};

/// Render update/notification messages.
/// Returns (top_line, bottom_line).
pub fn render_messages(messages: &[String]) -> (String, String) {
    let warn_color = fg_rgb(Rgb(0xe5, 0xc0, 0x7b));
    let r = reset();

    let top = messages
        .first()
        .map(|m| format!("{warn_color}{m}{r}"))
        .unwrap_or_default();

    let bot = messages
        .get(1)
        .map(|m| format!("{warn_color}{m}{r}"))
        .unwrap_or_default();

    (top, bot)
}
