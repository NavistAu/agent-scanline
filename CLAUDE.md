# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Toolchain

This project uses **mise** for toolchain management (see `mise.toml` for Rust version).
Run `mise install` if a required tool version is missing.

## Build & Test

- `cargo build` — debug build
- `cargo build --release` — optimized binary (LTO, strip, size-optimized)
- `cargo test` — run all tests
- `cargo test <test_name>` — run a single test (e.g. `cargo test statusline_width_reserves_claude_code_inset`)
- `scripts/fmt-templates.sh` — reformat `src/templates/*.jinja` (djlint, pinned, via `uvx`); `--check` to verify only. `tests/templates_fmt_test.rs` runs the check when `uvx` is reachable and skips otherwise.

Tests live in `tests/` as integration tests against the `claude_scanline` library crate.

## Architecture

Single Rust binary (`claude-scanline`) with a companion library crate (`claude_scanline`).

### Execution modes

1. **Statusline mode** (default, no args): reads Claude Code's JSON status blob from stdin, renders an ANSI statusline (2 rows with the default layout, but the layout is configurable) to stdout. This path is **synchronous only** — no network calls, aside from a local beachcomber socket round trip (bounded worst-case latency, paid only on a cold connect — no daemon listening, or one mid-restart; see `comb.rs`'s module doc). `--verbose` turns on debug logging for this one run without touching `config.toml`. `CLAUDE_STATUSLINE_DUMP_STDIN` (any non-empty value) appends the raw stdin payload to `<cache dir>/stdin-dump.jsonl`, captured before parsing so an unparseable payload is still recorded — a debug affordance for seeing what Claude Code actually sent, independent of `debug`/`--verbose`.
2. **Refresh mode** (`claude-scanline refresh <source>`): fetches one external data source and writes it to the XDG cache. Spawned as a detached background subprocess by the statusline path when cached data is stale.
3. **Eject** (`claude-scanline eject [--force]`): writes the built-in default `layout.html`/`style.css` to the XDG config dir as a starting point for customization; skips a file that already exists unless `--force` is given.

`main.rs`'s usage guard runs before any of the above: `--help`/`-h`/`help` prints usage and exits 0; any other unrecognized flag or subcommand prints usage to stderr and exits 2 — otherwise a typo'd invocation would fall through to statusline mode and block forever reading stdin.

### Data flow

The renderer is a small declarative layout engine — CSS-like cascade +
flexbox solve + cell paint — driven by two config-editable source files
(`layout.html`, `style.css`) instead of hardcoded column code:

```
Claude Code JSON (stdin)
  → stdin.rs   (StdinData deserialization)
  → main.rs    (orchestrates everything)
    → config.rs     (TOML config; loads layout.html/style.css, XDG or built-in)
    → collect.rs     (gathers every fact a render needs into ScanlineValues:
                       git.rs, transcript.rs, cache.rs, bridge.rs, and the
                       stdin data itself, all in one pass)
    → render.rs      (the pipeline: markup + stylesheet parse, bind,
                       cascade, taffy solve, paint — see below)
      → markup.rs        (layout.html → Node tree, five whitelisted tags)
      → bind.rs          (resolves every <widget>, renders every <text>
                           template — must run before the cascade, which
                           needs to know which widgets collapsed;
                           load-bearing order, not incidental)
      → style/*          (style.css + inline style="" → cascade → StyledTree)
      → layout.rs::solve  (StyledTree → taffy flexbox solve → absolute Rects)
      → widgets/*        (native widget registry: measure + paint per src)
      → paint.rs         (StyledTree + Rects + widgets → CellGrid)
      → grid.rs          (CellGrid → ANSI row strings)
  → stdout (N-line ANSI output, one println! per row)
```

`collect::collect` is the only place that reads stdin/git/transcript/cache —
everything downstream (`render::render` and the widgets) operates on the
immutable `ScanlineValues` snapshot it produces, plus the two source strings
and the resolved config defaults.

### Activity locus (`git.rs` + `transcript.rs`)

The session cwd goes stale with models that never `cd` and do branch work in
worktrees via absolute paths. The transcript's Edit/Write/NotebookEdit
`file_path`s are the accurate signal: the most recent touched path in the same
repo family as the cwd (same main repo, matched via linked-worktree `gitdir:`
pointers) becomes the *activity locus*. Git status/branch/worktree detection
run at the locus root, and the workspace path renders as
`<project-root>/<locus subdir>` — subdir in cyan when the locus is inside a
worktree. Accepted loci persist per-session in the cache
(`activity-<session>.json`); paths outside the repo family are ignored rather
than evicting a good locus. No locus → plain cwd behavior.

Two extra signal paths keep this accurate in practice:
- **Seeding**: when a session has no activity entry (first render with this
  binary, or a wiped cache), the whole transcript is rescanned once from
  offset 0 — the shared `transcript-pos` offset may already be at EOF. A
  null-data marker is written when nothing resolves so the full scan never
  repeats.
- **Subagent transcripts**: agent edits live in
  `<transcript dir>/<session>/subagents/*.jsonl`, not the main transcript.
  Each render scans their deltas (per-file offsets in
  `agent-pos-<session>.json`, mtime-ordered) and their touches take
  precedence over main-loop ones in the reverse walk.

