use crate::color::{Rgb, bg_rgb, bold, fg_rgb, reset};
use crate::config::ColorConfig;

/// Formats a duration in seconds to a human-readable string.
pub fn format_time_remaining(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;

    if days > 0 {
        format!("{}d{}h", days, hours)
    } else if hours > 0 {
        format!("{}h{}m", hours, mins)
    } else {
        format!("{}m", mins)
    }
}

fn window_duration_secs(label: &str) -> u64 {
    match label {
        "5H" => 5 * 3600,
        "7D" => 7 * 86400,
        _ => 5 * 3600,
    }
}

/// Renders a bar segment with bold text overlaid on fill.
/// `fill_from_right`: if true, fill grows from the right edge toward the left.
fn render_bar_segment(
    text: &str,
    filled: usize,
    color: Rgb,
    colors: &ColorConfig,
    fill_from_right: bool,
) -> String {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let filled = filled.min(len);
    let mut out = String::new();

    for (i, &ch) in chars.iter().enumerate() {
        let is_filled = if fill_from_right {
            i >= len - filled
        } else {
            i < filled
        };

        if is_filled {
            out.push_str(&bg_rgb(color));
            out.push_str(&fg_rgb(colors.bar_dark_fg));
            out.push_str(bold());
            out.push(ch);
            out.push_str(reset());
        } else {
            out.push_str(&bg_rgb(colors.bar_empty));
            if ch != ' ' {
                out.push_str(&fg_rgb(color));
                out.push_str(bold());
                out.push(ch);
            } else {
                out.push(' ');
            }
            out.push_str(reset());
        }
    }

    out
}

/// Renders a dual-bar with usage percentage and time remaining.
///
/// Left half: fill grows right-to-left, percentage text overlaid.
/// Center: `  LABEL  ` with 2-space padding, bold white on bar color.
/// Right half: fill grows left-to-right, time text overlaid.
pub fn render_dual_bar(
    label: &str,
    usage_pct: f64,
    time_remaining_secs: u64,
    total_width: usize,
    colors: &ColorConfig,
) -> String {
    let time_str = format_time_remaining(time_remaining_secs);
    let pct_str = format!("{:.0}%", usage_pct);

    // Center label: 2 spaces + label + 2 spaces
    let center = format!("  {}  ", label);
    let center_len = center.chars().count();

    let available = total_width.saturating_sub(center_len);
    let left_width = available / 2;
    let right_width = available - left_width;

    let color = colors.threshold(usage_pct);

    // Left half: usage fill grows from right (center) toward left
    let left_filled = ((usage_pct / 100.0) * left_width as f64).round() as usize;
    let left_text = format!("{:>width$}", pct_str, width = left_width);
    let left = render_bar_segment(&left_text, left_filled, color, colors, true);

    // Right half: time elapsed fill grows from left (center) toward right
    let window_secs = window_duration_secs(label);
    let elapsed_secs = window_secs.saturating_sub(time_remaining_secs);
    let elapsed_pct = if window_secs > 0 {
        elapsed_secs as f64 / window_secs as f64
    } else {
        0.0
    };
    let right_filled = (elapsed_pct * right_width as f64).round() as usize;
    let right_text = format!("{:<width$}", time_str, width = right_width);
    let right = render_bar_segment(&right_text, right_filled, color, colors, false);

    // Center label: bold dark text on bar color (matches filled bar segments)
    format!(
        "{left}{}{}{}{center}{}{right}",
        bg_rgb(color),
        fg_rgb(colors.bar_dark_fg),
        bold(),
        reset()
    )
}

/// Describes the dollar amount shown in the overage bar.
pub enum OverageAmount {
    /// Account balance remaining (from Claude Usage script).
    Balance(f64),
    /// Session spend so far (from stdin cost data).
    Spent(f64),
    /// No dollar amount available.
    None,
}

/// Renders the overage top line: left text label + right countdown bar.
///
/// Left: "OVER: $XX.XX CUR Remains/spent" (red text, no bar background)
/// Right: countdown bar that fills green from left as time elapses toward reset.
pub fn render_overage_bar(
    amount: &OverageAmount,
    currency: &str,
    time_remaining_secs: u64,
    total_width: usize,
    colors: &ColorConfig,
) -> String {
    let label = match amount {
        OverageAmount::Balance(v) => format!(" OVER: ${:.2}{} ", v, currency),
        OverageAmount::Spent(v) => format!(" OVER: ${:.2}{} spent ", v, currency),
        OverageAmount::None => " OVER ".to_string(),
    };
    let label_len = label.chars().count();

    let time_str = format_time_remaining(time_remaining_secs);

    // Right bar: countdown — fills green as time elapses (inverted: more fill = closer to reset)
    let right_width = total_width.saturating_sub(label_len);
    if right_width == 0 {
        // Terminal too narrow for the bar, just show the label
        let label_ansi = format!(
            "{}{}{}{}",
            fg_rgb(colors.red),
            bold(),
            label,
            reset()
        );
        return label_ansi;
    }

    let window_secs = 5 * 3600u64; // 5-hour window
    let elapsed_secs = window_secs.saturating_sub(time_remaining_secs);
    let elapsed_pct = if window_secs > 0 {
        (elapsed_secs as f64 / window_secs as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let right_filled = (elapsed_pct * right_width as f64).round() as usize;
    let right_text = format!("{:^width$}", time_str, width = right_width);
    let right_bar = render_bar_segment(&right_text, right_filled, colors.green, colors, false);

    // Left: red bold text on default background
    let label_ansi = format!(
        "{}{}{}{}",
        fg_rgb(colors.red),
        bold(),
        label,
        reset()
    );

    format!("{label_ansi}{right_bar}")
}
