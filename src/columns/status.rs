use crate::color::{Rgb, bg_rgb, bold, fg_rgb, reset};
use crate::config::ColorConfig;

/// Map a severity string to a block character for the sparkline.
pub fn severity_to_block(severity: &str) -> char {
    match severity {
        "minor" => '▃',
        "major" => '▅',
        "critical" => '█',
        _ => '▁',
    }
}

fn severity_color(severity: &str, colors: &ColorConfig) -> Rgb {
    match severity {
        "none" => colors.green,
        "minor" => colors.yellow,
        "major" => colors.orange,
        "critical" => colors.red,
        _ => colors.green,
    }
}

fn component_status_color(status: &str, colors: &ColorConfig) -> Rgb {
    match status {
        "operational" => colors.green,
        "degraded_performance" => colors.yellow,
        "partial_outage" => colors.orange,
        "major_outage" => colors.red,
        _ => colors.green,
    }
}

/// Render a sparkline from a slice of severity strings.
pub fn render_sparkline(buckets: &[String], colors: &ColorConfig) -> String {
    let mut out = String::new();
    for severity in buckets {
        let color = severity_color(severity, colors);
        let block = severity_to_block(severity);
        out.push_str(&fg_rgb(color));
        out.push(block);
    }
    if !buckets.is_empty() {
        out.push_str(reset());
    }
    out
}

/// Render component status as bg-colored text sections that fill the given width.
///
/// Each component gets a section with its abbreviated name on a bg colored
/// by its status. The sections are evenly divided across `total_width`.
pub fn render_status_sections(
    components: &[(String, String)],
    total_width: usize,
    colors: &ColorConfig,
) -> String {
    if components.is_empty() || total_width == 0 {
        return String::new();
    }

    // Each section: icon + 3-char label = 4 chars, centered in 8 = " ●WEB  "
    // 3 sections of 8 = 24 chars (matching sparkline width).
    let mut out = String::new();

    for (name, status) in components.iter() {
        let color = component_status_color(status, colors);
        let (icon, abbr) = match name.as_str() {
            "claude.ai" => ("●", "WEB"),
            "API" => ("◆", "API"),
            "CC" => ("■", "CLI"),
            other => ("●", other),
        };
        // "  ●WEB  " = 8 chars (2 left + icon + 3-char name + 2 right)
        let label = format!("  {icon}{abbr}  ");
        out.push_str(&bg_rgb(color));
        out.push_str(&fg_rgb(colors.bar_dark_fg));
        out.push_str(bold());
        out.push_str(&label);
        out.push_str(reset());
    }

    out
}

/// Compact component status for narrow layouts: ` W A C ` (7 visible cols).
/// Each component is a 2-char segment (space + bold letter) whose background
/// carries the status color — a miniature of the full bg-strip widget —
/// followed by one plain trailing space.
pub fn render_status_compact(components: &[(String, String)], colors: &ColorConfig) -> String {
    if components.is_empty() {
        return String::new();
    }

    let mut out = String::new();
    for (name, status) in components.iter() {
        let color = component_status_color(status, colors);
        let letter = match name.as_str() {
            "claude.ai" => 'W',
            "API" => 'A',
            "CC" => 'C',
            other => other.chars().next().unwrap_or('?').to_ascii_uppercase(),
        };
        out.push_str(&bg_rgb(color));
        out.push_str(&fg_rgb(colors.bar_dark_fg));
        out.push_str(bold());
        out.push(' ');
        out.push(letter);
        out.push_str(reset());
    }
    out.push(' ');
    out
}

/// Severity ordering for keeping the highest severity in a bucket.
fn severity_rank(s: &str) -> u8 {
    match s {
        "critical" => 3,
        "major" => 2,
        "minor" => 1,
        _ => 0,
    }
}

pub fn parse_iso_to_unix_secs(ts: &str) -> Option<i64> {
    let ts = ts.trim();
    if ts.len() < 19 {
        return None;
    }
    let year: i64 = ts[0..4].parse().ok()?;
    let month: i64 = ts[5..7].parse().ok()?;
    let day: i64 = ts[8..10].parse().ok()?;
    let hour: i64 = ts[11..13].parse().ok()?;
    let min: i64 = ts[14..16].parse().ok()?;
    let sec: i64 = ts[17..19].parse().ok()?;

    let months = [31i64, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);

    let mut days =
        (year - 1970) * 365 + (year - 1969) / 4 - (year - 1901) / 100 + (year - 1601) / 400;

    for (m, &month_days) in months.iter().enumerate().take((month - 1) as usize) {
        days += month_days;
        if m == 1 && is_leap {
            days += 1;
        }
    }
    days += day - 1;

    Some(days * 86400 + hour * 3600 + min * 60 + sec)
}

/// Build hourly severity buckets from a list of incidents.
pub fn build_hourly_buckets(incidents: &[serde_json::Value], hours: usize) -> Vec<String> {
    let mut buckets: Vec<String> = vec!["none".to_string(); hours];

    // hours == 0 when the status column is dropped; `hours - 1` below would
    // underflow.
    if hours == 0 {
        return buckets;
    }

    // Use real wall-clock time so the 24h window is always current.
    // The old approach used the latest incident timestamp, which meant
    // the sparkline was frozen when there were no recent incidents.
    let now_secs: i64 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    if now_secs == 0 {
        return buckets;
    }

    let window_secs = (hours as i64) * 3600;
    let window_start = now_secs - window_secs;

    for inc in incidents {
        let impact = inc["impact"].as_str().unwrap_or("none");
        if impact == "none" || severity_rank(impact) == 0 {
            continue;
        }

        let created = inc["created_at"]
            .as_str()
            .and_then(parse_iso_to_unix_secs)
            .unwrap_or(now_secs);

        let resolved = inc["resolved_at"]
            .as_str()
            .and_then(parse_iso_to_unix_secs)
            .unwrap_or(now_secs);

        let start = created.max(window_start);
        let end = resolved.min(now_secs);

        if start > end {
            continue;
        }

        let start_bucket = ((start - window_start) / 3600) as usize;
        let end_bucket = ((end - window_start) / 3600) as usize;

        for bucket in buckets
            .iter_mut()
            .take(end_bucket.min(hours - 1) + 1)
            .skip(start_bucket)
        {
            if severity_rank(impact) > severity_rank(bucket) {
                *bucket = impact.to_string();
            }
        }
    }

    buckets
}

/// Extract known component statuses from a status page JSON payload.
pub fn extract_components(data: &serde_json::Value) -> Vec<(String, String)> {
    const KNOWN: &[(&str, &str)] = &[
        ("rwppv331jlwc", "claude.ai"),
        ("k8w3r06qmzrp", "API"),
        ("yyzkbfz2thpt", "CC"),
    ];

    let components = match data["components"].as_array() {
        Some(arr) => arr,
        None => return vec![],
    };

    let mut results: Vec<(String, String)> = Vec::new();

    for (id, label) in KNOWN {
        for comp in components {
            if comp["id"].as_str() == Some(id) {
                let status = comp["status"].as_str().unwrap_or("operational").to_string();
                results.push((label.to_string(), status));
                break;
            }
        }
    }

    results
}
