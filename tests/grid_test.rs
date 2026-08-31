use claude_scanline::color::{self, Rgb};
use claude_scanline::grid::{Canvas, CellGrid, CellStyle, Rect};

// ─── Test: Rect::inset saturates instead of underflowing ─────────────────────

#[test]
fn inset_saturates_and_can_empty() {
    let rect = Rect {
        x: 0,
        y: 0,
        w: 2,
        h: 5,
    };
    // Over-insetting the left edge saturates width to 0 rather than
    // underflowing/panicking.
    let inset = rect.inset(0, 0, 0, 5);
    assert_eq!(inset.w, 0);
    assert_eq!(inset.x, 5);
    assert!(inset.is_empty());

    // A normal inset on all sides shrinks as expected and stays non-empty.
    let rect2 = Rect {
        x: 1,
        y: 1,
        w: 10,
        h: 10,
    };
    let inset2 = rect2.inset(1, 1, 1, 1);
    assert_eq!(
        inset2,
        Rect {
            x: 2,
            y: 2,
            w: 8,
            h: 8,
        }
    );
    assert!(!inset2.is_empty());
}

// ─── Test: fresh grid is all spaces with default style ───────────────────────

#[test]
fn new_grid_is_spaces() {
    let grid = CellGrid::new(5, 2);
    assert_eq!(grid.width(), 5);
    assert_eq!(grid.height(), 2);
    for y in 0..2 {
        for x in 0..5 {
            let cell = grid.get(x, y).unwrap();
            assert_eq!(cell.ch, ' ');
            assert_eq!(cell.style, CellStyle::default());
        }
    }
    assert!(grid.get(5, 0).is_none());
    assert!(grid.get(0, 2).is_none());
}

// ─── Test: put outside clip is silently ignored ───────────────────────────────

#[test]
fn put_outside_clip_is_ignored() {
    let mut grid = CellGrid::new(5, 5);
    let clip = Rect {
        x: 1,
        y: 1,
        w: 2,
        h: 2,
    };
    {
        let mut canvas = Canvas::new(&mut grid, clip);
        canvas.put(5, 5, 'X', CellStyle::default()); // far outside
        canvas.put(2, 0, 'Y', CellStyle::default()); // x == clip.w: outside
        canvas.put(0, 2, 'Z', CellStyle::default()); // y == clip.h: outside
    }
    for y in 0..5 {
        for x in 0..5 {
            assert_eq!(grid.get(x, y).unwrap().ch, ' ');
        }
    }
}

// ─── Test: put_str stops at the clip edge and reports cells consumed ─────────

#[test]
fn put_str_stops_at_clip_edge_and_returns_consumed() {
    let mut grid = CellGrid::new(10, 1);
    let clip = Rect {
        x: 0,
        y: 0,
        w: 5,
        h: 1,
    };
    let consumed = {
        let mut canvas = Canvas::new(&mut grid, clip);
        canvas.put_str(0, 0, "hello world", CellStyle::default())
    };
    assert_eq!(consumed, 5);
    let row = grid.row_cells(0);
    assert_eq!(row[0].ch, 'h');
    assert_eq!(row[1].ch, 'e');
    assert_eq!(row[2].ch, 'l');
    assert_eq!(row[3].ch, 'l');
    assert_eq!(row[4].ch, 'o');
    // Nothing past the clip's right edge was touched.
    assert_eq!(row[5].ch, ' ');
}

// ─── Test: wide chars occupy two cells; the continuation is skipped in ANSI ──

#[test]
fn wide_char_takes_two_cells_and_continuation_is_skipped_in_ansi() {
    let mut grid = CellGrid::new(4, 1);
    let clip = Rect {
        x: 0,
        y: 0,
        w: 4,
        h: 1,
    };
    {
        let mut canvas = Canvas::new(&mut grid, clip);
        canvas.put(0, 0, '中', CellStyle::default());
    }
    let row = grid.row_cells(0);
    assert_eq!(row[0].ch, '中');
    assert_eq!(row[1].ch, '\0');
    assert_eq!(row[2].ch, ' ');
    assert_eq!(row[3].ch, ' ');

    let rows = grid.to_ansi_rows();
    assert_eq!(color::strip_ansi(&rows[0]), "中  ");
    assert_eq!(color::visible_width(&rows[0]), 4);
}

