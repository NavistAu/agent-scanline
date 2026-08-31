# Legacy render fixture

Ground truth for the layout-engine port's cell-for-cell legacy-equality
assertion (Task 14). Captured from the pre-layout-engine renderer before any
source changes in this plan.

## Binary size

- Baseline (release binary, before adding layout-engine deps): expected
  `1769600` (measured 2026-08-29 on `1d228ab`). Measured on this checkout
  (libbeachcomber 0.9.0, commit `9221887`): `1769616` — a 16-byte delta,
  consistent with the plan's note that the checkout has since moved to
  libbeachcomber 0.9.0.
- After adding `taffy`, `roxmltree`, `cssparser` to `Cargo.toml` (Step 4;
  no `use` statements added anywhere — see Task 1+): `1769600`. The three
  crates are unreferenced, so LTO strips them entirely; the ~16-byte
  decrease from the pre-deps build is noise from codegen layout, not a real
  regression. Delta from Step 1's measured baseline: -16 bytes, well under
  the +200 KiB stop-and-report threshold.
- After Task 13 (`main.rs` on the new pipeline; `src/columns/` and the
  legacy `layout.rs` column-sizing/`fit_to_width`/bordered-frame code
  deleted): `1952576`. Unlike the Step 4 measurement above, `taffy`,
  `roxmltree`, and `cssparser` are now fully wired into the render path
  (Tasks 1–12), so this delta (+182976 bytes / ~+179 KiB from the
  unreferenced-deps baseline) is the real cost of the layout engine, not
  noise — expected, and left for Task 14 to reconcile against the legacy
  binary's own size.

## Fixture

- `stdin.json` — Claude Code statusline JSON with a `@FIXTURE_REPO@`
  placeholder in `workspace.current_dir`, substituted by `capture.sh` with a
  fresh temp git repo path. No `rate_limits`, no `transcript_path`, no
  `agent`, no `worktree` — these are the wall-clock- and filesystem-state
  sensitive inputs, deliberately absent so the render is deterministic.
- `cache/claude-scanline/{status,incidents,exchange}.json` — `CacheEntry`
  fixtures (`ttl_secs: 4000000000`, so they never go stale) copied into a
  fresh `XDG_CACHE_HOME` by `capture.sh` for each capture. `status.json`
  reports all three known status-page components
  (`rwppv331jlwc`/`k8w3r06qmzrp`/`yyzkbfz2thpt`) as `operational`;
  `incidents.json` is an empty array; `exchange.json`'s `data.rate` is
  `1.55` (the same value `main.rs` falls back to when this cache is
  missing, so the fixture is a no-op either way — kept for completeness
  and to match the cache-shape the real refresh path writes).
- The fixture git repo (`capture.sh`, built fresh per run under
  `mktemp -d`): `git init -b feat/golden-fixture-with-a-long-name`, one
  committed file, then the same file modified but unstaged (`dirty: true`,
  no staged changes, no ahead/behind — no upstream is configured). The repo
  lives outside `$HOME` under a `golden/fixture-repo` tail, so
  `shorten_path` renders it as `/…/golden/fixture-repo` on every machine
  even though the absolute temp path differs run to run.
- The branch name `feat/golden-fixture-with-a-long-name` is exactly 36
  characters. The git column's bottom line is glyph + one-cell icon slot +
  branch name = `1 + 1 + 36 = 38` visible cells; `main.rs:325` clamps the
  git column to `18..=36`, so this fixture forces the widest git column the
  legacy renderer ever allows (`G = 36`) — the case Task 12's default
  breakpoints are tuned against, and what lets Task 14 assert legacy
  equality exactly. `fit_to_width` truncates the 38-cell content to the
  36-cell column, dropping the branch name's trailing `me`. Verified at
  capture time: `color::visible_width` of the git column's raw text
  (` feat/golden-fixture-with-a-long-na`) in `w250.ans` row 2 is
  exactly `36`.
- `BEACHCOMBER_SOCKET` is set to a path longer than 104 bytes
  (`/tmp/` + 120 `x` + `/sock`). `git::try_comb` uses `auto_start: true`; a
  merely nonexistent socket path would make libbeachcomber try to spawn a
  daemon and wait up to its timeout. An over-long path
  (`MAX_SOCKET_PATH_BYTES = 104` in `beachcomber/libbeachcomber/src/lib.rs`)
  is rejected up front instead, so git info always comes from the `git
  status --porcelain=v2 --branch` subprocess fallback — `lines_added` /
  `lines_removed` / `files_changed` are `0` there (Task 14's fixture values
  use the same zeros).
- `capture.sh` gives every width its own fresh copy of the fixture cache
  dir (and a fresh, empty `XDG_CONFIG_HOME`) rather than sharing one across
  the 8 widths in a single run. The binary spawns detached background
  refreshes (`oauth-usage`, `claude-usage`, `auth`) for any cache file it
  doesn't find; those can complete and write back into a shared cache dir
  before the *next* width's invocation starts, changing what that later
  render sees (e.g. `oauth-usage.json` appearing partway through the sweep
  would switch C1's bottom line from the plain model line to a model quota
  bar). Isolating each width's cache dir removes that race entirely.
  `XDG_CACHE_HOME` must be an absolute path — the binary resolves it as
  given — so `capture.sh` always builds these under `mktemp -d`.

## Capturing

```
cargo build --release
tests/golden/legacy/capture.sh target/release/claude-scanline
```

Writes `wN.ans` for `N` in `60 80 100 120 135 160 200 250` (`$COLUMNS`; the
root width the engine sees is `statusline_width(N) = N - 4`: `56 76 96 116
131 156 196 246`).

Re-running `capture.sh` overwrites the tracked `wN.ans` files in place —
review the result with `git diff` afterwards (a clean diff confirms the
capture is still deterministic; any change here is the signal to
investigate, not to commit blindly).

## Verified at capture time

- Every `wN.ans` has exactly 2 lines.
- Every line's `color::visible_width` equals `N - 4`.
- `w250.ans` renders all five columns (context bar, rate limits, git,
  workspace, status sparkline/dots).
- The git column's raw text in `w250.ans` row 2 has `visible_width == 36`.
- Two consecutive `capture.sh` runs produce byte-identical `wN.ans` files
  (`diff -r` of both output sets: no differences).
