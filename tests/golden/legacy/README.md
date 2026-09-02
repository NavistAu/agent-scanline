# Legacy render fixture

**Policy (2026-09-02): the legacy-parity era is over.** Task 14 (below)
proved cell-for-cell equality between the layout engine and the deleted
pre-engine renderer, and every change up through commit `de5e337` preserved
that equality byte-for-byte. Starting with the cwd/context/rate visual
changes that followed `de5e337`, this directory's `wN.ans` files stop being
a frozen comparison target for a renderer that no longer exists — the
pre-engine renderer is long gone, `capture.sh` has run the CURRENT binary
for many commits now (see "Capturing" below), and holding these files to a
dead renderer's output was never going to survive an intentional visual
change anyway.

From here on, `wN.ans` pin the CURRENT default rendering — the same role
`../new/`'s self-snapshots already play, just captured through the real
binary end to end (stdin → `collect` → render) instead of through
`render::render` alone over a fixed `ScanlineValues`. `golden_test.rs`'s
`legacy_cell_equality_across_eight_widths` still runs every commit, but it's
now a regression net, not a parity proof: a failure means the render
changed, and the fix is to look at *why* — a real behaviour change gets the
captures regenerated (below) and the diff described in the commit; anything
else is a bug. The history below (binary size, the Task 14 `Canvas::new` fix,
the original fixture rationale) stays for provenance — it's still accurate
about what happened, just no longer the reason this directory is checked.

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
- After Task 14 (this task — `tests/golden_test.rs`, `fixture_values.json`,
  and the one `src/grid.rs` engine fix below; no new dependencies, no new
  `use` statements outside `tests/`): `1952576`, byte-for-byte identical to
  Task 13's measurement. Final delta from the legacy binary itself (this
  checkout's own pre-layout-engine baseline, `1769616`): `+182960` bytes
  (~+178.7 KiB) — matching spec §8's ballpark once accounted for the newer
  dependency versions this checkout carries (spec §8 estimated ~+97 KiB
  against older pins). Reconciled: the layout engine's fixed cost is the
  taffy/roxmltree/cssparser dependency weight from Task 13, and this task
  adds none of its own — a `src/grid.rs` fix that only reorders which `Rect`
  a `Canvas` stores (see below) doesn't move the needle at this scale.

## Legacy equality result

All eight widths (`60 80 100 120 135 160 200 250`) pass **exact** cell-for-cell
equality (`ch`, `fg`, `bg`, `bold`) against their `wN.ans` file — no width
needed the plan's documented prefix-only fallback for a legacy row shorter
than the new one.

Width 60 (root width 56) initially failed with a real content mismatch in
the `#rate` widget, not a truncation difference: at that width `#context`
(28, `flex-shrink: 0`) + `#rate` (28, `flex-shrink: 0`) overflow the
available row, so `#rate`'s solved rect (`x: 37, w: 28`) runs past the
56-cell grid's right edge. `Canvas::new` was intersecting every node's clip
rect against the grid's own physical bounds, so `RateWidget::paint` saw
`canvas.width() == 19` (the visible remainder) instead of its true `28`, and
recomputed its whole 5H/7D bar layout — text alignment, marker position, the
center label's offset — for a 19-wide bar instead of a 28-wide one. The
legacy renderer never had this problem: it built the full 28-wide bar text
once and truncated the finished *row string* to the terminal width,
preserving the left prefix of the correct, wider layout.

