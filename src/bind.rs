//! Resolves every `<widget>` source and renders every `<text>` template —
//! everything that must happen *before* the cascade even runs (spec §3, §6
//! "Binding"). The cascade (`style::cascade::compute`) needs to know which
//! widgets collapsed to `display: none` (spec §3 "Collapses").
//!
//! [`bind`] is the entry point; [`Binder`] is the trait a caller implements
//! to answer where widget data comes from. [`NativeBinder`] reproduces plan
//! 1's behaviour exactly (natives only, `<text>` always literal) so plan 1's
//! tests stay valid unchanged; [`CombBinder`] resolves everything through
//! beachcomber ([`Templates`]).

use crate::ansi;
use crate::comb::Lookup;
use crate::markup::{MarkupError, Node, NodeKind};
use crate::style::parse::{DeclTarget, Declaration};
use crate::style::value::Property;
use crate::template::{self, Templates};
use crate::values::ScanlineValues;
use crate::widgets::deferred::DeferredWidget;
use crate::widgets::renderable::RenderableWidget;
use crate::widgets::template::TemplateWidget;
use crate::widgets::{self, Widget};

// ─── WidgetKind / Origin ────────────────────────────────────────────────────

/// Which of the three renderers (spec §5) a resolved widget uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetKind {
    Native,
    Template,
    Renderable,
}

/// Where a resolved (or missed) widget's value came from — the two words
/// spec §7's debug line uses for `source=`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// From comb — a template, or a provider's data.
    Comb,
    /// A native, rendered from in-memory values, never comb.
    Fallback,
}

// ─── Resolution ──────────────────────────────────────────────────────────

/// One resolved widget: its renderer, provenance, and (for a provider's
/// data) the `min_width` default it declared for itself.
pub struct ResolvedWidget {
    pub kind: WidgetKind,
    pub origin: Origin,
    pub lookup: Lookup,
    /// What comb holds at a `src` that resolved to a native anyway — recorded
    /// only when [`crate::debug::is_enabled`], since nothing but the debug
    /// line reads it. `None` for every non-native widget, and for a native
    /// resolved by [`NativeBinder`], which never touches comb at all.
    pub probe: Option<Lookup>,
    pub min_width: Option<u32>,
    pub widget: Box<dyn Widget>,
}

/// A [`Binder::resolve`] answer for one `<widget src="...">`. `Miss` still
/// carries `origin` for the debug line's `source=` field — see `render.rs`'s
/// per-widget line.
pub enum Resolution {
    Found(ResolvedWidget),
    /// A widget with a template: it draws at its solved width, which the
    /// solve has not produced yet, so the node binds `placeholder` now and
    /// `render::render` resolves `src` between the final solve and paint,
    /// via [`Binder::resolve_deferred`].
    Deferred {
        src: String,
        /// What measures this node until the post-solve pass replaces it —
        /// [`crate::widgets::deferred::DeferredWidget`], which delegates to
        /// the native of the same `src` so the solve sizes the node exactly
        /// as it would have natively. The binder supplies it because only
        /// the binder knows how to build a native.
        placeholder: Box<dyn Widget>,
    },
    Miss {
        origin: Origin,
        lookup: Lookup,
    },
}

/// [`ResolvedWidget`] minus the widget box: the slot-indexed metadata
/// [`Bound::into_parts`] hands to `render.rs` for its per-widget debug
/// line, once the box itself has moved into the `WidgetMap`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidgetMeta {
    pub kind: WidgetKind,
    pub origin: Origin,
    pub lookup: Lookup,
    /// See [`ResolvedWidget::probe`].
    pub probe: Option<Lookup>,
    pub min_width: Option<u32>,
}

// ─── Binder ──────────────────────────────────────────────────────────────

