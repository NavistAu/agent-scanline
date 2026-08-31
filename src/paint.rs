//! Painting a solved [`StyledTree`] into a [`CellGrid`] (spec §5's "Paint"
//! phase): backgrounds, borders, text and widgets, in pre-order so a child
//! always paints over its parent.
//!
//! Visibility is read off `solved.rects[i]`: a `Rect::default()` marks both
//! a `display: none` subtree (per `layout::accumulate_rects`) and the rare
//! genuinely-zero-sized-but-visible node — the two are indistinguishable
//! here, but a zero-area node paints nothing either way, so treating them
//! alike costs nothing and lets this module skip the whole node, including
//! its children, without consulting `layout.display` itself.

use std::collections::HashMap;

use crate::ansi::sanitize_text;
use crate::color::visible_width;
use crate::grid::{Canvas, CellGrid, CellStyle, Rect};
use crate::layout::Solved;
use crate::markup::NodeKind;
use crate::style::cascade::{PaintProps, StyledTree};
use crate::style::value::{BorderStyle, Edges, TextAlign};
use crate::widgets::{PaintCtx, WidgetMap};

/// Write-operation counts per widget node (see `Canvas::cells_written`) —
/// used by the debug line, not by painting itself.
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
    let mut stats = PaintStats {
        cells: HashMap::new(),
    };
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
    let rect = solved.rects[idx];
    if rect == Rect::default() {
        return;
    }
    let styled = &tree.nodes[idx];
    let paint_props = &styled.paint;

    // 1. Background.
    if let Some(bg) = paint_props.background {
        let mut canvas = Canvas::new(grid, rect);
        canvas.fill(
            ' ',
            CellStyle {
                fg: None,
                bg: Some(bg),
                bold: false,
                dim: false,
                italic: false,
                underline: false,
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
                paint_text(grid, content_rect, text, paint_props);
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
            _ => {}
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
        bg: None,
        bold: false,
        dim: false,
        italic: false,
        underline: false,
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

    if has_top {
        for x in 0..w {
            canvas.put(x, 0, top_ch, style);
        }
    }
    if has_bottom {
        for x in 0..w {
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
    // glyph" (left_ch/right_ch, already drawn above by the left/right pass,
    // but written again explicitly so the result doesn't depend on draw
    // order above).
    if has_top && has_left {
        let ch = match paint.border_style {
            BorderStyle::Solid => '┌',
            BorderStyle::Accent => left_ch,
        };
        canvas.put(0, 0, ch, style);
    }
    if has_top && has_right {
        let ch = match paint.border_style {
            BorderStyle::Solid => '┐',
            BorderStyle::Accent => right_ch,
        };
        canvas.put(w - 1, 0, ch, style);
    }
    if has_bottom && has_left {
        let ch = match paint.border_style {
            BorderStyle::Solid => '└',
            BorderStyle::Accent => left_ch,
        };
        canvas.put(0, h - 1, ch, style);
    }
    if has_bottom && has_right {
        let ch = match paint.border_style {
            BorderStyle::Solid => '┘',
            BorderStyle::Accent => right_ch,
        };
        canvas.put(w - 1, h - 1, ch, style);
    }
}

// ─── Text ───────────────────────────────────────────────────────────────

/// Places `text`'s sanitized form on `content_rect`'s first row, per
/// `paint.text_align`, clipped at the content width — with truncation plus a
/// trailing `…` when `paint.ellipsis` is set and the text doesn't fit.
fn paint_text(grid: &mut CellGrid, content_rect: Rect, text: &str, paint: &PaintProps) {
    let sanitized = sanitize_text(text);
    let style = CellStyle {
        fg: paint.color,
        bg: paint.background,
        bold: paint.bold,
        dim: false,
        italic: paint.italic,
        underline: paint.underline,
    };

    let mut canvas = Canvas::new(grid, content_rect);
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
