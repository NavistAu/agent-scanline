//! Resolves every `<widget>` source and renders every `<text>` template —
//! everything that must happen *before* the cascade even runs (spec §3, §6
//! "Binding"). The cascade (`style::cascade::compute`) needs to know which
//! widgets collapsed to `display: none` (spec §3 "Collapses").
//!
//! [`bind`] is the entry point; [`Binder`] is the trait a caller implements
//! to answer where widget data comes from. [`NativeBinder`] reproduces plan
//! 1's behaviour exactly (natives only, `<text>` always literal) so plan 1's
//! tests stay valid unchanged; [`CombBinder`] resolves everything through a
//! beachcomber [`Source`].

use std::collections::HashMap;

use crate::ansi;
use crate::comb::{Fetch, Source};
use crate::markup::{MarkupError, Node, NodeKind};
use crate::materialise;
use crate::style::parse::{DeclTarget, Declaration};
use crate::style::value::Property;
use crate::template::TemplateEngine;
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
    /// Fetched from comb — a virtual field, a user's hand-written
    /// `[providers.x]`, or `scanline.*` read back.
    Comb,
    /// A native, rendered from in-memory values, never comb.
    Fallback,
}

// ─── Resolution ──────────────────────────────────────────────────────────

/// One resolved widget: its renderer, provenance, and (for a plugin) the
/// `min_width` default it declared for itself.
pub struct ResolvedWidget {
    pub kind: WidgetKind,
    pub origin: Origin,
    pub fetch: Fetch,
    /// The native probe result (spec §6): what comb said about a `src` that
    /// ended up resolving to a native anyway. Since the revision moved
    /// natives to step 3, comb is asked for *every* src on the way past step
    /// 2, so this is free rather than an extra round trip — it is still only
    /// recorded when [`crate::debug::is_enabled`], since nothing but the
    /// debug line reads it. `None` for every non-native widget, and for a
    /// native resolved by [`NativeBinder`], which never touches comb at all.
    pub probe: Option<Fetch>,
    pub min_width: Option<u32>,
    pub widget: Box<dyn Widget>,
}

/// A [`Binder::resolve`] answer for one `<widget src="...">`. `Miss` still
/// carries `origin` for the debug line's `source=` field — see `render.rs`'s
/// per-widget line.
pub enum Resolution {
    Found(ResolvedWidget),
    /// A virtual field whose expression references `widget.width` (spec
    /// §3.1): there is no width to evaluate against until the solve has run,
    /// so the node binds `placeholder` now and `render::render` evaluates
    /// `(provider, field)` between the final solve and paint, via
    /// [`Binder::resolve_deferred`].
    Deferred {
        provider: String,
        field: String,
        /// What measures this node until the post-solve pass replaces it —
        /// [`crate::widgets::deferred::DeferredWidget`], which delegates to
        /// the native of the same `src` so the solve sizes the node exactly
        /// as it would have natively. The binder supplies it because only
        /// the binder knows how to build a native.
        placeholder: Box<dyn Widget>,
    },
    Miss {
        origin: Origin,
        fetch: Fetch,
    },
}

/// [`ResolvedWidget`] minus the widget box: the slot-indexed metadata
/// [`Bound::into_parts`] hands to `render.rs` for its per-widget debug
/// line, once the box itself has moved into the `WidgetMap`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidgetMeta {
    pub kind: WidgetKind,
    pub origin: Origin,
    pub fetch: Fetch,
    /// See [`ResolvedWidget::probe`].
    pub probe: Option<Fetch>,
    pub min_width: Option<u32>,
}

// ─── Binder ──────────────────────────────────────────────────────────────

