use claude_scanline::layout::{CC_STATUSLINE_INSET, statusline_width};

// ─── Claude Code statusline budget ────────────────────────────────────────────

#[test]
fn statusline_width_reserves_claude_code_inset() {
    // Claude Code sets $COLUMNS to the full pane width but only renders
    // $COLUMNS - 4 columns of statusline content.
    assert_eq!(statusline_width(271), 267);
    assert_eq!(statusline_width(100), 96);
    assert_eq!(CC_STATUSLINE_INSET, 4);
}

#[test]
fn statusline_width_saturates_on_tiny_terminals() {
    for w in 0..=CC_STATUSLINE_INSET {
        assert_eq!(statusline_width(w), 0, "width {w} must saturate, not wrap");
    }
    assert_eq!(statusline_width(CC_STATUSLINE_INSET + 1), 1);
}
