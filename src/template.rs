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

use crate::ansi;
use crate::comb::Source;
use libbeachcomber::eval::{self, Form};
use libbeachcomber::render::render_data;
use libbeachcomber::virtual_fields::{EvalContext, VirtualFields};
use std::collections::HashMap;
use std::convert::Infallible;

// ─── TemplateEngine ─────────────────────────────────────────────────────────

/// Evaluates value expressions and templates for `<text>` nodes.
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

        let ctx = EvalContext {
            env_vars: &self.env_vars,
            daemon_data: &daemon_data,
        };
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
