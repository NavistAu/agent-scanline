//! Generates `<beachcomber config dir>/conf.d/10-scanline.toml` — the
//! legacy-flat `[providers.<name>]` stanza per discovered [`WidgetSource`]
//! (`plugins::discover`, Task 7), plus a `[providers.scanline.virtual]`
//! default expression for each of the ten row primitives (Task 8, spec
//! §3.3a) — and decides, once per render, whether that file needs
//! regenerating (spec §6 "Materialisation"). Task 9 wires `resync_if_needed`
//! in before comb is contacted, and (a fix-round extraction) builds
//! `<widgets-auto/>`'s candidate list via [`build_auto_sources`] — a pure,
//! testable function `main.rs` calls rather than inlining the loop itself.
//!
//! **Generated virtual fields**: [`generated_virtual_stanza`] is the public
//! per-primitive lookup — Task 9's carve-out byte-compares a field's
//! effective expression against it to tell a generated default apart from a
//! user override. [`split_virtual_key`] is the one src→`(provider, field)`
//! split shared by generation here, Task 9's lookup, and its carve-out
//! comparison. Every expression composes `claude-scanline render
//! bar|spark|span` (`render_cli.rs`) via beachcomber's `exec()` jinja
//! function against `scanline.*`/`scanline.theme.*` refs the engine
//! resolves in-process from the local put payload — never a daemon round
//! trip for those refs. Every one of the ten renders CELL-FOR-CELL
//! identically to the native it stands in for, which is what
//! `tests/generated_equivalence_test.rs` asserts (three fixtures × two
//! widths each, against the real binary through `exec()`, plus a
//! whole-statusline comparison of the real default layout bound through a
//! `CombBinder` against the same layout bound through a `NativeBinder`); the
//! one residual assumption is named in [`expr_model`]'s doc.
//!
//! **The generated-default contract: measure like the native, paint via the
//! expression.** All ten reference `widget.width`, so all ten take spec
//! §3.1's width-deferred path — including the four whose rendering does not
//! actually depend on the width and only carry [`SET_DEFER`] as a marker.
//! That uniformity is not tidiness, it is the correctness property. A
//! *non*-deferred generated default binds a
//! [`RenderableWidget`](crate::widgets::renderable::RenderableWidget), whose
//! `measure` is the sum of its own painted cells — and several natives
//! deliberately measure something else. `git::GitChangesWidget::measure`
//! returns `top.max(bottom)` so the git column's two rows solve to the same
//! width; a renderable measuring only row 0's own content solves narrower,
//! and the two rows misalign. Per-widget paint equality does not save you
//! there, because the divergence happens in the SOLVE, before paint. A
//! deferred node instead binds
//! [`DeferredWidget`](crate::widgets::deferred::DeferredWidget), which
//! delegates `measure` straight to the native of the same `src` — so layout
//! is native-identical by construction for every generated default, whatever
//! measure rule that native has now or grows later, and the expression owns
//! paint alone. Any future generated default must reference `widget.width`
//! for the same reason.
//!
//! **Requires beachcomber ≥ 0.9.1.** A 0.9.0 daemon's `validate_providers`
//! misclassifies this legacy-flat shape's `fields` table and
//! `[X.invalidation]` sub-table as unrecognised Phase-4 per-source blocks
//! (its `is_external_backend` check triggers on the bare top-level `command`
//! key alone) and refuses to start — for *every* provider on the machine,
//! not just this generated file's — until `10-scanline.toml` is removed.
//! Fixed upstream in beachcomber 0.9.1; verified live against both versions
//! (plan 2 Task 9's manual end-to-end).

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::cache;
use crate::comb::Source;
use crate::comb_config;
use crate::debug_log;
use crate::plugins::{self, Form, WidgetSource};

// ─── shell / toml quoting ───────────────────────────────────────────────────

/// Single-quotes `s` for use as one shell word: embedded `'` becomes
/// `'\''` (close the quote, an escaped literal quote, reopen).
pub fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Renders `s` as a TOML basic string (quotes + escapes), via `toml`'s own
/// serializer rather than hand-escaping — a stray `\` or `"` in an exec path
/// must round-trip exactly, and the serializer already knows TOML's escaping
/// rules. `toml::Value::String` can't be serialised bare (the format
/// requires a table at the document root), so it's wrapped in a one-key
/// table and the `key = ` prefix is stripped back off.
fn toml_string(s: &str) -> String {
    let mut table = toml::value::Table::new();
    table.insert("v".to_string(), toml::Value::String(s.to_string()));
    let doc = toml::to_string(&toml::Value::Table(table))
        .expect("a single string value always serialises");
    doc.strip_prefix("v = ")
        .expect("toml always serialises a single string field as `v = <value>`")
        .trim_end()
        .to_string()
}

// ─── generate ───────────────────────────────────────────────────────────────

/// Builds the whole `10-scanline.toml` text: one `[providers.<name>]`
/// stanza per source in `sources`, skipping any name the user's own
/// `config.toml` already defines as `[providers.<name>]`
/// (`comb_config::user_provider_names`) — the user's hand-written block
/// wins by omission, since conf.d's drop-in-over-config.toml precedence
/// would otherwise let the generated file override it. `ttls` supplies the
/// `invalidation.poll` value for a Complex source when known; anything
/// absent (including every Simple source) falls back to `"1s"`.
///
/// Also appends one `[providers.scanline.virtual]` block (Task 8): one
/// entry per [`GENERATED_ROW_PRIMITIVES`] name not already present in
/// `user_defined_virtual` (sourced from
/// `comb_config::user_virtual_fields_excluding`, so last run's own output
/// in `10-scanline.toml` is never mistaken for a user override — see the
/// module doc). `exe` is spliced into every generated expression as
/// `exec()`'s absolute command path.
///
/// Before returning, the whole text is round-tripped through
/// `toml::from_str` — an unparsable drop-in would block beachcomber's
/// restart gate, so scanline must never write one. A failure here means a
/// bug in this function, not bad input, so debug builds panic loudly;
/// release builds log and return an empty string (an empty conf.d file
/// generates nothing, which is safe).
pub fn generate(
    sources: &[WidgetSource],
    ttls: &HashMap<String, String>,
    user_defined: &BTreeSet<String>,
    exe: &Path,
    user_defined_virtual: &BTreeSet<(String, String)>,
) -> String {
    let mut out = String::new();
    out.push_str(
        "# Generated by claude-scanline — do not edit; override in a later drop-in (e.g. 20-mine.toml).\n",
    );

    for source in sources {
        if source.name.is_empty() {
            // Never reachable via `plugins::discover` (it now rejects an
            // empty normalised name itself) or a hardcoded literal — this
            // is a last-ditch guard so a future caller can't write
            // `[providers.]`, which isn't a valid TOML table header.
            debug_log!("materialise: skipping a widget source with an empty name");
            continue;
        }
        if user_defined.contains(&source.name) {
            debug_log!(
                "materialise: skipping provider {:?} — user's config.toml already defines [providers.{}]",
                source.name,
                source.name
            );
            continue;
        }

        // Not built with format!: `{{`/`}}` are format!'s own escape syntax
        // for a literal single brace, so `format!("... '{{ scanline.stdin
        // }}' ...")` would silently collapse the double braces beachcomber's
        // template syntax requires down to `{ scanline.stdin }` — a string
        // with zero refs, which `comb eval` then passes through as literal
        // text instead of the session JSON. Built by hand instead, where
        // `{{`/`}}` are just two brace characters.
        let mut command = String::from("comb eval '{{ scanline.stdin }}' | ");
        command.push_str(&shell_single_quote(&source.exec.to_string_lossy()));
        let output = match source.form {
            Form::Simple => "text",
            Form::Complex => "json",
        };
        // `"string"` here is declaration metadata, not the runtime type —
        // it only tells the daemon's registry which fields to route a get
        // to (see the module doc's "fields table is load-bearing" note).
        // `widgets` actually arrives as a JSON *object* (`output = "json"`
        // makes the whole stdout an object; `widgets` is one of its keys),
        // not a string — declaring it `"string"` still works today because
        // nothing validates a field's declared type against what the
        // script actually emits.
        let fields = match source.form {
            Form::Simple => r#"{ value = "string" }"#,
            Form::Complex => r#"{ widgets = "string", ttl = "string" }"#,
        };
        let poll = ttls
            .get(&source.name)
            .cloned()
            .unwrap_or_else(|| "1s".to_string());

        // `source.name` is interpolated as a bare TOML key with no
        // quoting/escaping — safe only because it's guaranteed to match
        // `[a-z0-9_]+`: every name in `sources` came either from
        // `plugins::normalise_name` (which maps to exactly that charset) or
        // a `RESERVED` literal, and the empty-name guard above rules out
        // the one normalised value that charset still permits but TOML
        // would reject as a table header.
        out.push_str(&format!(
            "\n[providers.{name}]\ncommand = {command}\noutput = \"{output}\"\nfields = {fields}\n\n  [providers.{name}.invalidation]\n  poll = {poll}\n",
            name = source.name,
            command = toml_string(&command),
            poll = toml_string(&poll),
        ));
    }

    out.push_str(&generate_virtual_block(exe, user_defined_virtual));

    if toml::from_str::<toml::Value>(&out).is_ok() {
        return out;
    }
    if cfg!(debug_assertions) {
        panic!("materialise::generate produced unparsable TOML:\n{out}");
    }
    debug_log!("materialise: generated TOML failed to round-trip — writing nothing");
    String::new()
}

