use claude_scanline::ansi::{parse_fragment, parse_rows, sanitize_text};
use claude_scanline::color::Rgb;
use claude_scanline::grid::{Canvas, CellGrid, CellStyle, Rect};

// ─── Test: sanitize_text strips C0, C1, and DEL but keeps emoji ─────────────

#[test]
fn sanitize_strips_c0_c1_and_del_keeps_emoji() {
    let input = "a\x1bb\tc\nd\u{007F}e\u{0090}f😀g";
    let out = sanitize_text(input);
    assert_eq!(out, "abcdef😀g");
}

// ─── Test: fragment truecolor fg/bg + bold ──────────────────────────────────

#[test]
fn fragment_truecolor_fg_bg_bold() {
    let cells = parse_fragment("\x1b[1;38;2;10;20;30;48;2;40;50;60mX");
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].ch, 'X');
    assert!(cells[0].style.bold);
    assert_eq!(cells[0].style.fg, Some(Rgb(10, 20, 30)));
    assert_eq!(cells[0].style.bg, Some(Rgb(40, 50, 60)));
}

// ─── Test: SGR reset (0) clears everything ──────────────────────────────────

#[test]
fn fragment_reset_clears_everything() {
    let cells = parse_fragment("\x1b[1;38;2;10;20;30mX\x1b[0mY");
    assert_eq!(cells.len(), 2);
    assert!(cells[0].style.bold);
    assert_eq!(cells[0].style.fg, Some(Rgb(10, 20, 30)));
    assert_eq!(cells[1].style, CellStyle::default());
}

// ─── Test: xterm-256 cube and grey ramp mapping ─────────────────────────────

#[test]
fn fragment_256_cube_and_grey_mapping() {
    let cells = parse_fragment("\x1b[38;5;196mA");
    assert_eq!(cells[0].style.fg, Some(Rgb(0xff, 0x00, 0x00)));

    let cells = parse_fragment("\x1b[38;5;244mB");
    assert_eq!(cells[0].style.fg, Some(Rgb(0x80, 0x80, 0x80)));
}

// ─── Test: cursor moves and OSC sequences produce no cells, no style change ─

#[test]
fn fragment_discards_cursor_move_and_osc() {
    let cells = parse_fragment("\x1b[2A");
    assert_eq!(cells.len(), 0);

    let cells = parse_fragment("\x1b]0;title\x07");
    assert_eq!(cells.len(), 0);

    let cells = parse_fragment("\x1b[2J");
    assert_eq!(cells.len(), 0);

    // Sandwiched between two styled runs, the discarded sequences must not
    // alter style state.
    let cells = parse_fragment("\x1b[1mA\x1b[2AB\x1b]0;t\x07C\x1b[2JD");
    assert_eq!(cells.len(), 4);
    for c in &cells {
        assert!(c.style.bold);
    }
}

// ─── Test: nF escape sequences (e.g. `tput sgr0`'s ESC ( B) are discarded ──

#[test]
fn fragment_nf_sequence_is_discarded() {
    let cells = parse_fragment("\x1b[1mA\x1b[m\x1b(BZ");
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].ch, 'A');
    assert!(cells[0].style.bold);
    assert_eq!(cells[1].ch, 'Z');
    assert_eq!(cells[1].style, CellStyle::default());

    // Multi-intermediate nF sequence.
    let cells = parse_fragment("A\x1b%(0B");
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].ch, 'A');
    assert_eq!(cells[1].ch, 'B');

    // Truncated nF sequence at EOF is dropped silently.
    let cells = parse_fragment("A\x1b(");
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].ch, 'A');
}

// ─── Test: named 8/16-colour SGR params and their clears ───────────────────

#[test]
fn fragment_named_and_bright_colors() {
    let cells = parse_fragment("\x1b[31mA");
    assert_eq!(cells[0].style.fg, Some(Rgb(0xcd, 0x00, 0x00)));

    let cells = parse_fragment("\x1b[90mA");
    assert_eq!(cells[0].style.fg, Some(Rgb(0x7f, 0x7f, 0x7f)));

    let cells = parse_fragment("\x1b[41mA");
    assert_eq!(cells[0].style.bg, Some(Rgb(0xcd, 0x00, 0x00)));

    let cells = parse_fragment("\x1b[105mA");
    assert_eq!(cells[0].style.bg, Some(Rgb(0xff, 0x00, 0xff)));

    let cells = parse_fragment("\x1b[31;41mA\x1b[39;49mB");
    assert_eq!(cells[0].style.fg, Some(Rgb(0xcd, 0x00, 0x00)));
    assert_eq!(cells[0].style.bg, Some(Rgb(0xcd, 0x00, 0x00)));
    assert_eq!(cells[1].style.fg, None);
    assert_eq!(cells[1].style.bg, None);
}

// ─── Test: malformed/incomplete 38/48 sequences fail safe ──────────────────

#[test]
fn fragment_malformed_sgr_is_ignored() {
    for seq in ["\x1b[38mA", "\x1b[38;5mA", "\x1b[38;2;10mA"] {
        let cells = parse_fragment(seq);
        assert_eq!(cells.len(), 1, "{seq:?}");
        assert_eq!(cells[0].ch, 'A');
        assert_eq!(cells[0].style, CellStyle::default(), "{seq:?}");
    }

    let cells = parse_fragment("\x1b[38;5;300mA");
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].ch, 'A');
    assert_eq!(cells[0].style, CellStyle::default());

    let cells = parse_fragment("\x1b[38;5;300;1mA");
    assert_eq!(cells.len(), 1);
    assert!(cells[0].style.bold);
    assert_eq!(cells[0].style.fg, None);
}

// ─── Test: a truncated/malformed sequence at end of input is dropped ───────

#[test]
fn fragment_truncated_sequence_is_dropped() {
    let cells = parse_fragment("A\x1b[1;38;2;10");
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].ch, 'A');
    assert_eq!(cells[0].style, CellStyle::default());

    let cells = parse_fragment("A\x1b");
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].ch, 'A');
}

// ─── Test: grid -> ansi -> cells round-trips against row_cells ─────────────

#[test]
fn roundtrip_grid_to_ansi_to_cells() {
    let mut grid = CellGrid::new(6, 2);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: 6,
                h: 2,
            },
        );
        canvas.put_str(
            0,
            0,
            "中中Z",
            CellStyle {
                fg: Some(Rgb(1, 2, 3)),
                bg: Some(Rgb(4, 5, 6)),
                bold: true,
                dim: false,
                italic: true,
                underline: false,
            },
        );
        canvas.put_str(0, 1, "abc", CellStyle::default());
    }

    let rows = grid.to_ansi_rows();
    let parsed = parse_rows(&rows);

    for (y, parsed_row) in parsed.iter().enumerate().take(2) {
        let expected: Vec<_> = grid
            .row_cells(y)
            .iter()
            .filter(|c| c.ch != '\0')
            .copied()
            .collect();
        assert_eq!(*parsed_row, expected, "row {y} mismatch");
    }
}