/// Everything [`bind`] needs from outside the markup tree.
pub trait Binder {
    /// Resolves one `<widget src="...">`. `line`/`col` are the node's
    /// position, threaded through for an implementation that positions an
    /// error at the offending `layout.html` node — the same shape a broken
    /// `<text>` template surfaces as. A virtual-field evaluation failure is
    /// no longer such an error (operator decision 2026-09-03, replacing the
    /// old loud-failure + generated-default carve-out): every virtual field
    /// — user-authored or generated — that fails to evaluate or evaluates
    /// empty warns and falls through to the native (or a collapse), uniformly.
    fn resolve(&mut self, src: &str, line: u32, col: u32) -> Result<Resolution, MarkupError>;
    /// Evaluates a node that [`Self::resolve`] answered
    /// [`Resolution::Deferred`] for, with `width` (its solved *content*
    /// width) bound as `widget.width`. Called once per deferred node by
    /// `render::render`, after the final solve and before paint.
    ///
    /// Symmetric with [`Self::resolve`]'s own warn-and-fallback path: on a
    /// failure or an empty result, this goes straight to the native
    /// ([`DeferredOutcome::Fallback`]), never the comb-data ladder — that
    /// ladder's answer is a content-sized `template`/`renderable` built from
    /// a value fetched at *bind* time, which is exactly the shape that
    /// cannot honour a width this node has already been solved for.
    ///
    /// Defaulted to a fallback with nothing behind it: only a binder that
    /// actually returns [`Resolution::Deferred`] ever has this called.
    fn resolve_deferred(
        &mut self,
        _provider: &str,
        _field: &str,
        _width: usize,
        _line: u32,
        _col: u32,
    ) -> Result<DeferredOutcome, MarkupError> {
        Ok(DeferredOutcome::Fallback(None))
    }
    /// Renders `template` — already known to be a template, not literal
    /// text, per [`TemplateEngine::is_template`] — to its final text.
    fn render_text(&mut self, template: &str) -> Result<String, String>;
}

/// The provider segment scanline publishes its own values under, and which
/// [`CombBinder::resolve`]'s step 2 therefore never reads back — see the
/// comment there.
const SCANLINE_PROVIDER: &str = "scanline";

/// One collapsed (missed) widget's debug info: `(node index, src, origin,
/// fetch)` — see [`Bound::misses`].
pub type MissRecord = (usize, String, Origin, Fetch);

/// One width-deferred widget: `(node index, provider, field)` — see
/// [`Bound::deferred`]. Node-indexed on the same contract as
/// [`Bound::misses`].
pub type DeferredRecord = (usize, String, String);

/// What [`Binder::resolve_deferred`] produced for one deferred node. The two
/// arms are distinguished so `render.rs`'s per-widget debug line can say
/// `source=deferred-fallback` instead of reporting the bind-time
/// `comb-hit`/placeholder measure that no longer describes what was painted.
pub enum DeferredOutcome {
    /// The virtual field evaluated at the solved width, to a non-empty
    /// result.
    Evaluated(Box<dyn Widget>),
    /// The virtual field failed to evaluate or evaluated to an empty result
    /// (warn-and-fallback, operator decision 2026-09-03): the widget here is
    /// the native for the same `src`, or `None` when there is none — in
    /// which case the placeholder stays and paints nothing.
    Fallback(Option<Box<dyn Widget>>),
}

// ─── Bound ───────────────────────────────────────────────────────────────