// ─── Test: a wide char that doesn't fit before the clip edge becomes a space ──

#[test]
fn wide_char_at_edge_becomes_space() {
    let mut grid = CellGrid::new(3, 1);
    let clip = Rect {
        x: 0,
        y: 0,
        w: 3,
        h: 1,
    };
    {
        let mut canvas = Canvas::new(&mut grid, clip);
        // Only one cell (x = 2) remains before the clip's right edge (w = 3).
        canvas.put(2, 0, '中', CellStyle::default());
    }
    let row = grid.row_cells(0);
    assert_eq!(row[2].ch, ' ');
}

// ─── Test: overwriting half of a wide char clears the other half ─────────────

#[test]
fn overwriting_half_of_wide_char_clears_other_half() {
    // Overwriting the first half clears the dangling continuation.
    let mut grid = CellGrid::new(4, 1);
    let clip = Rect {
        x: 0,
        y: 0,
        w: 4,
        h: 1,
    };
    {
        let mut canvas = Canvas::new(&mut grid, clip);
        canvas.put(0, 0, '中', CellStyle::default());
        canvas.put(0, 0, 'a', CellStyle::default());
    }
    let row = grid.row_cells(0);
    assert_eq!(row[0].ch, 'a');
    assert_eq!(row[1].ch, ' ');

    // Overwriting the second half (the continuation) clears the first half.
    let mut grid2 = CellGrid::new(4, 1);
    {
        let mut canvas = Canvas::new(&mut grid2, clip);
        canvas.put(0, 0, '中', CellStyle::default());
        canvas.put(1, 0, 'b', CellStyle::default());
    }
    let row2 = grid2.row_cells(0);
    assert_eq!(row2[0].ch, ' ');
    assert_eq!(row2[1].ch, 'b');
}

// ─── Test: a sub-canvas is clipped to both its rect and the parent's clip ────

#[test]
fn sub_canvas_is_clipped_to_both() {
    let mut grid = CellGrid::new(10, 10);
    let clip = Rect {
        x: 2,
        y: 2,
        w: 4,
        h: 4,
    }; // covers absolute x:2..6, y:2..6
    {
        let mut canvas = Canvas::new(&mut grid, clip);

        // Requested sub-rect (clip-relative) is far bigger than what remains.
        let mut sub = canvas.sub(Rect {
            x: 2,
            y: 2,
            w: 10,
            h: 10,
        });
        // Absolute origin (4,4); parent's clip only extends to x:6, y:6.
        assert_eq!(sub.width(), 2);
        assert_eq!(sub.height(), 2);

        sub.put(0, 0, 'Z', CellStyle::default());
    }

    assert_eq!(grid.get(4, 4).unwrap().ch, 'Z');
    // Outside the sub-canvas's effective clip, nothing changed.
    assert_eq!(grid.get(6, 4).unwrap().ch, ' ');
    assert_eq!(grid.get(5, 5).unwrap().ch, ' ');
}

// ─── Test: bg: None keeps the existing bg; other fields always replace ───────