/// Everything [`bind`] needs from outside the markup tree.
pub trait Binder {
    /// Resolves one `<widget src="...">`. `line`/`col` are the node's
    /// position, threaded through for an implementation that positions an
    /// error at the offending `layout.html` node — the same shape a broken
    /// `<text>` template surfaces as. A widget template's failure is not
    /// such an error: it warns and falls back to the native (or a collapse).
    fn resolve(&mut self, src: &str, line: u32, col: u32) -> Result<Resolution, MarkupError>;
    /// Draws a node that [`Self::resolve`] answered
    /// [`Resolution::Deferred`] for, at `width` (its solved *content*
    /// width). Called once per deferred node by `render::render`, after the
    /// final solve and before paint.
    ///
    /// On a failure this goes straight to the native
    /// ([`DeferredOutcome::Fallback`]), never the comb-data ladder — that
    /// ladder's answer is content-sized, the shape that cannot honour a
    /// width this node has already been solved for.
    ///
    /// Defaulted to a fallback with nothing behind it: only a binder that
    /// actually returns [`Resolution::Deferred`] ever has this called.
    fn resolve_deferred(
        &mut self,
        _src: &str,
        _width: usize,
        _line: u32,
        _col: u32,
    ) -> Result<DeferredOutcome, MarkupError> {
        Ok(DeferredOutcome::Fallback(None))
    }
    /// Renders `template` — already known to be a template, not literal
    /// text, per [`template::is_template`] — to its final text.
    fn render_text(&mut self, template: &str) -> Result<String, String>;
}

/// The provider segment scanline publishes its own values under, and which
/// [`CombBinder::resolve`]'s data ladder therefore never reads back — see
/// the comment there.
const SCANLINE_PROVIDER: &str = "scanline";

/// One collapsed (missed) widget's debug info: `(node index, src, origin,
/// lookup)` — see [`Bound::misses`].
pub type MissRecord = (usize, String, Origin, Lookup);

/// One deferred widget: `(node index, src)` — see [`Bound::deferred`].
/// Node-indexed on the same contract as [`Bound::misses`].
pub type DeferredRecord = (usize, String);

/// What [`Binder::resolve_deferred`] produced for one deferred node. The two
/// arms are distinguished so `render.rs`'s per-widget debug line can say
/// `source=deferred-fallback` instead of reporting the bind-time
/// `comb-hit`/placeholder measure that no longer describes what was painted.
pub enum DeferredOutcome {
    /// The template drew at the solved width (possibly nothing: a template
    /// that renders blank shows nothing, never the native).
    Evaluated(Box<dyn Widget>),
    /// The template failed: the widget here is the native for the same
    /// `src`, or `None` when there is none — in which case the placeholder
    /// stays and paints nothing.
    Fallback(Option<Box<dyn Widget>>),
}

// ─── Bound ───────────────────────────────────────────────────────────────

/// The result of one [`bind`] pass.
pub struct Bound {
    /// Every resolved widget, indexed by the [`Node::slot`] `bind` assigned
    /// it.
    pub widgets: Vec<ResolvedWidget>,
    /// Every collapsed (missed) widget's debug info: `(node index, src,
    /// origin, lookup)`. The node index is that node's preorder position in
    /// the tree — the same indexing `style::cascade::compute` assigns when
    /// it next walks this tree. Keyed by node index, not `src`, because the
    /// same missing `src` may legally appear on several nodes.
    pub misses: Vec<MissRecord>,
    /// Every deferred widget, node-indexed on the same contract as
    /// [`Self::misses`]. Each one already holds a placeholder in `widgets`
    /// (so it measures and lays out); `render::render` replaces that entry
    /// after the final solve.
    pub deferred: Vec<DeferredRecord>,
}

/// [`Bound::into_parts`]'s split: the widget boxes (slot-indexed), their
/// metadata (slot-indexed), the miss records and the deferred records (both
/// node-indexed).
pub type BoundParts = (
    Vec<Option<Box<dyn Widget>>>,
    Vec<WidgetMeta>,
    Vec<MissRecord>,
    Vec<DeferredRecord>,
);

impl Bound {
    /// Splits the widget boxes — slot-indexed, `Option` so each can be
    /// moved out exactly once while `render.rs` builds its node-indexed
    /// `WidgetMap` — from the slot-indexed metadata the debug line reads.
    pub fn into_parts(self) -> BoundParts {
        let mut boxes = Vec::with_capacity(self.widgets.len());
        let mut metas = Vec::with_capacity(self.widgets.len());
        for w in self.widgets {
            metas.push(WidgetMeta {
                kind: w.kind,
                origin: w.origin,
                lookup: w.lookup,
                probe: w.probe,
                min_width: w.min_width,
            });
            boxes.push(Some(w.widget));
        }
        (boxes, metas, self.misses, self.deferred)
    }
}

// ─── bind ────────────────────────────────────────────────────────────────

