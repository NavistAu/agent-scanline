//! Painting a solved [`StyledTree`] into a [`CellGrid`] (spec §5's "Paint"
//! phase): backgrounds, borders, text and widgets, in pre-order so a child
//! always paints over its parent.
//!
//! A node is skipped — itself and its whole subtree — only when its own
//! computed `display` is `None`: that's the one case `layout::accumulate_rects`
//! itself treats specially, leaving the node's (and every descendant's) rect
//! at `Rect::default()` without recursing into taffy's solved layout for
//! them. A merely zero-sized but still-visible node (e.g. `width: 0; height:
//! 0`) is *not* skipped — its children can still carry real, nonzero rects
//! (flex-shrink: 0 content overflowing a collapsed container under the
//! default `overflow: visible`), and dropping them would silently hide
//! visible content. The zero-sized node's own background/border/content
//! painting is naturally a no-op against an empty rect either way.

use std::collections::HashMap;

use crate::ansi::sanitize_text;
use crate::color::visible_width;
use crate::grid::{Canvas, CellGrid, CellStyle, Rect};
use crate::layout::Solved;
use crate::markup::NodeKind;
use crate::style::cascade::{PaintProps, StyledTree};
use crate::style::value::{BorderStyle, Display, Edges, TextAlign};
use crate::widgets::{PaintCtx, WidgetMap};

/// Write-operation counts per widget node (see `Canvas::cells_written`) —
/// used by the debug line, not by painting itself.
#[derive(Debug, Default)]
pub struct PaintStats {
    pub cells: HashMap<usize, usize>,
}

/// Paints every visible node of `tree`'s solved layout into `grid`, pre-order.
pub fn paint(
    tree: &StyledTree,
    solved: &Solved,
    widgets: &WidgetMap,
    grid: &mut CellGrid,
) -> PaintStats {
    let mut stats = PaintStats::default();
    paint_node(tree, solved, widgets, grid, 0, &mut stats);
    stats
}

fn paint_node(
    tree: &StyledTree,
    solved: &Solved,
    widgets: &WidgetMap,
    grid: &mut CellGrid,
    idx: usize,
    stats: &mut PaintStats,
) {
    let styled = &tree.nodes[idx];
    if styled.layout.display == Display::None {
        return;
    }
    let rect = solved.rects[idx];
    let paint_props = &styled.paint;

    // 1. Background.
    if let Some(bg) = paint_props.background {
        let mut canvas = Canvas::new(grid, rect);
        canvas.fill(
            ' ',
            CellStyle {
                bg: Some(bg),
                ..Default::default()
            },
        );
    }

    // 2. Border.
    paint_border(grid, rect, &styled.layout.border, paint_props);

    // 3-5. Content: text or widget.
    let content_rect = solved.content[idx];
    if !content_rect.is_empty() {
        match styled.node.kind {
            NodeKind::Text => {
                let text = styled.node.text.as_deref().unwrap_or("");
                let mut canvas = Canvas::new(grid, content_rect);
                paint_text(&mut canvas, text, paint_props);
            }
            NodeKind::Widget => {
                if let Some(widget) = widgets.get(&idx) {
                    let mut canvas = Canvas::new(grid, content_rect);
                    let palette = tree.palette(idx);
                    let ctx = PaintCtx {
                        paint: paint_props,
                        palette: &palette,
                        vars: &styled.vars,
                    };
                    widget.paint(&mut canvas, &ctx);
                    stats.cells.insert(idx, canvas.cells_written());
                }
            }
            NodeKind::Statusline | NodeKind::Row | NodeKind::Box | NodeKind::WidgetsAuto => {
                // <widgets-auto> is painted as nothing in this plan — plan 2
                // expands it into widgets before the cascade ever sees it.
            }
        }
    }

    // 6. Recurse into children (pre-order: children paint after, and thus
    // over, their parent).
    for &cidx in &styled.children {
        paint_node(tree, solved, widgets, grid, cidx, stats);
    }
}

// ─── Border ─────────────────────────────────────────────────────────────

