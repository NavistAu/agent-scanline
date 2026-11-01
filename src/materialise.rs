//! Generates `<beachcomber config dir>/conf.d/10-scanline.toml` — a
//! `[providers.scanline.virtual]` default expression for each of the twelve
//! row primitives (spec §3.3a; `cache` added by comb-model-correction plan
//! Task 4, later split into the `cache_hit`/`cache_churn` column pair) —
//! and decides, once per render, whether that file
//! needs regenerating (spec §6 "Materialisation"). `main.rs` calls
//! `resync_if_needed` before comb is contacted, since writing the file makes
//! beachcomber restart itself.
//!
//! **Plugin discovery is gone** (comb-model-correction plan Task 2): this
//! module used to also emit one legacy-flat `[providers.<name>]` stanza per
//! discovered widget executable (`plugins::discover`) and expand
//! `<widgets-auto/>`'s candidate list (`build_auto_sources`). A plugin now
//! self-onboards via its own conf.d drop-in — typically a `virtual` field
//! that `exec()`s a small script — placed by name in `layout.html`; see
//! README's "Writing a widget" section, and the `chronoclaude.last_activity`
//! example it walks through. What remains here is the virtual-field default
//! generation and the write/fingerprint/resync machinery it needs, plus
//! (Task 3) a sibling `[providers.gitstats]` script-provider stanza — see
//! the "gitstats prototype provider" section below.
//!
//! **Generated virtual fields**: [`generated_virtual_stanza`] is the public
//! per-primitive lookup — the source of truth [`generate_virtual_block`]
//! emits from. It has no consumer that compares against it any more: the
//! generated-default carve-out that used to (byte equality plus provenance,
//! to tell a generated default apart from a user override) was deleted
//! (operator decision 2026-09-03 — every virtual field, generated or
//! user-authored, now warns and falls back uniformly on failure; see
//! `template.rs`'s module doc). [`split_virtual_key`] is the one
//! src→`(provider, field)` split shared by generation here and
//! `bind.rs`'s resolution lookup. Every expression is **pure
//! jinja** — string composition over `scanline.*`/`scanline.theme.*` refs
//! the engine resolves in-process from the local put payload (never a
//! daemon round trip for those refs), coloured by libbeachcomber's
//! `fg`/`bg`/`bold`/`dim` filters. Not one of them spawns a process; see
//! "Pure jinja, not `exec()`" in the expression-templates section below.
//! Each one lives in its own file — `src/templates/<field>.jinja`, pulled in
//! with `include_str!` and emitted verbatim — formatted by
//! `scripts/fmt-templates.sh` (djlint, pinned) and guarded by
//! `tests/templates_fmt_test.rs`. Every one of the
//! twelve renders CELL-FOR-CELL identically to the native it stands in for,
//! which is what `tests/generated_equivalence_test.rs` asserts (three
//! fixtures × two widths each, plus a whole-statusline comparison of the
//! real default layout bound
//! through a `CombBinder` against the same layout bound through a
//! `NativeBinder`); the one residual assumption is named in
//! [`TEMPLATE_MODEL`]'s doc.
//!
//! **The generated-default contract: measure like the native, paint via the
//! expression.** All twelve reference `widget.width`, so all twelve take
//! spec §3.1's width-deferred path — including the five whose rendering does
//! not actually depend on the width and only carry the `defer` block as a
//! marker.
//! That uniformity is not tidiness, it is the correctness property. A
//! *non*-deferred generated default binds a
//! [`RenderableWidget`](crate::widgets::renderable::RenderableWidget), whose
//! `measure` is the sum of its own painted cells — and several natives
//! deliberately measure something else. `workspace::ClaudeChangesWidget::measure`/
//! `git::GitChangesWidget::measure` (the content-sized stats pair, comb-
//! model-correction plan Task 5) each return `max(own, sibling)` so the
//! pair's two rows solve to the same width; a renderable measuring only its
//! own content solves narrower, and the two rows misalign. Per-widget paint
//! equality does not save you there, because the divergence happens in the
//! SOLVE, before paint. A
//! deferred node instead binds
//! [`DeferredWidget`](crate::widgets::deferred::DeferredWidget), which
//! delegates `measure` straight to the native of the same `src` — so layout
//! is native-identical by construction for every generated default, whatever
//! measure rule that native has now or grows later, and the expression owns
//! paint alone. Any future generated default must reference `widget.width`
//! for the same reason.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cache;
use crate::comb_config;
use crate::debug_log;

// ─── toml quoting ───────────────────────────────────────────────────────────

/// Renders `s` as a TOML **multi-line basic string** (`"""..."""`) — the
/// readable form a generated expression's template file (`src/templates/
/// <field>.jinja`, see the expression-templates section) and the gitstats
/// script use. TOML doesn't need a literal
/// newline escaped inside a multi-line string — it stays a literal newline
/// in both the source text and the parsed value — so `s`'s own line breaks
/// pass straight through.
///
/// Quotes are left BARE rather than escaped (`\"`): legal per the TOML spec
/// for one or two adjacent quote characters, and the whole point of the
/// multi-line form is a jinja string literal like `"claude.ai"` reading as
/// `"claude.ai"` in the file, not `\"claude.ai\"`. Only three-in-a-row
/// (`"""`) is ambiguous with the closing delimiter, which is why that case
/// is asserted against below rather than silently escaped — nothing
/// scanline generates should ever produce one (audited: none of the twelve
/// expressions or the gitstats script do), so a future occurrence needs a
/// real look, not a silent fix-up.
///
/// Backslash is escaped (`\\`) since it always begins a TOML escape
/// sequence — none of scanline's own generated content contains one today,
/// but a correct emitter escapes it as a matter of course rather than
/// assuming the input never will. A line ending in an unescaped backslash is
/// asserted against too: TOML reads that as a line-continuation escape and
/// would swallow the following newline (and any leading whitespace on the
/// next line), silently corrupting the value.
///
/// TOML trims the newline immediately following the opening `"""` (spec), so
/// one is inserted here for readability — the file's content starts on its
/// own line rather than butting up against the delimiter. The closing `"""`
/// goes directly after `s`'s last character with no newline in between, so
/// the parsed value's tail matches `s` exactly — no trailing `\n` the caller
/// didn't ask for.
fn toml_multiline_string(s: &str) -> String {
    debug_assert!(
        !s.contains("\"\"\""),
        "TOML multi-line basic string content contains a literal triple-quote, which is \
         ambiguous with the closing delimiter: {s:?}"
    );
    debug_assert!(
        s.lines().all(|l| !l.ends_with('\\')),
        "TOML multi-line basic string content has a line ending in a trailing backslash — TOML \
         reads that as a line-continuation escape and would swallow the following newline: {s:?}"
    );
    let mut body = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => body.push_str("\\\\"),
            '\n' | '\t' | '\r' => body.push(ch),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                body.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => body.push(c),
        }
    }
    format!("\"\"\"\n{body}\"\"\"")
}

