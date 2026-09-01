//! The `scanline.session_bar` primitive: a full-height accent bar in the
//! session colour. Reproduces `paint::paint_border`'s left-border accent
//! path (`border-left: 1; border-style: accent`, today's
//! `src/defaults/style.css` root rule) as a standalone widget — Task 5
//! swaps the `<statusline>` root's border for this widget, so the two must
//! paint cell-for-cell identical.

use crate::color::Rgb;
use crate::grid::{Canvas, CellStyle};
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// `paint::paint_border`'s `left_ch` for `BorderStyle::Accent` — U+2590
/// RIGHT HALF BLOCK. Pinned by `accent_left_border_glyph` in
/// `tests/paint_test.rs`; must match exactly.
const ACCENT_GLYPH: char = '▐';

pub struct SessionBarWidget {
    pub color: Rgb,
}

impl Widget for SessionBarWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        // Deliberately 1x1: this widget doesn't know, and shouldn't try to
        // know, its container's height at measure time — the stylesheet
        // stretches it to the row height. `paint` fills whatever rect it's
        // actually given, not this nominal size.
        Size2 { w: 1, h: 1 }
    }

    fn paint(&self, canvas: &mut Canvas, _ctx: &PaintCtx) {
        // Fills the whole solved rect regardless of height — every cell of
        // every row, in the session colour carried from `ScanlineValues` at
        // construction (not `ctx.paint.border_color`, which is how the
        // border path this widget replaces gets its colour).
        canvas.fill(
            ACCENT_GLYPH,
            CellStyle {
                fg: Some(self.color),
                ..Default::default()
            },
        );
    }
}
