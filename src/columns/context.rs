use crate::color::{bg_rgb, bold, fg_rgb, reset};
use crate::config::ColorConfig;

use super::rate_limits::render_bar_segment;
use super::status::parse_iso_to_unix_secs;

/// A per-model quota meter from the OAuth usage endpoint.
#[derive(Debug, PartialEq)]
pub struct ModelMeter {
    /// Utilization percentage (0–100, may exceed 100).
    pub pct: f64,
    /// Unix epoch seconds when the window resets, if parseable.
    pub resets_at_secs: Option<i64>,
}

/// Finds the per-model weekly quota meter matching the current model, if any.
///
/// Scans the `limits[]` array of the `/api/oauth/usage` response for
/// `weekly_scoped` entries and matches the meter's model display name (e.g.
/// "Fable") against the session's model id/display name, case-insensitively.
pub fn find_model_meter(
    usage: &serde_json::Value,
    model_id: &str,
    model_display: &str,
) -> Option<ModelMeter> {
    let limits = usage["limits"].as_array()?;
    let id_lc = model_id.to_lowercase();
    let display_lc = model_display.to_lowercase();

    for limit in limits {
        if limit["kind"].as_str() != Some("weekly_scoped") {
            continue;
        }
        let Some(meter_name) = limit["scope"]["model"]["display_name"].as_str() else {
            continue;
        };
        let name_lc = meter_name.to_lowercase();
        if name_lc.is_empty() || (!id_lc.contains(&name_lc) && !display_lc.contains(&name_lc)) {
            continue;
        }
        let pct = limit["percent"].as_f64()?;
        let resets_at_secs = limit["resets_at"].as_str().and_then(parse_iso_to_unix_secs);
        return Some(ModelMeter {
            pct,
            resets_at_secs,
        });
    }
    None
}

/// Renders the model quota bar: model name (left) and usage percentage
/// (right) inside a bar that fills left-to-right, with a pace marker at the
/// expected-usage position for the 7-day window. The percentage moves next to
/// the name when it would collide with the marker. Without a reset time, the
/// bar falls back to threshold coloring and no marker.
pub fn render_model_quota_bar(
    model_name: &str,
    usage_pct: f64,
    remaining_secs: Option<u64>,
    width: usize,
    colors: &ColorConfig,
) -> String {
    if width == 0 {
        return String::new();
    }

    const WINDOW_SECS: u64 = 7 * 86400;
    let time_pct = remaining_secs.map(|rem| {
        let elapsed = WINDOW_SECS.saturating_sub(rem.min(WINDOW_SECS));
        (elapsed as f64 / WINDOW_SECS as f64) * 100.0
    });

    let color = match time_pct {
        Some(t) => colors.usage_color(usage_pct, t),
        None => colors.threshold(usage_pct),
    };

    let filled = (((usage_pct / 100.0) * width as f64).round() as usize).min(width);
    let marker = time_pct.and_then(|t| {
        let idx = ((t / 100.0) * width as f64).round() as usize;
        if t > 0.0 {
            Some(idx.min(width - 1))
        } else {
            None
        }
    });

    let pct_str = format!("{:.0}%", usage_pct);
    let mut row: Vec<char> = vec![' '; width];

    // Model name, left-aligned with one space of padding, truncated so it
    // never runs into the percentage.
    let name_max = width.saturating_sub(pct_str.chars().count() + 3);
    let name: String = model_name.chars().take(name_max).collect();
    for (i, ch) in name.chars().enumerate() {
        row[1 + i] = ch;
    }

    // Percentage: right-aligned with trailing space, unless the pace marker
    // would land inside it — then place it just after the name.
    let pct_len = pct_str.chars().count();
    let right_start = width.saturating_sub(pct_len + 1);
    let collides = marker.is_some_and(|m| m >= right_start && m < right_start + pct_len);
    let pct_start = if collides {
        (name.chars().count() + 2).min(right_start)
    } else {
        right_start
    };
    for (i, ch) in pct_str.chars().enumerate() {
        if pct_start + i < width {
            row[pct_start + i] = ch;
        }
    }

    let text: String = row.into_iter().collect();
    render_bar_segment(&text, filled, color, colors, false, marker)
}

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