// ─── generate ───────────────────────────────────────────────────────────────

/// Builds the whole `10-scanline.toml` text: a `[providers.gitstats]`
/// script-provider stanza (comb-model-correction plan Task 3 — see
/// [`generate_gitstats_stanza`]), skipped entirely when `gitstats` is
/// already in `user_defined_providers`; then a `[providers.scanline.virtual]`
/// block (Task 8, spec §3.3a) — one entry per [`GENERATED_ROW_PRIMITIVES`]
/// name not already present in `user_defined_virtual` (sourced from
/// `comb_config::user_virtual_fields_excluding`, so last run's own output
/// in `10-scanline.toml` is never mistaken for a user override — see the
/// module doc; `user_defined_providers` is `comb_config::user_provider_names`,
/// the equivalent skip source for a whole provider name rather than a
/// virtual field). Nothing is parameterised: a generated expression is the
/// verbatim content of its `src/templates/<field>.jinja` file. (The old
/// `exe` parameter — the absolute path a generated expression spliced in as
/// `exec()`'s command — went with the last `exec()` call; `ResyncState::
/// exe_path` still tracks the binary's path as a resync trigger.)
///
/// Before returning, the whole text is round-tripped through
/// `toml::from_str` — an unparsable drop-in would block beachcomber's
/// restart gate, so scanline must never write one. A failure here means a
/// bug in this function, not bad input, so debug builds panic loudly;
/// release builds log and return an empty string (an empty conf.d file
/// generates nothing, which is safe).
pub fn generate(
    user_defined_virtual: &BTreeSet<(String, String)>,
    user_defined_providers: &BTreeSet<String>,
) -> String {
    let mut out = String::new();
    out.push_str(
        "# Generated by claude-scanline — do not edit; override in a later drop-in (e.g. 20-mine.toml).\n",
    );

    if !user_defined_providers.contains(GITSTATS_PROVIDER_NAME) {
        out.push_str(&generate_gitstats_stanza());
    } else {
        debug_log!(
            "materialise: skipping provider {:?} — user's config.toml already defines \
             [providers.{}]",
            GITSTATS_PROVIDER_NAME,
            GITSTATS_PROVIDER_NAME
        );
    }

    out.push_str(&generate_virtual_block(user_defined_virtual));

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
fn generate_virtual_block(user_defined_virtual: &BTreeSet<(String, String)>) -> String {
    let mut lines = String::new();
    for field in GENERATED_ROW_PRIMITIVES {
        if user_defined_virtual.contains(&("scanline".to_string(), field.to_string())) {
            continue;
        }
        let Some(expr) = generated_virtual_stanza("scanline", field) else {
            continue;
        };
        lines.push_str(&format!("{field} = {}\n", toml_multiline_string(expr)));
    }
    if lines.is_empty() {
        return String::new();
    }
    format!("\n[providers.scanline.virtual]\n{lines}")
}

// ─── gitstats prototype provider (comb-model-correction plan Task 3) ───────
//
// comb's own built-in `git` provider (`beachcomber/src/provider/git.rs`)
// already serves branch/detached (`head`), ahead/behind/upstream/state/...
// (`refs`), unstaged lines_added/lines_removed/lines_staged_added/
// lines_staged_removed (`diff`), and staged/unstaged/untracked/conflicted/
// dirty (`status`) — every workdir-diffstat and branch-metadata field the
// git widgets need. `gitstats` originally prototyped the branch-vs-default
// delta too (no comb equivalent at the time); that half was superseded
// within a day when comb grew a `lineage` source
// (`lines_added_default`/`lines_removed_default`, plus a `_parent` pair —
// beachcomber develop `79a0bf6`/`2ab5120`) — `git_changes.jinja` now reads
// those `git.*` fields directly, and `gitstats` exists only for what comb
// STILL lacks: the worktree name (comb's gitdir resolver never surfaces it
// as a field). `files_changed` isn't declared here either — `git_changes.jinja`
// derives it as `git.staged + git.unstaged`, which is exactly what the
// native's own `git::try_comb` already computes it as (see that function's
// doc).
//
// Prototyped as config first (a generated script provider) rather than
// asking comb to grow these fields itself, per the plan's decisions of
// record — the delta half was proven here and proposed upstream, and comb
// accepted it as a built-in `git` field almost immediately; `worktree`
// stays prototyped the same way pending the same ask.
//
// Version gate: `lines_added_default`/`lines_removed_default` only exist on
// a daemon build carrying the `lineage` source (beachcomber develop,
// unreleased as of this writing). Against an older daemon (e.g. released
// 0.9.1) those two refs simply miss — `git_changes.jinja`'s `| default(0)`
// guards render the delta fallback blank rather than erroring, same as any
// other comb miss. This resolves itself at the existing 0.10.0 release
// gate (see the handover); no separate action needed here.

/// The `[providers.gitstats]` name — checked against `user_defined_providers`
/// in [`generate`] the same way a virtual field checks `user_defined_virtual`.
const GITSTATS_PROVIDER_NAME: &str = "gitstats";

/// The gitstats script provider's `sh -c` command text (the daemon already
/// runs a script provider's `command` via `sh -c`, so this is the literal
/// script body, not a `sh -c '...'` wrapper). Produces one `KEY=value` line
/// (`output = "kv"`, so the value round-trips as a *string*, though
/// `worktree` is only ever consumed as one).
///
/// Mirrors `git::worktree_name_from_gitdir`'s parse — kept in lockstep by
/// hand, since there is no implementation shared between a Rust binary and
/// a POSIX shell one-liner. Exits 0 with an empty field outside a git repo
/// (the `git rev-parse --is-inside-work-tree` guard).
///
/// The branch-delta fields the prototype originally carried
/// (`delta_added`/`delta_removed`) are GONE: comb's built-in git provider
/// grew a `lineage` source (beachcomber develop `79a0bf6`/`2ab5120`)
/// serving `lines_added_default`/`lines_removed_default` (and a
/// `_parent` pair), which supersedes them — the generated expressions
/// read those directly. `worktree` is the one field comb still lacks.
///
/// Lives in `src/templates/gitstats.sh` alongside the jinja templates, for
/// the same reason they do: it is emitted verbatim, so the file in this repo
/// and the `command` in `10-scanline.toml` are the same bytes. djlint does
/// not touch it (`scripts/fmt-templates.sh` formats `*.jinja` only).
const GITSTATS_SCRIPT: &str = include_str!("templates/gitstats.sh");

/// The `[providers.gitstats]` stanza: path-scoped, `output = \"kv\"`,
/// poll(30s) + watch on `.git/index`/`.git/HEAD` — the same relative-pattern
/// shape beachcomber's own built-in `git` provider's `status`/`head` sources
/// use for their `WatchAndPoll`/`Watch` invalidation
/// (`beachcomber/src/provider/git.rs`'s `status_meta`/`head_meta`), so
/// relative watch patterns for a path-scoped script provider are a
/// proven-working shape, not a guess. `fields` uses the plan-2 table-form
/// convention (all `"string"` — kv output never emits anything else, see
/// `GITSTATS_SCRIPT`'s doc).
fn generate_gitstats_stanza() -> String {
    format!(
        "\n[providers.gitstats]\nscope = \"path\"\noutput = \"kv\"\ncommand = {command}\nfields = {{ worktree = \"string\" }}\n\n  [providers.gitstats.invalidation]\n  poll = \"30s\"\n  watch = [\".git/index\", \".git/HEAD\"]\n",
        command = toml_multiline_string(GITSTATS_SCRIPT),
    )
}

// ─── generated virtual fields (Task 8) ──────────────────────────────────────

/// Basename of the generated conf.d file — shared between [`generated_path`]
/// and the `comb_config` `_excluding` reader the skip decision uses, so
/// neither can drift apart on what "the generated file" means.
pub const GENERATED_FILENAME: &str = "10-scanline.toml";

/// Bumped whenever any primitive's expression text below changes, or the
/// shape of what `generate` writes changes (comb-model-correction plan
/// Task 2: the `[providers.<plugin>]` stanzas stopped being emitted; Task 3:
/// a `[providers.gitstats]` stanza started being emitted, and
/// `git_changes`/`git_branch`'s expressions re-pointed at `git.*`/
/// `gitstats.*`; Task 4: a new `cache` primitive was added; Task 4 addendum:
/// `cache` split into the `cache_hit`/`cache_churn` column pair; 2026-09-03:
/// `git_changes`/`git_branch`/`claude_changes` re-pointed at the glyph-aligned,
/// parent-based expressions — see `widgets::git`'s module doc; 2026-09-03,
/// second: every one of the twelve went pure jinja, dropping `exec()`
/// entirely — see the expression-templates section's "Pure jinja, not
/// `exec()`"; 2026-09-03, third: every generated expression (and the
/// gitstats `command` script) switched from one concatenated single-line
/// TOML string to a multi-line TOML basic string, one template statement per
/// line — see [`toml_multiline_string`]; the rendered output is unchanged,
/// only the on-disk file's readability; 2026-09-03, fourth: the templates
/// moved out of Rust line arrays into `src/templates/*.jinja` and are
/// djlint-formatted, so the emitted expressions gained the formatter's
/// indentation — again render-identical, on-disk readability only).
/// `resync_if_needed`
/// compares this against the persisted value and treats a mismatch as a
/// regeneration trigger (alongside the exe path) — otherwise a binary
/// upgrade would never rewrite a generated file that's already sitting on
/// disk with content `resync_if_needed`'s other triggers don't otherwise
/// consider stale (an old-shape file whose virtual block still byte-matches
/// what the new `generate` would write for that block alone would never
/// regenerate — its now-orphaned `[providers.<plugin>]` stanzas, or a
/// missing `[providers.gitstats]`, would sit there forever without this).
const GENERATOR_VERSION: u32 = 17;

/// The twelve row primitives `generate` writes a default virtual field for.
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
    "cache_hit",
    "cache_churn",
];

