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
      → markup.rs        (layout.html → Node tree, six whitelisted tags)
      → bind.rs          (resolves every <widget>, renders every <text>
                           template, expands every <widgets-auto/> — must
                           run before the cascade, which needs to know
                           which widgets collapsed; load-bearing order, not
                           incidental)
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
(`markup::parse_layout`, six tags — `statusline`, `row`, `box`, `widget`,
`text`, `widgets-auto`) and `style.css` (`style::parse::parse_stylesheet`),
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
- `scanline.session_bar` — full-height session-colour accent bar (`align-self: stretch`; not a 1-row primitive like the other ten)
- `scanline.context_bar` — context window usage bar
- `scanline.model` — model name/quota bar (fast/thinking glyphs, effort tag, agent/session name)
- `scanline.rate_5h` / `scanline.rate_7d` — 5-hour / 7-day rate-limit bars, or the overage countdown bar (5H slot only)
- `scanline.git_changes` — diff stats + dirty dot
- `scanline.git_branch` — branch name + ahead/behind + worktree indicator
- `scanline.claude_changes` — `+N -N`, active tool spinner, running-agent count
- `scanline.cwd` — project path + subdir
- `scanline.api_sparkline` — hourly incident sparkline
- `scanline.api_status` — claude.ai/API/CLI component status
- `scanline.vim_mode` — vim mode indicator, `OVERAGE` when rate-limited (outside the eleven primitives — single-purpose already, no decomposition needed)
- `scanline.messages` — up to two notification lines (same as `vim_mode`)

The default `layout.html` recomposes the ten row primitives (plus
`session_bar`) back into the original two-row look; the legacy golden
captures are unchanged and still assert cell-for-cell equality against
that recomposition at all eight widths.