Session colour (the `/color` record) is cached separately, in
`session-color-<session>.json` beside `activity-<session>.json`, and seeds
the same way — a missing cache entry triggers one full rescan of the
transcript from offset 0 to pick up a `/color` set before this binary ever
ran, with a null-data marker written when nothing resolves so the scan
never repeats. It's a distinct rule from activity seeding above: the two
caches are independent (one entry existing never implies the other does),
so a session with a colour but no activity locus (or vice versa) seeds only
the missing half.

### The layout engine (`render.rs`, `markup.rs`, `style/`, `layout.rs`, `grid.rs`, `paint.rs`)

`render::render` runs the pipeline once per statusline: parse `layout.html`
(`markup::parse_layout`, five tags — `statusline`, `row`, `box`, `widget`,
`text`; `widgets-auto` was a sixth until comb-model-correction plan Task 2
deleted it along with the plugin-discovery subsystem it fed — see "Comb
integration" below — a layout that still contains it now gets a
positioned, actionable parse error instead of being parsed) and `style.css`
(`style::parse::parse_stylesheet`),
cascade them into a `StyledTree` (`style::cascade::compute` — selectors,
`var()` custom properties, `@container` queries against known container
widths), solve the flexbox layout with `taffy` (`layout::solve` — new code
added by the layout engine; `terminal_width`/`statusline_width` are the only
pre-widget-platform holdovers left in `layout.rs`), then paint every node
into a `CellGrid` (`paint::paint`) which flattens to ANSI row strings
(`CellGrid::to_ansi_rows`). A `@container` condition against a
flex-derived container width that isn't known before the first solve
triggers one extra cascade+solve pass (tier 2) — capped at two passes total,
never a loop.

Width budget: `terminal_width()` (from `$COLUMNS`, set per-pane by Claude
Code) minus `CC_STATUSLINE_INSET` (4) — Claude Code's notification area
prints on its own row, but Claude Code insets the statusline itself (2
columns of left indent, 2 of right margin) and truncates anything longer
than `$COLUMNS - 4` with an ellipsis. That result (`statusline_width`) is
the root `<statusline>` node's forced width; the grid is always exactly that
many cells, so every emitted row is exactly that wide regardless of whether
the layout itself overflows its box.

### Native widgets (`src/widgets/`)

Each widget implements the `Widget` trait (`measure` + `paint`, `mod.rs`)
and is looked up by its `<widget src="...">` value via the `native`
registry, which clones the slice of `ScanlineValues` it needs. The revision
(2026-09-01, see the spec cross-referenced below) decomposed the original
five aggregate widgets into eleven independently placeable, styleable,
overridable primitives — one Rust struct per row, no more 2-row fused
paints:
- `scanline.session_bar` — full-height session-colour accent bar (`align-self: stretch`; not a 1-row primitive like the rest). With vim mode on it is two columns and its shape is the mode: INSERT a thick right chevron (`◥◣` over `◢◤`), VISUAL a left one, NORMAL a 7/8-cell bar (`▐▍`)
- `scanline.context_bar` — context window usage bar
- `scanline.model` — model name/quota bar: `💭 ` (thinking) + name + `/<effort>` (mid or letter form only) + `/<output style>` (stdin `output_style.name`, unless `default`) + ` ⚡` (fast), then agent/session name. Fit order in `fit_model_name` / `macro.model.jinja` (keep identical): style (ellipsised to ≥3 chars, then dropped), `⚡`, effort mid → letter → dropped, `💭`, name truncates. The style shows only while everything else fits.
- `scanline.rate_5h` / `scanline.rate_7d` — 5-hour / 7-day rate-limit bars, or the overage countdown bar (5H slot only)
- `scanline.cwd` — project path + subdir
- `scanline.git_branch` — branch name + ahead/behind + worktree indicator, plus a trailing `(parent)` parenthetical naming the branch's resolved parent (2026-09-03 glyph-alignment revision) when it differs from the current branch
- `scanline.claude_changes` — a leading pencil glyph (U+270E, 2026-09-03), then `+N -N`, active tool spinner, running-agent count
- `scanline.git_changes` — a leading dirty-dot glyph, then diff stats; or (clean working tree) the SAME powerline branch glyph `git_branch` uses, in the relationship colour, then a bright (not dimmed) `+N -N` branch-vs-PARENT-branch delta (2026-09-03 glyph-alignment revision; was branch-vs-default, dim — see "gitstats prototype provider" below). Every state leads with a 2-cell glyph prefix so the numbers column-align with `claude_changes`'s across the two stats rows.
- `scanline.api_sparkline` — hourly incident sparkline
- `scanline.api_status` — claude.ai/API/CLI component status
- `scanline.vim_mode` — vim mode indicator, `OVERAGE` when rate-limited (outside the thirteen row primitives below — single-purpose already, no decomposition needed)
- `scanline.messages` — up to two notification lines (same as `vim_mode`)
- `scanline.cache_hit` / `scanline.cache_churn` — prompt-cache health as a coupled column pair (each `measure`s `max(own, sibling)`, same pattern as `claude_changes`/`git_changes`); originally one combined primitive (`scanline.cache`, comb-model-correction plan Task 4: `▹99% +1.2k`), split into this pair so a layout can place the two halves in separate rows. Data: stdin's `context_window.current_usage` (churn, per-call hit %; null or all-zero after `/compact` falls back to the transcript's last usage block) and `prompt_cache` (session `hit_ratio`; `cache_hit` appends `⏲ <minutes left>` green/yellow while warm, else `❄ <recache_tokens_if_cold>` blue; `cache_churn` appends `✗ <cause>` orange for a miss within 600s). `collect::cache_values` merges them; natives read `values.now`, templates `now()`. Not placed in the default layout — add `<widget src="scanline.cache_hit"/>`/`<widget src="scanline.cache_churn"/>` (one per row) to place them.