/// First `.` splits `src` into `(provider, field)` — beachcomber virtual
/// fields are strictly two-segment pairs, so a src with more than two
/// segments (e.g. a nested provider field `p.sub.field`) or no dot at all
/// returns `None`. Shared by [`generated_virtual_stanza`] here and
/// `bind.rs`'s resolution lookup (`CombBinder::resolve`), so both agree on
/// what counts as a virtual-overridable src.
pub fn split_virtual_key(src: &str) -> Option<(&str, &str)> {
    let (provider, field) = src.split_once('.')?;
    if field.contains('.') {
        None
    } else {
        Some((provider, field))
    }
}

// ─── expression templates ───────────────────────────────────────────────────
//
// Every primitive below is one file under `src/templates/`, pulled in at
// compile time with `include_str!` and emitted VERBATIM into the generated
// TOML (see [`toml_multiline_string`]) — so what a user reads inside the
// `"""` strings of `10-scanline.toml` is byte-for-byte the file in this
// repo, indentation included. There is no splicing left at all: a template
// is a static file, not a format string. (It used to be an array of `&str`
// lines joined in Rust, with an `@EXE@` marker replaced by the binary's own
// absolute path for the `exec()` calls the first cut painted through. Both
// are gone — the expressions went pure jinja on 2026-09-03, which left the
// marker inert, and the line arrays were not something a formatter could
// reach.)
//
// `scripts/fmt-templates.sh` is the formatter — djlint at a pinned version,
// run through `uvx`. `tests/templates_fmt_test.rs` re-runs it in check mode
// when djlint is reachable and enforces the shared-block invariant below
// everywhere.
//
// Every primitive is written in the **template form** of libbeachcomber's one
// expression syntax (`{%- set -%}` … `{{- … -}}`), not the bare-expression
// form the first cut used. Three reasons, each of them load-bearing for
// cell-parity with the natives:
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
//    parsing possible. It sees straight through a `{# comment #}`, though —
//    probed before the shared-block markers below were adopted.
//
// **Canonical bare refs, with one exception.** Every ref is written bare
// (`scanline.git.branch`) so it resolves through the virtual-field layer. The
// exception is a ref whose first two segments spell the *enclosing* generated
// field's own `(provider, field)` name: `scanline.model.…` inside
// `scanline.model`, `scanline.api_status.…` inside `scanline.api_status`.
// `build_context_json` treats a `Resolved(p, f)` as virtual whenever
// `vf.is_virtual(p, f)`, so a bare self-named ref recurses into the field
// being evaluated and dies with "virtual field cycle detected" (confirmed
// live). Those two — for THIS reason — use the `cache.` prefix
// (`cache.scanline.model.short`), which is a `Ref::CacheField`: documented as
// the raw cached value and by design not routed through virtual fields. Both
// ends stay correct — scanline's own engine answers `cache.scanline.*`
// in-process from the put payload (`template.rs`'s `is_scanline_key`), and an
// external consumer gets the daemon's raw cached field.
//
// `cache_hit.jinja`/`cache_churn.jinja` also use the `cache.` prefix
// (`cache.scanline.cache`), but not for self-cycle avoidance — their own
// enclosing field names are `cache_hit`/`cache_churn`, not `cache`, so a
// bare `scanline.cache.hit_pct` would no longer recurse. The underlying
// payload field is still named `cache` (the split renamed the widgets, not
// the data), and the prefix form is kept anyway: both halves of the pair
// read the exact same raw cached value the combined `scanline.cache`
// primitive they replace used to, unchanged by the split — see
// [`TEMPLATE_CACHE_HIT`]'s own doc.
//
// **Pure jinja, not `exec()`** (2026-09-03). Every expression here composes
// its own SGR escapes in-process. Nothing spawns a process.
//
// The first cut painted through `exec("<abs path>", "render",
// "bar"|"spark"|"span", …)` — `render_cli.rs`'s generic fragment renderers,
// reached by spawning this same binary again. That cost one process per
// fragment: 21 `exec()` sites across the twelve expressions, 13–16 actual
// spawns for the default two-row layout, measured at ~128ms per render
// against ~54ms for the natives. Almost none of that was spawn cost — a
// bare `render span` measures ~3.4ms standalone — but
// `libbeachcomber::exec::run` polls a child with a doubling 1ms→10ms
// backoff, so a ~3ms child is typically only collected on the 7ms tick, and
// the deferred stage alone accounted for ~92ms of the ~128.
//
// What made the conversion possible is that a widget's rendered fragment is
// ANSI text, parsed back into cells by `ansi::parse_fragment` either way —
// so an expression only has to produce a string that PARSES to the same
// cells, not the same bytes. libbeachcomber's `fg`/`bg`/`bold`/`dim` filters
// emit exactly the SGR forms `grid::sgr_for` does, each closing with a full
// reset, so segments concatenate with `~` without style leaking across a
// join, and an empty segment contributes nothing at all (the filters
// short-circuit on empty input before even parsing their colour) — which is
// what lets every conditional `("…" if cond else "")` segment stay a plain
// ternary. The coloured-string primitives are then direct: one `~`-joined
// chain per row. The bars need one `{%- for -%}` per bar, walking columns
// and emitting a styled cell each — see the `bar-cells` block below, which
// reproduces `widgets::bar::paint_bar`'s cell rules; `api_sparkline` the
// same, one `(glyph | fg(colour))` per bucket.
//
// `render_cli.rs` itself stays: `claude-scanline render bar|spark|span` is a
// documented public surface for a plugin author writing their own widget in
// a shell script, where there is no jinja to compose in.
//
// ─── shared blocks, denormalised ────────────────────────────────────────────
//
// libbeachcomber's `eval` compiles one standalone expression with no loader,
// so a template cannot `{% include %}` or `{% import %}` anything: a fragment
// two templates share has to be COPIED into both files. Each copy is fenced
// by a pair of jinja comments — `{#- <name>:begin -#}` … `{#- <name>:end -#}`
// — and `tests/templates_fmt_test.rs` extracts every copy by those fences and
// asserts they all match, modulo leading whitespace (djlint indents a block
// to whatever depth it sits at, and indentation between trimmed tags is
// render-neutral). Comments are the right marker because MiniJinja erases
// them completely: they render to nothing, `discover_refs` sees the refs
// around them, and `{#-`/`-#}` eat the newline on each side exactly like
// `{%-`/`-%}` do — all four probed before this shape was adopted.
//
// A block takes its parameters through plain locals the CALL SITE sets
// immediately above it (`_b…` for `bar-cells`, `_u…`/`_t…`/`_p…`/`_s…`/`_d…`
// for the others), which is what lets the block body itself stay literally
// identical everywhere. Block-internal scratch names carry an `x`
// (`_bxns`, `_uxr`, …) so a call site can never collide with one.
//
//  * `bar-cells` (8 copies: context_bar, model, rate_5h ×4, rate_7d ×2) —
//    `widgets::bar::paint_bar` as a `{%- for -%}`, one styled cell per
//    column, accumulated into `_bxns.s` and emitted by the trailing
//    `{{- -}}`. In: `_bw` (width), `_bfilled` (filled cells, clamped by the
//    block as `paint_bar` clamps), `_bfill` (fill colour), `_bfromright`
//    (fill grows from the right edge), `_bmk`/`_bmc` (marker column and its
//    glyph — `▏` everywhere but context_bar's `!`), `_bmfg` (the fg that
//    glyph forces, `""` for "marker cell takes its region's ordinary fg"),
//    `_btext` (overlay text) and `_blfg` (the fg its non-space characters
//    take over the UNFILLED region — `th.bar_label_fg` everywhere but
//    context_bar, which colours label text with the fill colour).
//    `th.bar_empty`/`th.bar_dark_fg` are baked in rather than passed.
//
//    It reproduces `paint_bar`'s cell rules exactly (see that function's
//    doc): filled cells get `bg fill, fg bar_dark_fg, bold`; unfilled cells
//    get `bg bar_empty`, with non-space text (and the marker cell)
//    additionally `fg _blfg, bold`; past the end of the text every remaining
//    column is a plain `bar_empty` space with the marker IGNORED — which is
//    why `_bxh` ("is there a text character for this column at all") gates
//    the first two arms rather than just selecting the character.
//
//    **Column cursor, not character index.** `_bxns.c` is the column and
//    `_bxns.i` the character index; they diverge the moment a width-2
//    character appears, exactly as `paint_bar`'s own `col`/`idx` do. The
//    width rule here is one column per character except for the two width-2
//    glyphs `model.jinja`'s name field can append (`⚡`, `💭`) — the same
//    display-width assumption [`TEMPLATE_MODEL`]'s doc already names, now
//    shared by the painting half. The `{%- if _bxns.c < _bw -%}` guard is
//    `paint_bar`'s `while col < width`: `range(_bw)` is an upper bound on
//    the iteration count (each pass advances the column by at least one),
//    and the guard turns the surplus passes into no-ops.
//
//    A marker index equal to the bar's own width can never match a column,
//    which is what lets a call site with no marker pass the width as the
//    index — the convention the `dual-bar` and overage call sites use.
//
//  * `dual-bar` (2 copies: rate_5h, rate_7d) — `paint_dual_bar`
//    (`widgets::rate`) as three fragments concatenated: the right-to-left
//    usage bar with its pace marker, the `  LABEL  ` centre strip, and the
//    left-to-right time bar. Concatenating fragments is sound because every
//    `fg`/`bg`/`bold` filter closes its segment with `\x1b[0m`, so no style
//    leaks across a join. In: `_dp` (usage percent), `_dr` (remaining
//    seconds), `_dtp` (elapsed-time percent), `_dl` (the two-character row
//    label); it reads `w`/`lw`/`rw`/`alignleft`/`th` from the enclosing
//    `rate-preamble`. Contains a `usage-color`, a `time-str` and two
//    `bar-cells` copies of its own.
//
//  * `rate-preamble` (2 copies: rate_5h, rate_7d) — each window's usage
//    percent and remaining seconds, the three column widths, each window's
//    elapsed-time percent, and — the cross-row part — each window's
//    marker/text collision flag, which is what `consistent_text_align`
//    (`widgets::rate`) is computed from. Both rows derive the SAME two flags
//    from BOTH windows, exactly as the native does, which is why a row's own
//    alignment cannot be derived from its own window alone. No parameters.
//
//  * `usage-color` (3 copies: model, and one inside each `dual-bar`) —
//    `usage_color` (`config::ColorConfig`). In: `_up` (usage percent),
//    `_utp` (time percent). Out: `ucol`.
//
//  * `time-str` (3 copies: rate_5h's overage arm, and one inside each
//    `dual-bar`) — `format_time_remaining` (`widgets::rate`). In: `_tr`
//    (remaining seconds). Out: `_tts`.
//
//  * `parse-iso` (2 copies, both in api_sparkline) —
//    `timeutil::parse_iso_to_unix_secs`. In: `_praw` (the raw timestamp,
//    which the call site MUST bind to a local first — MiniJinja's
//    meta-analysis cannot see through the slices this block does, so slicing
//    a ref directly would silently drop every ref in the whole template).
//    Out: `_pe` (epoch seconds) and `_pok` ("was it parsable at all").
//    `_pok` mirrors the native's own early `None` (a missing/short/non-string
//    value); a value that passes it but still isn't numeric makes `| int`
//    raise, which fails the field — and the warn-and-fallback policy then
//    falls the widget back to the native, which is the right answer for
//    unparsable input anyway.
//
//  * `status-color` (2 copies, both in api_status) —
//    `component_status_color` (`widgets::api_status`). In: `_sc` (the status
//    string). Out: `col`.
//
//  * `defer` (5 copies: git_changes, git_branch, claude_changes, cache_hit,
//    cache_churn) — one `{%- set _w = widget.width -%}` line, bound and
//    never read, purely to satisfy `TemplateEngine::widget_defers`. The
//    other seven templates read `widget.width` for real. See the
//    uniform-deferral contract in this module's doc for why every generated
//    default must defer, measure divergence being the reason.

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
/// the sentinel `w` when untriggered (below `CONTEXT_WARN_PCT`, whose 65 is
/// spelled as a literal in the template — mirroring
/// `widgets::context::CONTEXT_WARN_PCT`, see its doc for the operator
/// decision), matching the `bar-cells` convention that an index equal to the
/// width never matches a real column — so `collides` needs no separate "is a
/// marker even present" guard.
///
/// `text` is always built to exactly `w` characters (`pstart` leading
/// spaces, then `label` sliced to `span = pend - pstart` chars, then
/// trailing spaces out to `w`) — a deliberate uniform shape, not just the
/// non-colliding case's incidental one: it guarantees the `bar-cells`
/// per-column walk (`widgets::bar::paint_bar`'s, reproduced) never runs past
/// the end of the text before reaching `mcol`, which matters because that
/// walk only honours the marker on a column it still has a text character for —
/// past the end of a too-short string it silently falls back to a plain
/// `bar_empty` cell, marker included. Slicing `label` to `span` (rather than
/// splicing it in whole) reproduces the native's own truncation for a bar
/// narrower than the label: `pct_chars[i - pct_start]` is only read for
/// `i < pct_end`, so a label that would overhang `pend` loses its tail in
/// the native too, not just at the marker's own cell.
const TEMPLATE_CONTEXT_BAR: &str = include_str!("templates/context_bar.jinja");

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
const TEMPLATE_MODEL: &str = include_str!("templates/model.jinja");

