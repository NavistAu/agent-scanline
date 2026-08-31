//! The `template` widget kind (spec §5): a comb virtual field rendered
//! through `libbeachcomber::eval` into plain text, styled entirely by CSS —
//! the opposite of `renderable`, which carries its own colour.
//! [`TemplateWidget::new`] is the *only* way to build one and sanitises
//! `text` there, at construction — the single sanitisation point — so
//! [`Widget::measure`]'s [`visible_width`] and [`Widget::paint`]'s
//! [`paint_text`] always agree on exactly the same cells. `text` is private
//! for exactly this reason: a `pub` field would let a caller (or a test)
//! construct one with unsanitised text and quietly reintroduce the
//! measure/paint disagreement `new` exists to prevent. [`TemplateWidget::text`]
//! is the read-only accessor for tests that want to inspect it.

use crate::ansi::sanitize_text;
use crate::color::visible_width;
use crate::grid::Canvas;
use crate::paint::paint_text;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

pub struct TemplateWidget {
    text: String,
}

impl TemplateWidget {
    /// The one sanitisation point: every `TemplateWidget` is built this
    /// way, whether by `bind` (Task 6) or a test.
    pub fn new(text: &str) -> Self {
        Self {
            text: sanitize_text(text),
        }
    }

    /// The sanitised text this widget paints.
    pub fn text(&self) -> &str {
        &self.text
    }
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
