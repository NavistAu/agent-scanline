use claude_scanline::color::strip_ansi;
use claude_scanline::columns::status::{
    build_hourly_buckets, render_sparkline, render_status_sections, severity_to_block,
};
use claude_scanline::config::ColorConfig;

// ---------------------------------------------------------------------------
// severity_to_block
// ---------------------------------------------------------------------------

#[test]
fn severity_to_block_mapping() {
    assert_eq!(severity_to_block("minor"), '▃');
    assert_eq!(severity_to_block("major"), '▅');
    assert_eq!(severity_to_block("critical"), '█');
    // Any unknown string → lowest block
    assert_eq!(severity_to_block("none"), '▁');
}

// ---------------------------------------------------------------------------
// render_sparkline
// ---------------------------------------------------------------------------

#[test]
fn sparkline_all_clear() {
    let buckets: Vec<String> = vec!["none".to_string(); 24];
    let out = render_sparkline(&buckets, &ColorConfig::default());
    let plain = strip_ansi(&out);
    // 24 "none" buckets → 24 '▁' characters
    assert_eq!(plain.chars().count(), 24);
    assert!(plain.chars().all(|c| c == '▁'));
}

#[test]
fn sparkline_with_incident() {
    let buckets: Vec<String> = vec![
        "none".to_string(),
        "minor".to_string(),
        "major".to_string(),
        "critical".to_string(),
        "none".to_string(),
    ];
    let out = render_sparkline(&buckets, &ColorConfig::default());
    let plain = strip_ansi(&out);
    let chars: Vec<char> = plain.chars().collect();
    assert_eq!(chars.len(), 5);
    assert_eq!(chars[0], '▁');
    assert_eq!(chars[1], '▃');
    assert_eq!(chars[2], '▅');
    assert_eq!(chars[3], '█');
    assert_eq!(chars[4], '▁');
}

#[test]
fn sparkline_truncation() {
    // 12-bucket sparkline should produce exactly 12 characters
    let buckets: Vec<String> = vec!["none".to_string(); 12];
    let out = render_sparkline(&buckets, &ColorConfig::default());
    let plain = strip_ansi(&out);
    assert_eq!(plain.chars().count(), 12);
}

// ---------------------------------------------------------------------------
// render_status_sections
// ---------------------------------------------------------------------------

#[test]
fn status_sections_all_operational() {
    let components = vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "operational".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ];
    let out = render_status_sections(&components, 15, &ColorConfig::default());
    let plain = strip_ansi(&out);
    assert!(plain.contains("WEB"), "expected 'WEB' in: {plain}");
    assert!(plain.contains("API"), "expected 'api' in: {plain}");
    assert!(plain.contains("CLI"), "expected 'cli' in: {plain}");
}

#[test]
fn status_sections_degraded() {
    let components = vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "degraded_performance".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ];
    let out = render_status_sections(&components, 15, &ColorConfig::default());
    let plain = strip_ansi(&out);
    // The degraded component should still produce the right text
    // that by checking the raw colored output: the middle segment has a
    // Should contain all three abbreviations
    assert!(plain.contains("WEB"), "expected 'WEB' in: {plain}");
    assert!(plain.contains("API"), "expected 'api' in: {plain}");
    assert!(plain.contains("CLI"), "expected 'cli' in: {plain}");
}

// ---------------------------------------------------------------------------
// build_hourly_buckets
// ---------------------------------------------------------------------------

#[test]
fn build_hourly_buckets_empty_incidents() {
    let buckets = build_hourly_buckets(&[], 24);
    assert_eq!(buckets.len(), 24);
    assert!(
        buckets.iter().all(|b| b == "none"),
        "all buckets should be 'none' with no incidents"
    );
}

#[test]
fn build_hourly_buckets_zero_hours() {
    // hours == 0 (status column dropped) must not underflow
    let incidents = vec![serde_json::json!({
        "impact": "major",
        "created_at": "2026-01-01T00:00:00Z",
        "resolved_at": null
    })];
    assert!(build_hourly_buckets(&incidents, 0).is_empty());
}

// --- compact status widget ---

use claude_scanline::color::visible_width;
use claude_scanline::columns::status::render_status_compact;

fn compact_components() -> Vec<(String, String)> {
    vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "major_outage".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ]
}

#[test]
fn compact_status_is_seven_cols() {
    let cfg = claude_scanline::config::ColorConfig::default();
    let out = render_status_compact(&compact_components(), &cfg);
    assert_eq!(strip_ansi(&out), " W A C ");
    assert_eq!(visible_width(&out), 7);
}

#[test]
fn compact_status_colors_by_component_state() {
    let cfg = claude_scanline::config::ColorConfig::default();
    let out = render_status_compact(&compact_components(), &cfg);
    let green_bg = claude_scanline::color::bg_rgb(cfg.green);
    let red_bg = claude_scanline::color::bg_rgb(cfg.red);
    assert!(
        out.contains(&green_bg),
        "operational must be green: {out:?}"
    );
    assert!(out.contains(&red_bg), "major_outage must be red: {out:?}");
}

#[test]
fn compact_status_background_covers_segment() {
    // The bg must span the space + letter pair, not just the letter.
    let cfg = claude_scanline::config::ColorConfig::default();
    let out = render_status_compact(&compact_components(), &cfg);
    let seg = format!(
        "{}{}{} W",
        claude_scanline::color::bg_rgb(cfg.green),
        claude_scanline::color::fg_rgb(cfg.bar_dark_fg),
        claude_scanline::color::bold(),
    );
    assert!(
        out.contains(&seg),
        "bg must open before the leading space of the segment: {out:?}"
    );
}

#[test]
fn compact_status_empty_components() {
    let cfg = claude_scanline::config::ColorConfig::default();
    assert_eq!(render_status_compact(&[], &cfg), "");
}
