# Roadmap

## External statusline widgets (chronoclaude et al.)

[chronoclaude](https://github.com/pleasedodisturb/chronoclaude) ships
`scripts/statusline-fragment.js`: a Node script that reads the same Claude
Code stdin JSON and prints a short timing fragment (`3m 21s`, `1h 23m`, …).
Shell-script statuslines integrate it by piping their stdin through it;
scanline is a compiled binary with a render path that must never block, so
there is no injection point today.

**Planned approach — config-driven widget column via the refresh pattern:**

```toml
[[widget]]
name = "chronoclaude"
command = ["node", "/path/to/chronoclaude/scripts/statusline-fragment.js"]
ttl_secs = 5
```

- The render path reads `widget-<name>-<session>.json` from the XDG cache and
  splices the cached fragment into a column (probably alongside the workspace
  column top line); stale-while-revalidate like every other source.
- When stale, the statusline spawns `claude-scanline refresh widget:<name>`
  detached, forwarding the current stdin blob (write to a tmpfile and pass its
  path, since the refresh subprocess is detached from our stdin). The refresh
  runs the widget command with the blob on stdin and caches its stdout.
- Widget output is treated as opaque ANSI text; `visible_width()` already
  handles escape sequences for layout.

Open questions:
- Latency tolerance: a time-elapsed widget cached for ~5s is fine; per-render
  accuracy would need the fragment rewritten in-process (not worth it).
- Multiple widgets → one column with joined fragments, or one column each
  (droppable) — decide when a second widget shows up.