Fixed in `src/grid.rs`: `Canvas::new` no longer intersects `clip` against
the grid's bounds — it stores the node's rect as-is. This is safe because
every actual write already bounds-checks against the physical grid
independently, several layers deep (`Canvas::place`'s `abs_x >=
self.grid.width()` check, `CellGrid::set`, and `CellGrid::clear_wide_at` all
guard against the real grid dimensions before touching a cell), so nothing
outside the grid was ever reachable — the intersection was only ever
corrupting the width/height a widget measures itself against, never adding
real safety. After the fix, `#rate` at width 56 sees its true 28-cell
canvas, lays out identically to the legacy renderer, and the tail past
column 55 is silently dropped at write time — exactly reproducing the
legacy row's left-truncated content byte-for-byte (`ch`/`fg`/`bg`/`bold`).

One pre-existing test, `tests/paint_test.rs`'s `one_row_box_all_borders_
bottom_wins`, relied on the old (incorrect) clamping to force a top/bottom
border collision on a box whose grid was shorter than its own solved rect —
taffy never actually solves a bordered box down to a genuine 1-row rect (the
minimum with all four borders is 2: one row per border edge), so the test's
"1-row box" was really a 2-row box painted into an intentionally 1-row grid.
Under the old clamped behavior, that undersizing happened to make the box's
own row math collide at row 0; under the fix, the box correctly sees its
true 2-row height, paints its top border into the grid's one visible row,
and its bottom border row lands outside the grid and is silently dropped —
no collision, no panic. Renamed to `box_taller_than_grid_paints_only_the_
visible_row` with an assertion update to match (see the test's own comment
for the full trace); `solid_border_all_sides_with_corners` already covers
the normal, uncramped case where distinct top and bottom corners both
paint.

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
  lives under `$WORK/golden/fixture-repo` (`$WORK` itself the `mktemp -d`
  root), so `shorten_path` renders `workspace.path` as
  `~/golden/fixture-repo` on every machine even though the absolute temp
  path differs run to run.
- `capture.sh` sets `HOME="$WORK"` for the binary invocation (2026-09-02,
  added alongside the cwd width-aware change this directory's policy change
  above refers to) — not the real ambient `$HOME`. Before that, only `path`
  (`shorten_path`'s elided, last-two-components form) was ever painted, so
  the repo living "outside `$HOME`" was enough: the absolute temp path
  always got collapsed away regardless.
  Once `CwdWidget` can also paint `path_full` (the un-elided form, whenever
  it fits the solved width — `widgets::workspace`), that form has no
  truncation to hide behind: without a `$HOME` match it would leak the
  literal, run-to-run-different `mktemp` path straight into `wN.ans`,
  breaking the "two consecutive `capture.sh` runs produce byte-identical
  files" invariant below at any width wide enough to fit it. Scoping `HOME`
  to `$WORK` gives `path_full` the same deterministic `~/golden/fixture-repo`
  collapse `path` already had — verified: two consecutive runs now diff
  clean at every width, `path`/`path_full` included.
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

## fixture_values.json

`../fixture_values.json` (one directory up, at `tests/golden/`, not under
`legacy/` — it's the new engine's input, not a legacy capture) is a
`ScanlineValues` (Task 10's `Deserialize`d value structs) that encodes
exactly what `collect::collect` produces from this directory's `stdin.json`
+ fixture repo, under the same isolated environment `capture.sh` builds. It
is what `tests/golden_test.rs` feeds to `render::render` at each of the
eight widths — the legacy-equality test never runs `collect::collect`
itself, only the render pipeline downstream of it.

To re-derive it: build the same fixture git repo, XDG dirs, and
`BEACHCOMBER_SOCKET` this directory's `capture.sh` builds (steps above), run
`collect::collect(&data, &config)` on the substituted `stdin.json` under
that environment, and write the result with
`serde_json::to_string_pretty(&values)`. Two fields need a manual pin
afterward, for host/run independence rather than because `collect` is wrong:
- `now` — clock-derived and otherwise different every run. Safe to pin to
  any fixed value here specifically because this fixture has no
  `active_tool` (workspace spinner is inert), no model quota (context
  widget's countdown is inert), and no incidents (api_status's hourly
  buckets are inert) — every other fixture would need to check this before
  relying on it.
- `workspace.project_root` — the fixture repo's `mktemp -d` path. No widget
  reads it directly (only the display forms derived from it — `path`, the
  elided form, and `path_full`, the un-elided form `CwdWidget` paints
  whenever it fits, added 2026-09-02 — are), so it's pinned to a stable
  placeholder rather than baked in from one particular run.

**Scope note:** `fixture_values.json` is a `ScanlineValues` snapshot, not a
stdin blob — the golden gate exercises `render::render` (markup → cascade →
solve → paint) against fixed values, and deliberately bypasses
`collect::collect` entirely. A bug or behavior change in `collect` itself
(git parsing, transcript scanning, cache reads, path shortening, ...) is out
of this gate's scope and won't be caught here regardless of what this
fixture encodes — `tests/collect_test.rs` owns that surface. This fixture
only needs to be re-derived when `ScanlineValues`'s shape changes (see the
round-trip guard in `golden_test.rs::fixture_values`) or when the legacy
capture's own `stdin.json`/fixture-repo setup changes.

## Capturing (the sanctioned update path)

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

Since the 2026-09-02 policy change above, this IS the update mechanism for a
deliberate rendering change, same standing as `UPDATE_GOLDEN=1` for
`../new/`: build release, run `capture.sh`, diff the result, and describe
what changed (and why) in the commit. `../fixture_values.json` /
`fixture_values_color.json` describe the same underlying scenario (see
"fixture_values.json" above) and need re-deriving in step whenever a field
`collect::collect` would populate differently changes — most often just
`workspace.path`/`.path_full`, copied over from the freshly-captured
`wN.ans` output.

## Verified at capture time

- Every `wN.ans` has exactly 2 lines.
- Every line's `color::visible_width` equals `N - 4`.
- `w250.ans` renders all five columns (context bar, rate limits, git,
  workspace, status sparkline/dots).
- The git column's raw text in `w250.ans` row 2 has `visible_width == 36`.
- Two consecutive `capture.sh` runs produce byte-identical `wN.ans` files
  (`diff -r` of both output sets: no differences).
