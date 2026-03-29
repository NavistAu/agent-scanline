use claude_scanline::color::Rgb;
use claude_scanline::layout::{ColumnDef, ColumnSizing, compute_layout, render_bordered_frame};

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
