//! The placeholder a `widget.width`-deferred node binds with (spec §3.1
//! "Width-dependent widgets defer to post-solve").
//!
//! `bind` runs before the flexbox solve, so a virtual field whose expression
//! references `widget.width` has nothing to evaluate against yet. Its node
//! binds this instead, and it must measure *exactly* as the node would have
//! measured natively — the solve's answer becomes the `widget.width` the
//! expression is evaluated at, so any divergence silently changes what a
//! deferred override renders into.
//!
//! It therefore delegates [`Widget::measure`] to the native of the same
//! `src` whenever one exists, rather than approximating it: all twelve
//! generated defaults are width-deferred (the uniform contract — measure
//! like the native, paint via the expression), and the natives do not
//! share one measure rule — `context_bar`/`rate_5h`/`rate_7d` are
//! `avail.width.unwrap_or(28)`, `api_sparkline` clamps to 7-or-24, and the
//! two content-sized coupled pairs — `claude_changes`/`git_changes` (comb-
//! model-correction plan Task 5) and `cache_hit`/`cache_churn` (the same
//! plan's Task 4, later split into this pair) — each measure `max(own,
//! sibling)`. That cross-widget coupling is what made uniform deferral
//! necessary for layout equality in the first place — see
//! `materialise.rs`'s contract doc.
//! A virtual field may also override any src at all, including ones
//! added later. `avail.width.unwrap_or(28)` — the bar rule — remains the
//! fallback for a src with no native behind it.
//!
//! It never paints: `render::render` replaces this entry in the `WidgetMap`
//! with the evaluated [`crate::widgets::renderable::RenderableWidget`]
//! between the final solve and paint. The one case where it survives to
//! paint is a deferred-stage warn-and-fallback with no native to fall back
//! on, where painting nothing is the right answer anyway.

use crate::grid::Canvas;
use crate::widgets::{Avail, PaintCtx, Size2, Widget};

pub struct DeferredWidget {
    /// The native for this node's `src`, when there is one — see the module
    /// doc for why measure delegates to it rather than approximating it.
    native: Option<Box<dyn Widget>>,
}

impl DeferredWidget {
    pub fn new(native: Option<Box<dyn Widget>>) -> Self {
        Self { native }
    }
}

impl Widget for DeferredWidget {
    fn measure(&self, avail: Avail) -> Size2 {
        match &self.native {
            Some(native) => native.measure(avail),
            None => Size2 {
                w: avail.width.unwrap_or(28),
                h: 1,
            },
        }
    }

    fn paint(&self, _canvas: &mut Canvas, _ctx: &PaintCtx) {}
}