#[test]
fn put_with_no_bg_keeps_existing_bg() {
    let mut grid = CellGrid::new(3, 1);
    let clip = Rect {
        x: 0,
        y: 0,
        w: 3,
        h: 1,
    };
    let bg = Rgb(10, 20, 30);
    {
        let mut canvas = Canvas::new(&mut grid, clip);
        canvas.put(
            0,
            0,
            'a',
            CellStyle {
                bg: Some(bg),
                ..Default::default()
            },
        );
        // bg: None here must NOT clear the existing bg.
        canvas.put(
            0,
            0,
            'b',
            CellStyle {
                fg: Some(Rgb(1, 2, 3)),
                ..Default::default()
            },
        );

        // fg/bold/dim/italic/underline are always replaced, even to their
        // zero value, unlike bg.
        canvas.put(
            1,
            0,
            'x',
            CellStyle {
                bold: true,
                fg: Some(Rgb(5, 5, 5)),
                ..Default::default()
            },
        );
        canvas.put(1, 0, 'y', CellStyle::default());
    }

    let cell0 = grid.get(0, 0).unwrap();
    assert_eq!(cell0.ch, 'b');
    assert_eq!(cell0.style.bg, Some(bg));
    assert_eq!(cell0.style.fg, Some(Rgb(1, 2, 3)));

    let cell1 = grid.get(1, 0).unwrap();
    assert_eq!(cell1.ch, 'y');
    assert_eq!(cell1.style, CellStyle::default());
}

// ─── Test: fill replaces bg unconditionally ───────────────────────────────────

#[test]
fn fill_replaces_bg() {
    let mut grid = CellGrid::new(3, 1);
    let clip = Rect {
        x: 0,
        y: 0,
        w: 3,
        h: 1,
    };
    {
        let mut canvas = Canvas::new(&mut grid, clip);
        canvas.put(
            0,
            0,
            'x',
            CellStyle {
                bg: Some(Rgb(1, 1, 1)),
                ..Default::default()
            },
        );
        canvas.fill(
            ' ',
            CellStyle {
                bg: None,
                ..Default::default()
            },
        );
    }
    for x in 0..3 {
        let cell = grid.get(x, 0).unwrap();
        assert_eq!(cell.ch, ' ');
        assert_eq!(cell.style.bg, None);
    }
}

// ─── Test: put_str skips control characters without consuming a cell ─────────
//
// The plan's parenthetical claiming this yields "abc" is wrong (see task
// report); the BEHAVIOUR text is authoritative: put_str only skips control
// characters — it is not an ANSI parser. `\x1b`, `[`, `3`, `1`, `m` are all
// individually printable except `\x1b` itself, and `\t` is also control.
// So "a\x1b[31mb\tc" writes "a[31mbc" (7 printable chars, 7 cells).

#[test]
fn put_str_skips_control_chars_without_consuming_cells() {
    let mut grid = CellGrid::new(10, 1);
    let clip = Rect {
        x: 0,
        y: 0,
        w: 10,
        h: 1,
    };
    let consumed = {
        let mut canvas = Canvas::new(&mut grid, clip);
        canvas.put_str(0, 0, "a\x1b[31mb\tc", CellStyle::default())
    };
    assert_eq!(consumed, 7);
    let row = grid.row_cells(0);
    let text: String = row.iter().take(consumed).map(|c| c.ch).collect();
    assert_eq!(text, "a[31mbc");
    assert_eq!(row[7].ch, ' '); // untouched past what was written
}

// ─── Test: ANSI emission coalesces runs of identical style into one SGR ──────

#[test]
fn ansi_rows_coalesce_runs() {
    let mut grid = CellGrid::new(3, 1);
    let clip = Rect {
        x: 0,
        y: 0,
        w: 3,
        h: 1,
    };
    let style = CellStyle {
        fg: Some(Rgb(255, 0, 0)),
        ..Default::default()
    };
    {
        let mut canvas = Canvas::new(&mut grid, clip);
        canvas.put_str(0, 0, "abc", style);
    }
    let rows = grid.to_ansi_rows();
    let row = &rows[0];
    assert_eq!(row.matches("38;2;255;0;0").count(), 1);
    assert_eq!(color::strip_ansi(row), "abc");
}

// ─── Test: a row ends with a reset only when it emitted any styling ──────────

