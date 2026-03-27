use crate::color::{dim, fg_rgb, reset, threshold_color};

/// Formats a duration in seconds to a human-readable string.
/// - days > 0: "4d12h"
/// - hours > 0: "2h14m"
/// - else: "45m"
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

/// Renders a dual-bar with usage percentage and time remaining.
/// Format: `███ 62%│5H│1h52m ░░░`
pub fn render_dual_bar(
    label: &str,
    usage_pct: f64,
    time_remaining_secs: u64,
    total_width: usize,
) -> String {
    let time_str = format_time_remaining(time_remaining_secs);
    let pct_str = format!("{:.0}%", usage_pct);

    // Build center label: │label│pct_str│time_str
    let center = format!("{}│{}│{}", pct_str, label, time_str);
    let center_len = center.chars().count() + 2; // +2 for surrounding │

    // Available width for fill blocks
    let fill_width = if total_width > center_len {
        total_width - center_len
    } else {
        0
    };

    let filled = ((usage_pct / 100.0) * fill_width as f64).round() as usize;
    let filled = filled.min(fill_width);
    let empty = fill_width - filled;

    let color = threshold_color(usage_pct);
    let filled_blocks: String = "█".repeat(filled);
    let empty_blocks: String = "░".repeat(empty);

    format!(
        "{}{}{}{}│{}│{}{}{}{}",
        fg_rgb(color),
        filled_blocks,
        reset(),
        dim(),
        center,
        empty_blocks,
        reset(),
        dim(),
        reset(),
    )
}

/// Renders a credit bar showing spending against a limit.
/// Format: `████│$18│░░░░░ $48 AUD`
pub fn render_credit_bar(
    spent: f64,
    limit: f64,
    currency: &str,
    total_width: usize,
) -> String {
    let usage_pct = if limit > 0.0 {
        (spent / limit * 100.0).min(100.0)
    } else {
        0.0
    };

    let spend_label = format!("${:.0}", spent);
    let limit_suffix = format!(" ${:.0} {}", limit, currency);

    // Center label: │spend_label│
    let center = format!("│{}│", spend_label);
    let center_len = center.chars().count();
    let suffix_len = limit_suffix.chars().count();

    let available = if total_width > center_len + suffix_len {
        total_width - center_len - suffix_len
    } else {
        0
    };

    let filled = ((usage_pct / 100.0) * available as f64).round() as usize;
    let filled = filled.min(available);
    let empty = available - filled;

    let color = threshold_color(usage_pct);
    let filled_blocks: String = "█".repeat(filled);
    let empty_blocks: String = "░".repeat(empty);

    format!(
        "{}{}{}{}{}{}{}{}{}",
        fg_rgb(color),
        filled_blocks,
        reset(),
        center,
        dim(),
        empty_blocks,
        reset(),
        limit_suffix,
        reset(),
    )
}
