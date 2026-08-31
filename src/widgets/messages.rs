//! The messages widget: up to two notification lines, yellow — ported
//! cell-for-cell from the legacy `messages` column.

use crate::color::visible_width;
use crate::grid::{Canvas, CellStyle};
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

pub struct MessagesWidget {
    pub messages: Vec<String>,
}

impl Widget for MessagesWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        let w = self
            .messages
            .iter()
            .take(2)
            .map(|m| visible_width(m))
            .max()
            .unwrap_or(0);
        Size2 { w, h: 2 }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        let style = CellStyle {
            fg: Some(ctx.palette.yellow),
            ..Default::default()
        };
        if let Some(m) = self.messages.first() {
            canvas.put_str(0, 0, m, style);
        }
        if let Some(m) = self.messages.get(1) {
            canvas.put_str(0, 1, m, style);
        }
    }
}