/// Builds the `[providers.scanline.virtual]` block: one `field = "<expr>"`
/// line per [`GENERATED_ROW_PRIMITIVES`] entry, skipping any `(provider,
/// field)` pair already in `user_defined_virtual`. Empty (no header at all)
/// when every primitive is user-shadowed, so an all-overridden config never
/// leaves a dangling empty table behind.
fn generate_virtual_block(exe: &Path, user_defined_virtual: &BTreeSet<(String, String)>) -> String {
    let mut lines = String::new();
    for field in GENERATED_ROW_PRIMITIVES {
        if user_defined_virtual.contains(&("scanline".to_string(), field.to_string())) {
            continue;
        }
        let Some(expr) = generated_virtual_stanza("scanline", field, exe) else {
            continue;
        };
        lines.push_str(&format!("{field} = {}\n", toml_string(&expr)));
    }
    if lines.is_empty() {
        return String::new();
    }
    format!("\n[providers.scanline.virtual]\n{lines}")
}

// ─── generated virtual fields (Task 8) ──────────────────────────────────────

/// Basename of the generated conf.d file — shared between [`generated_path`],
/// the `comb_config` `_excluding` reader the skip decision uses, and Task 9's
/// carve-out provenance check (`TemplateEngine::from_config`), so none of
/// them can drift apart on what "the generated file" means.
pub const GENERATED_FILENAME: &str = "10-scanline.toml";

/// Bumped whenever any primitive's expression text below changes.
/// `resync_if_needed` compares this against the persisted value and treats a
/// mismatch as a regeneration trigger (alongside the exe path) — otherwise a
/// binary upgrade that only fixes an expression would never rewrite a
/// generated file that's already sitting on disk and unchanged by every
/// other trigger.
const GENERATOR_VERSION: u32 = 5;

/// The ten row primitives `generate` writes a default virtual field for.
/// `scanline.session_bar` is deliberately excluded (spec §3.3a): its
/// rendering is height-dependent and only `widget.width` is ever bound, so
/// its native stays the only default; a user virtual field can still
/// override it like any other src.
const GENERATED_ROW_PRIMITIVES: &[&str] = &[
    "context_bar",
    "model",
    "rate_5h",
    "rate_7d",
    "git_changes",
    "git_branch",
    "claude_changes",
    "cwd",
    "api_sparkline",
    "api_status",
];

/// First `.` splits `src` into `(provider, field)` — beachcomber virtual
/// fields are strictly two-segment pairs, so a src with more than two
/// segments (e.g. a Complex plugin's `p.widgets.clock`) or no dot at all
/// returns `None`. Shared by [`generated_virtual_stanza`] here, Task 9's
/// resolution lookup, and Task 9's carve-out comparison, so all three agree
/// on what counts as a virtual-overridable src.
pub fn split_virtual_key(src: &str) -> Option<(&str, &str)> {
    let (provider, field) = src.split_once('.')?;
    if field.contains('.') {
        None
    } else {
        Some((provider, field))
    }
}

/// A JSON string literal for `exe`'s absolute path, spliced directly into a
/// generated expression as `exec()`'s first argument. JSON string escaping
/// (`\"`, `\\`, ...) is valid minijinja double-quoted string syntax too, so
/// this round-trips exactly for any path — apostrophes included, the reason
/// `shell_single_quote` can't be reused here: these are jinja expressions in
/// TOML strings, not shell words.
fn exe_literal(exe: &Path) -> String {
    serde_json::to_string(&exe.to_string_lossy()).expect("a string always serialises")
}

// ─── expression templates ───────────────────────────────────────────────────
//
// Every primitive below is written in the **template form** of
// libbeachcomber's one expression syntax (`{%- set -%}` … `{{- exec(…) -}}`),
// not the bare-expression form the first cut used. Three reasons, each of
// them load-bearing for cell-parity with the natives:
//
//  * `{%- set -%}` names a subexpression once. The rate rows alone reuse the
//    half-widths, the pace marker and the `consistent_text_align` derivation
//    a dozen times each; spelled inline they would be an unreadable — and
//    unreviewable — kilobyte of nested ternaries.
//  * `{%- for -%}` is the only way to walk a variable-length array
//    (`api_status.components`, `api_status.incidents`). A bare expression has
//    neither loops nor call-site argument spreading, which is what forced the
//    first cut's `api_status` to index positionally (mislabelling a component
//    whenever the array was short) and left `api_sparkline` an inert
//    placeholder.
//  * MiniJinja's meta-analysis does not see through a SLICE: `discover_refs`
//    on `p.f[0:4]` returns NO refs at all, so `p.f` would never be fetched
//    and the slice would run on undefined. Binding the ref to a local first
//    (`{%- set t = p.f -%}` … `t[0:4]`) keeps discovery intact — which is
//    what makes both the agent-name shortening and the ISO-8601 timestamp
//    parsing below possible.
//
// **Canonical bare refs, with one exception.** Every ref is written bare
// (`scanline.git.branch`) so it resolves through the virtual-field layer. The
// exception is a ref whose first two segments spell the *enclosing* generated
// field's own `(provider, field)` name: `scanline.model.…` inside
// `scanline.model`, `scanline.api_status.…` inside `scanline.api_status`.
// `build_context_json` treats a `Resolved(p, f)` as virtual whenever
// `vf.is_virtual(p, f)`, so a bare self-named ref recurses into the field
// being evaluated and dies with "virtual field cycle detected" (confirmed
// live). Those two — and only those two — use the `cache.` prefix
// (`cache.scanline.model.short`), which is a `Ref::CacheField`: documented as
// the raw cached value and by design not routed through virtual fields. Both
// ends stay correct — scanline's own engine answers `cache.scanline.*`
// in-process from the put payload (`template.rs`'s `is_scanline_key`), and an
// external consumer gets the daemon's raw cached field.
//
// **Cost, and it is not small.** Each `exec()` is one process spawn per
// render. Seven primitives spawn one apiece; a rate row spawns three (left
// bar, centre label, right bar) and `api_status` one per component — so the
// default two-row layout is 13–16 spawns per render rather than the 10 the
// first cut needed. Measured on an M-series mac, release build, warm cache:
// ~145ms per render with these defaults against ~44ms with the natives.
// Most of that ~100ms is NOT spawn cost (a bare `render span` measures
// ~3.4ms): `libbeachcomber::exec::run` polls the child with a doubling
// 1ms→10ms backoff, so a ~3ms child is typically collected only on the 7ms
// tick. Reducing it is a libbeachcomber question (a shorter poll floor, or
// waiting on the pid), not one this generator can answer — but the operator
// should know the price before shipping these as the shipped defaults.

/// The deferral marker for a generated default whose own rendering does NOT
/// depend on the solved width. Six of the ten read `widget.width` for real
/// (and bind it as `w`); these four bind it and never read it, purely to
/// satisfy `TemplateEngine::widget_defers` — see the uniform-deferral
/// contract in this module's doc for why every generated default must defer,
/// measure divergence being the reason.
const SET_DEFER: &str = "{%- set _w = widget.width -%}";

/// Joins one primitive's template lines into the single-line expression that
/// goes into the TOML, splicing `exe` (already a quoted string literal) in for
/// every `@EXE@` marker.
///
/// The parts are separate `&str`s purely for readability in this file —
/// nothing is inserted between them, so the emitted expression is exactly
/// their concatenation and every tag therefore carries its own `{%-`/`-%}`
/// whitespace control. Built this way rather than with `format!` because a
/// template body is full of `{%`/`{{`, which `format!` reads as its own
/// escape syntax.
fn tmpl(parts: &[&str], exe: &str) -> String {
    parts.concat().replace("@EXE@", exe)
}

/// The three palette flags every `render bar` call forwards, so a `[colors]`
/// override reaches a generated bar exactly as it reaches the native's
/// `ColorConfig`. `context_bar` passes its own `--bar-label-fg` instead (the
/// native colours the label with the *fill* colour there, not `bar_label_fg`)
/// and so spells the other two out itself.
const BAR_PALETTE: &str = "\"--bar-empty\", th.bar_empty, \"--bar-dark-fg\", th.bar_dark_fg, \"--bar-label-fg\", th.bar_label_fg, ";

/// `usage_color` (`config::ColorConfig`) as `{%- set -%}` lines, leaving the
/// colour in `ucol`. `@P@`/`@TP@` are the usage- and time-percent variable
/// names in the enclosing template.
const SET_USAGE_COLOR: &[&str] = &[
    "{%- set rr = [[0, (100 - @TP@) / 100] | max, 1] | min -%}",
    "{%- set gb = 10 * rr -%}",
    "{%- set wb = 20 * rr -%}",
    "{%- set dv = @P@ - @TP@ -%}",
    "{%- set ucol = th.green if ((dv | abs) < gb) else ((th.orange if (dv < wb) else th.red) if (dv > 0) else (th.cyan if (dv > (0 - wb)) else th.purple)) -%}",
];

