use claude_scanline::color::visible_width;
use claude_scanline::columns::status::{render_sparkline, render_status_sections};
use claude_scanline::config::ColorConfig;

/// The sparkline and status sections must have identical visible width
/// so they align vertically in the statusline.
#[test]
fn sparkline_and_status_sections_same_width() {
    let colors = ColorConfig::default();

    // 24-hour sparkline (all clear — no incidents)
    let buckets: Vec<String> = vec!["none".to_string(); 24];
    let sparkline = render_sparkline(&buckets, &colors);

    // 3 components, all operational
    let components = vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "operational".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ];
    let sections = render_status_sections(&components, 24, &colors);

    let spark_width = visible_width(&sparkline);
    let section_width = visible_width(&sections);

    assert_eq!(
        spark_width, section_width,
        "sparkline width ({spark_width}) must equal status sections width ({section_width})"
    );
}

/// Both should be exactly 24 visible chars.
#[test]
fn sparkline_and_status_sections_are_24_chars() {
    let colors = ColorConfig::default();

    let buckets: Vec<String> = vec!["none".to_string(); 24];
    let sparkline = render_sparkline(&buckets, &colors);

    let components = vec![
        ("claude.ai".to_string(), "operational".to_string()),
        ("API".to_string(), "operational".to_string()),
        ("CC".to_string(), "operational".to_string()),
    ];
    let sections = render_status_sections(&components, 24, &colors);

    assert_eq!(
        visible_width(&sparkline),
        24,
        "sparkline should be 24 chars"
    );
    assert_eq!(
        visible_width(&sections),
        24,
        "status sections should be 24 chars"
    );
}