The revision decomposed the original five aggregate widgets into eleven of
the primitives above (everything except `vim_mode`/`messages`, which
predate the decomposition as already-single-purpose widgets); the
comb-model-correction batch's Task 4 added a twelfth, `scanline.cache` —
same primitive shape (native + generated default), not part of the
original decomposition — later split into a thirteenth, the
`cache_hit`/`cache_churn` pair (net +1 primitive).

The default `layout.html` recomposes ten of the row primitives (plus
`session_bar`; `cache_hit`/`cache_churn` aren't placed by default — see
above) into the original two-row look, re-paired by the comb-model-correction batch's Task
5: `cwd` and `claude_changes` swapped columns, so `cwd`/`git_branch` now
share the long, flex-grow identity column and `claude_changes`/`git_changes`
share the short, content-sized stats column — long pairs with long, short
with short, in place of the revision's original `git_changes`/`git_branch`
(stats paired with identity) and `claude_changes`/`cwd` (identity paired
with stats) columns. The legacy golden captures were regenerated to match
this re-pairing and now assert cell-for-cell equality against it (not the
original pairing) at all eight widths.

`widgets/bar.rs` holds the shared bar-painting primitive (also what
`render_cli.rs`'s `render bar` shells out to — see below); `timeutil.rs`
(top-level, not under `widgets/`) holds `parse_iso_to_unix_secs`, the one
pure time helper shared between a widget (`api_status`) and `collect.rs` —
kept out of `widgets/` so `collect.rs` never needs to import from the
widget layer.

### Comb integration (`comb.rs`, `comb_config.rs`, `template.rs`, `bind.rs`, `materialise.rs`)

Plan 2 wires every `<widget>` and `<text>` through
[beachcomber](https://beachcomber.sh) (`comb`), a daemon that caches shell
environment state, instead of hardcoded columns. The 2026-09-01 revision
(`docs/superpowers/specs/2026-09-01-widget-platform-revision-comb-first.md`)
made this comb-first: a comb virtual field of a widget's exact name wins
over the native, not the other way around.

The comb-model-correction batch (2026-09-02/03,
`docs/superpowers/plans/2026-09-02-comb-model-correction.md`) left that
resolution order untouched but **decommissioned the plugin
discovery/provider subsystem** (Task 2): `plugins.rs` is deleted, along
with the generated `[providers.<plugin>]` stanzas it fed and the
`<widgets-auto/>` markup tag — a layout that still contains
`<widgets-auto/>` now gets a positioned, actionable parse error
(`markup.rs`) instead of silently doing nothing. A plugin now
self-onboards via its own beachcomber `conf.d` drop-in (typically one
virtual field `exec()`-ing a small script) and is placed by name in
`layout.html`, exactly like any other `src` — there is no scanline-side
discovery or registration left to hook into. README's "Writing a widget"
section documents the pattern, built around the
`chronoclaude.last_activity` worked example
(`~/.config/claude-scanline/examples/chronoclaude-last-activity` +
`~/.config/beachcomber/conf.d/20-chronoclaude.toml`) — the reference
example the decommissioned discovery shim became.

**§3.1 resolution order** — `CombBinder::resolve` tries, in order, for
every `<widget src="NAME">`:
1. **Virtual field** — a comb virtual field named `NAME` (two-segment srcs
   only; a deeper, nested provider field like `p.sub.field` has no
   expressible virtual name and skips straight to step 2). Evaluated
   widget-grade (`TemplateEngine::render_widget`, not `render` —
   fragment-parsed so SGR colour survives, unlike a `<text>` template's
   ESC-stripping `sanitize_text`), through the same `libbeachcomber::eval`
   front half `<text>` templates use. An expression referencing
   `widget.width` (a scanline-supplied eval-context binding that shadows
   any provider literally named `widget` — `is_widget_key`, `template.rs`,
   filters every `widget.*` key out of the daemon fetch closure so it's
   never forwarded as a real fetch) can't evaluate until the flexbox solve
   has run, so it binds a native-measuring placeholder now
   (`widgets::deferred::DeferredWidget`) and defers to a post-solve,
   pre-paint pass (`render.rs`, capped at once, same philosophy as the
   tier-2 `@container` pass). **Uniform warn-and-fallback (operator decision
   2026-09-03, replacing the original loud-failure rule + generated-default
   carve-out)**: a virtual field — user-authored or scanline-generated,
   resolved at bind time or deferred — that fails to evaluate (compile
   error, eval error, exec failure, a daemon-unavailable ref) or evaluates
   to an empty result logs one warning (`debug_log!` — visible on stderr
   with `--verbose`/`debug = true`/`CLAUDE_STATUSLINE_DEBUG`, naming the src
   and the cause) and falls straight through to step 3 (the native), never
   step 2's comb-data ladder — or to step 4 (collapse) when there is no
   native for that src either. There is no more positioned
   `MarkupError`/`LoadError` from a widget's virtual field; a `<text>`
   template's failures are unchanged (still a positioned load error). What
   used to matter only for the generated-default carve-out's "environmental
   failure" test — a moved binary, or (comb-model-correction plan Task 3) a
   down daemon for the two generated defaults that fetch real comb refs
   (`git_changes`/`git_branch` — see "gitstats prototype provider" below) —
   is now moot: EVERY failure reason falls through the same way, for every
   virtual field.
2. **comb data** — the pre-revision shape ladder over a daemon `get`,
   reached only when step 1 found no virtual field at all for `NAME`
   — **except the `scanline` namespace**: `bind.rs`'s `CombBinder::resolve`
   never runs step 2 for a `scanline.*` src, because that would read
   scanline's own just-published payload back and let a same-named scalar
   field (`scanline.vim_mode` collided in practice) silently replace a
   native's rich paint with its bare JSON text.
3. **Native fallback** — the Rust widget, from in-memory `ScanlineValues`;
   the floor, not the ceiling. Natives never miss.
4. **Collapse** — `node.collapsed = true`, unchanged from pre-revision.

- **`comb.rs`** — the `Source` trait (`put`/`get`/`available`) and `Fetch`
  (`Hit{stale,age_ms}` / `Miss` / `Unavailable`, distinguishing a semantic
  miss from an outage). `CombSource` is the real beachcomber-backed
  implementation (`auto_start: true`, 50ms per-op timeout — connecting
  itself can take up to ~1.75s of retry backoff plus daemon-spawn wait, paid
  only when no daemon is listening or one is mid-restart; see the module
  doc). **Deviation from spec §3's "one socket per render"**: `git.rs`'s
  `try_comb` opens its own one-shot `libbeachcomber::Client` connection
  during `collect::collect`, before this render's `CombSource` connects for
  the put/widget-resolution phase — two separate socket round trips per
  render, not one. `git.rs`'s comb integration predates plan 2 and was out
  of surgical scope for it; accepted as a pre-existing deviation. `MapSource`
  is an in-memory stand-in for tests. `CachedSource`
  memoises each key's `get` result for the life of one render (`main.rs`
  wraps the render's `CombSource` in one, per the Task 6 decision that main
  owns the wrapping, not `bind.rs`).
- **`comb_config.rs`** — reads beachcomber's own composed config
  (`config.toml` + `conf.d/*.toml`, in lexical order) directly off disk, not
  through the daemon: `user_virtual_fields()` feeds `TemplateEngine`,
  `user_provider_names()` feeds `materialise`'s resync (a name already in
  the user's own `[providers.<name>]` is never auto-generated or
  auto-placed).
