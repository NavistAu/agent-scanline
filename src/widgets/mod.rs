//! The `Widget` trait: the contract between a widget implementation and the
//! layout/paint engine. [`Widget::measure`] sizes a widget during taffy's
//! solve (`layout::solve`, Task 7); [`Widget::paint`] draws it into its
//! solved rect (a later task). Concrete widgets are built in Task 11 — this
//! module only defines the trait, the small value types it trades in, and
//! the map that looks a widget instance up by node index.

use std::collections::HashMap;

use crate::config::ColorConfig;
use crate::grid::Canvas;
use crate::style::cascade::PaintProps;

/// Space available to a widget being measured along one axis. `None` means
/// max-content: size to the widget's natural content, unconstrained.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Avail {
    pub width: Option<usize>,
    pub height: Option<usize>,
}

/// A measured or solved size, in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Size2 {
    pub w: usize,
    pub h: usize,
}

/// Everything a widget's [`Widget::paint`] needs beyond its own clipped
/// [`Canvas`]: its computed paint properties, the resolved color palette,
/// and the custom-property scope visible at its node.
pub struct PaintCtx<'a> {
    pub paint: &'a PaintProps,
    pub palette: &'a ColorConfig,
    pub vars: &'a HashMap<String, String>,
}

/// One widget implementation, looked up by node index via [`WidgetMap`].
pub trait Widget {
    /// This widget's size given the space available to it. Called from the
    /// layout solve's measure closure (`layout::solve`); `avail` reflects
    /// taffy's known/available space for whichever of the node's dimensions
    /// aren't already fixed by style.
    fn measure(&self, avail: Avail) -> Size2;

    /// Paints this widget into `canvas`, which is already clipped to its
    /// solved content rect.
    fn paint(&self, canvas: &mut Canvas, ctx: &PaintCtx);
}

/// Widget instances for the nodes that have one, by node index. Text nodes
/// are measured/painted by the engine itself; `Widget` nodes get an
/// instance from the registry (Task 11) — a node with no entry here (an
/// unrecognized `src`) measures as zero-size.
pub type WidgetMap = HashMap<usize, Box<dyn Widget>>;