/// Per-pass state threaded through the recursive tree walk.
struct BindCtx<'a> {
    binder: &'a mut dyn Binder,
    widgets: Vec<ResolvedWidget>,
    misses: Vec<MissRecord>,
    deferred: Vec<DeferredRecord>,
    /// Preorder node-index counter — see [`Bound::misses`]'s doc for why
    /// this must match the index `style::cascade::compute` will later
    /// assign to the same tree.
    node_index: usize,
}

/// Walks `root` in pre-order, resolving every `<widget>` and rendering every
/// `<text>` template in place.
pub fn bind(root: &mut Node, binder: &mut dyn Binder) -> Result<Bound, MarkupError> {
    let mut ctx = BindCtx {
        binder,
        widgets: Vec::new(),
        misses: Vec::new(),
        deferred: Vec::new(),
        node_index: 0,
    };
    bind_node(root, &mut ctx)?;
    Ok(Bound {
        widgets: ctx.widgets,
        misses: ctx.misses,
        deferred: ctx.deferred,
    })
}

fn bind_node(node: &mut Node, ctx: &mut BindCtx) -> Result<(), MarkupError> {
    let this_index = ctx.node_index;
    ctx.node_index += 1;

    match node.kind {
        NodeKind::Text => bind_text(node, ctx)?,
        NodeKind::Widget => bind_widget(node, this_index, ctx)?,
        NodeKind::Statusline | NodeKind::Row | NodeKind::Box => {}
    }

    for child in &mut node.children {
        bind_node(child, ctx)?;
    }
    Ok(())
}

/// A template `<text>` body is rendered in place; a broken template is a
/// broken config and must be visible as a positioned [`MarkupError`], not
/// silently swallowed.
fn bind_text(node: &mut Node, ctx: &mut BindCtx) -> Result<(), MarkupError> {
    let text = node.text.as_deref().unwrap_or("");
    if !template::is_template(text) {
        return Ok(());
    }
    match ctx.binder.render_text(text) {
        Ok(rendered) => {
            node.text = Some(rendered);
            Ok(())
        }
        Err(e) => Err(MarkupError {
            line: node.line,
            col: node.col,
            message: format!("template error: {e}"),
        }),
    }
}

/// Resolve one `<widget>`'s `src`.
fn bind_widget(node: &mut Node, node_index: usize, ctx: &mut BindCtx) -> Result<(), MarkupError> {
    let src = node.src.as_deref().unwrap_or("").to_string();
    match ctx.binder.resolve(&src, node.line, node.col)? {
        Resolution::Found(resolved) => {
            let min_width = resolved.min_width;
            let slot = ctx.widgets.len();
            ctx.widgets.push(resolved);
            node.slot = Some(slot);
            if let Some(n) = min_width {
                node.defaults.push(Declaration {
                    property: DeclTarget::Prop(Property::MinWidth),
                    raw: n.to_string(),
                    line: node.line,
                    col: node.col,
                });
            }
        }
        Resolution::Deferred { src, placeholder } => {
            // The placeholder measures as the native would, so the solve
            // sizes this node exactly as it would have natively;
            // `render::render` swaps in the drawn widget once that width
            // is known.
            let slot = ctx.widgets.len();
            ctx.widgets.push(ResolvedWidget {
                kind: WidgetKind::Renderable,
                origin: Origin::Comb,
                lookup: FRESH,
                probe: None,
                min_width: None,
                widget: placeholder,
            });
            node.slot = Some(slot);
            ctx.deferred.push((node_index, src));
        }
        Resolution::Miss { origin, lookup } => {
            node.collapsed = true;
            ctx.misses.push((node_index, src, origin, lookup));
        }
    }
    Ok(())
}

/// A widget drawn from its template now: comb's, and as fresh as can be.
const FRESH: Lookup = Lookup::Hit {
    stale: false,
    age_ms: 0,
};

// ─── NativeBinder ────────────────────────────────────────────────────────

/// Plan 1 behaviour, preserved exactly: natives only, `<text>` is always
/// rendered unchanged (no daemon, no templates).
pub struct NativeBinder<'a> {
    pub values: &'a ScanlineValues,
}

