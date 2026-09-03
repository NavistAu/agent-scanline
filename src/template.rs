//! Renders `<text>` templates through `libbeachcomber::eval` — the same one
//! expression syntax `comb eval` and `comb get -f text` use. Scanline links
//! no minijinja and does no rendering of its own; every `{{ }}` in a
//! `layout.html` `<text>` node goes through here.
//!
//! `scanline.*` refs are answered from the `local` value passed to
//! [`TemplateEngine::render`] — the same object [`crate::collect::put_payload`]
//! (or `put_payload`'s equivalent) sends to the daemon a moment earlier — so a
//! template renders identically with no daemon running (spec §3's "one
//! uniform path", deliberately refined: `scanline.*` never round-trips
//! through `source`). Every other ref is fetched from `source`.
//!
//! The whole payload is `{{ cache.scanline }}` (a `cache.P` provider ref); a
//! bare `{{ scanline }}` is not dotted, so it is not a ref at all — it
//! renders as an ordinary undefined top-level variable, i.e. empty.
//!
//! [`TemplateEngine::render_widget`] is the *widget*-grade sibling of
//! [`TemplateEngine::render`] (spec §3.1 step 1): same data pathway, but
//! exec-enabled, `widget.*` supplied by the caller instead of fetched, and
//! the result fragment-parsed rather than text-sanitised — so a virtual
//! field renders a coloured widget while a `<text>` template stays plain.

use crate::ansi;
use crate::comb::{Fetch, Source};
use crate::widgets::renderable::RenderableWidget;
use libbeachcomber::eval::{self, Form};
use libbeachcomber::render::render_data;
use libbeachcomber::virtual_fields::{EvalContext, Ref, VirtualFields};
use std::collections::HashMap;
use std::convert::Infallible;

// ─── TemplateEngine ─────────────────────────────────────────────────────────

/// Evaluates value expressions and templates for `<text>` nodes, and — via
/// [`Self::render_widget`] — the widget-grade path every `<widget src>` goes
/// through first (spec §3.1 step 1).
pub struct TemplateEngine {
    vf: VirtualFields,
    env_vars: HashMap<String, String>,
}

impl TemplateEngine {
    /// `user_virtual` overrides/extends the built-in virtual fields
    /// (`comb_config::user_virtual_fields`); `env_vars` is the environment
    /// `env.*` refs resolve against. `env_vars` is attacker-adjacent (it can
    /// carry anything the calling shell exported) and is sanitised once
    /// here, up front, the same way every daemon-fetched value is sanitised
    /// per-render in [`Self::render`] — so `{{ env.X | truncate(n) }}`
    /// counts visible characters for an env value exactly like it does for
    /// a provider field.
    pub fn new(
        user_virtual: Vec<((String, String), String)>,
        env_vars: HashMap<String, String>,
    ) -> Self {
        let env_vars = env_vars
            .into_iter()
            .map(|(k, v)| (k, ansi::sanitize_text(&v)))
            .collect();
        Self {
            vf: VirtualFields::with_config_overrides(user_virtual),
            env_vars,
        }
    }

    /// Whether `text` is a template that needs evaluation, as opposed to
    /// literal text. A `<text>` node with no `{{ }}` tags at all is literal
    /// text — never treated as a bare expression the way `comb eval` treats
    /// an untagged source.
    pub fn is_template(text: &str) -> bool {
        eval::classify(text) != Form::Expression
    }

    /// Renders `template` against `local` (the `scanline.*` data — the put
    /// payload) and `source` (every other provider).
    ///
    /// Call this only when [`Self::is_template`] is true. Literal text
    /// routed here becomes a compile error under `libbeachcomber`'s one
    /// expression syntax, which treats an untagged source as a bare
    /// expression — the caller (Task 6) is what guards the split.
    ///
    /// A ref discovery or evaluation failure is returned positioned at the
    /// `<text>` node, like a compile error; a fetch miss never errors — a
    /// statusline never aborts on a fetch.
    pub fn render(
        &self,
        template: &str,
        local: &serde_json::Value,
        source: &mut dyn Source,
    ) -> Result<String, String> {
        let refs = eval::daemon_refs(template, &self.vf)?;

        // The closure never fails (every miss is `Ok(None)`), so `E =
        // Infallible` and this `Result` is always `Ok` — the `unwrap` can't
        // panic.
        let daemon_data = eval::fetch_daemon_data::<Infallible>(&refs, |key| {
            Ok(if is_scanline_key(key) {
                scanline_local(local, key).map(sanitize_value)
            } else {
                // The `Fetch` (hit/miss/unavailable) is discarded: a
                // provider that hasn't computed this field yet and a daemon
                // that isn't running both feed the closure the same `None`,
                // so a template renders empty either way. Task 5
                // differentiates hit/miss/unavailable for status-dot
                // widgets; a template's job here is only to fill in text.
                let (value, _fetch) = source.get(key);
                value.map(sanitize_value)
            })
        })
        .unwrap();

        let ctx = EvalContext::new(&self.env_vars, &daemon_data);
        let value = eval::evaluate(template, &self.vf, &ctx)?;

        let mut text = match value {
            serde_json::Value::String(s) => s,
            other => render_data(Some(&other), "text"),
        };
        // One-row constraint: a multi-field object (`render_data`'s
        // `key=value` lines) or a multi-line `<text>` body would otherwise
        // have its newlines deleted outright by `sanitize_text` below,
        // butting adjacent lines together (`"a=1b=2"`). A newline becomes a
        // single space instead; every other control character is stripped
        // as usual.
        text = text.replace('\n', " ");
        Ok(ansi::sanitize_text(&text))
    }

