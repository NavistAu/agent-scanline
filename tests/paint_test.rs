// Task 8: painting a solved StyledTree into a CellGrid (src/paint.rs).

use std::collections::HashMap;

use claude_scanline::color::{Rgb, visible_width};
use claude_scanline::grid::{Canvas, CellGrid, CellStyle, Rect};
use claude_scanline::layout::solve;
use claude_scanline::markup::parse_layout;
use claude_scanline::paint::paint;
use claude_scanline::style::cascade::{ContainerWidths, StyledTree, compute};
use claude_scanline::style::parse::parse_stylesheet;
use claude_scanline::widgets::{Avail, PaintCtx, Size2, Widget, WidgetMap};

fn root_widths(w: usize) -> ContainerWidths {
    let mut m = HashMap::new();
    m.insert(0, w);
    m
}

fn build_tree(html: &str, css: &str) -> StyledTree {
    let root = parse_layout(html).unwrap();
    let sheet = parse_stylesheet(css).unwrap();
    compute(&root, &sheet, &[], &root_widths(9999))
        .unwrap()
        .tree
}

/// Builds, solves and paints `html` into a grid `grid_w`x`grid_h`, solving at
/// `root_width`. Returns the tree, solved layout and painted grid.
fn render(
    html: &str,
    root_width: usize,
    grid_w: usize,
    grid_h: usize,
    widgets: &WidgetMap,
) -> (StyledTree, CellGrid) {
    let tree = build_tree(html, "");
    let solved = solve(&tree, widgets, root_width).unwrap();
    let mut grid = CellGrid::new(grid_w, grid_h);
    paint(&tree, &solved, widgets, &mut grid);
    (tree, grid)
}

// ─── Test: background fills the border-box rect ───────────────────────────

#[test]
fn background_fills_border_box() {
    let html = r#"<statusline><box style="width: 5; height: 2; background-color: red"></box></statusline>"#;
    let (_tree, grid) = render(html, 5, 5, 2, &WidgetMap::new());
    for y in 0..2 {
        for x in 0..5 {
            let cell = grid.get(x, y).unwrap();
            assert_eq!(cell.ch, ' ');
            assert_eq!(cell.style.bg, Some(Rgb(0xff, 0x00, 0x00)));
        }
    }
}

// ─── Test: solid border draws all four sides + corners ────────────────────

#[test]
fn solid_border_all_sides_with_corners() {
    let html = r#"<statusline><box style="width: 5; height: 3; border: 1; border-color: blue"></box></statusline>"#;
    let (_tree, grid) = render(html, 5, 5, 3, &WidgetMap::new());
    let top: Vec<char> = grid.row_cells(0).iter().map(|c| c.ch).collect();
    assert_eq!(top, vec!['┌', '─', '─', '─', '┐']);
    let mid: Vec<char> = grid.row_cells(1).iter().map(|c| c.ch).collect();
    assert_eq!(mid, vec!['│', ' ', ' ', ' ', '│']);
    let bottom: Vec<char> = grid.row_cells(2).iter().map(|c| c.ch).collect();
    assert_eq!(bottom, vec!['└', '─', '─', '─', '┘']);
    for cell in grid.row_cells(0) {
        assert_eq!(cell.style.fg, Some(Rgb(0x00, 0x00, 0xff)));
    }
}

// ─── Test: accent style left border glyph ──────────────────────────────────

#[test]
fn accent_left_border_glyph() {
    let html = r#"<statusline><box style="width: 4; height: 2; border-left: 1; border-style: accent; border-color: green"></box></statusline>"#;
    let (_tree, grid) = render(html, 4, 4, 2, &WidgetMap::new());
    for y in 0..2 {
        let cell = grid.get(0, y).unwrap();
        assert_eq!(cell.ch, '▐');
        assert_eq!(cell.style.fg, Some(Rgb(0x00, 0x80, 0x00)));
    }
    // No border on the other sides.
    for y in 0..2 {
        for x in 1..4 {
            assert_eq!(grid.get(x, y).unwrap().ch, ' ');
        }
    }
}

// ─── Test: text-align left/center/right ────────────────────────────────────