/// The result of one [`bind`] pass.
pub struct Bound {
    /// Every resolved widget, indexed by the [`Node::slot`] `bind` assigned
    /// it.
    pub widgets: Vec<ResolvedWidget>,
    /// Every collapsed (missed) widget's debug info: `(node index, src,
    /// origin, fetch)`. The node index is that node's preorder position in
    /// the tree — the same indexing `style::cascade::compute` assigns when
    /// it next walks this tree. Keyed by node index, not `src`, because the
    /// same missing `src` may legally appear on several nodes.
    pub misses: Vec<MissRecord>,
    /// Every width-deferred widget (spec §3.1), node-indexed on the same
    /// contract as [`Self::misses`]. Each one already holds a placeholder in
    /// `widgets` (so it measures and lays out); `render::render` replaces
    /// that entry after the final solve.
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
                fetch: w.fetch,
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

/// Step 2 of the plan: a template `<text>` body is rendered in place; a
/// broken template is a broken config and must be visible as a positioned
/// [`MarkupError`], not silently swallowed.
fn bind_text(node: &mut Node, ctx: &mut BindCtx) -> Result<(), MarkupError> {
    let text = node.text.as_deref().unwrap_or("");
    if !TemplateEngine::is_template(text) {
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

/// Step 3 of the plan: resolve one `<widget>`'s `src`. Fallible since the
/// revision: spec §3.1 makes a user-authored virtual field that fails to
/// evaluate a positioned load error, not a silent collapse.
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
        Resolution::Deferred {
            provider,
            field,
            placeholder,
        } => {
            // The placeholder measures as the native would, so the solve
            // sizes this node exactly as it would have natively;
            // `render::render` swaps in the evaluated widget once that width
            // is known.
            let slot = ctx.widgets.len();
            ctx.widgets.push(ResolvedWidget {
                kind: WidgetKind::Renderable,
                origin: Origin::Comb,
                fetch: Fetch::Hit {
                    stale: false,
                    age_ms: 0,
                },
                probe: None,
                min_width: None,
                widget: placeholder,
            });
            node.slot = Some(slot);
            ctx.deferred.push((node_index, provider, field));
        }
        Resolution::Miss { origin, fetch } => {
            node.collapsed = true;
            ctx.misses.push((node_index, src, origin, fetch));
        }
    }
    Ok(())
}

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
            Some(widget) => Resolution::Found(ResolvedWidget {
                kind: WidgetKind::Native,
                origin: Origin::Fallback,
                fetch: Fetch::Unavailable,
                probe: None,
                min_width: None,
                widget,
            }),
            None => Resolution::Miss {
                origin: Origin::Comb,
                fetch: Fetch::Unavailable,
            },
        })
    }

    fn render_text(&mut self, template: &str) -> Result<String, String> {
        Ok(template.to_string())
    }
}

// ─── CombBinder ──────────────────────────────────────────────────────────

/// Resolves every `<widget>` through comb, in the revision's spec §3.1
/// order: (1) a comb **virtual field** of that exact name — user `conf.d`
/// definitions layered over builtins — evaluated widget-grade, so an
/// override renders a *coloured* widget and can replace any built-in; a
/// virtual field that fails to evaluate or evaluates empty warns and falls
/// straight to (3), skipping (2) entirely (operator decision 2026-09-03 —
/// see `resolve`'s step 1 below); (2) the shipped comb-data shape ladder
/// over a daemon `get`, reached only when `src` names no virtual field at
/// all; (3) the Rust **native**, which is the floor, not the ceiling;
/// (4) collapse.
///
/// Natives moved from first check to third with the revision (divergence
/// D2): a native `src` with no virtual field and no comb data still renders
/// byte-identically, but a virtual field of the same name now wins. Step 2
/// skips the `scanline` namespace entirely — see the comment on it in
/// [`Binder::resolve`] for the hazard that closes.
pub struct CombBinder<'a> {
    pub values: &'a ScanlineValues,
    pub local: serde_json::Value,
    pub source: &'a mut dyn Source,
    pub templates: &'a TemplateEngine,
}