/// Draws each side of `rect` with a border, per `border`'s widths and
/// `paint`'s style/color — through a `Canvas` clipped to `rect` itself
/// (the border-box), so a border never paints outside the node's own rect.
fn paint_border(grid: &mut CellGrid, rect: Rect, border: &Edges<u8>, paint: &PaintProps) {
    let has_top = border.top == 1;
    let has_bottom = border.bottom == 1;
    let has_left = border.left == 1;
    let has_right = border.right == 1;
    if !(has_top || has_bottom || has_left || has_right) {
        return;
    }

    let style = CellStyle {
        fg: paint.border_color.or(paint.color),
        ..Default::default()
    };

    let mut canvas = Canvas::new(grid, rect);
    let w = canvas.width();
    let h = canvas.height();
    if w == 0 || h == 0 {
        return;
    }

    let (top_ch, bottom_ch, left_ch, right_ch) = match paint.border_style {
        BorderStyle::Solid => ('─', '─', '│', '│'),
        BorderStyle::Accent => ('▄', '▀', '▐', '▌'),
    };

    // Bounded to `visible_width()`, not the nominal `w` — a border-box
    // whose rect overflows a too-narrow grid (see `Canvas::new`) would
    // otherwise walk every no-op column up to the full nominal width, same
    // rationale as `Canvas::fill`.
    let visible_w = canvas.visible_width();
    if has_top {
        for x in 0..visible_w {
            canvas.put(x, 0, top_ch, style);
        }
    }
    if has_bottom {
        for x in 0..visible_w {
            canvas.put(x, h - 1, bottom_ch, style);
        }
    }
    if has_left {
        for y in 0..h {
            canvas.put(0, y, left_ch, style);
        }
    }
    if has_right {
        for y in 0..h {
            canvas.put(w - 1, y, right_ch, style);
        }
    }

    // Corners: only where two adjacent sides are both present. Solid gets a
    // dedicated corner glyph; Accent's corner "takes the vertical side's
    // glyph" (left_ch/right_ch). Written last (top corners then bottom),
    // defensively — a degenerate rect (e.g. a border-box whose height
    // collapses to a single grid-visible row, `w`/`h` still computed from
    // the nominal, un-clamped clip) could in principle put a top and a
    // bottom corner on the same cell, and this order picks bottom in that
    // case. In practice, on this engine's own solve, no bordered box ever
    // actually lands both at row 0 — see
    // `box_taller_than_grid_paints_only_the_visible_row` in
    // tests/paint_test.rs for why a "1-row" bordered box is really 2 rows
    // with only the top one visible, not a same-row collision.
    let corner = |style_kind: BorderStyle, vertical: char, solid: char| match style_kind {
        BorderStyle::Solid => solid,
        BorderStyle::Accent => vertical,
    };
    if has_top && has_left {
        canvas.put(0, 0, corner(paint.border_style, left_ch, '┌'), style);
    }
    if has_top && has_right {
        canvas.put(w - 1, 0, corner(paint.border_style, right_ch, '┐'), style);
    }
    if has_bottom && has_left {
        canvas.put(0, h - 1, corner(paint.border_style, left_ch, '└'), style);
    }
    if has_bottom && has_right {
        canvas.put(
            w - 1,
            h - 1,
            corner(paint.border_style, right_ch, '┘'),
            style,
        );
    }
}

// ─── Text ───────────────────────────────────────────────────────────────

/// Places `text`'s sanitized form on `canvas`'s first row, per
/// `paint.text_align`, clipped at `canvas`'s width — with truncation plus a
/// trailing `…` when `paint.ellipsis` is set and the text doesn't fit.
pub(crate) fn paint_text(canvas: &mut Canvas, text: &str, paint: &PaintProps) {
    let sanitized = sanitize_text(text);
    let style = CellStyle {
        fg: paint.color,
        bg: paint.background,
        bold: paint.bold,
        italic: paint.italic,
        underline: paint.underline,
        ..Default::default()
    };

    let w = canvas.width();
    if w == 0 {
        return;
    }
    let len = visible_width(&sanitized);

    if len <= w {
        let x = match paint.text_align {
            TextAlign::Left => 0,
            TextAlign::Center => (w - len) / 2,
            TextAlign::Right => w - len,
        };
        canvas.put_str(x, 0, &sanitized, style);
        return;
    }

    if paint.ellipsis {
        {
            let mut sub = canvas.sub(Rect {
                x: 0,
                y: 0,
                w: w - 1,
                h: 1,
            });
            sub.put_str(0, 0, &sanitized, style);
        }
        canvas.put(w - 1, 0, '…', style);
    } else {
        canvas.put_str(0, 0, &sanitized, style);
    }
}