#[test]
fn text_left_center_right() {
    let html = r#"<statusline>
        <text style="width: 10; text-align: left">hi</text>
        <text style="width: 10; text-align: center">hi</text>
        <text style="width: 10; text-align: right">hi</text>
    </statusline>"#;
    let (_tree, grid) = render(html, 10, 10, 3, &WidgetMap::new());

    let row0: String = grid.row_cells(0).iter().map(|c| c.ch).collect();
    assert_eq!(row0, "hi        ");

    // center: (10-2)/2 = 4
    assert_eq!(grid.get(4, 1).unwrap().ch, 'h');
    assert_eq!(grid.get(5, 1).unwrap().ch, 'i');

    // right: 10-2 = 8
    assert_eq!(grid.get(8, 2).unwrap().ch, 'h');
    assert_eq!(grid.get(9, 2).unwrap().ch, 'i');
}

// ─── Test: text truncates with ellipsis when it doesn't fit ────────────────

#[test]
fn text_truncates_and_ellipsis() {
    let html = r#"<statusline><text style="width: 5; text-overflow: ellipsis">hello world</text></statusline>"#;
    let (_tree, grid) = render(html, 5, 5, 1, &WidgetMap::new());
    let row: String = grid.row_cells(0).iter().map(|c| c.ch).collect();
    assert_eq!(row, "hell…");
}

// ─── Test: text style comes from PaintProps ────────────────────────────────

#[test]
fn text_style_from_paint_props() {
    let html = r#"<statusline><text style="color: red; background-color: blue; font-weight: bold; font-style: italic; text-decoration: underline">hi</text></statusline>"#;
    let (_tree, grid) = render(html, 5, 5, 1, &WidgetMap::new());
    let cell = grid.get(0, 0).unwrap();
    assert_eq!(cell.ch, 'h');
    assert_eq!(cell.style.fg, Some(Rgb(0xff, 0x00, 0x00)));
    assert_eq!(cell.style.bg, Some(Rgb(0x00, 0x00, 0xff)));
    assert!(cell.style.bold);
    assert!(cell.style.italic);
    assert!(cell.style.underline);
    assert!(!cell.style.dim);
}

// ─── Test: text and border over a parent background keep that background ──

#[test]
fn text_and_border_over_parent_background_keep_it() {
    let html = r#"<statusline><box style="width: 8; height: 3; background-color: red; border: 1">
        <text>hi</text>
    </box></statusline>"#;
    let (_tree, grid) = render(html, 8, 8, 3, &WidgetMap::new());

    // Border corner keeps the parent's red background.
    let corner = grid.get(0, 0).unwrap();
    assert_eq!(corner.ch, '┌');
    assert_eq!(corner.style.bg, Some(Rgb(0xff, 0x00, 0x00)));

    // Text (content row 1, inset by the 1-cell border) keeps it too.
    let text_cell = grid.get(1, 1).unwrap();
    assert_eq!(text_cell.ch, 'h');
    assert_eq!(text_cell.style.bg, Some(Rgb(0xff, 0x00, 0x00)));
}

// ─── Test: a widget's writes are clipped to its content rect ──────────────

struct OverflowWidget;

impl Widget for OverflowWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        Size2 { w: 5, h: 1 }
    }
    fn paint(&self, canvas: &mut Canvas, _ctx: &PaintCtx) {
        let long: String = "X".repeat(100);
        canvas.put_str(0, 0, &long, CellStyle::default());
    }
}

#[test]
fn widget_paint_is_clipped_to_content_rect() {
    let html = r#"<statusline><box style="width: 10; height: 3; border: 1"><widget src="w" style="width: 8"></widget></box></statusline>"#;
    let tree = build_tree(html, "");
    // 0=statusline, 1=box, 2=widget
    let mut widgets: WidgetMap = HashMap::new();
    widgets.insert(2, Box::new(OverflowWidget) as Box<dyn Widget>);
    let solved = solve(&tree, &widgets, 10).unwrap();
    assert_eq!(
        solved.content[1],
        Rect {
            x: 1,
            y: 1,
            w: 8,
            h: 1
        }
    );
    assert_eq!(
        solved.content[2],
        Rect {
            x: 1,
            y: 1,
            w: 8,
            h: 1
        }
    );

    let mut grid = CellGrid::new(20, 5);
    let stats = paint(&tree, &solved, &widgets, &mut grid);

    // Content row: cols 1..9 are 'X', nothing outside that (border cell at
    // x=9 and x=0 still border glyphs; everything past the grid's box is
    // untouched).
    for x in 1..9 {
        assert_eq!(grid.get(x, 1).unwrap().ch, 'X', "x={x}");
    }
    assert_eq!(grid.get(9, 1).unwrap().ch, '│');
    assert_eq!(grid.get(0, 1).unwrap().ch, '│');
    for x in 10..20 {
        assert_eq!(grid.get(x, 1).unwrap().ch, ' ', "x={x}");
    }

    assert_eq!(*stats.cells.get(&2).unwrap(), 8);
}