/// `format_time_remaining` (`widgets::rate`) as `{%- set -%}` lines, leaving
/// the string in `@O@ts`. `@R@` is the remaining-seconds variable name and
/// `@O@` a prefix that keeps its four scratch variables from colliding when
/// one template needs two of these.
const SET_TIME_STR: &[&str] = &[
    "{%- set @O@d = @R@ // 86400 -%}",
    "{%- set @O@h = (@R@ % 86400) // 3600 -%}",
    "{%- set @O@m = (@R@ % 3600) // 60 -%}",
    "{%- set @O@ts = (@O@d ~ \"d\" ~ @O@h ~ \"h\") if @O@d > 0 else ((@O@h ~ \"h\" ~ @O@m ~ \"m\") if @O@h > 0 else (@O@m ~ \"m\")) -%}",
];

/// `component_status_color` (`widgets::api_status`) as one `{%- set -%}`
/// line, leaving the colour in `col`. `@S@` is the status-string expression.
const SET_STATUS_COLOR: &str = "{%- set col = th.green if @S@ == \"operational\" else (th.yellow if @S@ == \"degraded_performance\" else (th.orange if @S@ == \"partial_outage\" else (th.red if @S@ == \"major_outage\" else th.green))) -%}";

/// `timeutil::parse_iso_to_unix_secs` as `{%- set -%}` lines: reads the
/// timestamp out of `@F@` on the loop item, leaving epoch seconds in `@O@e`
/// and the "was it parsable at all" flag in `@O@ok`. `@O@` is a prefix that
/// keeps the scratch variables of two parses in one loop body apart.
///
/// `@O@t` binds the timestamp to a LOCAL before any slicing — MiniJinja's
/// meta-analysis cannot see through a slice, so slicing the ref directly
/// would silently drop every ref in the whole template (see this section's
/// header). The `@O@ok` guard mirrors the native's own early `None` (a
/// missing/short/non-string value); a value that passes it but still isn't
/// numeric makes `| int` raise, which fails the field — and spec §3.1's
/// carve-out then falls the widget back to the native, which is the right
/// answer for unparsable input anyway.
const SET_PARSE_ISO: &[&str] = &[
    "{%- set @O@raw = inc.@F@ -%}",
    "{%- set @O@ok = (@O@raw is string) and ((@O@raw | length) >= 19) -%}",
    "{%- set @O@t = @O@raw if @O@ok else \"1970-01-01T00:00:00Z\" -%}",
    "{%- set @O@y = @O@t[0:4] | int -%}",
    "{%- set @O@mo = @O@t[5:7] | int -%}",
    "{%- set @O@lp = (((@O@y % 4) == 0) and ((@O@y % 100) != 0)) or ((@O@y % 400) == 0) -%}",
    "{%- set @O@dd = ((@O@y - 1970) * 365) + ((@O@y - 1969) // 4) - ((@O@y - 1901) // 100) + ((@O@y - 1601) // 400) + ([0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][@O@mo - 1]) + (1 if (@O@lp and (@O@mo > 2)) else 0) + ((@O@t[8:10] | int) - 1) -%}",
    "{%- set @O@e = (@O@dd * 86400) + ((@O@t[11:13] | int) * 3600) + ((@O@t[14:16] | int) * 60) + (@O@t[17:19] | int) -%}",
];

/// `scanline.context_bar` (width-deferred). Reproduces
/// `widgets::context::paint_context_bar` cell for cell. Two operator
/// decisions, 2026-09-02:
///
/// The label right-aligns to the BAR's right edge (`pstart`/`pend` default
/// to `right_start`/`w`) instead of the fill edge, and `--bar-label-fg` is
/// set to the *fill* colour because that is what the native paints label
/// text over the unfilled region with. The fill colour is always the
/// ordinary threshold colour (no more `exceeds_200k` coupling).
///
/// When the `!` warning marker's column (`mcol`) would fall inside that
/// default span, the label shifts left to end one cell short of the marker
/// (`pend = mcol`) instead — same `>= start && < end` span-overlap test
/// `widgets::rate::marker_collides_with_text` uses, adapted to a shift
/// rather than that function's switch to a different alignment. `mcol` is
/// the sentinel `w` when untriggered (below `CONTEXT_WARN_PCT`, 65 —
/// mirroring `widgets::context::CONTEXT_WARN_PCT`, see its doc for the
/// operator decision), matching every other generated bar's "index equal to
/// width never matches a real column" convention (see [`dual_bar`]'s doc for
/// where that convention is spelled out at length) — so `collides` needs no
/// separate "is a marker even present" guard.
///
/// `--text` is always built to exactly `w` characters (`pstart` leading
/// spaces, then `label` sliced to `span = pend - pstart` chars, then
/// trailing spaces out to `w`) — a deliberate uniform shape, not just the
/// non-colliding case's incidental one: it guarantees `render bar`'s own
/// per-column walk (`widgets::bar::paint_bar`) never runs past the end of
/// `--text` before reaching `mcol`, which matters because `paint_bar` only
/// honours `--marker` on a column it still has a `--text` character for —
/// past the end of a too-short string it silently falls back to a plain
/// `bar_empty` cell, marker included. Slicing `label` to `span` (rather than
/// splicing it in whole) reproduces the native's own truncation for a bar
/// narrower than the label: `pct_chars[i - pct_start]` is only read for
/// `i < pct_end`, so a label that would overhang `pend` loses its tail in
/// the native too, not just at the marker's own cell.
fn expr_context_bar(exe: &str) -> String {
    tmpl(
        &[
            "{%- set w = widget.width -%}",
            "{%- set c = scanline.context -%}",
            "{%- set th = scanline.theme -%}",
            "{%- set p = c.used_pct | float -%}",
            "{%- set col = th.green if p < 50 else (th.orange if p <= 80 else th.red) -%}",
            "{%- set filled = [((p / 100 * w) | round | int), w] | min -%}",
            "{%- set label = (\"%.0f\" | format(p)) ~ \"% \" -%}",
            "{%- set pl = label | length -%}",
            "{%- set mcol = ([((65.0 / 100 * w) | int), w - 1] | min) if (p >= 65 and w > 0) else w -%}",
            "{%- set right_start = [0, w - pl] | max -%}",
            "{%- set collides = (mcol >= right_start) and (mcol < w) -%}",
            "{%- set pstart = ([mcol - pl, 0] | max) if collides else right_start -%}",
            "{%- set pend = mcol if collides else w -%}",
            "{%- set lbl = label[0:(pend - pstart)] -%}",
            "{%- set text = (\" \" * pstart) ~ lbl ~ (\" \" * ([0, w - pend] | max)) -%}",
            "{{- exec(@EXE@, \"render\", \"bar\", \"--width\", w, \"--filled\", filled, \"--fill\", col, \"--bar-empty\", th.bar_empty, \"--bar-dark-fg\", th.bar_dark_fg, \"--bar-label-fg\", col, \"--text\", text, \"--marker\", mcol, \"--marker-char\", \"!\", \"--marker-fg\", th.red, timeout_ms=1000) -}}",
        ],
        exe,
    )
}

