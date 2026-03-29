use crate::color::{Rgb, bold, fg_rgb, reset};

/// Returns (top_line, bottom_line) for the vim mode column.
pub fn render_vim_mode(mode: Option<&str>, is_overage: bool) -> (String, String) {
    let top = match mode {
        Some(m) => format!("{}{}{}", bold(), m, reset()),
        None => String::new(),
    };
    let bot = if is_overage {
        format!(
            "{}{}OVERAGE{}",
            bold(),
            fg_rgb(Rgb(0xff, 0x22, 0x22)),
            reset()
        )
    } else {
        String::new()
    };
    (top, bot)
}
