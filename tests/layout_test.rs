use claude_scanline::color::{Rgb, visible_width};
use claude_scanline::layout::{
    CC_STATUSLINE_INSET, ColumnDef, ColumnSizing, compute_layout, fit_to_width,
    render_bordered_frame, statusline_width,
};

/// Helper to build a ColumnDef quickly.
fn fixed(w: usize) -> ColumnDef {
    ColumnDef {
        sizing: ColumnSizing::Fixed(w),
        min: w,
    }
}

fn flex(min: usize) -> ColumnDef {
    ColumnDef {
        sizing: ColumnSizing::Flex,
        min,
    }
}

fn droppable(w: usize) -> ColumnDef {
    ColumnDef {
        sizing: ColumnSizing::Droppable(w),
        min: w,
    }
}

// ─── Test 1: Fixed columns get exact widths ───────────────────────────────────

#[test]
fn fixed_columns_get_exact_width() {
    // total_width = 1 (left border) + 10 (col0) + 1 (padding) + 5 (col1) = 17
    let cols = vec![fixed(10), fixed(5)];
    let result = compute_layout(&cols, 17, 1);

    assert!(result.dropped.is_empty(), "no columns should be dropped");
    assert_eq!(result.widths[0], 10, "first fixed column should be 10");
    assert_eq!(result.widths[1], 5, "second fixed column should be 5");
}

// ─── Test 2: Flex column takes remaining space ────────────────────────────────

#[test]
fn flex_column_takes_remaining() {
    // inner = 20 - 2 = 18; fixed takes 5, padding takes 1, flex gets 18-5-1=12
    let cols = vec![fixed(5), flex(2)];
    let result = compute_layout(&cols, 20, 1);

    assert!(result.dropped.is_empty());
    assert_eq!(result.widths[0], 5, "fixed column must be exactly 5");
    assert_eq!(
        result.widths[1], 12,
        "flex column should fill remaining space"
    );
}

// ─── Test 3: Droppable column is dropped when width is insufficient ───────────

#[test]
fn columns_drop_when_too_narrow() {
    // total = 20 → inner = 19.
    // fixed(10) + padding(1) + droppable(15) = 26 > 19 → must drop droppable.
    let cols = vec![fixed(10), droppable(15)];
    let result = compute_layout(&cols, 20, 1);

    assert!(
        result.dropped.contains(&1),
        "droppable column should be dropped"
    );
    assert_eq!(result.widths[1], 0, "dropped column must have width 0");
    assert_eq!(result.widths[0], 10, "fixed column must still be 10");
}

// ─── Test 4: Frame produces 2 lines of correct width ─────────────────────────

#[test]
fn bordered_frame_has_correct_width() {
    let total_width = 40;
    let border_color = Rgb(0xff, 0x00, 0x00);

    let frame = render_bordered_frame("hello", "world", total_width, border_color);
    let lines: Vec<&str> = frame.lines().collect();

    assert_eq!(lines.len(), 2, "frame must be exactly 2 lines");

    // Each line's visible width (ignoring ANSI) should equal total_width.
    for (i, line) in lines.iter().enumerate() {
        let vw = claude_scanline::color::visible_width(line);
        assert_eq!(
            vw, total_width,
            "line {i} visible width should be {total_width}, got {vw}"
        );
    }
}

// --- ANSI-preserving truncation ---

use claude_scanline::color::{strip_ansi as strip, visible_width as vis};

#[test]
fn fit_truncate_preserves_colors() {
    let s = format!(
        "{}hello{} {}world{}",
        claude_scanline::color::fg_rgb(claude_scanline::color::Rgb(255, 0, 0)),
        claude_scanline::color::reset(),
        claude_scanline::color::fg_rgb(claude_scanline::color::Rgb(0, 255, 0)),
        claude_scanline::color::reset(),
    );
    let out = fit_to_width(&s, 8);
    assert_eq!(vis(&out), 8, "visible width must be exact");
    assert_eq!(strip(&out), "hello wo");
    assert!(
        out.contains("\x1b[38;2;255;0;0m"),
        "red escape must survive truncation: {out:?}"
    );
    assert!(
        out.contains("\x1b[38;2;0;255;0m"),
        "green escape must survive truncation: {out:?}"
    );
    assert!(out.ends_with("\x1b[0m"), "must end with reset: {out:?}");
}

#[test]
fn fit_truncate_no_color_bleed() {
    // Cut INSIDE a colored span: the reset must still terminate the color.
    let s = format!(
        "ab{}cdefgh",
        claude_scanline::color::fg_rgb(claude_scanline::color::Rgb(1, 2, 3))
    );
    let out = fit_to_width(&s, 4);
    assert_eq!(strip(&out), "abcd");
    assert!(
        out.ends_with("\x1b[0m"),
        "open color must be reset: {out:?}"
    );
}

#[test]
fn fit_truncate_plain_text_unchanged_semantics() {
    let out = fit_to_width("plain text here", 5);
    assert_eq!(out, "plain");
}

#[test]
fn fit_truncate_wide_chars_with_ansi() {
    let s = format!(
        "{}日本語テスト{}",
        claude_scanline::color::fg_rgb(claude_scanline::color::Rgb(9, 9, 9)),
        claude_scanline::color::reset()
    );
    // 5 cols cuts mid-wide-char: 2 chars (4 cols) + 1 pad space
    let out = fit_to_width(&s, 5);
    assert_eq!(vis(&out), 5);
    assert_eq!(strip(&out), "日本 ");
}