/// `scanline.model` (width-deferred). Reproduces `widgets::context::
/// paint_model_row` — BOTH of its variants: the plain model line, and the
/// per-model quota bar the first cut skipped entirely. The quota bar is what
/// makes this width-deferred; the native's own `measure` is
/// `avail.width.unwrap_or(28)`, i.e. the node is width-filling either way, so
/// deferring changes no layout (the placeholder measures through the native).
///
/// One residual assumption, inherited from the native's own doc comment: the
/// quota bar's name-field truncation is by DISPLAY width, and this template
/// computes that width as one column per character plus one extra for each of
/// the two width-2 glyphs (`⚡`, `💭`) it appends itself. A `model.short`
/// carrying some *other* wide character would truncate a column early here.
/// `paint_model_quota_bar`'s own doc names those two glyphs as the reason it
/// stopped assuming 1 char == 1 column, so this matches the code's stated
/// input domain — but it is an assumption, not a proof.
fn expr_model(exe: &str) -> String {
    let mut parts: Vec<String> = vec![
        "{%- set w = widget.width -%}".to_string(),
        "{%- set th = scanline.theme -%}".to_string(),
        "{%- set m = cache.scanline.model -%}".to_string(),
        "{%- set s = scanline.session -%}".to_string(),
        "{%- set q = m.quota -%}".to_string(),
        "{%- if q -%}".to_string(),
        // ── the quota bar ────────────────────────────────────────────────
        "{%- set ra = q.resets_at -%}".to_string(),
        "{%- set hast = not (ra is none) -%}".to_string(),
        "{%- set rem = [0, ([0, ra] | max) - scanline.now] | max if hast else 0 -%}".to_string(),
        "{%- set tp = ((604800 - ([rem, 604800] | min)) / 604800 * 100) if hast else 0 -%}"
            .to_string(),
        "{%- set p = q.pct | float -%}".to_string(),
    ];
    parts.extend(
        SET_USAGE_COLOR
            .iter()
            .map(|l| l.replace("@P@", "p").replace("@TP@", "tp")),
    );
    parts.extend(
        [
            "{%- set col = ucol if hast else (th.green if p < 50 else (th.orange if p <= 80 else th.red)) -%}",
            "{%- set filled = [((p / 100 * w) | round | int), w] | min -%}",
            "{%- set mk = [((tp / 100 * w) | round | int), ([0, w - 1] | max)] | min -%}",
            "{%- set hasmk = hast and (tp > 0) -%}",
            "{%- set ps = (\"%.0f\" | format(p)) ~ \"%\" -%}",
            "{%- set pl = ps | length -%}",
            "{%- set budget = [0, w - (pl + 3)] | max -%}",
            // Name field, truncated by display width — see the doc comment.
            "{%- set base = m.short -%}",
            "{%- set bl = base | length -%}",
            "{%- set nm = base if bl <= budget else base[0:budget] -%}",
            "{%- set nw = bl if bl <= budget else budget -%}",
            // One separator space precedes the glyph block as a whole (spec
            // 2026-09-02) — `spok` is whether that space itself fits, gating
            // both glyphs exactly as the native's char-by-char truncation
            // walk does: once one char in the (name, space, fast-glyph,
            // thinking-glyph) sequence doesn't fit, every char after it is
            // dropped too, never just skipped.
            "{%- set hg = m.fast or m.thinking -%}",
            "{%- set spok = hg and ((nw + 1) <= budget) -%}",
            "{%- set nm = (nm ~ \" \") if spok else nm -%}",
            "{%- set nw = (nw + 1) if spok else nw -%}",
            "{%- set ff = m.fast and spok and ((nw + 2) <= budget) -%}",
            "{%- set nm = (nm ~ \"\u{26a1}\") if ff else nm -%}",
            "{%- set nw = (nw + 2) if ff else nw -%}",
            "{%- set tf = m.thinking and spok and ((not m.fast) or ff) and ((nw + 2) <= budget) -%}",
            "{%- set nm = (nm ~ \"\u{1f4ad}\") if tf else nm -%}",
            "{%- set nw = (nw + 2) if tf else nw -%}",
            "{%- set rstart = [0, w - (pl + 1)] | max -%}",
            "{%- set pstart = ([nw + 2, rstart] | min) if (hasmk and (mk >= rstart) and (mk < (rstart + pl))) else rstart -%}",
            "{%- set after = ([pstart, nw + 1] | max) + pl -%}",
            "{%- set text = \" \" ~ nm ~ (\" \" * ([0, pstart - (nw + 1)] | max)) ~ ps ~ (\" \" * ([0, w - after] | max)) -%}",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    parts.push(format!(
        "{}{}{}",
        "{{- exec(@EXE@, \"render\", \"bar\", \"--width\", w, \"--filled\", filled, \"--fill\", col, \"--marker\", (mk if hasmk else w), ",
        BAR_PALETTE,
        "\"--text\", text, timeout_ms=1000) -}}"
    ));
    parts.extend(
        [
            "{%- else -%}",
            // ── the plain model line ─────────────────────────────────────
            "{%- set glyphs = (\"\u{26a1}\" if m.fast else \"\") ~ (\"\u{1f4ad}\" if m.thinking else \"\") -%}",
            "{%- set name = m.short ~ ((\" \" ~ glyphs) if (m.fast or m.thinking) else \"\") -%}",
            "{%- set eff = m.effort -%}",
            "{%- set tag = (\" \u{b7}\" ~ eff) if (eff and (eff != \"medium\")) else \"\" -%}",
            "{%- set ag = s.agent -%}",
            "{%- set agn = \"\" if (not ag) else (ag if ((ag | length) <= 8) else (ag[0:7] ~ \"\u{2026}\")) -%}",
            "{%- set sn = s.name -%}",
            "{{- exec(@EXE@, \"render\", \"span\", name, \"--dim\", tag, ((\" \" ~ agn) if ag else \"\"), (\" \" if sn else \"\"), \"--bold\", (sn if sn else \"\"), timeout_ms=1000) -}}",
            "{%- endif -%}",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    tmpl(&refs, exe)
}

/// The `{%- set -%}` preamble both rate rows share: each window's usage
/// percent and remaining seconds, the three column widths, each window's
/// elapsed-time percent, and — the cross-row part — each window's
/// marker/text collision flag, which is what `consistent_text_align`
/// (`widgets::rate`) is computed from. Both rows derive the SAME two flags
/// from BOTH windows, exactly as the native does, which is why a row's own
/// alignment cannot be derived from its own window alone.
const RATE_PREAMBLE: &[&str] = &[
    "{%- set w = widget.width -%}",
    "{%- set th = scanline.theme -%}",
    "{%- set r = scanline.rate -%}",
    "{%- set fh = r.five_hour -%}",
    "{%- set sd = r.seven_day -%}",
    "{%- set fp = (fh.used_pct | float) if fh else 0.0 -%}",
    "{%- set fr = [0, ((fh.resets_at if fh else 0) - scanline.now)] | max -%}",
    "{%- set sp = (sd.used_pct | float) if sd else 0.0 -%}",
    "{%- set sr = [0, ((sd.resets_at if sd else 0) - scanline.now)] | max -%}",
    "{%- set avail = [0, w - 6] | max -%}",
    "{%- set lw = avail // 2 -%}",
    "{%- set rw = avail - lw -%}",
    "{%- set ftp = (18000 - ([fr, 18000] | min)) / 18000 * 100 -%}",
    "{%- set stp = (604800 - ([sr, 604800] | min)) / 604800 * 100 -%}",
    "{%- set fmk = [([0, (lw - ((ftp / 100 * lw) | round | int))] | max), ([0, lw - 1] | max)] | min -%}",
    "{%- set fpl = ((\"%.0f\" | format(fp)) ~ \"%\") | length -%}",
    "{%- set fst = [0, ([0, lw - 1] | max) - fpl] | max -%}",
    "{%- set fcol = (lw > 0) and (ftp > 0) and (fmk >= fst) and (fmk < (fst + fpl)) -%}",
    "{%- set smk = [([0, (lw - ((stp / 100 * lw) | round | int))] | max), ([0, lw - 1] | max)] | min -%}",
    "{%- set spl = ((\"%.0f\" | format(sp)) ~ \"%\") | length -%}",
    "{%- set sst = [0, ([0, lw - 1] | max) - spl] | max -%}",
    "{%- set scol = (lw > 0) and (stp > 0) and (smk >= sst) and (smk < (sst + spl)) -%}",
];

/// `paint_dual_bar` (`widgets::rate`) as three `exec()` calls concatenated:
/// the right-to-left usage bar with its pace marker, the `  LABEL  ` centre
/// strip, and the left-to-right time bar. Concatenating fragments is sound
/// because `CellGrid::to_ansi_rows` opens every non-default run with
/// `\x1b[0m` and closes the row with one, so no style leaks across a join.
///
/// `--marker` has no "absent" spelling, so a row with no pace marker passes
/// the bar's own width as the index: `paint_bar` only ever compares the
/// marker against columns `0..width`, so an index *equal to* the width can
/// never match. `@P@`/`@R@`/`@TP@` are the usage-percent, remaining-seconds
/// and time-percent variable names; `@L@` is the two-character row label.
fn dual_bar(pct: &str, rem: &str, tp: &str, label: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    parts.push("{%- set rp = 100 - @TP@ -%}".to_string());
    parts.extend(SET_USAGE_COLOR.iter().map(|l| l.to_string()));
    parts.extend(
        [
            "{%- set lfill = ((@P@ / 100 * lw) | round | int) -%}",
            "{%- set mk = [([0, (lw - ((@TP@ / 100 * lw) | round | int))] | max), ([0, lw - 1] | max)] | min -%}",
            "{%- set hasmk = (lw > 0) and (@TP@ > 0) -%}",
            "{%- set ps = (\"%.0f\" | format(@P@)) ~ \"%\" -%}",
            // LEFT-aligned mode only (operator decision 2026-09-02): a
            // single-digit percentage ("4%", 2 chars) gets one leading pad
            // space ("psl") so its digit and "%" land in the same column as
            // a two-(or more-)digit sibling ("19%") — mirrors
            // `widgets::rate::pad_single_digit_pct`. RIGHT-aligned mode
            // (`ps`/`lpad` below) is untouched: right-justification already
            // lines those up regardless of digit count.
            "{%- set psl = (\" \" ~ ps) if ((ps | length) == 2) else ps -%}",
            "{%- set lpad = [0, ([0, lw - 1] | max) - (ps | length)] | max -%}",
            "{%- set lpadl = [0, ([0, lw - 1] | max) - (psl | length)] | max -%}",
            "{%- set ltext = (\" \" ~ psl ~ (\" \" * lpadl)) if alignleft else ((\" \" * lpad) ~ ps ~ \" \") -%}",
            "{%- set tcol = th.green if rp < 20 else (th.yellow if rp < 50 else (th.orange if rp < 80 else th.red)) -%}",
            "{%- set rfill = ((@TP@ / 100 * rw) | round | int) -%}",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    parts.extend(SET_TIME_STR.iter().map(|l| l.replace("@O@", "b")));
    parts.push(
        "{%- set rtext = \" \" ~ bts ~ (\" \" * ([0, ([0, rw - 1] | max) - (bts | length)] | max)) -%}"
            .to_string(),
    );
    parts.push(format!(
        "{}{}{}",
        "{{- exec(@EXE@, \"render\", \"bar\", \"--width\", lw, \"--filled\", lfill, \"--fill\", ucol, \"--fill-from-right\", \"--marker\", (mk if hasmk else lw), ",
        BAR_PALETTE,
        "\"--text\", ltext, timeout_ms=1000) -}}"
    ));
    parts.push(
        "{{- exec(@EXE@, \"render\", \"span\", \"--bg\", th.bar_empty, \"--fg\", th.bar_label_fg, \"--bold\", \"  @L@  \", timeout_ms=1000) -}}"
            .to_string(),
    );
    parts.push(format!(
        "{}{}{}",
        "{{- exec(@EXE@, \"render\", \"bar\", \"--width\", rw, \"--filled\", rfill, \"--fill\", tcol, \"--marker\", rw, ",
        BAR_PALETTE,
        "\"--text\", rtext, timeout_ms=1000) -}}"
    ));
    parts
        .into_iter()
        .map(|l| {
            l.replace("@P@", pct)
                .replace("@R@", rem)
                .replace("@TP@", tp)
                .replace("@L@", label)
        })
        .collect()
}

/// `paint_overage_bar` (`widgets::rate`) as two `exec()` calls: the red bold
/// `OVER…` label, then a green elapsed-time bar with the remaining time
/// CENTRED in it (Rust's `{:^n}` puts the odd column on the right, which the
/// `ogap // 2` split reproduces).
fn overage_bar() -> Vec<String> {
    let mut parts: Vec<String> = vec![
        "{%- set ov = r.overage_amount -%}".to_string(),
        "{%- set lbl = \" OVER \" -%}".to_string(),
        "{%- set lbl = (\" OVER: $\" ~ (\"%.2f\" | format(ov.value | float)) ~ ov.currency ~ \" \") if (ov and (ov.kind == \"balance\")) else lbl -%}".to_string(),
        "{%- set lbl = (\" OVER: $\" ~ (\"%.2f\" | format(ov.value | float)) ~ ov.currency ~ \" spent \") if (ov and (ov.kind == \"spent\")) else lbl -%}".to_string(),
        "{%- set orw = [0, w - (lbl | length)] | max -%}".to_string(),
    ];
    parts.extend(
        SET_TIME_STR
            .iter()
            .map(|l| l.replace("@O@", "o").replace("@R@", "fr")),
    );
    parts.extend(
        [
            "{%- set oep = [[0, (18000 - ([fr, 18000] | min)) / 18000] | max, 1] | min -%}",
            "{%- set ofill = ((oep * orw) | round | int) -%}",
            "{%- set ogap = orw - (ots | length) -%}",
            "{%- set olp = [0, ogap // 2] | max -%}",
            "{%- set otext = (\" \" * olp) ~ ots ~ (\" \" * ([0, ogap - olp] | max)) -%}",
            "{{- exec(@EXE@, \"render\", \"span\", \"--fg\", th.red, \"--bold\", lbl, timeout_ms=1000) -}}",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    parts.push(format!(
        "{}{}{}",
        "{{- exec(@EXE@, \"render\", \"bar\", \"--width\", orw, \"--filled\", ofill, \"--fill\", th.green, \"--marker\", orw, ",
        BAR_PALETTE,
        "\"--text\", otext, timeout_ms=1000) -}}"
    ));
    parts
}

/// `scanline.rate_5h` (width-deferred): `widgets::rate::paint_rate_top_row` —
/// the overage countdown bar when `rate.overage` is set, otherwise the 5H
/// dual bar with its text alignment derived from BOTH windows.
fn expr_rate_5h(exe: &str) -> String {
    let mut parts: Vec<String> = RATE_PREAMBLE.iter().map(|s| s.to_string()).collect();
    parts.push("{%- set alignleft = fcol or scol -%}".to_string());
    parts.push("{%- if r.overage -%}".to_string());
    parts.extend(overage_bar());
    parts.push("{%- else -%}".to_string());
    parts.extend(dual_bar("fp", "fr", "ftp", "5H"));
    parts.push("{%- endif -%}".to_string());
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    tmpl(&refs, exe)
}

/// `scanline.rate_7d` (width-deferred): `widgets::rate::paint_rate_bottom_row`
/// — always the 7D dual bar, with alignment derived from both windows in
/// normal mode and from the 7D window alone in overage mode (where the 5H row
/// has become the overage bar and no longer carries a percentage).
fn expr_rate_7d(exe: &str) -> String {
    let mut parts: Vec<String> = RATE_PREAMBLE.iter().map(|s| s.to_string()).collect();
    parts.push("{%- set alignleft = scol if r.overage else (fcol or scol) -%}".to_string());
    parts.extend(dual_bar("sp", "sr", "stp", "7D"));
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    tmpl(&refs, exe)
}

/// `scanline.git_changes` (width-deferred by marker only — its rendering
/// does not use the width; see the module doc's generated-default contract):
/// `widgets::git::top_runs`, including its early
/// return — a tree that is neither dirty nor has any changed lines renders as
/// a genuinely EMPTY row (zero cells), not the blank separator space the
/// first cut always emitted.
fn expr_git_changes(exe: &str) -> String {
    tmpl(
        &[
            SET_DEFER,
            "{%- set g = scanline.git -%}",
            "{%- set th = scanline.theme -%}",
            "{%- set show = g.dirty or (g.lines_added > 0) or (g.lines_removed > 0) -%}",
            "{%- set stats = show and ((g.lines_added > 0) or (g.lines_removed > 0) or (g.files_changed > 0)) -%}",
            "{%- set dot = show and g.dirty -%}",
            "{{- exec(@EXE@, \"render\", \"span\", \"--fg\", th.green, ((\"+\" ~ g.lines_added ~ \"/\" ~ g.files_changed) if stats else \"\"), (\" \" if stats else \"\"), \"--fg\", th.red, ((\"-\" ~ g.lines_removed ~ \"/\" ~ g.files_changed) if stats else \"\"), (\" \" if (dot and stats) else \"\"), \"--fg\", th.yellow, (\"\u{25cf}\" if dot else \"\"), timeout_ms=1000) -}}",
        ],
        exe,
    )
}

/// `scanline.git_branch` (width-deferred by marker only; the git pair is
/// precisely why the contract exists — `GitChangesWidget`/`GitBranchWidget`
/// both measure `top.max(bottom)` to keep the column's two rows aligned):
/// `widgets::git::bottom_runs`, including the two
/// shapes the first cut collapsed — a branch that CONTAINS the worktree name
/// has that substring recoloured cyan in place (via `split(wt, 1)`) instead
/// of the name being appended a second time, and a repo with no branch at all
/// renders the worktree alone rather than a bare glyph pair.
fn expr_git_branch(exe: &str) -> String {
    tmpl(
        &[
            SET_DEFER,
            "{%- set g = scanline.git -%}",
            "{%- set th = scanline.theme -%}",
            "{%- set wt = g.worktree if g.worktree else \"\" -%}",
            "{%- set br = g.branch -%}",
            "{%- if br -%}",
            "{%- set inb = (wt != \"\") and (wt in br) -%}",
            "{%- set parts = (br | split(wt, 1) | list) if inb else [] -%}",
            "{%- set pre = parts[0] if inb else br -%}",
            "{%- set post = (parts[1] if ((parts | length) > 1) else \"\") if inb else \"\" -%}",
            "{%- set tail = (wt != \"\") and (not inb) -%}",
            "{{- exec(@EXE@, \"render\", \"span\", \"--fg\", th.purple, \"\u{e0a0}\", \"--fg\", th.cyan, (\"\u{2325}\" if (wt != \"\") else \"\"), (\" \" if (wt == \"\") else \"\"), \"--fg\", th.purple, pre, \"--fg\", th.cyan, (wt if inb else \"\"), \"--fg\", th.purple, post, ((\" +\" ~ g.ahead ~ \"\u{2191}\") if (g.ahead > 0) else \"\"), ((\" -\" ~ g.behind ~ \"\u{2193}\") if (g.behind > 0) else \"\"), (\" \" if tail else \"\"), \"--fg\", th.cyan, (wt if tail else \"\"), timeout_ms=1000) -}}",
            "{%- elif wt != \"\" -%}",
            "{{- exec(@EXE@, \"render\", \"span\", \"--fg\", th.cyan, (\"\u{2325}\" ~ wt), timeout_ms=1000) -}}",
            "{%- endif -%}",
        ],
        exe,
    )
}

/// `scanline.claude_changes` (width-deferred by marker only):
/// `widgets::workspace::top_runs`. Each separator
/// space is now conditional on there actually being a run either side of it,
/// so an idle row is empty rather than one blank cell wide; the spinner frame
/// indexes the same four glyphs by `scanline.now % 4`.
fn expr_claude_changes(exe: &str) -> String {
    tmpl(
        &[
            SET_DEFER,
            "{%- set ws = scanline.workspace -%}",
            "{%- set th = scanline.theme -%}",
            "{%- set stats = (ws.lines_added > 0) or (ws.lines_removed > 0) -%}",
            "{%- set tool = ws.active_tool -%}",
            "{%- set ag = ws.running_agents > 0 -%}",
            "{%- set sp = [\"\u{25d0}\", \"\u{25d3}\", \"\u{25d1}\", \"\u{25d2}\"][scanline.now % 4] -%}",
            "{{- exec(@EXE@, \"render\", \"span\", \"--fg\", th.green, ((\"+\" ~ ws.lines_added) if stats else \"\"), (\" \" if stats else \"\"), \"--fg\", th.red, ((\"-\" ~ ws.lines_removed) if stats else \"\"), (\" \" if (tool and stats) else \"\"), \"--fg\", th.blue, ((sp ~ \" \" ~ tool) if tool else \"\"), (\" \" if (ag and (stats or tool)) else \"\"), ((\"\u{23f3}\" ~ ws.running_agents) if ag else \"\"), timeout_ms=1000) -}}",
        ],
        exe,
    )
}

/// `scanline.cwd` (width-deferred for real — see below):
/// `widgets::workspace::bottom_runs`/`bottom_runs_full`, including
/// `shorten_subdir` — a subdir deeper than two components renders as
/// `…/last/two`, which the first cut printed in full.
///
/// Two operator decisions, 2026-09-02: the full (un-elided) `path_full` +
/// un-truncated `subdir` paint instead of the elided `path`/`short` pair
/// whenever the full form's char count fits `w` (`widget.width`) — this is
/// what turns this primitive's width deferral from a no-op marker into a
/// real read, mirroring `CwdWidget::paint`'s own fits/doesn't-fit call
/// (`widgets::workspace::full_line`) exactly, char count for char count. And
/// the subdir segment (`sub`, whichever form was picked) always carries
/// `--dim` — faded relative to the project segment, which stays
/// full-strength — while keeping its existing cyan-when-worktree hue.
fn expr_cwd(exe: &str) -> String {
    tmpl(
        &[
            "{%- set w = widget.width -%}",
            "{%- set ws = scanline.workspace -%}",
            "{%- set th = scanline.theme -%}",
            "{%- set sd = ws.subdir -%}",
            "{%- set parts = (sd | split(\"/\") | reject(\"eq\", \"\") | list) if sd else [] -%}",
            "{%- set n = parts | length -%}",
            "{%- set short = (parts | join(\"/\")) if (n <= 2) else (\"\u{2026}/\" ~ parts[n - 2] ~ \"/\" ~ parts[n - 1]) -%}",
            "{%- set full = ws.path_full ~ ((\"/\" ~ sd) if sd else \"\") -%}",
            "{%- set fits = (full | length) <= w -%}",
            "{%- set proj = ws.path_full if fits else ws.path -%}",
            "{%- set sub = sd if fits else short -%}",
            "{{- exec(@EXE@, \"render\", \"span\", \"--fg\", th.dir, proj, \"--fg\", (th.cyan if ws.in_worktree else th.dir), \"--dim\", ((\"/\" ~ sub) if sd else \"\"), timeout_ms=1000) -}}",
        ],
        exe,
    )
}

/// `scanline.api_sparkline` (width-deferred): `widgets::api_status::
/// paint_sparkline_row`, buckets and all — the first cut could only emit a
/// fixed row of quiet cells because a bare expression can neither loop over
/// `incidents` nor spell out a `--width`-long argument list.
///
/// Two things make it expressible here. `{%- for -%}` walks the incidents
/// (parsing each ISO timestamp inline, see [`SET_PARSE_ISO`]) into a list of
/// `[rank, first_bucket, last_bucket]` triples, then walks the buckets
/// resolving each cell's severity — the same `max(rank)` overlap rule
/// `build_hourly_buckets` applies, arrived at from the other side. And
/// `render spark`'s `-` positional splices the resulting value stream in from
/// stdin, which is what lets one `exec()` carry a cell count that is only
/// known at evaluation time.
fn expr_api_sparkline(exe: &str) -> String {
    let mut parts: Vec<String> = vec![
        "{%- set w = widget.width -%}".to_string(),
        "{%- set th = scanline.theme -%}".to_string(),
        "{%- set now = scanline.now -%}".to_string(),
        "{%- set start = now - (w * 3600) -%}".to_string(),
        "{%- set ns = namespace(ev=[]) -%}".to_string(),
        "{%- if (w > 0) and (now > 0) -%}".to_string(),
        "{%- for inc in cache.scanline.api_status.incidents -%}".to_string(),
        "{%- set imp = inc.impact -%}".to_string(),
        "{%- set rank = 3 if imp == \"critical\" else (2 if imp == \"major\" else (1 if imp == \"minor\" else 0)) -%}".to_string(),
        "{%- if rank > 0 -%}".to_string(),
    ];
    parts.extend(
        SET_PARSE_ISO
            .iter()
            .map(|l| l.replace("@O@", "c").replace("@F@", "created_at")),
    );
    parts.extend(
        SET_PARSE_ISO
            .iter()
            .map(|l| l.replace("@O@", "r").replace("@F@", "resolved_at")),
    );
    parts.extend(
        [
            "{%- set created = ce if cok else now -%}",
            "{%- set resolved = re if rok else now -%}",
            "{%- set sb = [created, start] | max -%}",
            "{%- set eb = [resolved, now] | min -%}",
            "{%- if sb <= eb -%}",
            "{%- set ns.ev = ns.ev + [[rank, ((sb - start) // 3600), ([((eb - start) // 3600), w - 1] | min)]] -%}",
            "{%- endif -%}",
            "{%- endif -%}",
            "{%- endfor -%}",
            "{%- endif -%}",
            "{%- set out = namespace(s=\"\") -%}",
            "{%- for i in range(w) -%}",
            "{%- set b = namespace(r=0) -%}",
            "{%- for e in ns.ev -%}",
            "{%- if (e[0] > b.r) and (i >= e[1]) and (i <= e[2]) -%}{%- set b.r = e[0] -%}{%- endif -%}",
            "{%- endfor -%}",
            "{%- set c = th.green if b.r == 0 else (th.yellow if b.r == 1 else (th.orange if b.r == 2 else th.red)) -%}",
            "{%- set out.s = out.s ~ \" --color \" ~ c ~ \" \" ~ b.r -%}",
            "{%- endfor -%}",
            "{{- exec(@EXE@, \"render\", \"spark\", \"--width\", w, \"-\", stdin=out.s, timeout_ms=1000) -}}",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    tmpl(&refs, exe)
}

/// `scanline.api_status` (width-deferred): `widgets::api_status::
/// paint_status_row` — the full bg-coloured sections at width ≥ 24 and the
/// compact letter strip below it, both driven by a `{%- for -%}` over
/// `components`. Looping is what removes the first cut's positional
/// mislabelling: `collect::extract_components` only pushes a component that
/// is actually present, so a short array shifted every later index and could
/// label API's status as claude.ai's.
///
/// The compact variant's one trailing plain space is emitted as literal
/// template text rather than a fourth `exec()`. That is sound, not a
/// shortcut: every preceding fragment ends with `\x1b[0m` (each section's
/// cells carry a background, so `to_ansi_rows` always closes the row), so the
/// literal space parses back as a default-styled cell — which is exactly what
/// `paint_status_compact` writes there.
fn expr_api_status(exe: &str) -> String {
    let section_color = SET_STATUS_COLOR.replace("@S@", "c[1]");
    tmpl(
        &[
            "{%- set w = widget.width -%}",
            "{%- set th = scanline.theme -%}",
            "{%- set comps = cache.scanline.api_status.components -%}",
            "{%- if w >= 24 -%}",
            "{%- for c in comps -%}",
            &section_color,
            "{%- set icon = \"\u{25cf}\" if c[0] == \"claude.ai\" else (\"\u{25c6}\" if c[0] == \"API\" else (\"\u{25a0}\" if c[0] == \"CC\" else \"\u{25cf}\")) -%}",
            "{%- set abbr = \"WEB\" if c[0] == \"claude.ai\" else (\"API\" if c[0] == \"API\" else (\"CLI\" if c[0] == \"CC\" else c[0])) -%}",
            "{{- exec(@EXE@, \"render\", \"span\", \"--bg\", col, \"--fg\", th.bar_dark_fg, \"--bold\", (\"  \" ~ icon ~ abbr ~ \"  \"), timeout_ms=1000) -}}",
            "{%- endfor -%}",
            "{%- else -%}",
            "{%- for c in comps -%}",
            &section_color,
            "{%- set ch = \"W\" if c[0] == \"claude.ai\" else (\"A\" if c[0] == \"API\" else (\"C\" if c[0] == \"CC\" else (c[0][0] | upper))) -%}",
            "{{- exec(@EXE@, \"render\", \"span\", \"--bg\", col, \"--fg\", th.bar_dark_fg, \"--bold\", (\" \" ~ ch), timeout_ms=1000) -}}",
            "{%- endfor -%}",
            "{%- if comps %} {% endif -%}",
            "{%- endif -%}",
        ],
        exe,
    )
}

/// The exact expression text for one generated primitive — `None` for any
/// `(provider, field)` pair this generator doesn't own, including
/// `("scanline", "session_bar")` (spec §3.3a: height-dependent, native
/// only). Public because Task 9's carve-out byte-compares an in-config
/// expression against this function's output (same `(provider, field)`
/// pair, via [`split_virtual_key`]) to tell a generated default apart from
/// a user override.
pub fn generated_virtual_stanza(provider: &str, field: &str, exe: &Path) -> Option<String> {
    if provider != "scanline" {
        return None;
    }
    let exe = exe_literal(exe);
    match field {
        "context_bar" => Some(expr_context_bar(&exe)),
        "model" => Some(expr_model(&exe)),
        "rate_5h" => Some(expr_rate_5h(&exe)),
        "rate_7d" => Some(expr_rate_7d(&exe)),
        "git_changes" => Some(expr_git_changes(&exe)),
        "git_branch" => Some(expr_git_branch(&exe)),
        "claude_changes" => Some(expr_claude_changes(&exe)),
        "cwd" => Some(expr_cwd(&exe)),
        "api_sparkline" => Some(expr_api_sparkline(&exe)),
        "api_status" => Some(expr_api_status(&exe)),
        _ => None,
    }
}

// ─── write_if_changed ───────────────────────────────────────────────────────

/// Writes `content` to `path` only if it differs from what's already there
/// (or nothing is there yet) — a no-op write still bumps mtime, which would
/// make beachcomber think the drop-in changed on every render. Creates
/// parent directories; writes via temp file + rename so a reader never sees
/// a partial file.
pub fn write_if_changed(path: &Path, content: &str) -> io::Result<bool> {
    if let Ok(existing) = fs::read_to_string(path)
        && existing == content
    {
        return Ok(false);
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    // pid-suffixed so two scanline processes racing to regenerate the same
    // file (two renders' resyncs overlapping) never share a temp path and
    // rename over each other's write mid-flight. If the write below fails
    // and returns early, this file is left on disk — harmless: it's
    // pid-suffixed and doesn't end in `.toml`, so it's invisible to both a
    // concurrent writer and beachcomber's conf.d scan.
    let tmp_path = path.with_extension(format!("{}.tmp", std::process::id()));
    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.flush()?;
    }
    fs::rename(&tmp_path, path)?;
    Ok(true)
}

/// `<dir>/conf.d/10-scanline.toml` — the generated file's path relative to a
/// given beachcomber config dir. Split out from [`generated_path`] so a test
/// (and `TemplateEngine::from_config`'s provenance check) can name the same
/// file under a temporary config dir without going through XDG.
pub fn generated_path_in(dir: &Path) -> PathBuf {
    dir.join("conf.d").join(GENERATED_FILENAME)
}

/// `<beachcomber config dir>/conf.d/10-scanline.toml`. `None` under the same
/// condition `comb_config::beachcomber_config_dir` returns `None`.
pub fn generated_path() -> Option<PathBuf> {
    Some(generated_path_in(&comb_config::beachcomber_config_dir()?))
}

// ─── resync state ───────────────────────────────────────────────────────────

/// Persisted across renders (`state_path`) so `resync_if_needed` can tell,
/// in one cheap comparison, whether anything that would change the
/// generated file has moved since the last resync.
#[derive(Default, Serialize, Deserialize)]
pub struct ResyncState {
    pub installed_mtime: Option<u64>,
    pub dropins_fingerprint: Option<u64>,
    pub user_defined: BTreeSet<String>,
    pub generated_ttls: HashMap<String, String>,
    pub observed_ttls: HashMap<String, String>,
    pub sources: Vec<WidgetSource>,
    /// `std::env::current_exe()` as of the last resync — a Task 8
    /// regeneration trigger: the generated virtual fields embed this path
    /// as `exec()`'s command, so a binary that's moved (or a fresh install
    /// at a new path) must rewrite it even though nothing else changed.
    pub exe_path: Option<PathBuf>,
    /// [`GENERATOR_VERSION`] as of the last resync — a Task 8 regeneration
    /// trigger: a binary upgrade that only fixes a generated expression's
    /// text must rewrite the file even though every other trigger is
    /// unchanged.
    pub generator_version: u32,
    /// [`fnv1a`] of the content last *successfully* written to the generated
    /// file. The regeneration trigger built on it is a content comparison,
    /// not an existence check: it fires when the file is gone, hand-edited,
    /// reverted, or left stale by a write that failed. That matters because
    /// Task 9's carve-out byte-compares the file's expressions against what
    /// this binary would generate — a stale file fails that comparison and
    /// its failures go loud, wiping the statusline over a file the user
    /// never touched. `None` (an older state file, or one written before a
    /// successful write) forces a resync.
    pub generated_fingerprint: Option<u64>,
}

/// `<cache dir>/plugins-state.json` — derived data, so it belongs in the
/// XDG cache rather than beside the generated config.
pub fn state_path() -> Option<PathBuf> {
    Some(cache::cache_dir()?.join("plugins-state.json"))
}

/// Loads state from `path`. Missing or unparsable both yield
/// `ResyncState::default()`, which — having no recorded mtimes or
/// fingerprint — always forces a resync on the next check.
pub fn load_state(path: &Path) -> ResyncState {
    let Ok(contents) = fs::read_to_string(path) else {
        return ResyncState::default();
    };
    serde_json::from_str(&contents).unwrap_or_default()
}

fn save_state(state: &ResyncState, path: &Path) -> io::Result<()> {
    let serialized =
        serde_json::to_string(state).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // See the matching comment in `write_if_changed`: pid-suffixed against
    // concurrent writers, and left behind harmlessly on a failed write.
    let tmp_path = path.with_extension(format!("{}.tmp", std::process::id()));
    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(serialized.as_bytes())?;
        file.flush()?;
    }
    fs::rename(&tmp_path, path)?;
    Ok(())
}

fn mtime_nanos(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode()
}

#[cfg(not(unix))]
fn mode_of(_meta: &fs::Metadata) -> u32 {
    0
}

/// A tiny FNV-1a over arbitrary bytes. `std::collections::hash_map::
/// DefaultHasher` is stable in practice across runs of the same build, but
/// its algorithm isn't part of Rust's stability guarantee — this value is
/// persisted to disk and compared against a value computed by a *different*
/// build (the next scanline release), so it needs an algorithm actually
/// pinned by spec, not merely observed to be stable today.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Hashes the drop-ins directory's mtime together with, for every immediate
/// subdirectory, the six `plugins::probe` candidate paths' `(exists, mode,
/// mtime)` — the directory mtime alone misses a `chmod +x` or a shebang
/// edit to an existing drop-in file, neither of which touches the parent
/// directory, and `probe` depends on exactly those two properties. `None`
/// when `dropins` doesn't exist (no drop-ins is the common case).
pub fn dropins_fingerprint(dropins: &Path) -> Option<u64> {
    let dir_meta = fs::metadata(dropins).ok()?;
    let mut buf = String::new();
    buf.push_str(&format!("dir\t{}\n", mtime_nanos(&dir_meta)));

    let mut subdirs: Vec<String> = fs::read_dir(dropins)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    subdirs.sort();

    for name in subdirs {
        let dir = dropins.join(&name);
        for candidate in plugins::candidate_paths() {
            let path = dir.join(candidate);
            match fs::metadata(&path) {
                Ok(meta) => buf.push_str(&format!(
                    "{}\t1\t{}\t{}\n",
                    path.display(),
                    mode_of(&meta),
                    mtime_nanos(&meta)
                )),
                Err(_) => buf.push_str(&format!("{}\t0\n", path.display())),
            }
        }
    }

    Some(fnv1a(buf.as_bytes()))
}

/// `^\d+(ms|s|m|h)$`, checked by hand rather than pulling in a regex crate
/// for one pattern: try stripping each allowed unit suffix and accept if
/// what's left is one or more ASCII digits. A malformed value written
/// verbatim into `10-scanline.toml` makes the daemon's flat-provider parser
/// silently drop the *whole* provider (`table.try_into().ok()`, no error,
/// no self-heal) — so an observed ttl this rejects must never reach disk.
fn is_valid_ttl(s: &str) -> bool {
    for suffix in ["ms", "s", "m", "h"] {
        if let Some(digits) = s.strip_suffix(suffix)
            && !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

/// Outcome of [`resync_if_needed`]: whether a resync ran at all, and — only
/// meaningful when it did — whether the generated file's content actually
/// changed as a result. `wrote` comes straight from [`write_if_changed`]'s
/// own return value, so a caller that wants this (the `plugins: resync ran
/// (N sources, file written|unchanged)` debug line, Task 9) never has to
/// read the generated file itself to find out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResyncOutcome {
    pub ran: bool,
    pub wrote: bool,
}

const NO_RESYNC: ResyncOutcome = ResyncOutcome {
    ran: false,
    wrote: false,
};

/// Runs a resync — `discover`, `generate`, `write_if_changed`, then update
/// and save `state` — when any of eight things have moved since the last
/// resync: the state file is missing; `installed`'s mtime differs from
/// `state.installed_mtime`; `dropins_fingerprint(dropins)` differs from
/// `state.dropins_fingerprint`; `user_defined` differs from
/// `state.user_defined`; some Complex source's `state.observed_ttls` entry
/// differs from its `state.generated_ttls` entry; the generated file's
/// content no longer hashes to `state.generated_fingerprint` (missing,
/// hand-edited, or left stale by a failed write — see that field's doc);
/// `std::env::current_exe()` differs from `state.exe_path`; or
/// [`GENERATOR_VERSION`] differs from `state.generator_version` (Task 8's
/// two additions — see their doc comments on [`ResyncState`]).
///
/// A resync whose write *fails* persists nothing at all and returns
/// `ran: true, wrote: false`, so the next render retries rather than
/// recording success-implying state over a file that was never written.
///
/// The virtual-field skip set (`comb_config::user_virtual_fields_excluding`)
/// is read fresh on every actual regeneration but, unlike `user_defined`
/// (provider names), isn't itself a tracked trigger: a user editing their
/// own `scanline.*` virtual-field override after the generated file already
/// exists doesn't by itself force a resync. In practice one of the other
/// triggers usually fires first; a config-only edit with nothing else
/// changing can lag until it does.
pub fn resync_if_needed(
    state: &mut ResyncState,
    state_path: &Path,
    installed: &Path,
    dropins: &Path,
    user_defined: &BTreeSet<String>,
) -> ResyncOutcome {
    let Some(generated) = generated_path() else {
        debug_log!("materialise: no beachcomber config dir — skipping resync");
        return NO_RESYNC;
    };

    let current_installed_mtime = fs::metadata(installed).ok().map(|m| mtime_nanos(&m));
    let current_dropins_fingerprint = dropins_fingerprint(dropins);
    let current_exe = std::env::current_exe().unwrap_or_else(|e| {
        debug_log!(
            "materialise: current_exe() failed ({e}) — generated virtual stanzas will reference an empty path"
        );
        PathBuf::new()
    });

    let state_missing = !state_path.exists();
    let installed_changed = current_installed_mtime != state.installed_mtime;
    let dropins_changed = current_dropins_fingerprint != state.dropins_fingerprint;
    let user_defined_changed = user_defined != &state.user_defined;
    let ttl_drifted = state
        .observed_ttls
        .iter()
        .any(|(name, observed)| state.generated_ttls.get(name) != Some(observed));
    // A content comparison, not an existence check — see
    // `ResyncState::generated_fingerprint`. Reading the file costs one small
    // read per render; leaving a stale file in place costs a wiped
    // statusline, since Task 9's carve-out byte-compares against it.
    let on_disk = fs::read(&generated).ok().map(|bytes| fnv1a(&bytes));
    let generated_stale = on_disk.is_none() || on_disk != state.generated_fingerprint;
    let exe_changed = state.exe_path.as_deref() != Some(current_exe.as_path());
    let generator_version_changed = state.generator_version != GENERATOR_VERSION;

    let needs_resync = state_missing
        || installed_changed
        || dropins_changed
        || user_defined_changed
        || ttl_drifted
        || generated_stale
        || exe_changed
        || generator_version_changed;

    if !needs_resync {
        return NO_RESYNC;
    }

    debug_log!(
        "materialise: resync triggered — state_missing={state_missing} installed_changed={installed_changed} dropins_changed={dropins_changed} user_defined_changed={user_defined_changed} ttl_drifted={ttl_drifted} generated_stale={generated_stale} exe_changed={exe_changed} generator_version_changed={generator_version_changed}"
    );

    let all_sources = plugins::discover(installed, dropins);
    let user_defined_virtual: BTreeSet<(String, String)> =
        comb_config::user_virtual_fields_excluding(GENERATED_FILENAME)
            .into_iter()
            .map(|(pair, _expr)| pair)
            .collect();

    let mut generated_ttls = HashMap::new();
    for source in &all_sources {
        if source.form == Form::Complex && !user_defined.contains(&source.name) {
            let ttl = match state.observed_ttls.get(&source.name) {
                Some(observed) if is_valid_ttl(observed) => observed.clone(),
                Some(bad) => {
                    debug_log!(
                        "materialise: provider {:?} reported malformed ttl {bad:?} — falling back to \"1s\"",
                        source.name
                    );
                    "1s".to_string()
                }
                None => "1s".to_string(),
            };
            generated_ttls.insert(source.name.clone(), ttl);
        }
    }

    let content = generate(
        &all_sources,
        &generated_ttls,
        user_defined,
        &current_exe,
        &user_defined_virtual,
    );
    let wrote = match write_if_changed(&generated, &content) {
        Ok(wrote) => wrote,
        Err(e) => {
            // Persist NOTHING on a failed write. Every field below is
            // success-implying: recording the new exe path (or generator
            // version, or fingerprint) would make the next render skip the
            // resync and read the *stale* file still on disk — whose
            // expressions no longer byte-equal what this binary generates,
            // so Task 9's carve-out correctly refuses to treat them as
            // generated defaults and the statusline goes loud, permanently,
            // over a file the user never touched. Leaving state untouched
            // means the same triggers fire again next render and the write
            // is retried.
            debug_log!(
                "materialise: failed to write {} ({e}) — leaving state untouched so the next \
                 render retries",
                generated.display()
            );
            return ResyncOutcome {
                ran: true,
                wrote: false,
            };
        }
    };
    if wrote {
        debug_log!(
            "materialise: wrote {} — requires beachcomber >= 0.9.1 (a 0.9.0 daemon rejects this \
             file at startup and refuses to start for everything on the machine until it's \
             removed)",
            generated.display()
        );
    }

    // A name no longer in `generated_ttls` (its source was uninstalled, its
    // drop-in vanished, or a user-defined block now shadows it) must also
    // leave `observed_ttls` — otherwise `ttl_drifted` above compares a
    // stale observed value against a `generated_ttls` entry that no longer
    // exists, sees a permanent mismatch, and reruns a resync on every
    // single render forever.
    state
        .observed_ttls
        .retain(|name, _| generated_ttls.contains_key(name));

    state.installed_mtime = current_installed_mtime;
    state.dropins_fingerprint = current_dropins_fingerprint;
    state.user_defined = user_defined.clone();
    state.generated_ttls = generated_ttls;
    state.sources = all_sources
        .into_iter()
        .filter(|s| !user_defined.contains(&s.name))
        .collect();
    state.exe_path = Some(current_exe);
    state.generator_version = GENERATOR_VERSION;
    // Fingerprint what is now actually on disk — `write_if_changed` returned
    // `Ok`, so that is `content` whether it wrote or found the file already
    // identical.
    state.generated_fingerprint = Some(fnv1a(content.as_bytes()));

    if let Err(e) = save_state(state, state_path) {
        debug_log!(
            "materialise: failed to write state {}: {e}",
            state_path.display()
        );
    }

    ResyncOutcome { ran: true, wrote }
}

/// Merges `seen` (each Complex provider's last-reported `<name>.ttl`) into
/// `state.observed_ttls`, saving only if anything actually changed — called
/// at the end of a render, so a render that reports nothing new never
/// touches disk. A `ttl` that fails [`is_valid_ttl`] is never recorded (a
/// debug line names it instead): storing it would leave `observed_ttls`
/// permanently mismatched against `generated_ttls`'s "1s" fallback for that
/// name, making `resync_if_needed`'s `ttl_drifted` check true forever and
/// triggering a full discover + state write on every single render.
pub fn record_observed_ttls(
    state: &mut ResyncState,
    state_path: &Path,
    seen: &HashMap<String, String>,
) {
    let mut changed = false;
    for (name, ttl) in seen {
        if !is_valid_ttl(ttl) {
            debug_log!(
                "materialise: provider {name:?} reported malformed ttl {ttl:?} — not recording it"
            );
            continue;
        }
        if state.observed_ttls.get(name) != Some(ttl) {
            state.observed_ttls.insert(name.clone(), ttl.clone());
            changed = true;
        }
    }
    if changed && let Err(e) = save_state(state, state_path) {
        debug_log!(
            "materialise: failed to write state {}: {e}",
            state_path.display()
        );
    }
}

// ─── auto sources ───────────────────────────────────────────────────────────

/// Builds `<widgets-auto/>`'s candidate list from `sources` — scanline's own
/// persisted discovery (`ResyncState::sources`), never the daemon's cache
/// listing (Task 1's `Source` note: a generated polling provider has no
/// cache rows until some client demands a key, so the first `get` here is
/// also what wakes it). `Form::Simple` contributes one `(name,
/// "<name>.value")` entry. `Form::Complex` fetches `<name>.widgets` — an
/// object yields one `("<name>-<key>", "<name>.widgets.<key>")` entry per
/// key — and each such entry's value is immediately seeded into `source`
/// (via [`Source::seed`]) from the very object this function already holds,
/// so the binder's later `get` for that exact key is a map lookup instead of
/// a second socket round trip, and never risks a torn read against a value
/// that changed between the two fetches. `<name>.ttl` (a string) is
/// collected into the returned map, which the caller feeds to
/// [`record_observed_ttls`] at the end of the render. A miss on either fetch
/// yields no entries for that source this render.
pub fn build_auto_sources(
    sources: &[WidgetSource],
    source: &mut dyn Source,
) -> (Vec<(String, String)>, HashMap<String, String>) {
    let mut auto = Vec::new();
    let mut seen = HashMap::new();
    for ws in sources {
        match ws.form {
            Form::Simple => auto.push((ws.name.clone(), format!("{}.value", ws.name))),
            Form::Complex => {
                let (widgets, fetch) = source.get(&format!("{}.widgets", ws.name));
                if let Some(obj) = widgets.as_ref().and_then(|v| v.as_object()) {
                    for (key, value) in obj {
                        let full_key = format!("{}.widgets.{key}", ws.name);
                        auto.push((format!("{}-{key}", ws.name), full_key.clone()));
                        source.seed(&full_key, Some(value.clone()), fetch.clone());
                    }
                }
                let (ttl, _fetch) = source.get(&format!("{}.ttl", ws.name));
                if let Some(ttl) = ttl.and_then(|v| v.as_str().map(str::to_string)) {
                    seen.insert(ws.name.clone(), ttl);
                }
            }
        }
    }
    (auto, seen)
}