`widgets/bar.rs` holds the shared bar-painting primitive (also what
`render_cli.rs`'s `render bar` shells out to — see below); `timeutil.rs`
(top-level, not under `widgets/`) holds `parse_iso_to_unix_secs`, the one
pure time helper shared between a widget (`api_status`) and `collect.rs` —
kept out of `widgets/` so `collect.rs` never needs to import from the
widget layer.

### Plugin widgets (`comb.rs`, `comb_config.rs`, `template.rs`, `bind.rs`, `plugins.rs`, `materialise.rs`)

Plan 2 wires every `<widget>`, `<text>`, and `<widgets-auto/>` through
[beachcomber](https://beachcomber.sh) (`comb`), a daemon that caches shell
environment state, instead of hardcoded columns. The 2026-09-01 revision
(`docs/superpowers/specs/2026-09-01-widget-platform-revision-comb-first.md`)
made this comb-first: a comb virtual field of a widget's exact name now
wins over the native, not the other way around.

**§3.1 resolution order** — `CombBinder::resolve` tries, in order, for
every `<widget src="NAME">`:
1. **Virtual field** — a comb virtual field named `NAME` (two-segment srcs
   only; a deeper src like a Complex plugin's `p.widgets.clock` has no
   expressible virtual name and skips straight to step 2). Evaluated
   widget-grade (`TemplateEngine::render_widget`, not `render` —
   fragment-parsed so SGR colour survives, unlike a `<text>` template's
   ESC-stripping `sanitize_text`), through the same `libbeachcomber::eval`
   front half `<text>` templates use. An expression referencing
   `widget.width` (a scanline-supplied eval-context binding that shadows
   any provider literally named `widget` — `widget` is therefore a
   reserved provider name alongside `scanline`/`env`/`cache`, enforced by
   `plugins::RESERVED`) can't evaluate until the flexbox solve has run, so
   it binds a native-measuring placeholder now (`widgets::deferred::DeferredWidget`)
   and defers to a post-solve, pre-paint pass (`render.rs`, capped at once,
   same philosophy as the tier-2 `@container` pass). A user-authored
   override that fails to evaluate is a positioned load error (loud, spec
   §7) — **except** a scanline-*generated, unmodified* default (§3.3a's
   carve-out: same provenance — winning definition came from
   `10-scanline.toml` itself — and byte-equal to what `materialise` would
   generate), which falls through to step 3 silently on an environmental
   failure (a moved binary, not a down daemon — generated defaults exec
   locally and don't need one).
2. **comb data** — the pre-revision shape ladder over a daemon `get`,
   **except the `scanline` namespace**: `bind.rs`'s `CombBinder::resolve`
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
  other ref fetches via `Source`. `from_config` additionally records, per
  `(provider, field)`, whether the winning definition's file was exactly
  the generated `10-scanline.toml` — the provenance half of §3.1's
  loud-failure carve-out.
- **`bind.rs`** — `bind()` resolves every `<widget src>` per §3.1's order
  above, renders every `<text>` template, and expands every
  `<widgets-auto/>`, all before the cascade runs (the cascade needs to
  know which widgets collapsed). `NativeBinder` reproduces plan 1 exactly
  (natives only, no daemon, nothing ever defers) — still used by plan 1's
  own tests. `CombBinder` is the full §3.1 path; `Origin::Plugin` (a
  provider in `state.sources`) vs. `Origin::Comb` (anything else,
  including a user's hand-written provider) is still recorded for the
  debug line, now alongside `WidgetKind::Renderable`'s two sources
  (virtual-field hit vs. plugin/user comb-data hit).
- **`plugins.rs`** — `discover()` probes `~/.claude/plugins/installed_plugins.json`
  entries plus `$XDG_CONFIG_HOME/claude-scanline/widgets/<name>/` drop-ins
  for two widget-executable contracts (`scanline`/Complex before
  `statusline`/Simple, first hit wins; must be a regular, executable file
  starting `#!`).
- **`materialise.rs`** — `generate()`/`resync_if_needed()` write
  `<beachcomber config dir>/conf.d/10-scanline.toml`, one
  `[providers.<name>]` legacy-flat-shape stanza per discovered
  `WidgetSource`, plus (since the revision) a `[providers.scanline.virtual]`
  block of default expressions for the ten row primitives — see
  "Generated defaults" below. Skips any provider name the user's own
  `config.toml` already defines; for virtual fields the skip is wider —
  any name defined in `config.toml` OR any conf.d file other than the
  generated `10-scanline.toml` itself (`user_virtual_fields_excluding`).
  Resync runs at most once per
  render, in `main.rs`, **before** comb is contacted — see "Ordering"
  below.

**Per-kind failure table** (spec §7's `source=`/`error=` fields; `source=`
in the debug line now also distinguishes `comb-hit` from `fallback`, since
step 3 is reached for every native whose src has no virtual field and
nothing viable in step 2):

| Widget kind | On comb miss/unavailable |
|---|---|
| Native | Never misses — always available as the step-3 floor. When debug is enabled (runtime: `--verbose`, config `debug`, or `CLAUDE_STATUSLINE_DEBUG` — not a build profile) comb is still probed even when a native is about to be used (`comb_probe=`, `ResolvedWidget::probe`), purely for the debug line; the probe is never awaited for correctness and can't change what gets painted. |
| Template (comb-data ladder, step 2) | Renders empty for the missing ref; a render never aborts over a fetch miss. A genuinely broken template *expression* (parse/eval error) is different — that surfaces as a positioned `MarkupError` and aborts, since a broken `layout.html` must be visible. |
| Virtual field (step 1) — user-authored | A definition that exists but fails to evaluate is a positioned load error (loud), exactly like a broken `<text>` template — never silently falls through to the native, which would mask a broken override. |
| Virtual field (step 1) — scanline-generated, unmodified | Falls through silently to steps 2/3 on an environmental failure (§3.3a's carve-out — provenance-from-`10-scanline.toml` AND byte-equal to what `materialise` would generate). A daemon that is merely down is *not* such a failure — generated defaults evaluate in-process against the local put payload via `exec()`, no daemon round trip needed. |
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

**Risk (spec §12 item 2)**: `~/.claude/plugins/installed_plugins.json` is a
Claude Code internal file with no schema guarantee (`version: 2` today) — a
future shape change silently ends plugin-widget discovery (`plugins.rs`
degrades to zero plugin sources with a debug line, never panics; natives and
`scanline.*` templates are unaffected). The fallback when that happens: a
user places a `[providers.<name>]` block directly in beachcomber's own
`config.toml` by hand, and references its fields from `layout.html`
themselves — the same path a user's own hand-written provider always takes,
since `<widgets-auto/>` only ever auto-places from `state.sources`
(scanline's own discovery), never from the daemon's provider list.

**Ordering in `main.rs`** (between `collect` and `render`): resync
(`materialise::resync_if_needed`) runs first, then `CombSource::connect` +
`put("scanline", …)`, then the `<widgets-auto/>` candidate list is built
from `state.sources` (a `Complex` source's `.widgets`/`.ttl` are fetched
here to expand its per-key entries and to seed the next render's ttl
comparison), then `render` with a `CombBinder`, then
`materialise::record_observed_ttls`. Resync-before-connect matters because
writing `10-scanline.toml` makes beachcomber restart itself (its
`config_watch` self-supervision, 5s poll backstop) — doing the write first
means the render that changes the plugin set pays the reconnect backoff
once, and its `put` has the best chance of landing on the new daemon rather
than one about to restart out from under it.

**Generated defaults (spec §3.3a, `materialise::generate_virtual_block` +
`generated_virtual_stanza`)**: alongside the plugin provider stanzas,
`materialise::generate` writes a `[providers.scanline.virtual]` block —
one default expression per row primitive except `session_bar` (excluded:
height-dependent, only `widget.width` is ever bound, native-only by
design), skipping any name the user's own `config.toml` already defines.
Every expression composes `claude-scanline render bar|spark|span` via
beachcomber's `exec()` jinja function against bare `scanline.*`/
`scanline.theme.*` refs — the canonical ref form generated expressions
use, resolved in-process from the local put payload, never a daemon round
trip. **The contract is uniform width-deferral**: all ten reference
`widget.width` and therefore all take the §3.1 deferred path — including
the four (`git_changes`, `git_branch`, `claude_changes`, `cwd`) whose own
rendering doesn't depend on the width and only bind it as an unused
`SET_DEFER` marker. This isn't tidiness, it's the correctness property: a
*non*-deferred default would bind a plain `RenderableWidget`, whose
`measure` is the sum of its own painted cells — but several natives
measure something else on purpose (`GitChangesWidget::measure` returns
`top.max(bottom)` so the git column's two rows solve to the same width).
Deferring instead binds `DeferredWidget`, which delegates `measure`
straight to the native of the same `src`, so layout is native-identical
by construction for every generated default regardless of what measure
rule the native has now or grows later — paint is the only thing the
expression owns. The one ref-naming exception: an expression whose first
two segments spell its *own* enclosing field (`scanline.model.…` inside
the `scanline.model` expression, `scanline.api_status.…` inside
`scanline.api_status`) would otherwise recurse into itself and die with
"virtual field cycle detected" — those two self-references use a
`cache.` prefix (`cache.scanline.model.short`) instead, a `Ref::CacheField`
documented as bypassing virtual-field routing; scanline's own engine still
answers it in-process (`template.rs`'s `is_scanline_key`) so nothing
actually changes except which resolution rule applies. Each of the ten
renders cell-for-cell identically to the native it stands in for
(`tests/generated_equivalence_test.rs`; live-verified against a real
isolated daemon in the revision's E2E, not just the in-process test
harness). **Cost**: not small — measured on an M-series Mac, release
build, warm cache (Task 11 E2E, 5-run medians): 54ms/render with natives
vs. 123ms with these defaults active (13-16 `exec()` spawns for the default two-row layout —
a rate row alone spawns three). Most of the delta is not spawn cost itself
but `libbeachcomber::exec::run`'s 1ms→10ms doubling poll backoff for
child collection; a lower poll floor is a `libbeachcomber` question, not
this generator's.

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
stdin in at that argv position (`stdin=` in an `exec()` call) — how a
generated default supplies a value count only known at eval time (e.g.
`api_sparkline`'s per-hour severities). `render span [--fg #rrggbb] [--bg
#rrggbb] [--bold] [--dim] TEXT...` paints styled segments concatenated on
one row, each flag styling the TEXT immediately following it. All three
are the vocabulary the generated defaults compose (§3.3a) but are
explicitly generic — extraction to a standalone binary/crate later is
unforeclosed, so the CLI contract carries nothing scanline-specific.

**Dual put + `scanline.theme` (`collect::publish_scanline`/`put_payload`,
spec §3.3/§3.4)**: every render publishes the same `scanline.*` payload
under **two** comb coordinates — `put --path "<locus root or cwd>#<session-id>"`
(the session-keyed slot, separating concurrent sessions that share a cwd)
and a second, pathless put (the "latest" mirror). **The pathless put is
not new** — it's the pre-revision behaviour, preserved unchanged, because
the generated plugin provider commands (`comb eval '{{ scanline.stdin }}'`)
run daemon-side with no session context and read comb's pathless global
slot; without the mirror they'd see a stale/empty slot forever once puts
became session-keyed. A path-keyed put writes only its own slot (verified
live: two same-cwd sessions each keep their own slot, and the pathless
mirror always reflects whichever session put most recently — the
documented "plugin providers see the global slot" limit). `put_payload`
also adds a `"theme"` key: the `[colors]` palette plus the resolved
session colour pair, all `#rrggbb` strings, snake_case field names
(`config::Theme`) — so a generated expression can pass `scanline.theme.red`
instead of hardcoding a colour. **Config-default-only, stated limit**: a
native widget's palette is resolved *per-node*, after the CSS cascade;
`scanline.theme` is published before layout/style are even loaded, so a
node-scoped CSS palette override never flows into it — a virtual-field
widget always renders with the config `[colors]`/session-pair defaults,
never a per-node CSS override (which still applies to it the way it
applies to any renderable — `color:`/`background-color` still work, they
just can't re-theme what the jinja expression itself already consulted).

**Upstream dependency**: the deferred/exec path needs beachcomber's
`exec()` jinja function, landing in the *next* beachcomber release
(0.10.0-to-be) — not yet on crates.io. `Cargo.toml` is path-patched to the
exec()-bearing `develop` branch of the sibling `beachcomber` repo
(symlinked, gitignored, at `./beachcomber`) for the duration of this
development; swapping back to a crates.io `libbeachcomber` pin (and
scanline's minimum-comb-version bump) is gated on that upstream release.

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
