//! The `scanline.session_bar` primitive: a full-height accent bar in the
//! session colour. Reproduces `paint::paint_border`'s left-border accent
//! path (`border-left: 1; border-style: accent`, today's
//! `src/defaults/style.css` root rule) as a standalone widget — Task 5
//! swaps the `<statusline>` root's border for this widget, so the two must
//! paint cell-for-cell identical.
//!
//! With vim mode on, the bar is two columns and its shape carries the mode,
//! its colour still the session's. Opposite wedges side by side meet along
//! the column boundary as one thick diagonal stroke, so INSERT is `◥◣` over
//! `◢◤`, a solid `>`; VISUAL and VISUAL LINE swap the rows for `<`. NORMAL
//! is `▐▍`, a 7/8-cell bar straddling the boundary: the chevron's stroke is
//! a cell wide across but about 0.9 of one at right angles, on cells twice
//! as tall as wide, and 7/8 is the nearest block width to that.

use crate::color::Rgb;
use crate::grid::{Canvas, CellStyle};
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// `paint::paint_border`'s `left_ch` for `BorderStyle::Accent` — U+2590
/// RIGHT HALF BLOCK. Pinned by `accent_left_border_glyph` in
/// `tests/paint_test.rs`; must match exactly.
const ACCENT_GLYPH: char = '▐';

pub struct SessionBarWidget {
    pub color: Rgb,
    /// Claude Code's `vim.mode`; `None` when vim mode is off.
    pub vim_mode: Option<String>,
}

/// NORMAL's two cells: U+2590 RIGHT HALF BLOCK and U+258D LEFT THREE
/// EIGHTHS BLOCK, a 7/8-cell bar on the column boundary.
const NORMAL_BAR: &str = "▐▍";
const STROKE_DOWN: &str = "◥◣"; // a thick `\`
const STROKE_UP: &str = "◢◤"; // a thick `/`

impl SessionBarWidget {
    /// Row `y` of a vim-mode bar `h` rows tall, as its two cells' glyphs.
    fn row(&self, y: usize, h: usize) -> &'static str {
        let upper = y < h / 2;
        match self.vim_mode.as_deref() {
            // shortcut: a 1-row bar has no room for a chevron, so it stays the bar.
            _ if h < 2 => NORMAL_BAR,
            Some("INSERT") => {
                if upper {
                    STROKE_DOWN
                } else {
                    STROKE_UP
                }
            }
            Some(m) if m.starts_with("VISUAL") => {
                if upper {
                    STROKE_UP
                } else {
                    STROKE_DOWN
                }
            }
            _ => NORMAL_BAR,
        }
    }
}

impl Widget for SessionBarWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        // Deliberately one row: this widget doesn't know, and shouldn't try
        // to know, its container's height at measure time — the stylesheet
        // stretches it to the row height. `paint` fills whatever rect it's
        // actually given, not this nominal size. Two columns with vim mode
        // on, for the chevrons.
        let w = if self.vim_mode.is_some() { 2 } else { 1 };
        Size2 { w, h: 1 }
    }

    fn paint(&self, canvas: &mut Canvas, _ctx: &PaintCtx) {
        // Fills the whole solved rect regardless of height — every cell of
        // every row, in the session colour carried from `ScanlineValues` at
        // construction (not `ctx.paint.border_color`, which is how the
        // border path this widget replaces gets its colour).
        let style = CellStyle {
            fg: Some(self.color),
            ..Default::default()
        };
        if self.vim_mode.is_none() {
            canvas.fill(ACCENT_GLYPH, style);
            return;
        }
        let h = canvas.height();
        for y in 0..h {
            canvas.put_str(0, y, self.row(y, h), style);
        }
    }
}