- **`template.rs`** — `TemplateEngine` renders `<text>` templates
  (`render`, text-grade — ESC-stripped) and `<widget>` virtual fields
  (`render_widget`, widget-grade — fragment-parsed, exec-enabled, takes
  `widget.width` as caller-supplied context) through `libbeachcomber::eval`,
  the same one-expression syntax `comb eval` uses; scanline links no
  minijinja and does no templating of its own. `scanline.*` refs resolve
  from the put payload directly (never round-trip through comb); every
  other ref fetches via `Source`. `render_widget` implements the uniform
  warn-and-fallback policy above (folding a failed or empty eval into
  `None`, logging the warning); `eval_widget_result` is its raw,
  non-swallowing sibling — `Some(Ok(widget))` / `Some(Err(msg))` / `None`
  stay distinct — for a caller that must fail loudly instead
  (`tests/generated_equivalence_test.rs`). No per-definition provenance is
  tracked any more: the old `from_config`/`SourcedVirtualField` plumbing
  that told a generated default apart from a user override existed only for
  the now-deleted carve-out, and was deleted with it —
  `TemplateEngine::new` is the only constructor left.
  **Comb-model-correction plan Task 3**: the
  widget-grade fetch closure (`eval_widget`) distinguishes a genuine
  `Fetch::Miss` (still silently falsy, exactly as before — the ref simply
  isn't there) from `Fetch::Unavailable` (no daemon, or a transport
  failure) — the latter fails the eval outright with an `Err`, so the
  warn-and-fallback policy above catches it and falls the widget through to
  the native. Before this fix a down daemon made every `git.*`/`gitstats.*`
  ref evaluate falsy and the generated git widgets silently rendered blank
  instead of falling back.
- **`bind.rs`** — `bind()` resolves every `<widget src>` per §3.1's order
  above and renders every `<text>` template, all before the cascade runs
  (the cascade needs to know which widgets collapsed). There is no more
  `<widgets-auto/>` to expand — comb-model-correction plan Task 2 deleted
  the tag along with the discovery subsystem that fed it; a layout still
  containing it now gets a positioned parse error instead (`markup.rs`).
  `NativeBinder` reproduces plan 1 exactly (natives only, no daemon,
  nothing ever defers) — still used by plan 1's own tests. `CombBinder` is
  the full §3.1 path; `Origin` now has just two variants, `Comb` (fetched
  from comb — a virtual field, or any user's/comb's own hand-written
  provider) and `Fallback` (a native, from memory, never comb) — recorded
  for the debug line alongside `WidgetKind::Renderable`'s hit source.
  `Origin::Plugin` existed only to distinguish a discovered-plugin comb hit
  from any other and was deleted with `plugins.rs`.
