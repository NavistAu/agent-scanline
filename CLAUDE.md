# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Toolchain

This project uses **mise** for toolchain management (see `mise.toml` for Rust version).
Run `mise install` if a required tool version is missing.

## Build & Test

- `cargo build` — debug build
- `cargo build --release` — optimized binary (LTO, strip, size-optimized)
- `cargo test` — run all tests
- `cargo test <test_name>` — run a single test (e.g. `cargo test test_compute_layout_basic`)

Tests live in `tests/` as integration tests against the `claude_scanline` library crate.

## Architecture

Single Rust binary (`claude-scanline`) with a companion library crate (`claude_scanline`).

### Two execution modes

1. **Statusline mode** (default): reads Claude Code's JSON status blob from stdin, renders a 2-line ANSI statusline to stdout. This path is **synchronous only** — no network calls.
2. **Refresh mode** (`claude-scanline refresh <source>`): fetches one external data source and writes it to the XDG cache. Spawned as a detached background subprocess by the statusline path when cached data is stale.

### Data flow

```
Claude Code JSON (stdin)
  → stdin.rs (StdinData deserialization)
  → main.rs (orchestrates everything)
    → config.rs     (TOML config from XDG config dir)
    → git.rs        (git status from activity locus, falling back to cwd)
    → transcript.rs (JSONL transcript parsing with seek offsets)
    → cache.rs      (read cached network data, spawn refresh if stale)
    → bridge.rs     (writes context % to tmpfile for external hooks)
    → columns/*     (6 column renderers produce top/bottom line strings)
    → layout.rs     (column width allocation, fit-to-width, bordered frame)
  → stdout (2-line ANSI output)
```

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

### Layout engine (`layout.rs`)

Columns have three sizing modes: `Fixed(n)`, `Flex` (fills remaining space), and `Droppable(n)` (dropped right-to-left when terminal is too narrow). The layout reserves 1 char for the left border (`▐`). `fit_to_width()` handles ANSI-aware string padding/truncation with Unicode width support; truncation copies escape sequences through and appends a reset, so colors survive any cut.

Width budget: `terminal_width()` (from `$COLUMNS`, set per-pane by Claude Code) minus 4. Claude Code's notification area prints on its own row, but Claude Code insets the statusline itself — 2 columns of left indent plus a 2-column right margin — and truncates anything longer than `$COLUMNS - 4` with an ellipsis. The status column is adaptive via `compute_layout_adaptive`: full (24) → compact (7, ` W A C ` + 7-hour sparkline) → dropped, always before the workspace path column gives up its 20-col minimum. A final ANSI-safe row clamp prevents wrapping when the detected width is wrong (e.g. `$COLUMNS` absent → `/dev/tty` returns the outer terminal width).

### Column renderers (`src/columns/`)

Each column module exposes functions that return `String` (top line) and `String` (bottom line):
- `vim_mode` — vim mode indicator (C1, fixed 8)
- `context` — context window bar + model name (C2, fixed 22)
- `workspace` — git/tool status + path/branch (C3, flex)
- `rate_limits` — 5H/7D rate bars or credit bar when in overage (C4, fixed 26)
- `messages` — notification messages (C5, droppable 20)
- `status` — Anthropic API sparkline + component dots (C6, droppable 16)

### Network sources (`src/sources/`)

Background-refreshed via `cache.rs` read-or-refresh pattern. Each source writes a `CacheEntry` (JSON + TTL + timestamp) to XDG cache:
- `status_api` — Anthropic statuspage components + incidents
- `anthropic` — API credit balance
- `exchange` — currency exchange rates
- `op` — 1Password auth token refresh
- `claude_usage` — claude.ai prepaid credit balance (session key from the Claude Usage app script)
- `oauth_usage` — `/api/oauth/usage` rate-limit meters incl. per-model quotas (Claude Code OAuth token from `~/.claude/.credentials.json` or macOS Keychain)

### Key design constraints

- The render path (stdin → stdout) must never block on network I/O. All external data comes from the cache, and stale-while-revalidate is the pattern.
- ANSI color output uses raw truecolor escapes (`\x1b[38;2;r;g;bm`). The `color.rs` module provides `strip_ansi()` and `visible_width()` for correct width calculations in the presence of escape sequences.
- Config is TOML loaded from `$XDG_CONFIG_HOME/claude-scanline/config.toml`.
- Cache files live in `$XDG_CACHE_HOME/claude-scanline/`.
