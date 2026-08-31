# Roadmap

## External statusline widgets (chronoclaude et al.)

[chronoclaude](https://github.com/pleasedodisturb/chronoclaude) ships
`scripts/statusline-fragment.js`: a Node script that reads the same Claude
Code stdin JSON and prints a short timing fragment (`3m 21s`, `1h 23m`, …).
Shell-script statuslines integrate it by piping their stdin through it;
scanline is a compiled binary with a render path that must never block, so
there is no injection point today.

**Planned approach — beachcomber as the widget host.** scanline already
queries the beachcomber daemon with a 50ms budget for git status (`git.rs`
`try_comb`); widgets fit the same shape, and beachcomber's demand-driven
lifecycle (warm on query, decay when sessions go quiet) handles scheduling
for free:

1. **Blob push**: each render, scanline pushes the relevant stdin fields
   (session_id, model.id, …) into the cache as a virtual provider write,
   keyed by session. Cheap, non-blocking.
2. **Widget execution**: a beachcomber script provider runs the widget
   command — e.g. the chronoclaude fragment fed a reconstructed stdin blob —
   on beachcomber's poll cadence and writes the fragment back into the cache
   (`widget:chronoclaude`, per-session path).
3. **Render**: scanline queries `widget:<name>` alongside the git query and
   splices the cached fragment into a `<widget>` node in `layout.html`.
   Output is opaque ANSI text; `visible_width()` already handles escapes for
   layout. Stale values render as-is (beachcomber never blocks a read).

Config sketch on the scanline side:

```toml
[[widget]]
name = "chronoclaude"
comb_key = "widget:chronoclaude"
```

with the provider definition living in beachcomber config (script provider),
so scanline stays a pure consumer.

Fallback if the provider route proves awkward (e.g. per-session stdin
plumbing): spawn `claude-scanline refresh widget:<name>` detached with the
blob in a tmpfile and cache the output in XDG like other sources — same
consumer path, without the shared scheduling.

Open questions:
- Per-session keying: chronoclaude tracks elapsed time per session_id, so
  the provider needs each session's blob — that's what the push step is for.
- A time-elapsed widget cached for a few seconds is fine; per-render
  accuracy would need the fragment logic reimplemented in-process.
- Multiple widgets → one `<widget>` with joined fragments, or one `<widget>`
  each with its own `@container` breakpoint to hide it on a narrow terminal
  — decide when a second widget shows up.