/// `scanline.rate_5h` (width-deferred): `widgets::rate::paint_rate_top_row` —
/// the overage countdown bar when `rate.overage` is set, otherwise the 5H
/// `dual-bar` with its text alignment derived from BOTH windows.
///
/// The overage arm is `paint_overage_bar` (`widgets::rate`) as two fragments:
/// the red bold `OVER…` label, then a green elapsed-time bar with the
/// remaining time CENTRED in it (Rust's `{:^n}` puts the odd column on the
/// right, which the `ogap // 2` split reproduces).
const TEMPLATE_RATE_5H: &str = include_str!("templates/rate_5h.jinja");

/// `scanline.rate_7d` (width-deferred): `widgets::rate::paint_rate_bottom_row`
/// — always the 7D `dual-bar`, with alignment derived from both windows in
/// normal mode and from the 7D window alone in overage mode (where the 5H row
/// has become the overage bar and no longer carries a percentage).
const TEMPLATE_RATE_7D: &str = include_str!("templates/rate_7d.jinja");

/// `scanline.git_changes` (width-deferred by marker only — its rendering
/// does not use the width; see the module doc's generated-default contract.
/// The marker matters here more than most: this primitive pairs with
/// `claude_changes` in the content-sized stats column (col4, comb-
/// model-correction plan Task 5) — `GitChangesWidget::measure` returns
/// `max(own, sibling)`, so measuring like the native is what keeps the
/// column's two rows aligned; see `widgets::git`'s module doc):
/// `widgets::git::top_runs`/`parent_runs`, re-pointed at comb's own `git.*`
/// provider for workdir diffstats/dirty (comb-model-correction plan Task 3
/// — see the gitstats module section's doc for exactly which fields comb
/// already serves) and, for the clean-tree parent-branch delta fallback,
/// `git.lines_added_parent`/`git.lines_removed_parent` — comb's own
/// `lineage` source (beachcomber develop `79a0bf6`/`2ab5120`); `gitstats`
/// serves only `worktree`, the one fact comb still lacks. `fc` (files
/// changed) is derived as `git.staged + git.unstaged` — the SAME formula the
/// native's own `git::try_comb` uses (`(staged + unstaged) as u32`, from
/// those two comb fields directly), so this is not an approximation.
///
/// **Glyph-aligned stats column, no dimming** (2026-09-03, operator
/// decision — see `widgets::git`'s module doc): `dot` now reproduces the
/// widget's `show`, not `show and dirty` — the dirty dot is the WORKDIR
/// MODE'S leading glyph now, not a conditional trailing marker, so it leads
/// whenever this arm renders at all. The old `"--dim"` flags are gone
/// entirely: the parent-delta arm's glyph (`th.blue`, the relationship
/// colour) and numbers (`th.green`/`th.red`, full brightness) now carry the
/// "not uncommitted work" signal the dimming used to.
///
/// Every ref defaults defensively (`| default(0)`/`| default(false)`): these
/// are now genuine daemon fetches that can legitimately miss (no `git`
/// cache entry yet, or on a pre-lineage daemon build where
/// `lines_added_parent`/`lines_removed_parent` don't exist at all — see
/// the gitstats module section's doc for the version gate), unlike the old
/// `scanline.git.*` refs, which were always fully populated
/// (`ScanlineValues::git`'s serialisation never omits a field). `| int` on
/// top of `| default(0)` costs nothing when the source is already numeric
/// and guards against a still-string-typed daemon build.
///
/// A tree that is neither dirty nor has any changed lines, with no parent
/// delta either, renders as a genuinely EMPTY row (zero cells) — `show`/
/// `showdelta` both false leaves every segment of the chain below an empty
/// string, and `fg` short-circuits an empty segment to nothing at all rather
/// than a stray escape pair.
const TEMPLATE_GIT_CHANGES: &str = include_str!("templates/git_changes.jinja");