#[test]
fn fit_pad_and_exact_still_work() {
    assert_eq!(fit_to_width("ab", 4), "ab  ");
    assert_eq!(fit_to_width("abcd", 4), "abcd");
}

// --- adaptive layout (compact status) ---

use claude_scanline::layout::compute_layout_adaptive;

fn scanline_cols(git_w: usize) -> Vec<ColumnDef> {
    vec![
        ColumnDef {
            sizing: ColumnSizing::Fixed(28),
            min: 28,
        },
        ColumnDef {
            sizing: ColumnSizing::Fixed(28),
            min: 28,
        },
        ColumnDef {
            sizing: ColumnSizing::Droppable(git_w),
            min: git_w,
        },
        ColumnDef {
            sizing: ColumnSizing::Flex,
            min: 20,
        },
        ColumnDef {
            sizing: ColumnSizing::Droppable(24),
            min: 24,
        },
    ]
}

#[test]
fn adaptive_wide_keeps_full_status() {
    let (layout, compact) = compute_layout_adaptive(&scanline_cols(20), 200, 5, 4, 7);
    assert!(!compact);
    assert_eq!(layout.widths[4], 24);
    assert!(layout.dropped.is_empty());
    assert!(layout.widths[3] >= 20, "workspace keeps its minimum");
}

#[test]
fn adaptive_medium_switches_to_compact() {
    // full: 28+28+20+20+24 + 4*5 = 140 > 138-2 inner → retry compact:
    // 28+28+20+20+7 + 20 = 123 <= 136 → compact wins, nothing dropped
    let (layout, compact) = compute_layout_adaptive(&scanline_cols(20), 140, 5, 4, 7);
    assert!(compact, "status must go compact before dropping");
    assert_eq!(layout.widths[4], 7);
    assert!(layout.dropped.is_empty());
    assert!(
        layout.widths[3] >= 20,
        "workspace keeps its minimum in compact"
    );
}

#[test]
fn adaptive_narrow_drops_status_before_git() {
    // Too narrow even for compact status: status drops, git survives.
    let (layout, compact) = compute_layout_adaptive(&scanline_cols(20), 118, 5, 4, 7);
    assert!(!compact);
    assert!(layout.dropped.contains(&4), "status dropped");
    assert!(!layout.dropped.contains(&2), "git column survives");
    assert_eq!(layout.widths[4], 0);
}

#[test]
fn adaptive_very_narrow_drops_git_too() {
    let (layout, _) = compute_layout_adaptive(&scanline_cols(20), 90, 5, 4, 7);
    assert!(layout.dropped.contains(&4));
    assert!(layout.dropped.contains(&2));
}

#[test]
fn adaptive_sweep_no_width_ever_overflows() {
    // At every width the allocated columns + padding must fit (except the
    // force-fit floor where nothing more can be dropped).
    for w in 60..=300 {
        let (layout, _) = compute_layout_adaptive(&scanline_cols(30), w, 5, 4, 7);
        let active: Vec<usize> = (0..5).filter(|i| !layout.dropped.contains(i)).collect();
        let content: usize = active.iter().map(|&i| layout.widths[i]).sum();
        let pads = layout.padding * active.len().saturating_sub(1);
        // Undroppable minimum: indent 2 + fixed 28+28 + flex min 20 + 2 gaps.
        // Below this force_fit overflows by design (the row clamp truncates).
        let floor: usize = 2 + 28 + 28 + 20 + 2 * 5;
        if w >= floor {
            assert!(
                content + pads <= w.saturating_sub(2),
                "width {w}: {content}+{pads} overflows inner {}",
                w - 2
            );
        }
    }
}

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

#[test]
fn rendered_row_never_exceeds_claude_code_budget() {
    // Regression: the render path once spent the full $COLUMNS, so Claude Code
    // truncated the right-most column with an ellipsis. Walk the same
    // arithmetic main.rs uses — budget, layout, compose, prefix — and check
    // the finished row still fits what Claude Code will actually print.
    // Measured against Claude Code 2.1.x: in a 271-column pane it printed at
    // most 267 columns of statusline before truncating with `…`. Hard-coded so
    // this test still fails if CC_STATUSLINE_INSET is changed to a wrong value
    // — deriving the budget from the constant would make it tautological.
    const OBSERVED_INSET: usize = 4;

    for term_w in 60..=300 {
        let width = statusline_width(term_w);
        let (layout, _) =
            compute_layout_adaptive(&scanline_cols(18), width.saturating_sub(2), 5, 4, 7);

        // main.rs joins the surviving columns with `layout.padding` spaces and
        // clamps the result to `width - 4`.
        let row_width = width.saturating_sub(4);
        let pad = " ".repeat(layout.padding);
        let row: String = (0..5)
            .filter(|i| layout.widths[*i] > 0 && !layout.dropped.contains(i))
            .map(|i| fit_to_width("x", layout.widths[i]))
            .collect::<Vec<_>>()
            .join(&pad);
        let clamped = fit_to_width(&row, row_width);

        // The printed row is `▐` + 3 spaces + the clamped content.
        let printed = 1 + 3 + visible_width(&clamped);
        assert!(
            printed + OBSERVED_INSET <= term_w,
            "terminal {term_w}: printed {printed} columns, but Claude Code only \
             prints {} before truncating with an ellipsis",
            term_w - OBSERVED_INSET
        );
    }
}
