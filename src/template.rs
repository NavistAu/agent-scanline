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
use crate::comb_config::SourcedVirtualField;
use crate::materialise;
use crate::widgets::renderable::RenderableWidget;
use libbeachcomber::eval::{self, Form};
use libbeachcomber::render::render_data;
use libbeachcomber::virtual_fields::{EvalContext, Ref, VirtualFields};
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::path::PathBuf;

// ─── TemplateEngine ─────────────────────────────────────────────────────────

/// Evaluates value expressions and templates for `<text>` nodes, and — via
/// [`Self::render_widget`] — the widget-grade path every `<widget src>` goes
/// through first (spec §3.1 step 1).
pub struct TemplateEngine {
    vf: VirtualFields,
    env_vars: HashMap<String, String>,
    /// The `(provider, field)` pairs whose *effective* definition came from
    /// the generated file. Half of the loud-failure carve-out (spec §3.1):
    /// the other half is byte equality against
    /// [`materialise::generated_virtual_stanza`].
    generated: HashSet<(String, String)>,
    /// The executable path the generated expressions are expected to embed —
    /// `std::env::current_exe()` in production, since that is what
    /// `materialise::resync_if_needed` writes into the file (and a moved
    /// binary is itself a regeneration trigger). Overridable via
    /// [`Self::with_exe`] so a test can pin a path without moving a binary.
    exe: PathBuf,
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
    ///
    /// No definition built this way carries provenance, so none of them is
    /// treated as a generated default — every eval failure is loud. Use
    /// [`Self::from_config`] for the real config-dir read.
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
            generated: HashSet::new(),
            exe: std::env::current_exe().unwrap_or_default(),
        }
    }

    /// [`Self::new`] from `comb_config`'s provenance-carrying reader: every
    /// definition whose winning file is exactly `generated_path` is recorded
    /// as generated, which is the provenance half of spec §3.1's loud-failure
    /// carve-out.
    ///
    /// `generated_path` is the *whole* path
    /// ([`materialise::generated_path`], or `generated_path_in` for a test's
    /// config dir), not a basename: a basename test would only be correct by
    /// coincidence of the reader currently composing from one directory, and
    /// would start accepting a user's own `10-scanline.toml` the moment that
    /// stopped being true. `None` (no resolvable config dir) means nothing
    /// is generated, so every failure is loud.
    pub fn from_config(
        user_virtual: Vec<SourcedVirtualField>,
        env_vars: HashMap<String, String>,
        generated_path: Option<PathBuf>,
    ) -> Self {
        let generated: HashSet<(String, String)> = user_virtual
            .iter()
            .filter(|(_key, (_expr, file))| Some(file) == generated_path.as_ref())
            .map(|(key, _)| key.clone())
            .collect();
        let fields = user_virtual
            .into_iter()
            .map(|(key, (expr, _file))| (key, expr))
            .collect();
        Self {
            generated,
            ..Self::new(fields, env_vars)
        }
    }

    /// Pins the executable path the carve-out's byte comparison splices into
    /// [`materialise::generated_virtual_stanza`]. Defaults to
    /// `std::env::current_exe()`.
    pub fn with_exe(mut self, exe: PathBuf) -> Self {
        self.exe = exe;
        self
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
            other => render_data(Some(&other)),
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
    /// `None` means "no widget here, fall through": either `(provider,
    /// field)` names no virtual field at all, or it named a *generated,
    /// unmodified* default that failed to evaluate — spec §3.1's carve-out,
    /// which requires both generated provenance and byte equality with
    /// [`materialise::generated_virtual_stanza`]. `Some(Err(msg))` is a
    /// user-authored definition that failed: loud, positioned by the caller.
    pub fn render_widget(
        &self,
        provider: &str,
        field: &str,
        local: &serde_json::Value,
        source: &mut dyn Source,
        extra: &HashMap<String, serde_json::Value>,
    ) -> Option<Result<RenderableWidget, String>> {
        let expr = self.vf.expression(provider, field)?.to_string();
        match self.eval_widget(&expr, local, source, extra) {
            Ok(cells) => Some(Ok(RenderableWidget { cells })),
            Err(e) if self.is_generated_default(provider, field, &expr) => {
                crate::debug_log!(
                    "bind: generated default {provider}.{field} failed to evaluate ({e}) — \
                     falling through to the native"
                );
                None
            }
            Err(e) => Some(Err(e)),
        }
    }

    /// The eval half of [`Self::render_widget`], split out so the carve-out
    /// decision sits in one place above.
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
        // spec §3.1's generated-default carve-out can catch it and fall back
        // to the native (comb-model-correction plan Task 3) — a daemon-down
        // git widget must show the native's in-memory answer, not nothing.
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
            other => render_data(Some(&other)),
        };
        // Same one-row constraint as the text path — see `render`.
        Ok(ansi::parse_fragment(&text.replace('\n', " ")))
    }

    /// Spec §3.1's carve-out predicate: provenance AND bytes. The effective
    /// definition must have come from the generated file itself *and*
    /// byte-equal the stanza this binary would generate for the same pair. A
    /// copy the user layered from their own file fails the first test even
    /// when byte-identical; an edited copy still sitting in the generated
    /// file fails the second.
    fn is_generated_default(&self, provider: &str, field: &str, expr: &str) -> bool {
        self.generated
            .contains(&(provider.to_string(), field.to_string()))
            && materialise::generated_virtual_stanza(provider, field, &self.exe).as_deref()
                == Some(expr)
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