- **`materialise.rs`** — `generate()`/`resync_if_needed()` write
  `<beachcomber config dir>/conf.d/10-scanline.toml`: a `[providers.gitstats]`
  script-provider stanza (see "gitstats prototype provider" below, skipped
  entirely when the user's own config already defines that provider name),
  then a `[providers.scanline.virtual]` block of default expressions for
  the row primitives (twelve of the thirteen — every one except
  `session_bar` — see "Generated defaults" below), skipping any `(provider,
  field)` pair already defined in `config.toml` or any other conf.d file
  (`user_virtual_fields_excluding`). Resync runs at most once per render,
  in `main.rs`, **before** comb is contacted — see "Ordering" below.
  Comb-model-correction plan Task 2 deleted everything this module used to
  do for plugin discovery: the `plugins::discover()`-fed `[providers.<name>]`
  stanzas, the installed-plugins/dropins fingerprints, and the observed-ttl
  tracking that fed `<widgets-auto/>`'s candidate list. What remains is
  exactly the virtual-field default generation, its write/fingerprint/resync
  machinery, and (Task 3) the gitstats stanza.

**gitstats prototype provider** (`materialise.rs`, comb-model-correction
plan Task 3): comb's own built-in `git` provider already serves
branch/ahead/behind/dirty/lines_added/lines_removed/staged/unstaged —
every workdir-diffstat and branch-metadata field the git widgets need.
`gitstats` was prototyped as a generated script provider for what comb
genuinely lacked, per the plan's decisions of record ("prove it as config
first, then propose it to comb as a built-in field" — rather than asking
comb to grow the field itself sight unseen). It originally carried two
things: a branch-vs-default-branch delta and the worktree name. **The
delta half was superseded within a day**: comb grew a built-in `lineage`
source (beachcomber develop `79a0bf6`/`2ab5120`) serving
`lines_added_default`/`lines_removed_default` (a delta against the
repository's default branch) plus a `_parent` pair (the same delta against
the branch's immediate PARENT instead) — `gitstats` was cut back to its one
remaining field, `worktree` (comb's gitdir resolver still never surfaces
it). The prototype-then-propose approach validated itself in under a day
for the half comb accepted.

**Parent, not default** (2026-09-03, glyph-alignment revision, operator
decision): `git_changes.jinja`'s clean-tree fallback and `git_branch.jinja`'s
new `(parent)` parenthetical (see "Native widgets" above) both switched
from the `_default` pair to the `_parent` pair — `git.branch_parent`/
`git.lines_added_parent`/`git.lines_removed_parent` — so the delta and the
parenthetical always agree on which branch they're comparing against.

**Version gate**: `lines_added_parent`/`lines_removed_parent`/
`branch_parent` only exist on a daemon build carrying the `lineage` source
(beachcomber develop, unreleased as of the comb-model-correction batch).
Against an older daemon those refs simply miss — `git_changes.jinja`'s
`| default(0)` guards render the delta fallback blank rather than erroring,
the same as any other comb miss (see the failure table below). This
resolves itself at the existing 0.10.0 release gate (see the handover); no
separate action needed.

Natives are unaffected by any of this in kind, though not unchanged in
detail: `git::resolve_branch_parent` + `git::lines_since` (a local
`git merge-base`/`git diff --numstat`, mirroring beachcomber's own
`GitLineage::execute` parent-resolution algorithm — see `widgets::git`'s
module doc for the mirror relationship) are the comb-absent floor, computed
the same way regardless of what comb's `lineage` source does or doesn't
have; `branch_parent`'s NAME is resolved unconditionally (git_branch's
parenthetical needs it regardless of workdir state) while the line counts
against it are only computed on a clean tree, same cost-saving rationale
this floor always had. The gitstats shell script mirrors only `worktree`'s
parse by hand now — the delta logic it used to duplicate is gone.

**Per-kind failure table** (spec §7's `source=`/`error=` fields; `source=`
in the debug line now also distinguishes `comb-hit` from `fallback`, since
step 3 is reached for every native whose src has no virtual field and
nothing viable in step 2):

| Widget kind | On comb miss/unavailable |
|---|---|
| Native | Never misses — always available as the step-3 floor. When debug is enabled (runtime: `--verbose`, config `debug`, or `CLAUDE_STATUSLINE_DEBUG` — not a build profile) comb is still probed even when a native is about to be used (`comb_probe=`, `ResolvedWidget::probe`), purely for the debug line; the probe is never awaited for correctness and can't change what gets painted. |
| Template (comb-data ladder, step 2) | Renders empty for the missing ref; a render never aborts over a fetch miss. A genuinely broken template *expression* (parse/eval error) is different — that surfaces as a positioned `MarkupError` and aborts, since a broken `layout.html` must be visible. |
| Virtual field (step 1) — any, user-authored or scanline-generated | **Uniform warn-and-fallback** (operator decision 2026-09-03, replacing the original loud-failure rule + generated-default carve-out): a definition that exists but fails to evaluate, or evaluates to an empty result, logs one warning and falls straight through to the native (step 3), or a collapse (step 4) when there is none — never step 2. No more positioned `MarkupError`/`LoadError` from this path, for any virtual field. `git_changes`/`git_branch` (comb-model-correction plan Task 3) are the two generated defaults that fetch real `git.*`/`gitstats.*` daemon refs; `template.rs`'s widget-grade fetch closure fails their eval with `Fetch::Unavailable` (distinct from a genuine `Fetch::Miss`, which stays silently falsy) so a down daemon falls back to the native's own in-memory git data rather than rendering blank. |
| Widget (any non-native `src`, no virtual field, step 2 miss) | `node.collapsed = true` — the widget disappears from the layout (spec §3 "Collapses"). No partial content, no panic. This is a `<widget>` miss specifically, not a "renderable" miss: `CombBinder::resolve` collapses on `Resolution::Miss` before `resolve_value` ever runs, so a missing value's *kind* (template vs. renderable) is never even determined. |

