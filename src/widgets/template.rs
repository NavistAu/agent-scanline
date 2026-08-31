//! The `template` widget kind (spec §5): a comb virtual field rendered
//! through `libbeachcomber::eval` into plain text, styled entirely by CSS —
//! the opposite of `renderable`, which carries its own colour. The binder
//! (Task 6) constructs `text` via `ansi::sanitize_text` before handing it
//! here, so [`Widget::measure`]'s [`visible_width`] and [`Widget::paint`]'s
//! [`paint_text`] agree on exactly the same cells.

use crate::color::visible_width;
use crate::grid::Canvas;
use crate::paint::paint_text;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

pub struct TemplateWidget {
    pub text: String,
}

impl Widget for TemplateWidget {
    fn measure(&self, _avail: Avail) -> Size2 {
        Size2 {
            w: visible_width(&self.text),
            h: 1,
        }
    }

    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx) {
        paint_text(canvas, &self.text, ctx.paint);
    }
}
