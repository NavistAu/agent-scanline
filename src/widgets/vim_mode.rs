//! The vim_mode widget: bold mode indicator (row 0), `OVERAGE` in red when
//! rate-limited (row 1) — ported cell-for-cell from the legacy `vim_mode` column.

use crate::color::{Rgb, visible_width};
use crate::grid::{Canvas, CellStyle};
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

/// Matches the legacy `render_vim_mode`'s hardcoded overage red —
/// not `ColorConfig::red`.
const OVERAGE_RED: Rgb = Rgb(0xff, 0x22, 0x22);

pub struct VimModeWidget {
    pub mode: Option<String>,
    pub overage: bool,
}

impl Widget for VimModeWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let w = self
            .mode
            .as_deref()
            .map(visible_width)
            .unwrap_or(0)
            .max(if self.overage { 7 } else { 0 });
        Size2 { w, h: 2 }
    }

    fn paint(&self, canvas: &mut Canvas, _ctx: &PaintCtx) {
        if let Some(mode) = &self.mode {
            canvas.put_str(
                0,
                0,
                mode,
                CellStyle {
                    bold: true,
                    ..Default::default()
                },
            );
        }
        if self.overage {
            canvas.put_str(
                0,
                1,
                "OVERAGE",
                CellStyle {
                    bold: true,
                    fg: Some(OVERAGE_RED),
                    ..Default::default()
                },
            );
        }
    }
}
