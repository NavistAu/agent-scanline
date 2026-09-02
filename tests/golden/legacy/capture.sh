#!/usr/bin/env bash
# Captures the legacy (pre-layout-engine) claude-scanline renderer's 2-line
# ANSI statusline output at a range of terminal widths, from a deterministic
# fixture. Ground truth for the layout-engine port's legacy-equality test.
#
# Usage: capture.sh <path-to-claude-scanline-binary>
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <path-to-claude-scanline-binary>" >&2
  exit 1
fi

BIN=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

# --- Deterministic fixture git repo, outside $HOME so shorten_path always
#     collapses it to /…/golden/fixture-repo, regardless of machine. ---
REPO="$WORK/golden/fixture-repo"
mkdir -p "$REPO"
git -C "$REPO" init -q -b main
git -C "$REPO" config user.email "golden@example.com"
git -C "$REPO" config user.name "Golden Fixture"
git -C "$REPO" config commit.gpgsign false
echo "committed" > "$REPO/committed.txt"
git -C "$REPO" add committed.txt
git -C "$REPO" commit -q -m "initial commit"
# Branch off `main` with an EXPLICIT start point (2026-09-03, glyph-alignment
# revision) so the reflog records "branch: Created from main" and
# git_branch's new `(parent)` parenthetical has something real to resolve —
# see tests/golden/legacy/README.md's "Fixture" section.
git -C "$REPO" checkout -q -b feat/golden-fixture-with-a-long-name main
echo "modified" > "$REPO/committed.txt"   # unstaged change -> dirty

# --- Substitute the fixture repo path into a temp copy of stdin.json. ---
STDIN_JSON="$WORK/stdin.json"
sed "s|@FIXTURE_REPO@|$REPO|" "$SCRIPT_DIR/stdin.json" > "$STDIN_JSON"

# BEACHCOMBER_SOCKET longer than 104 bytes is rejected up front by
# libbeachcomber instead of trying to auto-start a daemon and wait, so git
# info always comes from the `git status` subprocess fallback (lines_added /
# lines_removed / files_changed are 0 there).
LONG_SOCK="/tmp/$(printf 'x%.0s' {1..120})/sock"

for N in 60 80 100 120 135 160 200 250; do
  # A fresh XDG_CACHE_HOME copy per width: the binary spawns detached
  # background refreshes (oauth-usage, credits, auth) for caches it doesn't
  # find, and those can complete and write back before the *next* width in
  # this loop runs. Isolating each capture into its own copy of the tracked
  # fixture cache keeps every render starting from identical, known state.
  ITER_CACHE="$WORK/cache-$N"
  cp -R "$SCRIPT_DIR/cache" "$ITER_CACHE"

  # HOME=$WORK (not the real one): $REPO is $WORK/golden/fixture-repo, so
  # collect::substitute_home replaces the $WORK prefix with "~" — the same
  # trick that keeps the elided `path` deterministic (last-two-components
  # truncation) now also keeps the un-elided `path_full` (2026-09-02,
  # widgets::workspace's width-aware cwd) deterministic: both render
  # "~/golden/fixture-repo" on every machine, regardless of mktemp's actual
  # (random, run-to-run different) absolute path.
  COLUMNS="$N" \
  HOME="$WORK" \
  XDG_CACHE_HOME="$ITER_CACHE" \
  XDG_CONFIG_HOME="$WORK/config-$N" \
  BEACHCOMBER_SOCKET="$LONG_SOCK" \
  "$BIN" < "$STDIN_JSON" > "$SCRIPT_DIR/w${N}.ans"
done
