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
registry, which clones the slice of `ScanlineValues` it needs:
- `scanline.context` — context window bar + model name/quota bar
- `scanline.rate` — 5H/7D rate bars, or the overage countdown bar
- `scanline.git` — diff stats, dirty dot, branch + ahead/behind + worktree
- `scanline.workspace` — `+N -N`, active tool spinner, running-agent count, path
- `scanline.api_status` — hourly incident sparkline + component status
- `scanline.vim_mode` — vim mode indicator, `OVERAGE` when rate-limited
- `scanline.messages` — up to two notification lines

`widgets/bar.rs` holds the shared bar-painting primitive; `timeutil.rs`
(top-level, not under `widgets/`) holds `parse_iso_to_unix_secs`, the one
pure time helper shared between a widget (`api_status`) and `collect.rs` —
kept out of `widgets/` so `collect.rs` never needs to import from the
widget layer.

### Plugin widgets (`comb.rs`, `comb_config.rs`, `template.rs`, `bind.rs`, `plugins.rs`, `materialise.rs`)

Plan 2 wires every `<widget>`, `<text>`, and `<widgets-auto/>` through
[beachcomber](https://beachcomber.sh) (`comb`), a daemon that caches shell
environment state, instead of hardcoded columns:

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
- **`template.rs`** — `TemplateEngine` renders `<text>` templates through
  `libbeachcomber::eval`, the same one-expression syntax `comb eval` uses;
  scanline links no minijinja and does no templating of its own.
  `scanline.*` refs resolve from the put payload directly (never round-trip
  through comb); every other ref fetches via `Source`.
- **`bind.rs`** — `bind()` resolves every `<widget src>`, renders every
  `<text>` template, and expands every `<widgets-auto/>`, all before the
  cascade runs (the cascade needs to know which widgets collapsed).
  `NativeBinder` reproduces plan 1 exactly (natives only, no daemon).
  `CombBinder` is the full path: a native `src` still answers from
  in-memory `values` first (natives never round-trip through comb);
  everything else resolves via `Source`, classified `Origin::Plugin` (a
  provider in `state.sources`) or `Origin::Comb` (anything else, including
  `scanline.*` read back and a user's hand-written provider).
- **`plugins.rs`** — `discover()` probes `~/.claude/plugins/installed_plugins.json`
  entries plus `$XDG_CONFIG_HOME/claude-scanline/widgets/<name>/` drop-ins
  for two widget-executable contracts (`scanline`/Complex before
  `statusline`/Simple, first hit wins; must be a regular, executable file
  starting `#!`).
- **`materialise.rs`** — `generate()`/`resync_if_needed()` write
  `<beachcomber config dir>/conf.d/10-scanline.toml`, one
  `[providers.<name>]` legacy-flat-shape stanza per discovered
  `WidgetSource`, skipping any name the user's own `config.toml` already
  defines. Resync runs at most once per render, in `main.rs`, **before**
  comb is contacted — see "Ordering" below.

**Per-kind failure table** (spec §7's `source=`/`error=` fields):

| Widget kind | On comb miss/unavailable |
|---|---|
| Native | Never touches comb for its value (a debug-only probe aside) — comes from in-memory `ScanlineValues`, so it never misses. |
| Template | Renders empty for the missing ref; a render never aborts over a fetch miss. A genuinely broken template *expression* (parse/eval error) is different — that surfaces as a positioned `MarkupError` and aborts, since a broken `layout.html` must be visible. |
| Widget (any non-native `src`) | `node.collapsed = true` — the widget disappears from the layout (spec §3 "Collapses"). No partial content, no panic. This is a `<widget>` miss specifically, not a "renderable" miss: `CombBinder::resolve` collapses on `Resolution::Miss` before `resolve_value` ever runs, so a missing value's *kind* (template vs. renderable) is never even determined. |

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
