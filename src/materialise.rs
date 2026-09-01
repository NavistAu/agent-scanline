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
//! trip for those refs. These are deliberate approximations, not
//! byte-parity with the native paints (that parity is Task 10's job, driven
//! by `tests/generated_equivalence_test.rs`); each expression builder below
//! documents its own known gaps.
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
const GENERATOR_VERSION: u32 = 1;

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

/// One nested ternary mapping a beachcomber component-status string
/// (`operational`, `degraded_performance`, `partial_outage`,
/// `major_outage`, anything else) to its `scanline.theme.*` colour — mirrors
/// `component_status_color` (`widgets/api_status.rs`). `status_expr` is
/// spliced in unparenthesised, so a non-atomic caller must parenthesise it
/// itself; every caller below passes a bracket/attribute chain, which never
/// needs it.
fn status_color_expr(status_expr: &str) -> String {
    format!(
        "(scanline.theme.green if {s} == \"operational\" else (scanline.theme.yellow if {s} == \"degraded_performance\" else (scanline.theme.orange if {s} == \"partial_outage\" else (scanline.theme.red if {s} == \"major_outage\" else scanline.theme.green))))",
        s = status_expr
    )
}

/// Mirrors `ColorConfig::threshold`: green below 50, orange up to 80, red
/// above. `pct_expr` is spliced in unparenthesised, same rule as
/// [`status_color_expr`].
fn threshold_color_expr(pct_expr: &str) -> String {
    format!(
        "(scanline.theme.green if {p} < 50 else (scanline.theme.orange if {p} <= 80 else scanline.theme.red))",
        p = pct_expr
    )
}

/// `scanline.context_bar` (width-deferred). Approximates
/// `widgets::context::paint_context_bar`: a fill bar coloured by threshold
/// (forced red past the 200k ceiling) with a rounded percentage label.
///
/// Known gaps vs. the native: the label isn't right-aligned to the fill
/// edge (`render bar --text` always starts at column 0 — see its usage
/// doc); the `⚠` prefix `exceeds_200k` adds to the label text is dropped
/// (only the forced-red fill colour is kept).
fn expr_context_bar(exe: &str) -> String {
    format!(
        "exec({exe}, \"render\", \"bar\", \"--width\", widget.width, \"--filled\", (((scanline.context.used_pct / 100) * widget.width) | round | int), \"--fill\", (scanline.theme.red if scanline.context.exceeds_200k else {threshold}), \"--text\", (scanline.context.used_pct | round | int | string) ~ \"% \", timeout_ms=1000)",
        exe = exe,
        threshold = threshold_color_expr("scanline.context.used_pct")
    )
}

/// `scanline.model` (a text row, not width-deferred). Approximates
/// `widgets::context::paint_model_line` only — the quota-bar variant
/// (`paint_model_quota_bar`, painted when `model.quota` is set) is not
/// attempted here: it needs the solved width the same way the rate bars do,
/// but `model` isn't in the width-deferred primitive set (spec's explicit
/// four: context_bar, rate_5h, rate_7d, api_sparkline), so this default
/// always renders the plain name line, even when a quota is known. A
/// faithful quota-bar default is Task 10 territory (or a later width-defer
/// widening).
fn expr_model(exe: &str) -> String {
    format!(
        "exec({exe}, \"render\", \"span\", scanline.model.short ~ (\"⚡\" if scanline.model.fast else \"\") ~ (\"💭\" if scanline.model.thinking else \"\"), \"--dim\", ((\" ·\" ~ scanline.model.effort) if (scanline.model.effort and scanline.model.effort != \"medium\") else \"\"), ((\" \" ~ scanline.session.agent) if scanline.session.agent else \"\"), \"--bold\", ((\" \" ~ scanline.session.name) if scanline.session.name else \"\"), timeout_ms=1000)",
        exe = exe
    )
}

/// `scanline.rate_5h` (width-deferred). A best-effort single bar — the
/// native's dual usage/pace-marker/time-remaining bar (`widgets::rate`) is
/// COMPLEX (cross-row alignment coupling with `rate_7d`, a pace marker, a
/// separate time-remaining half) and not attempted cell-for-cell.
///
/// Known gaps vs. the native: no pace marker, no time-remaining half, no
/// `consistent_text_align` cross-row coupling with `rate_7d`, and the
/// overage countdown bar (`rate.overage`) is never selected — this always
/// renders the plain 5H usage bar. Colour uses the plain threshold ramp,
/// not `usage_color`'s pace-relative one (that needs `now`/`resets_at`
/// duration math this generator doesn't attempt yet).
fn expr_rate_5h(exe: &str) -> String {
    let pct = "(scanline.rate.five_hour.used_pct if scanline.rate.five_hour else 0)";
    format!(
        "exec({exe}, \"render\", \"bar\", \"--width\", widget.width, \"--filled\", ((({pct} / 100) * widget.width) | round | int), \"--fill\", {threshold}, \"--text\", \"5H \" ~ (({pct} | round | int) | string) ~ \"%\", timeout_ms=1000)",
        exe = exe,
        pct = pct,
        threshold = threshold_color_expr(pct)
    )
}