#[test]
fn ansi_row_ends_with_reset_only_when_styled() {
    let grid = CellGrid::new(3, 1);
    let rows = grid.to_ansi_rows();
    assert!(!rows[0].contains('\x1b'));

    let mut grid2 = CellGrid::new(3, 1);
    let clip = Rect {
        x: 0,
        y: 0,
        w: 3,
        h: 1,
    };
    {
        let mut canvas = Canvas::new(&mut grid2, clip);
        canvas.put(
            0,
            0,
            'a',
            CellStyle {
                bold: true,
                ..Default::default()
            },
        );
    }
    let rows2 = grid2.to_ansi_rows();
    assert!(rows2[0].ends_with("\x1b[0m"));
}

// ─── Test: an emitted row's visible width always equals the grid width ───────

#[test]
fn ansi_row_visible_width_equals_grid_width() {
    let mut grid = CellGrid::new(6, 1);
    let clip = Rect {
        x: 0,
        y: 0,
        w: 6,
        h: 1,
    };
    {
        let mut canvas = Canvas::new(&mut grid, clip);
        canvas.put_str(
            0,
            0,
            "a中b",
            CellStyle {
                fg: Some(Rgb(1, 2, 3)),
                ..Default::default()
            },
        );
    }
    let rows = grid.to_ansi_rows();
    assert_eq!(color::visible_width(&rows[0]), 6);
}

// ─── Test: a clip wider than the grid reports its nominal size, drops
//     off-grid writes, and stays fast to fill ─────────────────────────────

#[test]
fn clip_wider_than_grid_reports_nominal_width_and_drops_offgrid_writes() {
    let mut grid = CellGrid::new(5, 1);
    // A clip whose nominal width dwarfs the grid — the shape `Canvas::new`
    // produces for a `flex-shrink: 0` node whose solved rect overflows a
    // too-narrow terminal (Task 14's golden-test fix to `Canvas::new`, and
    // the fast-path fix to `Canvas::fill`). `usize::MAX / 2` doubles as a
    // pin on that fast path: if `fill` ever regressed to iterating the
    // nominal width again, this test would hang instead of quietly passing.
    let huge = usize::MAX / 2;
    let clip = Rect {
        x: 2,
        y: 0,
        w: huge,
        h: 1,
    };

    {
        let mut canvas = Canvas::new(&mut grid, clip);

        // width()/height() report the node's true nominal size, not
        // clamped to the grid — a widget measures its own layout against
        // this, even when most of the rect is off-grid.
        assert_eq!(canvas.width(), huge);
        assert_eq!(canvas.height(), 1);

        // An in-grid write lands: clip-relative x=0 is abs_x = clip.x + 0
        // = 2, inside the 5-wide grid.
        canvas.put(0, 0, 'A', CellStyle::default());

        // An out-of-grid write (abs_x = clip.x + 100 = 102, past the
        // grid's 5 columns) is silently dropped — no panic, no
        // out-of-bounds access.
        canvas.put(100, 0, 'B', CellStyle::default());
    }
    assert_eq!(grid.get(2, 0).unwrap().ch, 'A', "the in-grid write landed");
    for x in 0..5 {
        assert_ne!(
            grid.get(x, 0).unwrap().ch,
            'B',
            "the off-grid write never landed"
        );
    }

    // fill() over the oversized clip completes immediately (bounded to the
    // visible portion, not `huge` no-op iterations) and only touches what's
    // actually on the grid: columns 0-1 are left of the clip and untouched,
    // columns 2-4 are inside it and filled.
    {
        let mut canvas = Canvas::new(&mut grid, clip);
        canvas.fill('x', CellStyle::default());
    }
    for x in 0..2 {
        assert_eq!(
            grid.get(x, 0).unwrap().ch,
            ' ',
            "cell {x} is left of the clip and should be untouched"
        );
    }
    for x in 2..5 {
        assert_eq!(grid.get(x, 0).unwrap().ch, 'x', "cell {x} should be filled");
    }
}