impl Binder for CombBinder<'_> {
    fn resolve(&mut self, src: &str, _line: u32, _col: u32) -> Result<Resolution, MarkupError> {
        // ── Step 1: virtual field (spec §3.1). Only a two-segment src has
        // an expressible virtual name — a nested provider field like
        // `p.sub.field` skips straight to step 2.
        if let Some((provider, field)) = materialise::split_virtual_key(src) {
            match self.templates.widget_defers(provider, field) {
                Some(true) => {
                    return Ok(Resolution::Deferred {
                        provider: provider.to_string(),
                        field: field.to_string(),
                        placeholder: Box::new(DeferredWidget::new(widgets::native(
                            src,
                            self.values,
                        ))),
                    });
                }
                Some(false) => {
                    if let Some(widget) = self.templates.render_widget(
                        provider,
                        field,
                        &self.local,
                        self.source,
                        &HashMap::new(),
                    ) {
                        return Ok(found_virtual(Box::new(widget)));
                    }
                    // Failed to evaluate, or evaluated empty —
                    // `render_widget` already logged the warning (uniform
                    // warn-and-fallback policy, operator decision
                    // 2026-09-03). Straight to the native, never step 2's
                    // comb-data ladder: for a `scanline.*` src that ladder is
                    // excluded below anyway, and for any other src this path
                    // was never reachable pre-revision either (a failure was
                    // always loud then).
                    return Ok(native_or_miss(src, self.values));
                }
                None => {}
            }
        }

        // ── Step 2: the shipped comb-data shape ladder — EXCEPT for the
        // `scanline` namespace, which steps 1 and 3 own by construction.
        //
        // scanline puts its own values into comb (`collect::publish_scanline`,
        // two puts per render), so a `get` for a `scanline.*` src reads
        // scanline's own payload straight back. Any payload key that happens
        // to share a native's src name *and* serialises as a scalar would
        // then win the ladder and replace that native with a plain,
        // uncoloured `TemplateWidget` of its JSON text. `scanline.vim_mode`
        // is exactly that: `Option<String>` at the payload's top level, so
        // the ladder's `Value::String` arm silently swapped the native's
        // bold, 2-row, OVERAGE-bearing paint for the bare mode word.
        // Excluding the namespace removes the whole class rather than
        // special-casing the one key that happens to collide today.
        let provider = src.split('.').next().unwrap_or("");
        let origin = Origin::Comb;
        let scanline_ns = provider == SCANLINE_PROVIDER;
        let (value, fetch) = if scanline_ns {
            (None, Fetch::Miss)
        } else {
            self.source.get(src)
        };
        if let Some(value) = value
            && let Resolution::Found(resolved) = resolve_value(value, origin, fetch.clone())
        {
            return Ok(Resolution::Found(resolved));
        }

        // ── Step 3: the native fallback. `source=` stays `fallback` (a
        // native's value came from memory, not comb); render.rs's extra
        // `comb_probe=` field reports what comb *would* have said. For a
        // non-scanline src step 2 already asked, so the probe reuses that
        // answer for free; the excluded scanline namespace never asks, so
        // there the probe is the only ask — and only when debug is on, the
        // way the pre-revision debug-only probe worked. Either way the probe
        // is debug-only and never feeds `fetch`, so turning debug on cannot
        // change what this function resolves.
        if let Some(widget) = widgets::native(src, self.values) {
            let probe = crate::debug::is_enabled().then(|| {
                if scanline_ns {
                    self.source.get(src).1
                } else {
                    fetch.clone()
                }
            });
            return Ok(Resolution::Found(ResolvedWidget {
                kind: WidgetKind::Native,
                origin: Origin::Fallback,
                fetch: Fetch::Unavailable,
                probe,
                min_width: None,
                widget,
            }));
        }

        // ── Step 4: collapse.
        Ok(Resolution::Miss { origin, fetch })
    }

    fn resolve_deferred(
        &mut self,
        provider: &str,
        field: &str,
        width: usize,
        _line: u32,
        _col: u32,
    ) -> Result<DeferredOutcome, MarkupError> {
        let mut extra = HashMap::new();
        extra.insert("widget.width".to_string(), serde_json::json!(width));
        match self
            .templates
            .render_widget(provider, field, &self.local, self.source, &extra)
        {
            Some(widget) => Ok(DeferredOutcome::Evaluated(Box::new(widget))),
            // Failed to evaluate, or evaluated empty — `render_widget`
            // already logged the warning. This node falls back to its
            // native — sound here because the node was never collapsed, its
            // rect exists, and a native paints by rect. See the trait
            // method's doc for why this skips the comb-data ladder that
            // step 1's own warn-and-fallback path skips too.
            None => Ok(DeferredOutcome::Fallback(widgets::native(
                &format!("{provider}.{field}"),
                self.values,
            ))),
        }
    }

    fn render_text(&mut self, template: &str) -> Result<String, String> {
        self.templates.render(template, &self.local, self.source)
    }
}