/// `scanline.git_branch` (width-deferred by marker only — this primitive's
/// own measure is uncoupled: it pairs with `cwd` in the flex-grow identity
/// column now, and both get the same CSS flex rule instead of a measure
/// coupling; see `widgets::git`'s module doc):
/// `widgets::git::bottom_runs`, re-pointed at comb's own `git.branch`/
/// `git.ahead`/`git.behind` (comb-model-correction plan Task 3) and
/// `gitstats.worktree` — including the two shapes the first cut collapsed —
/// a branch that CONTAINS the worktree name has that substring recoloured
/// cyan in place (via `split(wt, 1)`) instead of the name being appended a
/// second time, and a repo with no branch at all renders the worktree alone
/// rather than a bare glyph pair.
///
/// `br`/`wt`/`bp` default to `""` (falsy, same as the native's `None`)
/// rather than erroring on a miss — see [`TEMPLATE_GIT_CHANGES`]'s doc for
/// why every ref here now needs a defensive default.
///
/// **`(parent)` parenthetical** (2026-09-03, operator decision — see
/// `widgets::git`'s module doc): `showp` reproduces
/// `bottom_runs`'s own omission rule (unknown/empty parent, or parent equal
/// to the current branch) exactly, and the parenthetical — no glyph inside
/// it, just `" (" ~ bp ~ ")"` in `th.blue`, the relationship colour —
/// trails everything else, worktree tail included, same as the native.
const TEMPLATE_GIT_BRANCH: &str = include_str!("templates/git_branch.jinja");

