//! The `Widget` trait: the contract between a widget implementation and the
//! layout/paint engine. [`Widget::measure`] sizes a widget during taffy's
//! solve (`layout::solve`, Task 7); [`Widget::paint`] draws it into its
//! solved rect. This module defines the trait, the small value types it
//! trades in, the map that looks a widget instance up by node index, and
//! [`native`], the registry that builds the built-in widgets from a `src`
//! string and a [`ScanlineValues`] snapshot.

use std::collections::HashMap;

use crate::config::ColorConfig;
use crate::grid::Canvas;
use crate::style::cascade::PaintProps;
use crate::values::ScanlineValues;

pub mod api_status;
pub mod bar;
pub mod context;
pub mod git;
pub mod messages;
pub mod rate;
pub mod renderable;
pub mod session_bar;
pub mod template;
pub mod vim_mode;
pub mod workspace;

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

/// Widget instances for the nodes that have one, by styled-tree node index.
/// Text nodes are measured/painted by the engine itself; a `Widget` node's
/// entry (if any) is a box `render.rs` moved here out of
/// [`crate::bind::Bound`] — a node `bind::bind` couldn't resolve (a
/// [`crate::bind::Resolution::Miss`]) has no entry and measures as
/// zero-size.
pub type WidgetMap = HashMap<usize, Box<dyn Widget>>;

/// Builds the native widget instance for a `<widget src="...">` node, or
/// `None` for an unrecognized `src`. Each widget holds a clone of the slice
/// of `values` it needs.
pub fn native(src: &str, values: &ScanlineValues) -> Option<Box<dyn Widget>> {
    match src {
        "scanline.context" => Some(Box::new(context::ContextWidget {
            context: values.context.clone(),
            model: values.model.clone(),
            session: values.session.clone(),
            now: values.now,
        })),
        "scanline.context_bar" => Some(Box::new(context::ContextBarWidget {
            context: values.context.clone(),
        })),
        "scanline.model" => Some(Box::new(context::ModelWidget {
            model: values.model.clone(),
            session: values.session.clone(),
            now: values.now,
        })),
        "scanline.rate" => Some(Box::new(rate::RateWidget {
            rate: values.rate.clone(),
            now: values.now,
        })),
        "scanline.rate_5h" => Some(Box::new(rate::Rate5hWidget {
            rate: values.rate.clone(),
            now: values.now,
        })),
        "scanline.rate_7d" => Some(Box::new(rate::Rate7dWidget {
            rate: values.rate.clone(),
            now: values.now,
        })),
        "scanline.git" => Some(Box::new(git::GitWidget {
            git: values.git.clone(),
        })),
        "scanline.git_changes" => Some(Box::new(git::GitChangesWidget {
            git: values.git.clone(),
        })),
        "scanline.git_branch" => Some(Box::new(git::GitBranchWidget {
            git: values.git.clone(),
        })),
        "scanline.workspace" => Some(Box::new(workspace::WorkspaceWidget {
            workspace: values.workspace.clone(),
            now: values.now,
        })),
        "scanline.claude_changes" => Some(Box::new(workspace::ClaudeChangesWidget {
            workspace: values.workspace.clone(),
            now: values.now,
        })),
        "scanline.cwd" => Some(Box::new(workspace::CwdWidget {
            workspace: values.workspace.clone(),
        })),
        "scanline.api_status" => Some(Box::new(api_status::ApiStatusAggregateWidget {
            components: values.api_status.components.clone(),
            incidents: values.api_status.incidents.clone(),
            now: values.now,
        })),
        "scanline.api_sparkline" => Some(Box::new(api_status::ApiSparklineWidget {
            incidents: values.api_status.incidents.clone(),
            now: values.now,
        })),
        // TODO(Task 5): rename this arm's src to "scanline.api_status" once
        // `ApiStatusAggregateWidget` (and the arm above) is deleted.
        "scanline.api_status_row" => Some(Box::new(api_status::ApiStatusWidget {
            components: values.api_status.components.clone(),
        })),
        "scanline.vim_mode" => Some(Box::new(vim_mode::VimModeWidget {
            mode: values.vim_mode.clone(),
            overage: values.rate.overage,
        })),
        "scanline.messages" => Some(Box::new(messages::MessagesWidget {
            messages: values.messages.clone(),
        })),
        "scanline.session_bar" => Some(Box::new(session_bar::SessionBarWidget {
            color: values.session.color,
        })),
        _ => None,
    }
}
