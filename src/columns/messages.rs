use crate::color::{fg_rgb, reset};
use crate::config::ColorConfig;

/// Render update/notification messages.
pub fn render_messages(messages: &[String], colors: &ColorConfig) -> (String, String) {
    let warn_color = fg_rgb(colors.yellow);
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