// ─── Test: a child's background paints over its parent's ──────────────────

#[test]
fn child_background_overrides_parent() {
    let html = r#"<statusline><box style="width: 10; height: 3; background-color: red">
        <box style="width: 4; height: 1; background-color: blue"></box>
    </box></statusline>"#;
    let (_tree, grid) = render(html, 10, 10, 3, &WidgetMap::new());

    for x in 0..4 {
        assert_eq!(
            grid.get(x, 0).unwrap().style.bg,
            Some(Rgb(0x00, 0x00, 0xff))
        );
    }
    for x in 4..10 {
        assert_eq!(
            grid.get(x, 0).unwrap().style.bg,
            Some(Rgb(0xff, 0x00, 0x00))
        );
    }
    for x in 0..10 {
        assert_eq!(
            grid.get(x, 1).unwrap().style.bg,
            Some(Rgb(0xff, 0x00, 0x00))
        );
    }
}

// ─── Test: a zero-sized-but-visible box still paints its children ─────────

#[test]
fn zero_sized_box_still_paints_its_children() {
    // The box collapses to width:0/height:0 (rect == Rect::default()), but
    // its text child (flex-shrink: 0, so it keeps its intrinsic size instead
    // of shrinking into the collapsed container; align-items: flex-start so
    // it isn't cross-axis stretched to that 0 height either) still solves to
    // a real, nonzero rect and must still be painted.
    let html = r#"<statusline><box style="width: 0; height: 0; align-items: flex-start">
        <text style="flex-shrink: 0">hi</text>
    </box></statusline>"#;
    let tree = build_tree(html, "");
    let widgets = WidgetMap::new();
    let solved = solve(&tree, &widgets, 20).unwrap();
    // 0=statusline, 1=box, 2=text
    assert_eq!(solved.rects[1], Rect::default());
    assert_ne!(solved.rects[2], Rect::default());

    let mut grid = CellGrid::new(20, 1);
    paint(&tree, &solved, &widgets, &mut grid);
    assert_eq!(grid.get(0, 0).unwrap().ch, 'h');
    assert_eq!(grid.get(1, 0).unwrap().ch, 'i');
}

// ─── Test: ellipsis truncation blanks a wide char it would split ──────────

#[test]
fn ellipsis_with_wide_chars_blanks_a_split_char() {
    let html = r#"<statusline><text style="width: 6; text-overflow: ellipsis">中中中中</text></statusline>"#;
    let (_tree, grid) = render(html, 6, 6, 1, &WidgetMap::new());
    let chars: Vec<char> = grid.row_cells(0).iter().map(|c| c.ch).collect();
    assert_eq!(chars, vec!['中', '\0', '中', '\0', ' ', '…']);

    let rows = grid.to_ansi_rows();
    assert_eq!(visible_width(&rows[0]), 6);
}

// ─── Test: a box taller than its grid doesn't panic; only what fits paints ─

#[test]
fn box_taller_than_grid_paints_only_the_visible_row() {
    // `height: 1` plus all four borders solves to a real rect height of 2
    // (border top + border bottom rows; content collapses to 0) — never 1,
    // so top and bottom border rows never land on the same absolute row
    // through any real solve. This test instead grids a physically shorter
    // canvas (1 row) than the box's own solved rect (2 rows), the vertical
    // analogue of a `flex-shrink: 0` row overflowing a too-narrow terminal
    // horizontally (Task 14's golden-test fix to `Canvas::new`): the box's
    // own canvas sees its true, un-clamped height, so the bottom border row
    // (absolute y=1) is real work that lands outside the physical grid and
    // is silently dropped by `Canvas::place`'s grid-bounds check — not a
    // top/bottom collision, and not a panic. Top wins here simply because
    // it's the only border row inside the grid; `solid_border_all_sides_
    // with_corners` above already covers the normal, uncramped case where
    // both corners are visible and distinct.
    let html = r#"<statusline><box style="width: 4; height: 1; border: 1"></box></statusline>"#;
    let (_tree, grid) = render(html, 4, 4, 1, &WidgetMap::new());
    let row: String = grid.row_cells(0).iter().map(|c| c.ch).collect();
    assert_eq!(row, "┌──┐");
}
