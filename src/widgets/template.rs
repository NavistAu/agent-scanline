//! The `template` widget kind (spec §5): a comb virtual field rendered
//! through `libbeachcomber::eval` into plain text, styled entirely by CSS —
//! the opposite of `renderable`, which carries its own colour.
//! [`TemplateWidget::new`] sanitises `text` once, at construction — the
//! single sanitisation point — so [`Widget::measure`]'s [`visible_width`]
//! and [`Widget::paint`]'s [`paint_text`] always agree on exactly the same
//! cells, regardless of whether the caller's text was already sanitised.
//! The `text` field stays `pub` for tests that want to construct a widget
//! directly from already-clean text.

use crate::ansi::sanitize_text;
use crate::color::visible_width;
use crate::grid::Canvas;
use crate::paint::paint_text;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

pub struct TemplateWidget {
    pub text: String,
}

impl TemplateWidget {
    /// The one sanitisation point: `bind` (Task 6) constructs every
    /// `TemplateWidget` this way.
    pub fn new(text: &str) -> Self {
        Self {
            text: sanitize_text(text),
        }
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