/// `scanline.claude_changes` (width-deferred by marker only — its rendering
/// does not use the width, but the marker still matters: this primitive
/// pairs with `git_changes` in the content-sized stats column (col4, comb-
/// model-correction plan Task 5) and `ClaudeChangesWidget::measure` returns
/// `max(own, sibling)`, so measuring like the native is what keeps the
/// column's two rows aligned; see `widgets::workspace`'s module doc):
/// `widgets::workspace::top_runs`. Each separator
/// space is now conditional on there actually being a run either side of it,
/// so an idle row is empty rather than one blank cell wide; the spinner frame
/// indexes the same four glyphs by `scanline.now % 4`.
///
/// **Glyph-aligned stats column** (2026-09-03, operator decision — see
/// `widgets::workspace`'s module doc): `show` reproduces the native's own
/// "is there anything to paint at all" check, and — when true — a plain
/// (unstyled) pencil prefix (U+270E) leads everything else, matching
/// `git_changes`'s dot/branch-glyph prefixes in the paired col4 row.
const TEMPLATE_CLAUDE_CHANGES: &str = include_str!("templates/claude_changes.jinja");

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
const TEMPLATE_CWD: &str = include_str!("templates/cwd.jinja");

/// `scanline.api_sparkline` (width-deferred): `widgets::api_status::
/// paint_sparkline_row`, buckets and all — the first cut could only emit a
/// fixed row of quiet cells because a bare expression cannot loop over
/// `incidents`.
///
/// `{%- for -%}` is what makes it expressible: one loop walks the incidents
/// (parsing each ISO timestamp inline through the `parse-iso` block) into a
/// list of `[rank, first_bucket, last_bucket]` triples, and a second walks
/// the buckets, resolving each cell's severity — the same `max(rank)`
/// overlap rule `build_hourly_buckets` applies, arrived at from the other
/// side — and appending one `(glyph | fg(colour))` per bucket. The glyph
/// ramp is `widgets::api_status::spark_glyph`'s, spelled out: `▁ ▃ ▅ █` for
/// ranks 0-3.
const TEMPLATE_API_SPARKLINE: &str = include_str!("templates/api_sparkline.jinja");

