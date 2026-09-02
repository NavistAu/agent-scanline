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
//! per-primitive lookup — the generated-default carve-out (`template.rs`)
//! byte-compares a field's effective expression against it to tell a
//! generated default apart from a user override. [`split_virtual_key`] is
//! the one src→`(provider, field)` split shared by generation here, the
//! carve-out's lookup, and its comparison. Every expression is **pure
//! jinja** — string composition over `scanline.*`/`scanline.theme.*` refs
//! the engine resolves in-process from the local put payload (never a
//! daemon round trip for those refs), coloured by libbeachcomber's
//! `fg`/`bg`/`bold`/`dim` filters. Not one of them spawns a process; see
//! "Pure jinja, not `exec()`" in the expression-templates section below.
//! Every one of the
//! twelve renders CELL-FOR-CELL identically to the native it stands in for,
//! which is what `tests/generated_equivalence_test.rs` asserts (three
//! fixtures × two widths each, plus a whole-statusline comparison of the
//! real default layout bound
//! through a `CombBinder` against the same layout bound through a
//! `NativeBinder`); the one residual assumption is named in [`expr_model`]'s
//! doc.
//!
//! **The generated-default contract: measure like the native, paint via the
//! expression.** All twelve reference `widget.width`, so all twelve take
//! spec §3.1's width-deferred path — including the five whose rendering does
//! not actually depend on the width and only carry [`SET_DEFER`] as a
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
/// readable form a generated expression's `\n`-joined template lines (see
/// [`tmpl`]) and the gitstats script use. TOML doesn't need a literal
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
/// virtual field). `exe` is the absolute path a generated expression would
/// splice in as `exec()`'s command — no expression does today (they are all
/// pure jinja), but it stays plumbed through: it is the resync trigger and
/// the carve-out's comparison key, and a future generated default that does
/// need to spawn something has the `@EXE@` marker waiting for it (see
/// [`tmpl`]).
///
/// Before returning, the whole text is round-tripped through
/// `toml::from_str` — an unparsable drop-in would block beachcomber's
/// restart gate, so scanline must never write one. A failure here means a
/// bug in this function, not bad input, so debug builds panic loudly;
/// release builds log and return an empty string (an empty conf.d file
/// generates nothing, which is safe).
pub fn generate(
    exe: &Path,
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
        lines.push_str(&format!("{field} = {}\n", toml_multiline_string(&expr)));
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
// beachcomber develop `79a0bf6`/`2ab5120`) — `expr_git_changes` now reads
// those `git.*` fields directly, and `gitstats` exists only for what comb
// STILL lacks: the worktree name (comb's gitdir resolver never surfaces it
// as a field). `files_changed` isn't declared here either — `expr_git_changes`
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
// 0.9.1) those two refs simply miss — `expr_git_changes`'s `| default(0)`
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
const GITSTATS_SCRIPT: &str = "\
if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  echo \"worktree=\"
  exit 0
fi
gd=$(git rev-parse --git-dir 2>/dev/null)
wt=\"\"
case \"$gd\" in
  */worktrees/*) wt=${gd##*/worktrees/}; wt=${wt%%/*} ;;
esac
echo \"worktree=$wt\"
";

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

/// Basename of the generated conf.d file — shared between [`generated_path`],
/// the `comb_config` `_excluding` reader the skip decision uses, and Task 9's
/// carve-out provenance check (`TemplateEngine::from_config`), so none of
/// them can drift apart on what "the generated file" means.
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
/// line — see [`tmpl`] and [`toml_multiline_string`]; the rendered output is
/// unchanged, only the on-disk file's readability). `resync_if_needed`
/// compares this against the persisted value and treats a mismatch as a
/// regeneration trigger (alongside the exe path) — otherwise a binary
/// upgrade would never rewrite a generated file that's already sitting on
/// disk with content `resync_if_needed`'s other triggers don't otherwise
/// consider stale (an old-shape file whose virtual block still byte-matches
/// what the new `generate` would write for that block alone would never
/// regenerate — its now-orphaned `[providers.<plugin>]` stanzas, or a
/// missing `[providers.gitstats]`, would sit there forever without this).
const GENERATOR_VERSION: u32 = 15;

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
/// returns `None`. Shared by [`generated_virtual_stanza`] here, `bind.rs`'s
/// resolution lookup (`CombBinder::resolve`), and `template.rs`'s carve-out
/// comparison, so all three agree on what counts as a virtual-overridable
/// src.
pub fn split_virtual_key(src: &str) -> Option<(&str, &str)> {
    let (provider, field) = src.split_once('.')?;
    if field.contains('.') {
        None
    } else {
        Some((provider, field))
    }
}

/// A JSON string literal for `exe`'s absolute path, for splicing into a
/// generated expression as `exec()`'s first argument. No expression uses it
/// today — every one of the twelve is pure jinja — but it stays with
/// [`tmpl`]'s `@EXE@` marker as the escaping half of that vocabulary: JSON
/// string escaping (`\"`, `\\`, ...) is valid minijinja double-quoted string
/// syntax too, so this round-trips exactly for any path — apostrophes
/// included: these are jinja expressions in TOML strings, not shell words.
fn exe_literal(exe: &Path) -> String {
    serde_json::to_string(&exe.to_string_lossy()).expect("a string always serialises")
}

// ─── expression templates ───────────────────────────────────────────────────
//
// Every primitive below is written in the **template form** of
// libbeachcomber's one expression syntax (`{%- set -%}` … `{{- … -}}`),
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
// live). Those two — for THIS reason — use the `cache.` prefix
// (`cache.scanline.model.short`), which is a `Ref::CacheField`: documented as
// the raw cached value and by design not routed through virtual fields. Both
// ends stay correct — scanline's own engine answers `cache.scanline.*`
// in-process from the put payload (`template.rs`'s `is_scanline_key`), and an
// external consumer gets the daemon's raw cached field.
//
// `expr_cache_hit`/`expr_cache_churn` also use the `cache.` prefix
// (`cache.scanline.cache`), but not for self-cycle avoidance — their own
// enclosing field names are `cache_hit`/`cache_churn`, not `cache`, so a
// bare `scanline.cache.hit_pct` would no longer recurse. The underlying
// payload field is still named `cache` (the split renamed the widgets, not
// the data), and the prefix form is kept anyway: both halves of the pair
// read the exact same raw cached value the combined `scanline.cache`
// primitive they replace used to, unchanged by the split — see
// `expr_cache_hit`'s own doc.
//
// **Pure jinja, not `exec()`** (2026-09-03). Every expression here composes
// its own SGR escapes in-process. Nothing below spawns a process.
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
// and emitting a styled cell each — see [`BAR_CELLS`], which reproduces
// `widgets::bar::paint_bar`'s cell rules; `api_sparkline` the same, one
// `(glyph | fg(colour))` per bucket.
//
// `render_cli.rs` itself stays: `claude-scanline render bar|spark|span` is a
// documented public surface for a plugin author writing their own widget in
// a shell script, where there is no jinja to compose in.

/// The deferral marker for a generated default whose own rendering does NOT
/// depend on the solved width. Seven of the twelve read `widget.width` for
/// real (and bind it as `w`): `context_bar`, `model`, `rate_5h`, `rate_7d`,
/// `cwd`, `api_sparkline`, `api_status`. The other five (`git_changes`,
/// `git_branch`, `claude_changes`, `cache_hit`, `cache_churn`) bind it and
/// never read it, purely to satisfy `TemplateEngine::widget_defers` — see
/// the uniform-deferral contract in this module's doc for why every
/// generated default must defer, measure divergence being the reason.
const SET_DEFER: &str = "{%- set _w = widget.width -%}";

/// Joins one primitive's template lines into the newline-separated
/// expression that goes into the TOML as a multi-line basic string (one
/// template statement per line — see [`toml_multiline_string`]), splicing
/// `exe` (already a quoted string literal) in for every `@EXE@` marker. No
/// primitive carries that marker any more — all twelve are pure jinja — so
/// the replacement is a no-op today; it stays as the vocabulary a future
/// generated default that genuinely must shell out would use.
///
/// The parts are separate `&str`s for readability in this file, and every
/// one of them carries its own `{%-`/`-%}`/`{{-`/`-}}` whitespace control on
/// BOTH edges (audited across every array element that feeds this function —
/// none is a bare text fragment relying on juxtaposition with its neighbour),
/// so the `\n` inserted between them is a whitespace-only seam a trimmed tag
/// on either side always eats: the rendered output is byte-identical to the
/// old bare-concatenation form. Built this way rather than with `format!`
/// because a template body is full of `{%`/`{{`, which `format!` reads as
/// its own escape syntax.
fn tmpl(parts: &[&str], exe: &str) -> String {
    parts.join("\n").replace("@EXE@", exe)
}

/// `widgets::bar::paint_bar` as `{%- for -%}` lines — the shared fill-bar
/// primitive every generated bar paints through, one styled cell per column,
/// accumulated into `@O@ns.s` and emitted by the trailing `{{- -}}`.
///
/// It reproduces `paint_bar`'s cell rules exactly (see that function's doc):
/// filled cells get `bg fill, fg bar_dark_fg, bold`; unfilled cells get `bg
/// bar_empty`, with non-space text (and the marker cell) additionally `fg
/// bar_label_fg, bold`; past the end of the text every remaining column is a
/// plain `bar_empty` space with the marker IGNORED — which is why `@O@h`
/// ("is there a text character for this column at all") gates the first two
/// arms rather than just selecting the character.
///
/// **Column cursor, not character index.** `@O@ns.c` is the column and
/// `@O@ns.i` the character index; they diverge the moment a width-2
/// character appears, exactly as `paint_bar`'s own `col`/`idx` do. The
/// width rule here is one column per character except for the two width-2
/// glyphs [`expr_model`]'s name field can append (`⚡`, `💭`) — the same
/// display-width assumption that function's doc already names, now shared
/// by the painting half. The `{%- if @O@ns.c < @W@ -%}` guard is
/// `paint_bar`'s `while col < width`: `range(@W@)` is an upper bound on the
/// iteration count (each pass advances the column by at least one), and the
/// guard turns the surplus passes into no-ops.
///
/// A marker index equal to the bar's own width can never match a column,
/// which is what lets a caller with no marker pass the width as the index —
/// see [`dual_bar`]'s doc, where that convention is spelled out.
const BAR_CELLS: &[&str] = &[
    "{%- set @O@fl = [@FILLED@, @W@] | min -%}",
    "{%- set @O@ns = namespace(s=\"\", c=0, i=0) -%}",
    "{%- for @O@z in range(@W@) -%}",
    "{%- if @O@ns.c < @W@ -%}",
    "{%- set @O@t = @T@[@O@ns.i:@O@ns.i + 1] -%}",
    "{%- set @O@h = @O@t != \"\" -%}",
    "{%- set @O@m = @O@ns.c == (@MK@) -%}",
    "{%- set @O@d = (@MC@) if (@O@m and @O@h) else (@O@t if @O@h else \" \") -%}",
    "{%- set @O@ns.s = @O@ns.s ~ ((@O@d | fg(@FFG@) | bg(@FILL@) | bold) if (@O@h and (@FTEST@)) else ((@O@d | fg(@EFG@) | bg(th.bar_empty) | bold) if (@O@h and (@O@m or (@O@d != \" \"))) else (@O@d | bg(th.bar_empty)))) -%}",
    "{%- set @O@ns.c = @O@ns.c + (2 if ((@O@d == \"\u{26a1}\") or (@O@d == \"\u{1f4ad}\")) else 1) -%}",
    "{%- set @O@ns.i = @O@ns.i + 1 -%}",
    "{%- endif -%}",
    "{%- endfor -%}",
    "{{- @O@ns.s -}}",
];

/// One [`BAR_CELLS`] call site's parameters. `th.bar_empty`/`th.bar_dark_fg`
/// are baked into the template rather than passed — every bar uses the
/// palette's own two — while `label_fg` varies (`context_bar` colours label
/// text with the *fill* colour, not `bar_label_fg`).
struct BarCells<'a> {
    /// Prefix for this bar's seven scratch variables, so two bars in one
    /// template (a rate row's usage and time halves) never collide.
    o: &'a str,
    /// Total width, filled-cell count, and fill colour — each an expression
    /// in the enclosing template. `filled` need not be pre-clamped to `w`;
    /// the template clamps it, as `paint_bar` does.
    w: &'a str,
    filled: &'a str,
    fill: &'a str,
    /// Fill grows from the right edge rather than the left.
    from_right: bool,
    /// Marker cell index, its glyph (a jinja string literal), and the fg
    /// override that glyph forces — `None` leaves the marker cell taking
    /// its region's ordinary fg, which is every caller but `context_bar`.
    marker: &'a str,
    marker_char: &'a str,
    marker_fg: Option<&'a str>,
    /// The overlay text, and the fg its non-space characters take over the
    /// UNFILLED region.
    text: &'a str,
    label_fg: &'a str,
}

/// [`BAR_CELLS`] with one call site's parameters substituted in.
fn bar_cells(b: &BarCells) -> Vec<String> {
    let (o, w) = (b.o, b.w);
    let filled_fg = match b.marker_fg {
        Some(c) => format!("({c} if {o}m else th.bar_dark_fg)"),
        None => "th.bar_dark_fg".to_string(),
    };
    let label = b.label_fg;
    let empty_fg = match b.marker_fg {
        Some(c) => format!("({c} if {o}m else {label})"),
        None => label.to_string(),
    };
    let fill_test = if b.from_right {
        format!("{o}ns.c >= ({w} - {o}fl)")
    } else {
        format!("{o}ns.c < {o}fl")
    };
    BAR_CELLS
        .iter()
        .map(|l| {
            l.replace("@O@", o)
                .replace("@W@", w)
                .replace("@FILLED@", b.filled)
                .replace("@FILL@", b.fill)
                .replace("@MK@", b.marker)
                .replace("@MC@", b.marker_char)
                .replace("@T@", b.text)
                .replace("@FFG@", &filled_fg)
                .replace("@EFG@", &empty_fg)
                .replace("@FTEST@", &fill_test)
        })
        .collect()
}

/// The pace marker's historical glyph (`▏`), as a jinja string literal —
/// every bar but `context_bar`'s warning marker uses it.
const PACE_MARKER: &str = "\"\u{258f}\"";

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
/// `text` is always built to exactly `w` characters (`pstart` leading
/// spaces, then `label` sliced to `span = pend - pstart` chars, then
/// trailing spaces out to `w`) — a deliberate uniform shape, not just the
/// non-colliding case's incidental one: it guarantees [`BAR_CELLS`]'
/// per-column walk (`widgets::bar::paint_bar`'s, reproduced) never runs past
/// the end of the text before reaching `mcol`, which matters because that
/// walk only honours the marker on a column it still has a text character for —
/// past the end of a too-short string it silently falls back to a plain
/// `bar_empty` cell, marker included. Slicing `label` to `span` (rather than
/// splicing it in whole) reproduces the native's own truncation for a bar
/// narrower than the label: `pct_chars[i - pct_start]` is only read for
/// `i < pct_end`, so a label that would overhang `pend` loses its tail in
/// the native too, not just at the marker's own cell.
fn expr_context_bar(exe: &str) -> String {
    let mut parts: Vec<String> = [
        "{%- set w = widget.width -%}",
        "{%- set c = scanline.context -%}",
        "{%- set th = scanline.theme -%}",
        "{%- set p = c.used_pct | float -%}",
        "{%- set col = th.green if p < 50 else (th.orange if p <= 80 else th.red) -%}",
        "{%- set filled = [((p / 100 * w) | round | int), w] | min -%}",
        "{%- set label = (\"%.0f\" | format(p)) ~ \"% \" -%}",
        "{%- set pl = label | length -%}",
        "{%- set mcol = ([((65.0 / 100 * w) | int), w - 1] | min) if (w > 0) else w -%}",
        "{%- set right_start = [0, w - pl] | max -%}",
        "{%- set collides = (mcol >= right_start) and (mcol < w) -%}",
        "{%- set pstart = ([mcol - pl, 0] | max) if collides else right_start -%}",
        "{%- set pend = mcol if collides else w -%}",
        "{%- set lbl = label[0:(pend - pstart)] -%}",
        "{%- set text = (\" \" * pstart) ~ lbl ~ (\" \" * ([0, w - pend] | max)) -%}",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    parts.extend(bar_cells(&BarCells {
        o: "b",
        w: "w",
        filled: "filled",
        fill: "col",
        from_right: false,
        marker: "mcol",
        marker_char: "\"!\"",
        marker_fg: Some("th.red"),
        text: "text",
        label_fg: "col",
    }));
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    tmpl(&refs, exe)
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
    parts.extend(bar_cells(&BarCells {
        o: "b",
        w: "w",
        filled: "filled",
        fill: "col",
        from_right: false,
        marker: "mk if hasmk else w",
        marker_char: PACE_MARKER,
        marker_fg: None,
        text: "text",
        label_fg: "th.bar_label_fg",
    }));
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
            "{{- name ~ (tag | dim) ~ ((\" \" ~ agn) if ag else \"\") ~ (\" \" if sn else \"\") ~ ((sn if sn else \"\") | bold) -}}",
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

/// `paint_dual_bar` (`widgets::rate`) as three fragments concatenated: the
/// right-to-left usage bar with its pace marker, the `  LABEL  ` centre
/// strip, and the left-to-right time bar. Concatenating fragments is sound
/// because every `fg`/`bg`/`bold` filter closes its segment with `\x1b[0m`,
/// so no style leaks across a join.
///
/// The marker index has no "absent" spelling, so a row with no pace marker
/// passes the bar's own width as the index: a bar only ever compares the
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
    parts.extend(bar_cells(&BarCells {
        o: "ba",
        w: "lw",
        filled: "lfill",
        fill: "ucol",
        from_right: true,
        marker: "mk if hasmk else lw",
        marker_char: PACE_MARKER,
        marker_fg: None,
        text: "ltext",
        label_fg: "th.bar_label_fg",
    }));
    parts.push("{{- (\"  @L@  \" | fg(th.bar_label_fg) | bg(th.bar_empty) | bold) -}}".to_string());
    parts.extend(bar_cells(&BarCells {
        o: "bb",
        w: "rw",
        filled: "rfill",
        fill: "tcol",
        from_right: false,
        marker: "rw",
        marker_char: PACE_MARKER,
        marker_fg: None,
        text: "rtext",
        label_fg: "th.bar_label_fg",
    }));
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

/// `paint_overage_bar` (`widgets::rate`) as two fragments: the red bold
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
            "{{- (lbl | fg(th.red) | bold) -}}",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    parts.extend(bar_cells(&BarCells {
        o: "bc",
        w: "orw",
        filled: "ofill",
        fill: "th.green",
        from_right: false,
        marker: "orw",
        marker_char: PACE_MARKER,
        marker_fg: None,
        text: "otext",
        label_fg: "th.bar_label_fg",
    }));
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
fn expr_git_changes(exe: &str) -> String {
    tmpl(
        &[
            SET_DEFER,
            "{%- set th = scanline.theme -%}",
            "{%- set dirty = git.dirty | default(false) -%}",
            "{%- set la = git.lines_added | default(0) -%}",
            "{%- set lr = git.lines_removed | default(0) -%}",
            "{%- set fc = (git.staged | default(0)) + (git.unstaged | default(0)) -%}",
            "{%- set show = dirty or (la > 0) or (lr > 0) -%}",
            "{%- set stats = show and ((la > 0) or (lr > 0) or (fc > 0)) -%}",
            "{%- set dot = show -%}",
            "{%- set da = git.lines_added_parent | default(0) | int -%}",
            "{%- set dr = git.lines_removed_parent | default(0) | int -%}",
            "{%- set showdelta = (not show) and ((da > 0) or (dr > 0)) -%}",
            "{{- ((\"\u{25cf} \" if dot else \"\") | fg(th.yellow)) ~ (((\"+\" ~ la ~ \"/\" ~ fc) if stats else \"\") | fg(th.green)) ~ (\" \" if stats else \"\") ~ (((\"-\" ~ lr ~ \"/\" ~ fc) if stats else \"\") | fg(th.red)) ~ ((\"\u{e0a0} \" if showdelta else \"\") | fg(th.blue)) ~ (((\"+\" ~ da) if showdelta else \"\") | fg(th.green)) ~ (\" \" if showdelta else \"\") ~ (((\"-\" ~ dr) if showdelta else \"\") | fg(th.red)) -}}",
        ],
        exe,
    )
}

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
/// rather than erroring on a miss — see `expr_git_changes`'s doc for why
/// every ref here now needs a defensive default.
///
/// **`(parent)` parenthetical** (2026-09-03, operator decision — see
/// `widgets::git`'s module doc): `showp` reproduces
/// `bottom_runs`'s own omission rule (unknown/empty parent, or parent equal
/// to the current branch) exactly, and the parenthetical — no glyph inside
/// it, just `" (" ~ bp ~ ")"` in `th.blue`, the relationship colour —
/// trails everything else, worktree tail included, same as the native.
fn expr_git_branch(exe: &str) -> String {
    tmpl(
        &[
            SET_DEFER,
            "{%- set th = scanline.theme -%}",
            "{%- set wt = gitstats.worktree | default(\"\") -%}",
            "{%- set br = git.branch | default(\"\") -%}",
            "{%- set ahead = git.ahead | default(0) -%}",
            "{%- set behind = git.behind | default(0) -%}",
            "{%- set bp = git.branch_parent | default(\"\") -%}",
            "{%- if br -%}",
            "{%- set inb = (wt != \"\") and (wt in br) -%}",
            "{%- set parts = (br | split(wt, 1) | list) if inb else [] -%}",
            "{%- set pre = parts[0] if inb else br -%}",
            "{%- set post = (parts[1] if ((parts | length) > 1) else \"\") if inb else \"\" -%}",
            "{%- set tail = (wt != \"\") and (not inb) -%}",
            "{%- set showp = (bp != \"\") and (bp != br) -%}",
            "{{- (\"\u{e0a0}\" | fg(th.purple)) ~ ((\"\u{2325}\" if (wt != \"\") else \"\") | fg(th.cyan)) ~ (\" \" if (wt == \"\") else \"\") ~ (pre | fg(th.purple)) ~ ((wt if inb else \"\") | fg(th.cyan)) ~ (post | fg(th.purple)) ~ ((\" +\" ~ ahead ~ \"\u{2191}\") if (ahead > 0) else \"\") ~ ((\" -\" ~ behind ~ \"\u{2193}\") if (behind > 0) else \"\") ~ (\" \" if tail else \"\") ~ ((wt if tail else \"\") | fg(th.cyan)) ~ (((\" (\" ~ bp ~ \")\") if showp else \"\") | fg(th.blue)) -}}",
            "{%- elif wt != \"\" -%}",
            "{{- ((\"\u{2325}\" ~ wt) | fg(th.cyan)) -}}",
            "{%- endif -%}",
        ],
        exe,
    )
}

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
fn expr_claude_changes(exe: &str) -> String {
    tmpl(
        &[
            SET_DEFER,
            "{%- set ws = scanline.workspace -%}",
            "{%- set th = scanline.theme -%}",
            "{%- set stats = (ws.lines_added > 0) or (ws.lines_removed > 0) -%}",
            "{%- set tool = ws.active_tool -%}",
            "{%- set ag = ws.running_agents > 0 -%}",
            "{%- set show = stats or tool or ag -%}",
            "{%- set sp = [\"\u{25d0}\", \"\u{25d3}\", \"\u{25d1}\", \"\u{25d2}\"][scanline.now % 4] -%}",
            "{{- (\"\u{270e} \" if show else \"\") ~ (((\"+\" ~ ws.lines_added) if stats else \"\") | fg(th.green)) ~ (\" \" if stats else \"\") ~ (((\"-\" ~ ws.lines_removed) if stats else \"\") | fg(th.red)) ~ (\" \" if (tool and stats) else \"\") ~ (((sp ~ \" \" ~ tool) if tool else \"\") | fg(th.blue)) ~ (\" \" if (ag and (stats or tool)) else \"\") ~ ((\"\u{23f3}\" ~ ws.running_agents) if ag else \"\") -}}",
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
            "{{- (proj | fg(th.dir)) ~ (((\"/\" ~ sub) if sd else \"\") | fg(th.cyan if ws.in_worktree else th.dir) | dim) -}}",
        ],
        exe,
    )
}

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
/// did pre-split — see `expr_model`/`expr_api_status` for where that trap
/// still applies): it is documented as the raw cached value, read once,
/// consistently, by both halves of the pair.
///
/// `hp` defaults to `0.0` when unset (never read past the `show` guard)
/// rather than comparing a possibly-null field directly — a bare `hp >= 80`
/// on a JSON `null` is a MiniJinja comparison error, not a falsy value, so
/// the default must land before the first comparison, mirroring
/// `expr_model`'s `hast` guard around `q.resets_at`.
///
/// Renders nothing when no usage has been seen yet (`hit_pct` null) —
/// mirrors the native's blank-collapse convention. `CacheValues::hit_pct`/
/// `churn` are `None` together only, so checking `hit_pct` alone is
/// sufficient.
fn expr_cache_hit(exe: &str) -> String {
    tmpl(
        &[
            SET_DEFER,
            "{%- set th = scanline.theme -%}",
            "{%- set c = cache.scanline.cache -%}",
            "{%- set show = not (c.hit_pct is none) -%}",
            "{%- set hp = (c.hit_pct | float) if show else 0.0 -%}",
            "{%- set col = th.green if (hp >= 80) else (th.orange if (hp >= 50) else th.red) -%}",
            "{{- ((\"\u{25b9}\" if show else \"\") | dim) ~ (((((\"%.0f\" | format(hp)) ~ \"%\") if show else \"\")) | fg(col)) -}}",
        ],
        exe,
    )
}

/// `scanline.cache_churn` (width-deferred by marker only — content-sized,
/// like the `git_changes`/`git_branch` pair; couples with `cache_hit` as a
/// column pair): `widgets::cache_stats::CacheChurnWidget`. The right half of
/// the split described in [`expr_cache_hit`]'s doc — same `cache.`-prefixed
/// ref form, same reasoning.
///
/// Renders nothing when no usage has been seen yet (`churn` null) — see
/// [`expr_cache_hit`]'s doc for why checking `churn` alone is sufficient.
fn expr_cache_churn(exe: &str) -> String {
    tmpl(
        &[
            SET_DEFER,
            "{%- set c = cache.scanline.cache -%}",
            "{%- set show = not (c.churn is none) -%}",
            "{%- set chn = (c.churn | int) if show else 0 -%}",
            "{%- set abbr = ((\"%.1f\" | format(chn / 1000000.0)) ~ \"M\") if (chn >= 1000000) else (((\"%.1f\" | format(chn / 1000.0)) ~ \"k\") if (chn >= 1000) else (chn ~ \"\")) -%}",
            "{{- (((\"+\" ~ abbr) if show else \"\") | dim) -}}",
        ],
        exe,
    )
}

/// `scanline.api_sparkline` (width-deferred): `widgets::api_status::
/// paint_sparkline_row`, buckets and all — the first cut could only emit a
/// fixed row of quiet cells because a bare expression cannot loop over
/// `incidents`.
///
/// `{%- for -%}` is what makes it expressible: one loop walks the incidents
/// (parsing each ISO timestamp inline, see [`SET_PARSE_ISO`]) into a list of
/// `[rank, first_bucket, last_bucket]` triples, and a second walks the
/// buckets, resolving each cell's severity — the same `max(rank)` overlap
/// rule `build_hourly_buckets` applies, arrived at from the other side — and
/// appending one `(glyph | fg(colour))` per bucket. The glyph ramp is
/// `widgets::api_status::spark_glyph`'s, spelled out: `▁ ▃ ▅ █` for ranks
/// 0-3.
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
            "{%- set g = \"\u{2581}\" if b.r == 0 else (\"\u{2583}\" if b.r == 1 else (\"\u{2585}\" if b.r == 2 else \"\u{2588}\")) -%}",
            "{%- set out.s = out.s ~ (g | fg(c)) -%}",
            "{%- endfor -%}",
            "{{- out.s -}}",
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
/// template text, unstyled. That is sound, not a shortcut: every preceding
/// section ends with `\x1b[0m` (each carries a background, so its `bg`
/// filter always closes it), so the literal space parses back as a
/// default-styled cell — which is exactly what `paint_status_compact` writes
/// there.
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
            "{{- ((\"  \" ~ icon ~ abbr ~ \"  \") | fg(th.bar_dark_fg) | bg(col) | bold) -}}",
            "{%- endfor -%}",
            "{%- else -%}",
            "{%- for c in comps -%}",
            &section_color,
            "{%- set ch = \"W\" if c[0] == \"claude.ai\" else (\"A\" if c[0] == \"API\" else (\"C\" if c[0] == \"CC\" else (c[0][0] | upper))) -%}",
            "{{- ((\" \" ~ ch) | fg(th.bar_dark_fg) | bg(col) | bold) -}}",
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
        "cache_hit" => Some(expr_cache_hit(&exe)),
        "cache_churn" => Some(expr_cache_churn(&exe)),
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
    /// reverted, or left stale by a write that failed. That matters because
    /// the generated-default carve-out (`template.rs`) byte-compares the
    /// file's expressions against what this binary would generate — a stale
    /// file fails that comparison and its failures go loud, wiping the
    /// statusline over a file the user never touched. `None` (an older state
    /// file, or one written before a successful write) forces a resync.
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
    // read per render; leaving a stale file in place costs a wiped
    // statusline, since the generated-default carve-out (`template.rs`)
    // byte-compares against it.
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

    let content = generate(&current_exe, &user_defined_virtual, &user_defined_providers);
    let wrote = match write_if_changed(&generated, &content) {
        Ok(wrote) => wrote,
        Err(e) => {
            // Persist NOTHING on a failed write. Every field below is
            // success-implying: recording the new exe path (or generator
            // version, or fingerprint) would make the next render skip the
            // resync and read the *stale* file still on disk — whose
            // expressions no longer byte-equal what this binary generates,
            // so the generated-default carve-out correctly refuses to treat
            // them as generated defaults and the statusline goes loud,
            // permanently, over a file the user never touched. Leaving
            // state untouched means the same triggers fire again next
            // render and the write is retried.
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
