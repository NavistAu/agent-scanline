use crate::color::{bg_rgb, bold, fg_rgb, reset};
use crate::config::ColorConfig;

/// Autocompact-adjusted context usage percentage.
pub fn autocompact_adjusted_usage(remaining_pct: f64) -> f64 {
    let raw_used = 100.0 - remaining_pct;
    let scale = ((raw_used - 5.0) / (50.0 - 5.0)).clamp(0.0, 1.0);
    let usable_pct = (1.0 - 0.165) * 100.0;
    let adjusted = scale * raw_used / usable_pct * 100.0;
    adjusted.round()
}

/// Renders a context bar with percentage text tracking the fill boundary.
///
/// The percentage label sits at the right edge of the filled region,
/// so it moves rightward as usage increases.
pub fn render_context_bar(used_pct: f64, total_width: usize, colors: &ColorConfig) -> String {
    let pct_str = format!("{:.0}% ", used_pct); // trailing space for readability
    let pct_chars: Vec<char> = pct_str.chars().collect();
    let pct_len = pct_chars.len();

    let filled = ((used_pct / 100.0) * total_width as f64).round() as usize;
    let filled = filled.min(total_width);

    // Position the percentage text so it ends at the fill boundary.
    // If the fill is too narrow, push it to start at position 0.
    let pct_start = if filled >= pct_len {
        filled - pct_len
    } else {
        0
    };
    let pct_end = (pct_start + pct_len).min(total_width);

    let color = colors.threshold(used_pct);
    let mut out = String::new();

    for i in 0..total_width {
        let is_filled = i < filled;
        let ch = if i >= pct_start && i < pct_end {
            pct_chars[i - pct_start]
        } else {
            ' '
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

/// Formats a short model identifier.
pub fn format_model_name(model_id: &str, display_name: &str, context_size: u64) -> String {
    let version = extract_version(model_id);

    let tier = if context_size >= 1_000_000 {
        "1M".to_string()
    } else {
        let k = context_size / 1_000;
        format!("{}K", k)
    };

    let family = display_name
        .split_whitespace()
        .next()
        .unwrap_or(display_name);

    format!("{}{}-{}", family, version, tier)
}

fn extract_version(model_id: &str) -> String {
    let clean = model_id.split('[').next().unwrap_or(model_id);
    let parts: Vec<&str> = clean.split('-').collect();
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

/// Renders the model line.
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
            // Truncate long agent names to 8 chars
            let short = if agent.len() > 8 {
                format!("{}…", &agent[..7])
            } else {
                agent.to_string()
            };
            parts.push(short);
        }
    }

    if let Some(session) = session_name {
        if !session.is_empty() {
            parts.push(format!("{}{}{}", bold(), session, reset()));
        }
    }

    parts.join(" ")
}