/// `scanline.api_status` (width-deferred): `widgets::api_status::
/// paint_status_row` — the full bg-coloured sections at width ≥ 24 and the
/// compact letter strip below it, both driven by a `{%- for -%}` over
/// `components`. Looping is what removes the first cut's positional
/// mislabelling: `collect::extract_components` only pushes a component that
/// is actually present, so a short array shifted every later index and could
/// label API's status as claude.ai's.
///
/// The compact variant's one trailing plain space is emitted as
/// `{{- (" " if comps else "") -}}`, unstyled. That is sound, not a
/// shortcut: every preceding section ends with `\x1b[0m` (each carries a
/// background, so its `bg` filter always closes it), so the space parses back
/// as a default-styled cell — which is exactly what `paint_status_compact`
/// writes there. It used to be literal template text between an untrimmed
/// `{%- if comps %}` and `{% endif -%}`; the ternary says the same thing
/// without a whitespace-significant seam a formatter can break (djlint
/// splits that pair across two lines, turning the space into a newline plus
/// an indent).
const TEMPLATE_API_STATUS: &str = include_str!("templates/api_status.jinja");

/// `scanline.cache_hit` (width-deferred by marker only — content-sized,
/// like the `git_changes`/`git_branch` pair; couples with `cache_churn` as
/// a column pair, see the module doc's generated-default contract):
/// `widgets::cache_stats::CacheHitWidget`. Was the left half of the single
/// combined `scanline.cache` primitive (comb-model-correction plan Task 4:
/// `▹99% +1.2k`), split into this column pair so a layout can place the two
/// halves in separate rows.
///
/// The underlying data field is still named `cache` (`ScanlineValues::cache`
/// / `CacheValues`) — the split renamed the WIDGETS, not the payload — so
/// this reads `cache.scanline.cache`, the same `cache.`-prefixed
/// `Ref::CacheField` form the combined primitive used, unchanged by the
/// split. That form matters independent of self-cycle avoidance (this
/// field's own name is now `cache_hit`, not `cache`, so a bare
/// `scanline.cache.hit_pct` would no longer recurse into itself the way it
/// did pre-split — see `model.jinja`/`api_status.jinja` for where that trap
/// still applies): it is documented as the raw cached value, read once,
/// consistently, by both halves of the pair.
///
/// `hp` defaults to `0.0` when unset (never read past the `show` guard)
/// rather than comparing a possibly-null field directly — a bare `hp >= 80`
/// on a JSON `null` is a MiniJinja comparison error, not a falsy value, so
/// the default must land before the first comparison, mirroring
/// `model.jinja`'s `hast` guard around `q.resets_at`.
///
/// Renders nothing when no usage has been seen yet (`hit_pct` null) —
/// mirrors the native's blank-collapse convention. `CacheValues::hit_pct`/
/// `churn` are `None` together only, so checking `hit_pct` alone is
/// sufficient.
const TEMPLATE_CACHE_HIT: &str = include_str!("templates/cache_hit.jinja");

/// `scanline.cache_churn` (width-deferred by marker only — content-sized,
/// like the `git_changes`/`git_branch` pair; couples with `cache_hit` as a
/// column pair): `widgets::cache_stats::CacheChurnWidget`. The right half of
/// the split described in [`TEMPLATE_CACHE_HIT`]'s doc — same `cache.`-prefixed
/// ref form, same reasoning.
///
/// Renders nothing when no usage has been seen yet (`churn` null) — see
/// [`TEMPLATE_CACHE_HIT`]'s doc for why checking `churn` alone is sufficient.
const TEMPLATE_CACHE_CHURN: &str = include_str!("templates/cache_churn.jinja");