/// A step-1 hit: freshly evaluated from comb *config*, so `origin` is
/// [`Origin::Comb`] and `fetch` a zero-age hit — the debug line reads
/// `comb-hit`, which is what a virtual field is.
fn found_virtual(widget: Box<dyn Widget>) -> Resolution {
    Resolution::Found(ResolvedWidget {
        kind: WidgetKind::Renderable,
        origin: Origin::Comb,
        fetch: Fetch::Hit {
            stale: false,
            age_ms: 0,
        },
        probe: None,
        min_width: None,
        widget,
    })
}

/// The native fallback for `src`, or a semantic miss when there is none —
/// used by step 1's warn-and-fallback path above (`CombBinder::resolve`),
/// which per the uniform policy goes straight here without a look at step
/// 2's comb-data ladder.
fn native_or_miss(src: &str, values: &ScanlineValues) -> Resolution {
    match widgets::native(src, values) {
        Some(widget) => Resolution::Found(ResolvedWidget {
            kind: WidgetKind::Native,
            origin: Origin::Fallback,
            fetch: Fetch::Unavailable,
            probe: None,
            min_width: None,
            widget,
        }),
        None => Resolution::Miss {
            origin: Origin::Comb,
            fetch: Fetch::Miss,
        },
    }
}

/// Shapes a comb value into a [`Resolution`], per spec §6 "Binding": a bare
/// string is always a `template` (sanitized, uncoloured text — a hand-written
/// provider that wants coloured widget-grade output uses a virtual field,
/// step 1, instead); an object needs a `kind` field naming `renderable` or
/// `template` explicitly; a number or bool becomes a `template` of its JSON
/// text; `null`, an object without `kind`, or an array is a miss.
fn resolve_value(value: serde_json::Value, origin: Origin, fetch: Fetch) -> Resolution {
    match value {
        serde_json::Value::String(s) => found_template(&s, origin, fetch, None),
        serde_json::Value::Object(map) => {
            let Some(kind) = map.get("kind").and_then(|v| v.as_str()) else {
                return Resolution::Miss { origin, fetch };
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
                    Some(fragment) => found_renderable(fragment, origin, fetch, min_width),
                    None => Resolution::Miss { origin, fetch },
                },
                "template" => match map.get("text").and_then(|v| v.as_str()) {
                    Some(text) => found_template(text, origin, fetch, min_width),
                    None => Resolution::Miss { origin, fetch },
                },
                // An unrecognised `kind` is a provider declaring a renderer
                // this scanline doesn't have; miss, don't guess.
                _ => Resolution::Miss { origin, fetch },
            }
        }
        serde_json::Value::Number(_) | serde_json::Value::Bool(_) => {
            found_template(&value.to_string(), origin, fetch, None)
        }
        serde_json::Value::Null | serde_json::Value::Array(_) => Resolution::Miss { origin, fetch },
    }
}

fn found_renderable(
    fragment: &str,
    origin: Origin,
    fetch: Fetch,
    min_width: Option<u32>,
) -> Resolution {
    Resolution::Found(ResolvedWidget {
        kind: WidgetKind::Renderable,
        origin,
        fetch,
        probe: None,
        min_width,
        widget: Box::new(RenderableWidget {
            cells: ansi::parse_fragment(fragment),
        }),
    })
}

fn found_template(text: &str, origin: Origin, fetch: Fetch, min_width: Option<u32>) -> Resolution {
    Resolution::Found(ResolvedWidget {
        kind: WidgetKind::Template,
        origin,
        fetch,
        probe: None,
        min_width,
        widget: Box::new(TemplateWidget::new(text)),
    })
}
