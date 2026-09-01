//! The placeholder a `widget.width`-deferred node binds with (spec §3.1
//! "Width-dependent widgets defer to post-solve").
//!
//! `bind` runs before the flexbox solve, so a virtual field whose expression
//! references `widget.width` has nothing to evaluate against yet. Its node
//! binds this instead: it measures exactly like a native bar
//! (`avail.width.unwrap_or(28)` — `widgets::context::ContextBarWidget`,
//! `widgets::rate`), so the stylesheet's `width`/`min-width` rules govern the
//! solve just as they do for the native it stands in for.
//!
//! It never paints: `render::render` replaces this entry in the `WidgetMap`
//! with the evaluated [`crate::widgets::renderable::RenderableWidget`]
//! between the final solve and paint. The one case where it survives to
//! paint is the deferred-stage carve-out — a generated default that failed
//! to evaluate and has no native to fall back on — where painting nothing is
//! the right answer anyway.

use crate::grid::Canvas;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

pub struct DeferredWidget;

impl Widget for DeferredWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        Size2 {
            w: avail.width.unwrap_or(28),
            h: 1,
        }
    }

    fn paint(&self, _canvas: &mut Canvas, _ctx: &PaintCtx) {}
}
