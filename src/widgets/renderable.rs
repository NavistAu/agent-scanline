//! The `renderable` widget kind (spec §5): pre-coloured cells produced by
//! `ansi::parse_fragment` from a plugin's ANSI fragment. Plugin colour
//! survives into each [`Cell`]'s style; plugin bytes that aren't SGR never
//! do — `parse_fragment` already discarded everything but the glyphs and
//! their style. CSS still reaches in: setting `color:` on the widget node
//! strips every cell's own foreground and repaints it with the computed
//! one (spec §5 "`color:` strips and repaints").

use unicode_width::UnicodeWidthChar;

use crate::grid::{Canvas, Cell};
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

pub struct RenderableWidget {
    pub cells: Vec<Cell>,
}

impl Widget for RenderableWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let w = self
            .cells
            .iter()
            .map(|c| UnicodeWidthChar::width(c.ch).unwrap_or(0))
            .sum();
        Size2 { w, h: 1 }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let mut x = 0usize;
        for cell in &self.cells {
            let mut style = cell.style;
            if let Some(color) = ctx.paint.color {
                style.fg = Some(color);
            }
            if style.bg.is_none() {
                style.bg = ctx.paint.background;
            }
            canvas.put(x, 0, cell.ch, style);
            x += UnicodeWidthChar::width(cell.ch).unwrap_or(0);
        }
    }
}