    // ─── widget grade (spec §3.1 step 1) ────────────────────────────────

    /// Whether `(provider, field)` is a virtual field, and if so whether its
    /// expression references `widget.width` — i.e. whether the node must
    /// defer to the post-solve pass (spec §3.1 "Width-dependent widgets
    /// defer to post-solve"). `None` when no such virtual field exists.
    ///
    /// Detection is [`eval::discover_refs`] over *this* expression only, per
    /// the plan: a width reference reached indirectly, through another
    /// virtual field this one calls, is not detected and evaluates at bind
    /// time with `widget.width` unbound (falsy). Every generated default
    /// names `widget.width` directly.
    pub fn widget_defers(&self, provider: &str, field: &str) -> Option<bool> {
        let expr = self.vf.expression(provider, field)?;
        Some(
            eval::discover_refs(expr)
                .iter()
                .any(|r| matches!(r, Ref::Resolved(p, f) if p == "widget" && f == "width")),
        )
    }

    /// Renders the `(provider, field)` virtual field as a *widget* — spec
    /// §3.1 step 1's widget-grade eval, the coloured sibling of
    /// [`Self::render`].
    ///
    /// Shares `render`'s whole data pathway (`daemon_refs` →
    /// `fetch_daemon_data` → `evaluate`, `scanline.*` answered in-process
    /// from `local`, every other ref sanitised text-grade on the way in),
    /// and differs from it in exactly four ways:
    ///
    /// - `extra` is pre-seeded into the eval data, keyed the way daemon data
    ///   is (`"widget.width"` → a number). Every `widget.*` key is filtered
    ///   *out* of the fetch closure: `widget.*` is an eval-context binding
    ///   scanline supplies, never a daemon provider (spec §3.1's namespace
    ///   rule), so it is never forwarded.
    /// - the context is exec-enabled ([`EvalContext::with_exec`]) — the
    ///   generated defaults compose `claude-scanline render …` through
    ///   `exec()`, and a virtual field is trusted config, the same surface
    ///   `comb eval` gives a shell.
    /// - the result is parsed by [`ansi::parse_fragment`] (fragment grade:
    ///   SGR kept, everything else dropped) instead of `sanitize_text`, so a
    ///   virtual field renders a *coloured* widget.
    /// - a non-string result is coerced through
    ///   [`render_data`] first, newlines joined to spaces as in the text
    ///   path (spec §3.1 "Typed results"). No type is an error.
    ///
    /// `None` means "no widget here, fall through to the native (or a
    /// collapse when there is none)" — the uniform warn-and-fallback policy
    /// (operator decision 2026-09-03, replacing the old loud-failure +
    /// generated-default carve-out design): either `(provider, field)` names
    /// no virtual field at all (the ordinary "not overridden" case — silent,
    /// nothing went wrong), or it named one that failed to evaluate (compile
    /// error, eval error, exec failure, a daemon-unavailable ref), in which
    /// case one warning is logged (`debug_log!` — visible on stderr with
    /// `--verbose`/`debug = true`/`CLAUDE_STATUSLINE_DEBUG`) naming the src
    /// and the cause. A field that evaluates SUCCESSFULLY to an empty result
    /// is not a failure — it renders blank, no warning, no fallback (the
    /// override deliberately suppressed content). This
    /// applies uniformly to every virtual field — user-authored or
    /// scanline-generated, resolved at bind time or deferred to post-solve —
    /// there is no more positioned [`crate::markup::MarkupError`] from a
    /// widget's virtual field (a `<text>` template's failures are unchanged).
    ///
    /// [`Self::eval_widget_result`] is the raw, non-swallowing sibling this
    /// method is built on — for a caller (the equivalence-test harness) that
    /// needs to tell "no field" / "empty" / "eval error" apart instead of
    /// folding all three to `None`.
    pub fn render_widget(
        &self,
        provider: &str,
        field: &str,
        local: &serde_json::Value,
        source: &mut dyn Source,
        extra: &HashMap<String, serde_json::Value>,
    ) -> Option<RenderableWidget> {
        match self.eval_widget_result(provider, field, local, source, extra)? {
            // A successful evaluation IS the override doing its job — even to
            // empty. An override that renders blank (a clean tree, no cache
            // usage yet) means "show nothing here"; falling through to the
            // native would paint the very content the override suppressed.
            // Only an evaluation *error* warns and falls back.
            Ok(widget) => Some(widget),
            Err(e) => {
                crate::debug_log!(
                    "bind: widget {provider}.{field} failed to evaluate ({e}) — \
                     falling through to the native"
                );
                None
            }
        }
    }