/// `scanline.rate_7d` (width-deferred). Same best-effort single-bar
/// approach and the same known gaps as [`expr_rate_5h`], against the 7D
/// window; unlike the 5H row this one never has an overage variant to skip.
fn expr_rate_7d(exe: &str) -> String {
    let pct = "(scanline.rate.seven_day.used_pct if scanline.rate.seven_day else 0)";
    format!(
        "exec({exe}, \"render\", \"bar\", \"--width\", widget.width, \"--filled\", ((({pct} / 100) * widget.width) | round | int), \"--fill\", {threshold}, \"--text\", \"7D \" ~ (({pct} | round | int) | string) ~ \"%\", timeout_ms=1000)",
        exe = exe,
        pct = pct,
        threshold = threshold_color_expr(pct)
    )
}

/// `scanline.git_changes` (a text row). Approximates `widgets::git::top_runs`.
///
/// Known gap: the native renders an entirely empty (zero-width) row when
/// there's nothing to show; this always renders the separating space
/// between the two stat runs, so a clean tree shows one blank cell instead
/// of none.
fn expr_git_changes(exe: &str) -> String {
    let has_diff = "(scanline.git.lines_added > 0 or scanline.git.lines_removed > 0 or scanline.git.files_changed > 0)";
    format!(
        "exec({exe}, \"render\", \"span\", \"--fg\", scanline.theme.green, ((\"+\" ~ scanline.git.lines_added ~ \"/\" ~ scanline.git.files_changed) if {has_diff} else \"\"), \" \", \"--fg\", scanline.theme.red, ((\"-\" ~ scanline.git.lines_removed ~ \"/\" ~ scanline.git.files_changed) if {has_diff} else \"\"), \"--fg\", scanline.theme.yellow, (\"●\" if scanline.git.dirty else \"\"), timeout_ms=1000)",
        exe = exe,
        has_diff = has_diff
    )
}

/// `scanline.git_branch` (a text row). Approximates
/// `widgets::git::bottom_runs`.
///
/// Known gaps: the native elides the worktree name out of the branch text
/// (recolouring the matching substring cyan) when the branch contains it,
/// appending it only otherwise; this always appends it in cyan
/// unconditionally, so a branch that already contains the worktree name
/// shows it twice.
fn expr_git_branch(exe: &str) -> String {
    format!(
        "exec({exe}, \"render\", \"span\", \"--fg\", scanline.theme.purple, \"\u{e0a0}\", \"--fg\", scanline.theme.cyan, (\"\u{2325}\" if scanline.git.worktree else \" \"), \"--fg\", scanline.theme.purple, (scanline.git.branch or \"\"), ((\" +\" ~ scanline.git.ahead ~ \"\u{2191}\") if scanline.git.ahead > 0 else \"\"), ((\" -\" ~ scanline.git.behind ~ \"\u{2193}\") if scanline.git.behind > 0 else \"\"), \"--fg\", scanline.theme.cyan, ((\" \" ~ scanline.git.worktree) if scanline.git.worktree else \"\"), timeout_ms=1000)",
        exe = exe
    )
}

/// `scanline.claude_changes` (a text row — not called out by name in the
/// spec's illustrative bar/text/spark grouping, but structurally identical
/// to `git_changes`). Approximates `widgets::workspace::top_runs`; the
/// spinner frame indexes the same four glyphs by `scanline.now % 4`.
///
/// Known gap: same as `git_changes` — always renders the separating space
/// even when there's nothing either side of it.
fn expr_claude_changes(exe: &str) -> String {
    let has_diff = "(scanline.workspace.lines_added > 0 or scanline.workspace.lines_removed > 0)";
    format!(
        "exec({exe}, \"render\", \"span\", \"--fg\", scanline.theme.green, ((\"+\" ~ scanline.workspace.lines_added) if {has_diff} else \"\"), \" \", \"--fg\", scanline.theme.red, ((\"-\" ~ scanline.workspace.lines_removed) if {has_diff} else \"\"), \"--fg\", scanline.theme.blue, (([\"◐\", \"◓\", \"◑\", \"◒\"][scanline.now % 4] ~ \" \" ~ scanline.workspace.active_tool) if scanline.workspace.active_tool else \"\"), ((\"⏳\" ~ scanline.workspace.running_agents) if scanline.workspace.running_agents > 0 else \"\"), timeout_ms=1000)",
        exe = exe,
        has_diff = has_diff
    )
}