impl Binder for NativeBinder<'_> {
    fn resolve(&mut self, src: &str, _line: u32, _col: u32) -> Result<Resolution, MarkupError> {
        // Natives only: nothing here can fail, and nothing ever defers.
        Ok(match widgets::native(src, self.values) {
            Some(widget) => Resolution::Found(native(widget, None)),
            None => Resolution::Miss {
                origin: Origin::Comb,
                lookup: Lookup::Unavailable,
            },
        })
    }

    fn render_text(&mut self, template: &str) -> Result<String, String> {
        Ok(template.to_string())
    }
}

// ─── CombBinder ──────────────────────────────────────────────────────────

/// Resolves every `<widget>` through comb, in this order:
///
/// 1. **A template** — `src` has one (scanline's generated defaults, a later
///    drop-in's override, any provider's `[client.providers.<p>]`
///    template): the widget draws what `comb get src` prints
///    ([`Templates::widget`]), SGR kept. It draws at its solved width
///    (`SCANLINE_WIDTH`), deferred until the solve, when it has a native to
///    measure like or its template may read the width; otherwise it draws
///    now, its own content's size. A template that fails warns and falls
///    straight to (3), or collapses with no native.
/// 2. **A provider's data** — a `src` with no template, read raw and shaped
///    by [`resolve_value`]. Never for the `scanline` namespace (see below).
/// 3. **The native** — the Rust widget, from in-memory values: the floor,
///    not the ceiling.
/// 4. **Collapse.**
pub struct CombBinder<'a, 'b> {
    pub values: &'a ScanlineValues,
    pub templates: &'a mut Templates<'b>,
}

impl Binder for CombBinder<'_, '_> {
    fn resolve(&mut self, src: &str, _line: u32, _col: u32) -> Result<Resolution, MarkupError> {
        // ── 1. A template. A widget with a native defers whether or not its
        // template reads the width, so its node measures like the native
        // whatever it draws — the coupled column pairs
        // (`claude_changes`/`git_changes`, `cache_hit`/`cache_churn`) solve
        // to the same width only because each measures as its native does.
        if let Some(reads_width) = self.templates.reads_width(src) {
            let native = widgets::native(src, self.values);
            if native.is_some() || reads_width {
                return Ok(Resolution::Deferred {
                    src: src.to_string(),
                    placeholder: Box::new(DeferredWidget::new(native)),
                });
            }
            return Ok(match self.templates.widget(src, None) {
                Ok(value) => Resolution::Found(drawn(value.as_ref())),
                Err(e) => {
                    warn_failed(src, &e);
                    Resolution::Miss {
                        origin: Origin::Comb,
                        lookup: Lookup::Miss,
                    }
                }
            });
        }

        // ── 2. A provider's data — EXCEPT for the `scanline` namespace,
        // which (1) and (3) own by construction. scanline puts its own
        // values into comb, so a read of a `scanline.*` src is scanline's
        // own payload straight back, and a payload field that shares a
        // native's name and is a scalar (`scanline.vim_mode`) would replace
        // that native's paint with its bare text.
        let scanline_ns = src.split('.').next() == Some(SCANLINE_PROVIDER);
        let (value, lookup) = if scanline_ns {
            (None, Lookup::Miss)
        } else {
            let answer = self.templates.node(src);
            let lookup = Lookup::of(&answer);
            (answer.ok().flatten().and_then(|got| got.data), lookup)
        };
        if let Some(value) = value
            && let Resolution::Found(resolved) = resolve_value(value, Origin::Comb, lookup.clone())
        {
            return Ok(Resolution::Found(resolved));
        }

        // ── 3. The native. `source=` stays `fallback`; the debug-only
        // `comb_probe=` reports what comb held there.
        if let Some(widget) = widgets::native(src, self.values) {
            let probe = crate::debug::is_enabled().then(|| {
                if scanline_ns {
                    Lookup::of(&self.templates.node(src))
                } else {
                    lookup.clone()
                }
            });
            return Ok(Resolution::Found(native(widget, probe)));
        }

        // ── 4. Collapse.
        Ok(Resolution::Miss {
            origin: Origin::Comb,
            lookup,
        })
    }

