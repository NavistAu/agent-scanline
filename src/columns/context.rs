use crate::color::{bold, fg_rgb, reset, threshold_color};

/// Claude Code reserves ~16.5% of the context window as an autocompact buffer.
/// This function adjusts the visible "remaining %" for that buffer and returns the
/// rounded percentage of usable context that has been consumed.
///
/// - `remaining_pct`: raw remaining context percentage (0–100), as reported by
///   Claude Code.
///
/// Steps:
/// 1. Derive raw used % = 100 - remaining_pct.
/// 2. Compute a scale factor that ramps linearly from 0 (at 5% raw usage) to 1
///    (at 50% raw usage), clamped to [0, 1].  This smooths out the "dead zone"
///    near 0 so the bar doesn't jump immediately.
/// 3. Apply the 16.5% autocompact buffer: usable = (1 - 0.165) × 100 = 83.5%.
/// 4. Adjusted used % = scale × raw_used / usable × 100, rounded.
pub fn autocompact_adjusted_usage(remaining_pct: f64) -> f64 {
    let raw_used = 100.0 - remaining_pct;

    // Scale factor: 0 below 5% raw usage, 1 above 50%, linear between.
    let scale = ((raw_used - 5.0) / (50.0 - 5.0)).clamp(0.0, 1.0);

    // Usable window after the autocompact buffer.
    let usable_pct = (1.0 - 0.165) * 100.0; // 83.5

    let adjusted = scale * raw_used / usable_pct * 100.0;
    adjusted.round()
}

/// Renders a horizontal progress bar with colour coding and a percentage label.
///
/// - `used_pct`:  0–100 value for how full the bar should appear.
/// - `bar_width`: number of block characters in the bar (not counting the label).
pub fn render_context_bar(used_pct: f64, bar_width: usize) -> String {
    let filled = ((used_pct / 100.0) * bar_width as f64).round() as usize;
    let filled = filled.min(bar_width);
    let empty = bar_width - filled;

    let color = fg_rgb(threshold_color(used_pct));
    let bar: String = format!(
        "{}{}{}{}",
        color,
        "▰".repeat(filled),
        "░".repeat(empty),
        reset(),
    );

    format!("{} {}{}%{}", bar, color, used_pct.round() as u64, reset())
}

/// Formats a short human-readable model identifier from its API model ID,
/// display name, and context window size.
///
/// Examples:
/// - `"claude-opus-4-6"`, `"Opus"`, `1_000_000` → `"Opus4.6-1M"`
/// - `"claude-sonnet-4-6"`, `"Sonnet"`, `200_000` → `"Sonnet4.6-200K"`
/// - `"claude-haiku-4-5-20251001"`, `"Haiku"`, `200_000` → `"Haiku4.5-200K"`
pub fn format_model_name(model_id: &str, display_name: &str, context_size: u64) -> String {
    // Extract the version from the model ID.
    // IDs follow the pattern: "claude-<name>-<major>-<minor>[-<date>]"
    // We strip the leading "claude-<name>-" prefix, take the next two numeric
    // segments, and join them with a dot.
    let version = extract_version(model_id);

    let tier = if context_size >= 1_000_000 {
        "1M".to_string()
    } else {
        let k = context_size / 1_000;
        format!("{}K", k)
    };

    format!("{}{}-{}", display_name, version, tier)
}

/// Extracts "major.minor" version string from a Claude model ID.
///
/// Given "claude-opus-4-6" or "claude-haiku-4-5-20251001", returns "4.6" / "4.5".
fn extract_version(model_id: &str) -> String {
    // Split by '-', skip "claude" and the model name word(s), then collect
    // numeric-only tokens.
    let parts: Vec<&str> = model_id.split('-').collect();
    let numeric_parts: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|p| p.chars().all(|c| c.is_ascii_digit()) && p.len() <= 2)
        .collect();

    if numeric_parts.len() >= 2 {
        format!("{}.{}", numeric_parts[0], numeric_parts[1])
    } else if numeric_parts.len() == 1 {
        numeric_parts[0].to_string()
    } else {
        String::new()
    }
}

/// Renders the model line shown in the status bar.
///
/// Combines the model name, optional capability flags, agent name, and session
/// name into a single string.
///
/// - `⚡` is appended when `is_fast` is true.
/// - `💭` is appended when `is_thinking` is true.
pub fn render_model_line(
    model_name: &str,
    is_fast: bool,
    is_thinking: bool,
    agent_name: Option<&str>,
    session_name: Option<&str>,
) -> String {
    let mut parts: Vec<String> = Vec::new();

    let mut name_part = model_name.to_string();
    if is_fast {
        name_part.push('⚡');
    }
    if is_thinking {
        name_part.push('💭');
    }
    parts.push(name_part);

    if let Some(agent) = agent_name {
        if !agent.is_empty() {
            parts.push(agent.to_string());
        }
    }

    if let Some(session) = session_name {
        if !session.is_empty() {
            parts.push(format!("{}{}{}", bold(), session, reset()));
        }
    }

    parts.join(" ")
}
