use crate::color::{Rgb, bg_rgb, bold, fg_rgb, reset};
use crate::config::ColorConfig;

/// Controls horizontal placement of the percentage label in the usage bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    /// Right-aligned with trailing space (default): `"  75% "`
    Right,
    /// Left-aligned with leading space: `" 75%  "`
    Left,
}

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
/// `marker`: optional char index to render a `▏` pace marker.
pub(crate) fn render_bar_segment(
    text: &str,
    filled: usize,
    color: Rgb,
    colors: &ColorConfig,
    fill_from_right: bool,
    marker: Option<usize>,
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

        let is_marker = marker.map_or(false, |idx| i == idx);
        let display_ch = if is_marker { '▏' } else { ch };

        if is_filled {
            out.push_str(&bg_rgb(color));
            out.push_str(&fg_rgb(colors.bar_dark_fg));
            out.push_str(bold());
            out.push(display_ch);
            out.push_str(reset());
        } else {
            out.push_str(&bg_rgb(colors.bar_empty));
            if is_marker {
                out.push_str(&fg_rgb(colors.bar_label_fg));
                out.push_str(bold());
                out.push(display_ch);
            } else if display_ch != ' ' {
                out.push_str(&fg_rgb(colors.bar_label_fg));
                out.push_str(bold());
                out.push(display_ch);
            } else {
                out.push(' ');
            }
            out.push_str(reset());
        }
    }

    out
}

/// Formats text within a bar of `width` chars using the given alignment.
fn format_bar_text(text: &str, width: usize, align: TextAlign) -> String {
    if width == 0 {
        return String::new();
    }
    match align {
        TextAlign::Right => format!("{:>width$} ", text, width = width.saturating_sub(1)),
        TextAlign::Left => format!(" {:<width$}", text, width = width.saturating_sub(1)),
    }
}

/// Computes the pace marker index for the left (usage) bar, given bar width and time_pct.
fn pace_marker_idx(left_width: usize, time_pct: f64) -> Option<usize> {
    if left_width > 0 && time_pct > 0.0 {
        let expected_filled = ((time_pct / 100.0) * left_width as f64).round() as usize;
        let idx = left_width.saturating_sub(expected_filled);
        Some(idx.min(left_width.saturating_sub(1)))
    } else {
        None
    }
}

/// Returns true if the right-aligned percentage text would collide with the marker.
fn marker_collides_with_text(pct_str: &str, left_width: usize, marker: Option<usize>) -> bool {
    marker.map_or(false, |m| {
        let text_len = pct_str.len();
        let start = left_width.saturating_sub(1).saturating_sub(text_len);
        let end = start + text_len;
        m >= start && m < end
    })
}

/// Checks whether either of two dual bars needs left-aligned text due to marker collision.
/// Returns the alignment that both bars should use for visual consistency.
pub fn consistent_text_align(
    five_hour: Option<(f64, u64)>, // (usage_pct, time_remaining_secs)
    seven_day: Option<(f64, u64)>,
    total_width: usize,
) -> TextAlign {
    let center_len = 6; // "  XX  "
    let available = total_width.saturating_sub(center_len);
    let left_width = available / 2;

    let check = |usage_pct: f64, time_remaining_secs: u64, label: &str| -> bool {
        let window_secs = window_duration_secs(label);
        let elapsed_secs = window_secs.saturating_sub(time_remaining_secs);
        let time_pct = if window_secs > 0 {
            (elapsed_secs as f64 / window_secs as f64) * 100.0
        } else {
            0.0
        };
        let pct_str = format!("{:.0}%", usage_pct);
        let marker = pace_marker_idx(left_width, time_pct);
        marker_collides_with_text(&pct_str, left_width, marker)
    };

    let fh_collides = five_hour.map_or(false, |(u, t)| check(u, t, "5H"));
    let sd_collides = seven_day.map_or(false, |(u, t)| check(u, t, "7D"));

    if fh_collides || sd_collides {
        TextAlign::Left
    } else {
        TextAlign::Right
    }
}

/// Renders a dual-bar with usage percentage and time remaining.
///
/// Left half: usage fill grows right-to-left, with a `│` pace marker showing
/// where usage *should* be based on elapsed time. Color reflects deviation:
/// green (on pace), orange/red (overuse), cyan/purple (underuse).
///
/// Center: `  LABEL  ` with 2-space padding, bold dark text on usage color.
///
/// Right half: time elapsed fill grows left-to-right. Color is inverted —
/// green near reset (good), red when far from reset.
pub fn render_dual_bar(
    label: &str,
    usage_pct: f64,
    time_remaining_secs: u64,
    total_width: usize,
    colors: &ColorConfig,
    text_align: TextAlign,
) -> String {
    let time_str = format_time_remaining(time_remaining_secs);
    let pct_str = format!("{:.0}%", usage_pct);

    // Center label: 2 spaces + label + 2 spaces
    let center = format!("  {}  ", label);
    let center_len = center.chars().count();

    let available = total_width.saturating_sub(center_len);
    let left_width = available / 2;
    let right_width = available - left_width;

    // Compute time elapsed as percentage of window
    let window_secs = window_duration_secs(label);
    let elapsed_secs = window_secs.saturating_sub(time_remaining_secs);
    let time_pct = if window_secs > 0 {
        (elapsed_secs as f64 / window_secs as f64) * 100.0
    } else {
        0.0
    };
    let remaining_pct = 100.0 - time_pct;

    // Left bar: usage — colored by deviation from expected pace
    let usage_color = colors.usage_color(usage_pct, time_pct);
    let left_filled = ((usage_pct / 100.0) * left_width as f64).round() as usize;

    let marker = pace_marker_idx(left_width, time_pct);
    let left_text = format_bar_text(&pct_str, left_width, text_align);
    let left = render_bar_segment(&left_text, left_filled, usage_color, colors, true, marker);

    // Right bar: time remaining — green near reset, red when far
    let time_color = colors.time_remaining_color(remaining_pct);
    let right_filled = ((time_pct / 100.0) * right_width as f64).round() as usize;
    let right_text = format!(
        " {:<width$}",
        time_str,
        width = right_width.saturating_sub(1)
    );
    let right = render_bar_segment(&right_text, right_filled, time_color, colors, false, None);

    // Center label: bright text on neutral bar-empty background (divider between bars)
    format!(
        "{left}{}{}{}{center}{}{right}",
        bg_rgb(colors.bar_empty),
        fg_rgb(colors.bar_label_fg),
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
        let label_ansi = format!("{}{}{}{}", fg_rgb(colors.red), bold(), label, reset());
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
    let right_bar =
        render_bar_segment(&right_text, right_filled, colors.green, colors, false, None);

    // Left: red bold text on default background
    let label_ansi = format!("{}{}{}{}", fg_rgb(colors.red), bold(), label, reset());

    format!("{label_ansi}{right_bar}")
}