    fn resolve_deferred(
        &mut self,
        src: &str,
        width: usize,
        _line: u32,
        _col: u32,
    ) -> Result<DeferredOutcome, MarkupError> {
        match self.templates.widget(src, Some(width)) {
            Ok(value) => Ok(DeferredOutcome::Evaluated(drawn(value.as_ref()).widget)),
            // The node was never collapsed, its rect exists, and a native
            // paints by rect — so the native can stand in.
            Err(e) => {
                warn_failed(src, &e);
                Ok(DeferredOutcome::Fallback(widgets::native(src, self.values)))
            }
        }
    }

    fn render_text(&mut self, template: &str) -> Result<String, String> {
        self.templates.text(template)
    }
}

/// What a template drew, as a coloured widget: its text parsed into cells,
/// SGR kept, a newline a space (one row).
fn drawn(value: Option<&serde_json::Value>) -> ResolvedWidget {
    let text = template::as_text(value).replace('\n', " ");
    ResolvedWidget {
        kind: WidgetKind::Renderable,
        origin: Origin::Comb,
        lookup: FRESH,
        probe: None,
        min_width: None,
        widget: Box::new(RenderableWidget {
            cells: ansi::parse_fragment(&text),
        }),
    }
}

/// The one warning a template that failed to draw logs.
fn warn_failed(src: &str, e: &libbeachcomber::resolve::ResolveError) {
    crate::debug_log!(
        "bind: widget {src} failed to resolve ({}: {e}) — falling through to the native",
        e.kind()
    );
}

/// A native, from memory, never comb.
fn native(widget: Box<dyn Widget>, probe: Option<Lookup>) -> ResolvedWidget {
    ResolvedWidget {
        kind: WidgetKind::Native,
        origin: Origin::Fallback,
        lookup: Lookup::Unavailable,
        probe,
        min_width: None,
        widget,
    }
}

/// Shapes a provider's data into a [`Resolution`], per spec §6 "Binding": a
/// bare string is always a `template` (sanitized, uncoloured text — a
/// provider that wants a coloured widget gives it a template, step 1,
/// instead); an object needs a `kind` field naming `renderable` or
/// `template` explicitly; a number or bool becomes a `template` of its JSON
/// text; an object without `kind`, or an array, is a miss.
pub fn resolve_value(value: serde_json::Value, origin: Origin, lookup: Lookup) -> Resolution {
    match value {
        serde_json::Value::String(s) => found_template(&s, origin, lookup, None),
        serde_json::Value::Object(map) => {
            let Some(kind) = map.get("kind").and_then(|v| v.as_str()) else {
                return Resolution::Miss { origin, lookup };
            };
            let min_width = match map.get("min_width") {
                None => None,
                Some(v) => match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
                    Some(n) => Some(n),
                    None => {
                        crate::debug_log!("bind: min_width present but not a valid u32: {v}");
                        None
                    }
                },
            };
            match kind {
                "renderable" => match map.get("fragment").and_then(|v| v.as_str()) {
                    Some(fragment) => found_renderable(fragment, origin, lookup, min_width),
                    None => Resolution::Miss { origin, lookup },
                },
                "template" => match map.get("text").and_then(|v| v.as_str()) {
                    Some(text) => found_template(text, origin, lookup, min_width),
                    None => Resolution::Miss { origin, lookup },
                },
                // An unrecognised `kind` is a provider declaring a renderer
                // this scanline doesn't have; miss, don't guess.
                _ => Resolution::Miss { origin, lookup },
            }
        }
        serde_json::Value::Number(_) | serde_json::Value::Bool(_) => {
            found_template(&value.to_string(), origin, lookup, None)
        }
        serde_json::Value::Null | serde_json::Value::Array(_) => {
            Resolution::Miss { origin, lookup }
        }
    }
}

fn found_renderable(
    fragment: &str,
    origin: Origin,
    lookup: Lookup,
    min_width: Option<u32>,
) -> Resolution {
    Resolution::Found(ResolvedWidget {
        kind: WidgetKind::Renderable,
        origin,
        lookup,
        probe: None,
        min_width,
        widget: Box::new(RenderableWidget {
            cells: ansi::parse_fragment(fragment),
        }),
    })
}

fn found_template(
    text: &str,
    origin: Origin,
    lookup: Lookup,
    min_width: Option<u32>,
) -> Resolution {
    Resolution::Found(ResolvedWidget {
        kind: WidgetKind::Template,
        origin,
        lookup,
        probe: None,
        min_width,
        widget: Box::new(TemplateWidget::new(text)),
    })
}