/// `scanline.cwd` (a text row). Approximates `widgets::workspace::bottom_runs`.
///
/// Known gap: the native shortens a subdir deeper than two components to
/// `…/last/two`; this always prints the full `subdir` unshortened.
fn expr_cwd(exe: &str) -> String {
    format!(
        "exec({exe}, \"render\", \"span\", \"--fg\", scanline.theme.dir, scanline.workspace.path, \"--fg\", (scanline.theme.cyan if scanline.workspace.in_worktree else scanline.theme.dir), ((\"/\" ~ scanline.workspace.subdir) if scanline.workspace.subdir else \"\"), timeout_ms=1000)",
        exe = exe
    )
}

/// `scanline.api_sparkline` (width-deferred). A simpler placeholder, per
/// the plan's explicit allowance: `widgets::api_status::paint_sparkline_row`
/// buckets `api_status.incidents` into hourly cells, which needs iterating a
/// dynamic-length array — impossible from a single bare jinja expression
/// (no loops, no call-site arg spreading; `render spark`'s value count must
/// equal `--width`, and `--width` itself is only known at eval time). This
/// mirrors only the native's own two-tier width choice (measure picks 7
/// cells below 24, else 24) via a static ternary between two fixed-length
/// `render spark` calls, both filled with quiet (`0`) cells — it ignores
/// `incidents` entirely. A faithful default needs either a `render_cli`
/// capability for variable-length spark data (e.g. via stdin) or
/// template-form iteration; left for Task 10.
fn expr_api_sparkline(exe: &str) -> String {
    let zeros24 = ["\"0\""; 24].join(", ");
    let zeros7 = ["\"0\""; 7].join(", ");
    format!(
        "(exec({exe}, \"render\", \"spark\", \"--width\", 24, {zeros24}, timeout_ms=1000) if widget.width >= 24 else exec({exe}, \"render\", \"spark\", \"--width\", 7, {zeros7}, timeout_ms=1000))",
        exe = exe,
        zeros24 = zeros24,
        zeros7 = zeros7
    )
}

/// `scanline.api_status` (a text row; not width-deferred, so unlike the
/// native this never switches to the compact-letters variant). Approximates
/// `widgets::api_status::paint_status_sections` for up to the three known
/// components (`claude.ai`/WEB, API, CC/CLI), indexed positionally into
/// `scanline.api_status.components` and guarded by `| length` so a shorter
/// array never indexes out of range (each guard's `if` short-circuits the
/// index access it guards, same as Jinja's `if`/`else` generally).
///
/// Known gap: `extract_components` (`collect.rs`) only pushes a component
/// when it's actually present in the status-page payload, so a missing
/// middle component (e.g. API down but claude.ai and CC present) shifts
/// every later index — this can mislabel a component's status when the
/// array is shorter than 3. A faithful default needs to match by name, not
/// position, which needs iteration (see `api_sparkline`'s gap note).
fn expr_api_status(exe: &str) -> String {
    let len = "(scanline.api_status.components | length)";
    format!(
        "exec({exe}, \"render\", \"span\", \"--bg\", ({c0} if {len} > 0 else scanline.theme.bar_empty), \"--fg\", scanline.theme.bar_dark_fg, \"--bold\", (\"  ●WEB  \" if {len} > 0 else \"\"), \"--bg\", ({c1} if {len} > 1 else scanline.theme.bar_empty), \"--fg\", scanline.theme.bar_dark_fg, \"--bold\", (\"  ◆API  \" if {len} > 1 else \"\"), \"--bg\", ({c2} if {len} > 2 else scanline.theme.bar_empty), \"--fg\", scanline.theme.bar_dark_fg, \"--bold\", (\"  ■CLI  \" if {len} > 2 else \"\"), timeout_ms=1000)",
        exe = exe,
        len = len,
        c0 = status_color_expr("scanline.api_status.components[0][1]"),
        c1 = status_color_expr("scanline.api_status.components[1][1]"),
        c2 = status_color_expr("scanline.api_status.components[2][1]"),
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