/// The exact expression text for one generated primitive — `None` for any
/// `(provider, field)` pair this generator doesn't own, including
/// `("scanline", "session_bar")` (spec §3.3a: height-dependent, native
/// only). This is the canonical source [`generate_virtual_block`] emits
/// from — it returns the `include_str!`'d file content directly, so what
/// lands in `10-scanline.toml` is byte-for-byte the file in this repo.
/// Public for tests that pin individual primitives' expression text
/// (`tests/materialise_test.rs`) or build a fixture from one directly
/// (`tests/bind_test.rs`).
pub fn generated_virtual_stanza(provider: &str, field: &str) -> Option<&'static str> {
    if provider != "scanline" {
        return None;
    }
    match field {
        "context_bar" => Some(TEMPLATE_CONTEXT_BAR),
        "model" => Some(TEMPLATE_MODEL),
        "rate_5h" => Some(TEMPLATE_RATE_5H),
        "rate_7d" => Some(TEMPLATE_RATE_7D),
        "git_changes" => Some(TEMPLATE_GIT_CHANGES),
        "git_branch" => Some(TEMPLATE_GIT_BRANCH),
        "claude_changes" => Some(TEMPLATE_CLAUDE_CHANGES),
        "cwd" => Some(TEMPLATE_CWD),
        "api_sparkline" => Some(TEMPLATE_API_SPARKLINE),
        "api_status" => Some(TEMPLATE_API_STATUS),
        "cache_hit" => Some(TEMPLATE_CACHE_HIT),
        "cache_churn" => Some(TEMPLATE_CACHE_CHURN),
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
    /// `std::env::current_exe()` as of the last resync — a regeneration
    /// trigger, kept for a generated virtual field that embeds this path as
    /// `exec()`'s command, so a binary that's moved (or a fresh install at a
    /// new path) rewrites it even though nothing else changed. No generated
    /// default embeds it today (all twelve are pure jinja), which makes this
    /// trigger inert-but-harmless rather than wrong: it fires a regeneration
    /// that produces identical bytes, and `write_if_changed` then does
    /// nothing.
    pub exe_path: Option<PathBuf>,
    /// [`GENERATOR_VERSION`] as of the last resync — a regeneration trigger:
    /// a binary upgrade that only fixes a generated expression's text (or
    /// changes what shape `generate` writes) must rewrite the file even
    /// though every other trigger is unchanged.
    pub generator_version: u32,
    /// [`fnv1a`] of the content last *successfully* written to the generated
    /// file. The regeneration trigger built on it is a content comparison,
    /// not an existence check: it fires when the file is gone, hand-edited,
    /// reverted, or left stale by a write that failed — so a hand edit or a
    /// failed write gets repaired on the next render rather than sitting
    /// there indefinitely (a virtual field that no longer matches what
    /// `generate` would write is still a perfectly normal user override
    /// today — the uniform warn-and-fallback policy no longer distinguishes
    /// it from any other — but a stale generated file is still worth
    /// correcting on its own terms: it should read as what this binary
    /// actually ships). `None` (an older state file, or one written before a
    /// successful write) forces a resync.
    pub generated_fingerprint: Option<u64>,
}

/// `<cache dir>/materialise-state.json` — derived data, so it belongs in the
/// XDG cache rather than beside the generated config.
pub fn state_path() -> Option<PathBuf> {
    Some(cache::cache_dir()?.join("materialise-state.json"))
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

/// Outcome of [`resync_if_needed`]: whether a resync ran at all, and — only
/// meaningful when it did — whether the generated file's content actually
/// changed as a result. `wrote` comes straight from [`write_if_changed`]'s
/// own return value, so a caller that wants this (the `materialise: resync
/// ran (file written|unchanged)` debug line) never has to read the
/// generated file itself to find out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResyncOutcome {
    pub ran: bool,
    pub wrote: bool,
}

const NO_RESYNC: ResyncOutcome = ResyncOutcome {
    ran: false,
    wrote: false,
};

/// Runs a resync — `generate`, `write_if_changed`, then update and save
/// `state` — when any of three things have moved since the last resync: the
/// state file is missing; the generated file's content no longer hashes to
/// `state.generated_fingerprint` (missing, hand-edited, or left stale by a
/// failed write — see that field's doc); `std::env::current_exe()` differs
/// from `state.exe_path`; or [`GENERATOR_VERSION`] differs from
/// `state.generator_version` (see their doc comments on [`ResyncState`]).
///
/// A resync whose write *fails* persists nothing at all and returns
/// `ran: true, wrote: false`, so the next render retries rather than
/// recording success-implying state over a file that was never written.
///
/// The virtual-field skip set (`comb_config::user_virtual_fields_excluding`)
/// is read fresh on every actual regeneration but isn't itself a tracked
/// trigger: a user editing their own `scanline.*` virtual-field override
/// after the generated file already exists doesn't by itself force a
/// resync. In practice one of the other triggers usually fires first; a
/// config-only edit with nothing else changing can lag until it does.
pub fn resync_if_needed(state: &mut ResyncState, state_path: &Path) -> ResyncOutcome {
    let Some(generated) = generated_path() else {
        debug_log!("materialise: no beachcomber config dir — skipping resync");
        return NO_RESYNC;
    };

    let current_exe = std::env::current_exe().unwrap_or_else(|e| {
        debug_log!(
            "materialise: current_exe() failed ({e}) — generated virtual stanzas will reference an empty path"
        );
        PathBuf::new()
    });

    let state_missing = !state_path.exists();
    // A content comparison, not an existence check — see
    // `ResyncState::generated_fingerprint`. Reading the file costs one small
    // read per render; leaving a stale file in place costs the generated
    // file drifting from what this binary actually ships.
    let on_disk = fs::read(&generated).ok().map(|bytes| fnv1a(&bytes));
    let generated_stale = on_disk.is_none() || on_disk != state.generated_fingerprint;
    let exe_changed = state.exe_path.as_deref() != Some(current_exe.as_path());
    let generator_version_changed = state.generator_version != GENERATOR_VERSION;

    let needs_resync = state_missing || generated_stale || exe_changed || generator_version_changed;

    if !needs_resync {
        return NO_RESYNC;
    }

    debug_log!(
        "materialise: resync triggered — state_missing={state_missing} generated_stale={generated_stale} exe_changed={exe_changed} generator_version_changed={generator_version_changed}"
    );

    let user_defined_virtual: BTreeSet<(String, String)> =
        comb_config::user_virtual_fields_excluding(GENERATED_FILENAME)
            .into_iter()
            .map(|(pair, _expr)| pair)
            .collect();
    // `config.toml` only (never conf.d) — same as the virtual-field skip
    // source's rationale: the generated file's own prior `[providers.
    // gitstats]` output must never be mistaken for a user override.
    let user_defined_providers = comb_config::user_provider_names();

    let content = generate(&user_defined_virtual, &user_defined_providers);
    let wrote = match write_if_changed(&generated, &content) {
        Ok(wrote) => wrote,
        Err(e) => {
            // Persist NOTHING on a failed write. Every field below is
            // success-implying: recording the new exe path (or generator
            // version, or fingerprint) would make the next render skip the
            // resync and permanently leave the *stale* file on disk, out of
            // step with what this binary would generate. Leaving state
            // untouched means the same triggers fire again next render and
            // the write is retried.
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
        debug_log!("materialise: wrote {}", generated.display());
    }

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
