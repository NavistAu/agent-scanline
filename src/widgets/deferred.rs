//! The placeholder a widget drawn by its template at its solved width binds
//! with until the solve has given it that width.
//!
//! `bind` runs before the flexbox solve, so a widget drawn by its template
//! at its width (`CombBinder`, step 1: one with a native, or one whose
//! template reads `SCANLINE_WIDTH`) has no width to draw at yet. Its node
//! binds this instead, and it must measure *exactly* as the node would have
//! measured natively — the solve's answer becomes the `env.SCANLINE_WIDTH`
//! the template is drawn at, so any divergence silently changes what it
//! draws into.
//!
//! It therefore delegates [`Widget::measure`] to the native of the same
//! `src` whenever one exists, rather than approximating it: every widget
//! with a native and a template defers (measure like the native, draw via
//! the template), and the natives do not share one measure rule — `context_bar`/`rate_5h`/
//! `rate_7d` are `avail.width.unwrap_or(28)`, `api_sparkline` clamps to
//! 7-or-24, and the two content-sized coupled pairs — `claude_changes`/
//! `git_changes` and `cache_hit`/`cache_churn` — each measure `max(own,
//! sibling)`. That coupling is why each of them defers: a widget measuring
//! only its own drawn cells would solve its column narrower than its
//! partner's. `avail.width.unwrap_or(28)` — the bar rule — is the measure
//! for a `src` with no native behind it (another provider's template that
//! reads its width).
//!
//! It never paints: `render::render` replaces this entry in the `WidgetMap`
//! with the drawn [`crate::widgets::renderable::RenderableWidget`] between
//! the final solve and paint. The one case where it survives to paint is a
//! template that failed with no native to fall back on, where painting
//! nothing is the right answer anyway.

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