**Generated file path and precedence**: `<beachcomber config dir>/conf.d/10-scanline.toml`
(`materialise::generated_path`, via `comb_config::beachcomber_config_dir()` +
`conf.d`). Beachcomber composes `config.toml` then every `conf.d/*.toml` in
lexical filename order, later files winning key-for-key — `10-scanline.toml`
sorts early, so a hand-written `20-mine.toml` (or a `[providers.<name>]`
block directly in the user's `config.toml`) overrides one of its stanzas.
The two can't collide on the *same* provider name, though: `generate()`
skips any name already in `comb_config::user_provider_names()` (top-level
`config.toml` only) entirely, so the generated file never even declares it.

**Ordering in `main.rs`** (between `collect` and `render`): resync
(`materialise::resync_if_needed`) still runs first, then `CombSource::connect`,
then the two puts (`session_payload`/`global_payload` — see "Publish
split" below), then `render` with a `CombBinder`. Resync-before-connect
still matters for the same reason it always did: writing
`10-scanline.toml` makes beachcomber restart itself (its `config_watch`
self-supervision, 5s poll backstop) — doing the write first means the
render that changes the generated content pays the reconnect backoff once,
and its `put` has the best chance of landing on the new daemon rather than
one about to restart out from under it. What's gone with comb-model-correction
plan Task 2: there is no `<widgets-auto/>` candidate list to build (no
`state.sources` to build it from — `plugins.rs`'s discovery is deleted) and
no `materialise::record_observed_ttls` step; both were plugin-subsystem
machinery with nothing left to feed them.

**Where the templates live**: one file per primitive under
`src/templates/<field>.jinja` (plus `src/templates/gitstats.sh` for the
script provider), pulled into `materialise.rs` with `include_str!` and
emitted VERBATIM into `10-scanline.toml` — so what a user reads inside the
`"""` strings is byte-for-byte the file in this repo. There is **no
splicing**: a template is a static file, not a format string (the old
`@EXE@` marker went with the last `exec()` call, and with it the `exe`
parameter on `generate`/`generated_virtual_stanza`/`TemplateEngine`).
`scripts/fmt-templates.sh` is the formatter — djlint at a pinned version
via `uvx`, `--profile=jinja --no-function-formatting --no-set-formatting`;
`--check` is the CI/test mode. Because `eval` compiles one standalone
expression with no loader, a template cannot `{% include %}` anything, so a
shared fragment is **denormalised** — copied into every file that needs it,
fenced by `{#- <name>:begin -#}` … `{#- <name>:end -#}` jinja comments and
parameterised through plain locals the call site sets just above it
(`_b…` for `bar-cells`, `_u…`/`_t…`/`_p…`/`_s…`/`_d…` for the rest), which
is what lets each copy stay literally identical. `tests/templates_fmt_test.rs`
guards all of it: it extracts every fenced copy and asserts they match
(modulo leading whitespace — djlint indents a block to its nesting depth,
which is render-neutral), pins the per-block copy census, pins the file set
against the twelve primitives, and re-runs the formatter in check mode when
`uvx` is reachable (skipping with a printed note when it isn't). One
construct is banned by that formatter and must not come back: an untrimmed
`{%- if x %} {% endif -%}` whose payload is the literal space between the
tags — djlint splits it across lines, turning the space into a newline plus
an indent. Write `{{- (" " if x else "") -}}` instead.

**Generated defaults (spec §3.3a, `materialise::generate_virtual_block` +
`generated_virtual_stanza`)**: alongside the gitstats stanza,
`materialise::generate` writes a `[providers.scanline.virtual]` block —
one default expression per row primitive except `session_bar` (excluded:
height-dependent, only `widget.width` is ever bound, native-only by
design) — twelve as of the comb-model-correction batch's Task 4 addendum,
which split `cache` into the `cache_hit`/`cache_churn` pair (Task 4 itself
made it eleven, adding the single `cache` to the original ten) —
skipping any name the user's own `config.toml` already defines. Every
expression is **pure jinja** — no `exec()`, no process spawn anywhere (see
"Cost" below) — composing its own SGR escapes through libbeachcomber's
`fg`/`bg`/`bold`/`dim` filters; ten of the twelve do so against
bare `scanline.*`/`scanline.theme.*` refs only — resolved in-process from
the local put payload, never a daemon round trip — while
`git_changes`/`git_branch` also reference real daemon refs
(`git.*`/`gitstats.*`, comb-model-correction plan Task 3 — see "gitstats
prototype provider" above). **The contract is uniform width-deferral**:
all twelve reference `widget.width` and therefore all take the §3.1
deferred path — including the five (`git_changes`, `git_branch`,
`claude_changes`, `cache_hit`, `cache_churn`) whose own rendering doesn't
depend on the width and only bind it as an unused `defer`-block marker
(`cwd` is NOT in that five — it reads `widget.width` for real, to decide
whether the un-elided path form fits). This isn't
tidiness, it's the correctness property: a *non*-deferred default would
bind a plain `RenderableWidget`, whose `measure` is the sum of its own
painted cells — but several natives measure something else on purpose
(`GitChangesWidget::measure` returns `max(own, sibling)` so the col4 stats
pair's two rows solve to the same width — see "Native widgets" above for
the Task 5 re-pairing). Deferring instead binds `DeferredWidget`, which
delegates `measure` straight to the native of the same `src`, so layout is
native-identical by construction for every generated default regardless of
what measure rule the native has now or grows later — paint is the only
thing the expression owns. The one ref-naming exception: an expression
whose first two segments spell its *own* enclosing field
(`scanline.model.…` inside the `scanline.model` expression,
`scanline.api_status.…` inside `scanline.api_status`, and — since Task
4 — `scanline.cache.…` inside the new `scanline.cache` expression) would
otherwise recurse into itself and die with "virtual field cycle detected"
— those three self-references use a `cache.` prefix
(`cache.scanline.model.short`, `cache.scanline.cache.hit_pct`) instead, a
`Ref::CacheField` documented as bypassing virtual-field routing (the
prefix's name is an unrelated coincidence with the `scanline.cache`
primitive it now also shields); scanline's own engine still answers it
in-process (`template.rs`'s `is_scanline_key`) so nothing actually changes
except which resolution rule applies. Each of the twelve renders
cell-for-cell identically to the native it stands in for
(`tests/generated_equivalence_test.rs`, extended in Task 3 with a
`git`/`gitstats` `MapSource` fixture now that two of them fetch through
the daemon-ref path; live-verified against a real isolated daemon in the
revision's E2E, not just the in-process test harness). **Cost**: the
generated defaults used to paint by spawning this binary again
(`exec("<abs path>", "render", "bar"|"spark"|"span", …)`) — 21 `exec()`
sites, 13-16 spawns per render, and ~128ms/render against ~54ms for the
natives, almost all of it `libbeachcomber::exec::run`'s 1ms→10ms doubling
poll backoff for child collection rather than spawn cost. 2026-09-03 they
went **pure jinja**, which closed that gap: the coloured-string primitives
became one `~`-joined chain of `(segment | fg(colour))` per row, and the
bars/sparkline a `{%- for -%}` emitting one styled cell per column
(the `bar-cells` template block reproduces `widgets::bar::paint_bar`'s cell
rules). This works because a widget's fragment is ANSI text parsed back
into cells by `ansi::parse_fragment` either way — an expression only has
to produce a string that PARSES to the same cells, not the same bytes —
and because the filters short-circuit an empty segment to nothing at all,
so a conditional segment stays a plain ternary. Same M-series Mac, release
build, warm cache, 5-run averages: **128ms → 53ms** on the Task 11 E2E
fixture, and **186ms → 94ms** live against the operator's real config at
`COLUMNS=200`, with output byte-identical to the exec-based binary's at
the same instant.

**Render CLI (`render_cli.rs`, `claude-scanline render bar|spark|span`)**:
three generic, scanline-agnostic SGR fragment renderers, dispatched
before config/stdin are ever read (same tier as `--help`) — pure
argv→stdout, no stdin/config/cache involvement, routed through the same
cell painter (`widgets::bar::paint_bar`, a bare `Canvas`) the native
widgets paint with, so output is byte-identical to a native's for
equivalent inputs. `render bar --width N --filled N --fill #rrggbb [--text
STR] [--marker N] [--fill-from-right] [--bar-empty/--bar-dark-fg/--bar-label-fg
#rrggbb]` paints one fill bar. `render spark --width N [--color #rrggbb]
V...` paints one row of the 4-level sparkline ramp (▁▃▅█), one glyph per
0-3 value; a bare `-` positional splices whitespace-separated tokens from
stdin in at that argv position (`stdin=` in an `exec()` call) — a value
count only known at eval time. `render span [--fg #rrggbb] [--bg
#rrggbb] [--bold] [--dim] TEXT...` paints styled segments concatenated on
one row, each flag styling the TEXT immediately following it. All three
were the vocabulary the generated defaults composed until they went pure
jinja (2026-09-03, see "Cost" above); they stay as a **public surface for
a widget author writing in a shell script**, where there is no jinja to
compose in. They are explicitly generic — extraction to a standalone
binary/crate later is unforeclosed, so the CLI contract carries nothing
scanline-specific.

**Publish split (`collect::publish_scanline`/`session_payload`/
`global_payload`/`put_payload`, comb-model-correction plan Task 1,
superseding spec §3.4's "identical payload twice" design)**: `main.rs`
builds one full local value first (`collect::put_payload` — the in-process
eval superset every `scanline.*` template ref resolves from directly, not
a put payload itself), then splits it into two DIFFERENT payloads for the
two comb puts, by semantics rather than by session-vs-global mirroring:

- **Session put** (`session_payload`) — everything except the global keys
  below — context, model, session identity (colour/name/agent), workspace
  (locus path, transcript-derived changes/tool/agent counts), vim mode,
  messages, cache (Task 4), pr/remote-session info, and the raw stdin
  string — goes to the session-keyed slot,
  `put --path "<locus root or cwd>#<session-id>"`, separating concurrent
  sessions that share a cwd. Filtered by exclusion (not an enumerated
  allow-list), so a future session-scoped field lands here automatically
  without a code change.
- **Global put** (`global_payload`) — exactly `rate` (5h/7d windows, plus
  the nested credit-balance overage estimate), `api_status`, and `theme` —
  goes to the pathless slot. This is genuinely global, account/config-level
  data, not a "latest" mirror of the session payload kept alive for a
  session-blind reader.

**`git` leaves the publish entirely** — neither put carries it. comb's own
git provider is meant to own path-keyed git facts (decisions of record);
Task 1 dropped it from both puts, and Task 3 finished the job by
re-pointing the git-widget generated defaults at comb's own `git.*`/
`gitstats.*` refs instead of `scanline.git.*`, so `put_payload`'s in-process
eval context needed it even less — it's gone from there too now, matching
the publish exactly.

**The pathless put is no longer a "latest" mirror**: that was pre-revision
behaviour, kept alive because the (now-decommissioned) generated plugin
provider commands ran daemon-side with no session context and read comb's
pathless global slot — without a mirror they'd have seen a stale/empty
slot forever once puts became session-keyed. With the plugin subsystem
gone (Task 2) there is no session-blind reader left to serve; the pathless
put is simply the right home for data that is genuinely global. A
path-keyed put and a pathless put on the same provider name land in
different slots with different field sets now: the global slot holds only
`global_payload`'s three keys, the session slot only `session_payload`'s —
a reader of one must not expect the other's fields.

`put_payload` still adds a `"theme"` key: the `[colors]` palette plus the
resolved session colour pair, all `#rrggbb` strings, snake_case field
names (`config::Theme`) — so a generated expression can pass
`scanline.theme.red` instead of hardcoding a colour; it travels in the
global put now, not the session one. **Config-default-only, stated
limit**: a
native widget's palette is resolved *per-node*, after the CSS cascade;
`scanline.theme` is published before layout/style are even loaded, so a
node-scoped CSS palette override never flows into it — a virtual-field
widget always renders with the config `[colors]`/session-pair defaults,
never a per-node CSS override (which still applies to it the way it
applies to any renderable — `color:`/`background-color` still work, they
just can't re-theme what the jinja expression itself already consulted).

**Upstream dependency**: the generated defaults need libbeachcomber's
`fg`/`bg`/`bold`/`dim` jinja filters (and the deferred path still needs
`exec()`, for a *user's* own virtual field), all landing in the *next*
beachcomber release (0.10.0-to-be) — not yet on crates.io. `Cargo.toml` is
path-patched to the `develop` branch of the sibling `beachcomber` repo
(symlinked, gitignored, at `./beachcomber`) for the duration of this
development; swapping back to a crates.io `libbeachcomber` pin (and
scanline's minimum-comb-version bump) is gated on that upstream release.
Note the filters are needed by whoever *evaluates* a generated expression:
scanline itself always does (in-process, via the path-patched
libbeachcomber), but a `comb get scanline.model` against an older daemon
would fail on the unknown filter — the same 0.10.0 gate.

### Config surface

Three optional files under `$XDG_CONFIG_HOME/claude-scanline/`:
`config.toml` (colors, currency, credits, auth — `config::AppConfig`),
`layout.html`, and `style.css`. The latter two default independently to the
built-in `src/defaults/layout.html` and `src/defaults/style.css` when
absent; `claude-scanline eject` writes both built-in defaults to disk as a
starting point for customization (`--force` to overwrite existing files).
`[colors]` in `config.toml` seeds
the eleven palette custom properties (`--green`, `--bar-empty`, ...) as
cascade defaults on the root; the session border color is injected the same
way as `--session-color`/`--session-color-dim`.

### Network sources (`src/sources/`)

Background-refreshed via `cache.rs` read-or-refresh pattern. Each source writes a `CacheEntry` (JSON + TTL + timestamp) to XDG cache:
- `status_api` — Anthropic statuspage components + incidents
- `anthropic` — API credit balance
- `exchange` — currency exchange rates
- `op` — 1Password auth token refresh
- `claude_usage` — claude.ai prepaid credit balance (session key from the Claude Usage app script)
- `oauth_usage` — `/api/oauth/usage` rate-limit meters incl. per-model quotas (Claude Code OAuth token from `~/.claude/.credentials.json` or macOS Keychain)

### Key design constraints

- The render path (stdin → stdout) must never block on network I/O — a local beachcomber socket round trip is the one deliberate exception (bounded worst-case latency, paid only on a cold connect; see `comb.rs`'s module doc). Every other external data source comes from the cache, and stale-while-revalidate is the pattern.
- ANSI color output uses raw truecolor escapes (`\x1b[38;2;r;g;bm`). `color::visible_width()` is the width API — correct cell-width calculation in the presence of escape sequences and wide characters. `color::strip_ansi()` is a separate helper (mainly for tests) that strips escapes down to the plain text; it doesn't itself measure width.
- Config is TOML loaded from `$XDG_CONFIG_HOME/claude-scanline/config.toml`.
- Cache files live in `$XDG_CACHE_HOME/claude-scanline/`.