    /// The evaluate-only half of [`Self::render_widget`], with the raw
    /// [`Result`] surfaced instead of collapsed into the uniform
    /// warn-and-fallback `None`. `None` — `(provider, field)` names no
    /// virtual field at all. `Some(Ok(widget))` — it evaluated (`widget.cells`
    /// may be empty). `Some(Err(msg))` — it evaluated but failed.
    ///
    /// [`Self::render_widget`] is the only production caller; this exists
    /// separately so a test harness that must fail loudly on a broken
    /// expression (`tests/generated_equivalence_test.rs` — the whole point of
    /// which is catching a regression in a generated template) isn't blind to
    /// exactly the failure it exists to catch, which folding every outcome to
    /// `None` would make it.
    pub fn eval_widget_result(
        &self,
        provider: &str,
        field: &str,
        local: &serde_json::Value,
        source: &mut dyn Source,
        extra: &HashMap<String, serde_json::Value>,
    ) -> Option<Result<RenderableWidget, String>> {
        let expr = self.vf.expression(provider, field)?;
        Some(
            self.eval_widget(expr, local, source, extra)
                .map(|cells| RenderableWidget { cells }),
        )
    }

    fn eval_widget(
        &self,
        expr: &str,
        local: &serde_json::Value,
        source: &mut dyn Source,
        extra: &HashMap<String, serde_json::Value>,
    ) -> Result<Vec<crate::grid::Cell>, String> {
        let refs = eval::daemon_refs(expr, &self.vf)?;

        // Unlike `render`'s text-grade fetch (a miss never errors — see that
        // function's doc), a widget-grade fetch distinguishes a genuine
        // `Fetch::Miss` (silently falsy, exactly as before) from
        // `Fetch::Unavailable` (no daemon, or a transport failure): an
        // outage must fail the eval rather than silently rendering blank, so
        // the uniform warn-and-fallback policy above can catch it and fall
        // back to the native (comb-model-correction plan Task 3) — a
        // daemon-down git widget must show the native's in-memory answer,
        // not nothing.
        let mut daemon_data = eval::fetch_daemon_data::<String>(&refs, |key| {
            if is_widget_key(key) {
                // Supplied by `extra` below, never fetched.
                Ok(None)
            } else if is_scanline_key(key) {
                Ok(scanline_local(local, key).map(sanitize_value))
            } else {
                let (value, fetch) = source.get(key);
                if matches!(fetch, Fetch::Unavailable) {
                    return Err(format!("{key}: daemon unavailable"));
                }
                Ok(value.map(sanitize_value))
            }
        })?;
        for (key, value) in extra {
            daemon_data.insert(key.clone(), value.clone());
        }

        let ctx = EvalContext::new(&self.env_vars, &daemon_data).with_exec();
        let value = eval::evaluate(expr, &self.vf, &ctx)?;

        let text = match value {
            serde_json::Value::String(s) => s,
            other => render_data(Some(&other), "text"),
        };
        // Same one-row constraint as the text path — see `render`.
        Ok(ansi::parse_fragment(&text.replace('\n', " ")))
    }
}

/// Whether `key` names the `widget` eval-context namespace scanline supplies
/// itself (spec §3.1: `widget.*` shadows any provider of that name and is
/// never a daemon fetch — `widget` is a reserved provider name for exactly
/// this reason).
fn is_widget_key(key: &str) -> bool {
    key == "widget" || key.starts_with("widget.")
}

/// Whether `key` (as `fetch_daemon_data` spells it — `"p"` or `"p.f"`)
/// belongs to the `scanline` provider.
fn is_scanline_key(key: &str) -> bool {
    key == "scanline" || key.starts_with("scanline.")
}

/// Answers a `"scanline"` / `"scanline.<field>"` fetch key from `local`
/// instead of `source` — `"scanline"` is the whole put payload, and
/// `"scanline.<field>"` is one top-level field of it. Deeper attribute
/// navigation (e.g. the `.used_pct` of `scanline.context.used_pct`) is not
/// part of the fetch key: `libbeachcomber` resolves it later via ordinary
/// attribute access on the fetched field's value.
fn scanline_local(local: &serde_json::Value, key: &str) -> Option<serde_json::Value> {
    match key.strip_prefix("scanline.") {
        Some(field) => local.as_object()?.get(field).cloned(),
        None => Some(local.clone()),
    }
}

/// Recursively sanitises every string in `value` (spec §5: text-grade
/// sanitisation happens before a value enters a template context, so a
/// filter like `truncate` counts visible characters, not escape bytes).
fn sanitize_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(ansi::sanitize_text(&s)),
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(sanitize_value).collect())
        }
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, sanitize_value(v)))
                .collect(),
        ),
        other => other,
    }
}
