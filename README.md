# claude-scanline

A Claude Code plugin that renders a rich, configurable ANSI statusline: context window usage, git status, rate limits, workspace path, and Anthropic API status — refreshed in the background so the statusline itself never blocks on the network.

## What it shows

By default, two rows:

- **Context bar** — context window usage percentage, plus the model name (or a per-model quota bar, when the current model has its own weekly quota meter).
- **Rate limits** — 5-hour / 7-day usage bars with a pace marker, or an overage countdown bar once the 5-hour window is spent.
- **Git** — diff stats and a dirty dot, plus branch name, ahead/behind counts, and a worktree indicator.
- **Workspace** — lines changed, the active tool (with a spinner) and running-agent count, and the project path — tracking the actual file being edited (the *activity locus*), not just the shell's cwd, so branch work in a worktree via absolute paths still shows the right place.
- **API status** — an hourly incident sparkline plus claude.ai/API/CLI component status.

All of this is driven by two editable files (`layout.html`, `style.css`) rather than hardcoded — see [Customising the layout](#customising-the-layout). Under the hood each row above is one of eleven independent widget primitives (`scanline.context_bar`, `scanline.model`, `scanline.rate_5h`/`scanline.rate_7d`, `scanline.git_changes`/`scanline.git_branch`, `scanline.claude_changes`/`scanline.cwd`, `scanline.api_sparkline`/`scanline.api_status`, plus the full-height `scanline.session_bar`) — see the `<widget src="...">` table below and [Overriding a widget's rendering](#overriding-a-widgets-rendering) to replace one independently.

## Installation

Install the plugin via the marketplace, then point Claude Code's statusline at the binary it installs:

1. Add the plugin (see the workspace's marketplace setup) and start a session — the `SessionStart` hook (`plugin/hooks/ensure-binary.sh`) downloads the `claude-scanline` binary from GitHub Releases into `${CLAUDE_PLUGIN_DATA}/bin/claude-scanline`.
2. Set `statusLine.command` in Claude Code's `settings.json` to that path:

   ```json
   {
     "statusLine": {
       "command": "~/.claude/plugins/data/claude-scanline/bin/claude-scanline"
     }
   }
   ```

   (The exact `${CLAUDE_PLUGIN_DATA}` path is printed by the install hook on first run.)

Building from source instead: `cargo build --release`, then point `statusLine.command` at `target/release/claude-scanline`. (Interim note: until libbeachcomber 0.10 is on crates.io, the build needs a `beachcomber` symlink at the repo root pointing at a checkout of beachcomber's `develop` — `Cargo.toml` path-patches the dependency through it.)

Unix-targeted (macOS/Linux). It builds and mostly runs elsewhere, but a couple of `terminal_width()`'s fallback probes (`/dev/tty`, borrowed-fd `stderr`) are `#[cfg(unix)]`-gated and silently skipped on other platforms, falling back further down the detection order (`$COLUMNS`, then the `terminal_size` crate, then a hardcoded 80).

## `config.toml`

Optional, at `$XDG_CONFIG_HOME/claude-scanline/config.toml` (usually `~/.config/claude-scanline/config.toml`). Every field has a default — the file (and every section in it) can be partial or absent entirely:

```toml
debug = false

[auth]
anthropic_admin_key = ""
anthropic_org_id = ""

[currency]
code = "AUD"
# fixed_rate = 1.55   # otherwise fetched live

[credits]
limit = 0.0

[colors]
green = "#a6e22e"
yellow = "#e6db74"
orange = "#fd971f"
red = "#f92672"
blue = "#66d9ef"
purple = "#ae81ff"
cyan = "#a1efe4"
dir = "#a0a090"
bar_empty = "#3e3d32"
bar_dark_fg = "#1a1a14"
bar_label_fg = "#ffffff"
```

`[colors]` doubles as the starting point for the eleven `--green`/`--bar-empty`/... custom properties available in `style.css` — see below. Two more custom properties are injected the same way but aren't configurable from `[colors]`: `--session-color` and `--session-color-dim` (half-brightness), the resolved session border color — the built-in `style.css` uses them for `border-color` on the root and (commented out) on widgets. `[color] session`, below, controls how that color is resolved.

```toml
[color]
session = "follow"   # or "hash"
```

`[color] session` picks how the session border color (`--session-color`/`--session-color-dim`, above) is chosen: `"follow"` (the default) uses the name from Claude Code's `/color` slash command when it's a known name (`red`, `green`, `yellow`, `blue`, `purple`, `cyan`, `orange`, `pink`), falling back to a hash of the session id otherwise; `"hash"` always uses the hash, ignoring `/color`. This is read-only — scanline reads the `/color` record left in the session transcript and never writes one or drives Claude Code's own colour state; it has no way to change what `/color` shows in the input box, only what its own border renders.

`debug = true` (or `claude-scanline --verbose` for a one-off run) turns on debug logging. Output is intentionally loud: a line per widget plus render timing, on **every** render — sent to both stderr (which Claude Code captures) and `$XDG_CACHE_HOME/claude-scanline/debug.log`. Leave it off unless you're actively diagnosing something.

## Customising the layout

The statusline is two files, both optional:

```
claude-scanline eject
```

writes the built-in defaults to `$XDG_CONFIG_HOME/claude-scanline/{layout.html,style.css}` (`--force` to overwrite existing ones). Either file missing falls back to its built-in default independently, so you can customize just one. Edit them, save, and the next render picks up the change — no restart needed.

### The six tags

`layout.html` is a small, strict HTML dialect — six whitelisted elements, every tag must close, unknown tags/attributes are load errors:

| Tag | Purpose |
|---|---|
| `<statusline>` | The root. Exactly one, forced to the terminal's usable width; `flex-direction: column` by default. |
| `<row>` / `<box>` | Flex containers, functionally identical (`flex-direction: row` by default, like everything but `<statusline>`) — pick whichever name reads better. |
| `<widget src="...">` | A native or plugin widget. Built-in `src` values: `scanline.session_bar`, `scanline.context_bar`, `scanline.model`, `scanline.rate_5h`, `scanline.rate_7d`, `scanline.git_changes`, `scanline.git_branch`, `scanline.claude_changes`, `scanline.cwd`, `scanline.api_sparkline`, `scanline.api_status`, `scanline.vim_mode`, `scanline.messages`. Anything else is looked up through [beachcomber](https://beachcomber.sh) — see [Plugin widgets](#plugin-widgets). |
| `<text>` | Literal text, or a `{{ }}` template evaluated through beachcomber's expression syntax — see [Plugin widgets](#plugin-widgets). |
| `<widgets-auto>` | Expands to one `<widget>` per discovered plugin widget not already placed elsewhere in the layout — see [Plugin widgets](#plugin-widgets). |

`style.css` is a small CSS dialect: standard selectors (`#id`, `.class`, type, descendant/child combinators), flexbox properties (`flex-grow`, `flex-shrink`, `flex-basis`, `justify-content`, `align-items`, `gap`, ...), box properties (`width`, `min-width`, `max-width`, `padding`, `margin`, `border`), colors (named, `#rrggbb`, `var(--custom-property)`), and `@container` queries.

All lengths are unitless terminal cells — `28`, not `28px`. `ch` is accepted as an explicit alias for the same thing (`28ch` == `28`); `px`, `em`, `rem`, `fr`, and `vw` are rejected with an error naming the unit, since none of them mean anything in a character grid. This is the most likely first mistake when hand-editing `style.css`.

### Container queries

`@container` lets a rule apply only when a container's width crosses a breakpoint — the mechanism behind the default layout's "drop the status widget before the git column, drop git before it gets any narrower" behavior:

```css
/* status widget shrinks to compact form below 159 cells */
@container (max-width: 159) { #status { width: 7; } }
/* then disappears entirely below 142 */
@container (max-width: 142) { #status { display: none; } }
```

A `@container` condition is evaluated against the width of the nearest ancestor with `container-type: inline-size` — the root (`<statusline>`) always counts as one implicitly (its width is the terminal's usable width), so a query with no other container declared in scope, like the two above, is measured against the whole statusline.

### Migrating from `[display] column_borders`

The old `config.toml`'s `[display] column_borders = true` option no longer exists — border rendering moved to CSS. The built-in `style.css` ships the equivalent, commented out:

```css
/* The old [display] column_borders = true look, now CSS — uncomment:
widget { border: 1; border-color: var(--session-color-dim) }
*/
```

## Plugin widgets

Any Claude Code plugin (or a hand-installed script) can contribute a widget
without scanline knowing about it in advance. scanline probes for a widget
executable in two places:

- **Installed plugins** — `~/.claude/plugins/installed_plugins.json`'s
  `installPath` for each installed plugin, one probe per plugin.
- **Drop-ins** — `$XDG_CONFIG_HOME/claude-scanline/widgets/<name>/`, one
  directory per widget, for a script that isn't part of a Claude Code
  plugin at all.

In either location, the probe order is `scanline` / `bin/scanline` /
`scripts/scanline` (the **complex** contract) before `statusline` /
`bin/statusline` / `scripts/statusline` (the **simple** contract) — first
hit wins. A candidate must be a regular, executable file whose first two
bytes are `#!` (never run through a guessed interpreter).

`~/.claude/plugins/installed_plugins.json` is a Claude Code internal file
with no schema guarantee — if its shape ever changes, plugin-widget
discovery silently stops (natives and `scanline.*` templates keep working);
the fallback is a hand-written `[providers.<name>]` block placed directly in
beachcomber's own `config.toml`, referenced from `layout.html` yourself.

### The two contracts

Both are invoked as `comb eval '{{ scanline.stdin }}' | <your-executable>` —
Claude Code's own statusline JSON on stdin, exactly as scanline itself
received it. That said, the invocation happens on beachcomber's own poll
schedule, not synchronously with a render — so `scanline.stdin` there is
whatever the *previous* render last `put`, and a plugin widget effectively
renders one frame behind live input (spec §12's accepted lag).

scanline writes the generated `[providers.<name>]` stanzas to
`~/.config/beachcomber/conf.d/10-scanline.toml` (in the user's own
beachcomber config dir). **This requires beachcomber ≥ 0.9.1** — a 0.9.0
daemon rejects that file at startup and refuses to start for *everything*
on the machine, not just plugin widgets, until the file is removed. If
that happens, deleting `10-scanline.toml` is the recovery step; the next
render regenerates it once a current-enough `comb` is installed.

**Simple** — a `statusline` executable prints one line of text (an ANSI
fragment is fine) to stdout:

```
14:22 (idle 2m)
```

This becomes `<name>.value`, auto-placed by `<widgets-auto/>` as a single
widget.

**Complex** — a `scanline` executable prints one JSON object to stdout:

```json
{
  "widgets": {
    "clock": { "kind": "template", "min_width": 5, "text": "14:22" },
    "idle": { "kind": "renderable", "min_width": 8, "fragment": "[35m◔ 2m14s[0m" }
  },
  "ttl": "1s"
}
```

Each key under `widgets` becomes its own `<name>-<key>` widget
(`<name>.widgets.<key>`), auto-placed independently. `kind: "template"`
renders `text` through the same `{{ }}` expression syntax `<text>` nodes
use; `kind: "renderable"` paints `fragment` as a literal ANSI string.
`min_width` is a default `min-width` your own `style.css` can still
override; `ttl` tells scanline how often to poll — a value it discovers
once and feeds back into the generated beachcomber config on the next
render (one frame of lag, by design).

Either way, the widget is auto-placed only via `<widgets-auto/>` somewhere
in your `layout.html` — put one in a `<row>` and scanline fills in whatever
it discovers; place a `<widget src="chronoclaude.value">` explicitly instead
if you want control over where it lands.

### Worked example: adapting an existing statusline script

[chronoclaude](https://github.com/navistau/claude-chronoclaude) ships its
own statusline fragment script that expects to be fed Claude Code's stdin
JSON directly — exactly what `comb eval '{{ scanline.stdin }}'` reconstructs.
A one-line shim at
`$XDG_CONFIG_HOME/claude-scanline/widgets/chronoclaude/statusline`
(`chmod +x`) is all it takes:

```sh
#!/bin/sh
exec node "$HOME/.claude/plugins/cache/chronoclaude/chronoclaude/0.5.4/scripts/statusline-fragment.js"
```

(Adjust the version segment to whatever's actually installed under
`~/.claude/plugins/cache/chronoclaude/`.) Add `<widgets-auto/>` to
`layout.html` and the fragment shows up as `chronoclaude.value` on the next
render.

## Overriding a widget's rendering

Every built-in widget — native or generated — checks for a beachcomber
[virtual field](https://beachcomber.sh) of its own exact name first: define
`[providers.scanline.virtual]` in your own beachcomber `conf.d/` drop-in
(e.g. `~/.config/beachcomber/conf.d/20-mine.toml`, which sorts after
scanline's own generated `10-scanline.toml` and so wins) and it replaces
that widget's rendering, machine-wide, for scanline and any other comb
consumer that evaluates it — no Rust change, no rebuild:

```toml
# ~/.config/beachcomber/conf.d/20-mine.toml
[providers.scanline.virtual]
git_branch = "{{ exec(\"/path/to/claude-scanline\", \"render\", \"span\", \"--fg\", \"#ff00ff\", \"--bold\", \"on \" ~ scanline.git.branch, timeout_ms=1000) }}"
```

The expression is beachcomber's usual `{{ }}` syntax (`comb eval` syntax) —
`scanline.*` refs resolve straight from scanline's own last-published
values, no round trip needed, so this keeps working even if the beachcomber
daemon is down. A bar-shaped override that needs to know its own solved
width binds `widget.width` (e.g. `{%- set w = widget.width -%}`); scanline
detects that reference and defers evaluating the field until after layout
solves, so it paints to exactly the right cell count. An override that
fails to evaluate is a loud, positioned error — same as a broken
`layout.html` — never a silent fallback to the built-in.

## Render commands

`claude-scanline render bar|spark|span` are three generic SGR fragment
renderers, usable standalone (no scanline config/stdin/cache involved) —
what the generated default overrides above compose via `exec()`, and handy
for previewing a fragment before dropping it into a virtual field:

```sh
# a 20-cell usage bar, 65% filled, green
claude-scanline render bar --width 20 --filled 13 --fill '#a6e22e' --text ' 65% '

# a 4-glyph severity sparkline (quiet, minor, major, critical)
claude-scanline render spark --width 4 --color '#a6e22e' 0 --color '#e6db74' 1 --color '#fd971f' 2 --color '#f92672' 3

# styled text segments
claude-scanline render span --fg '#66d9ef' --bold 'main' ' ' --fg '#a0a090' '(clean)'
```

Run `claude-scanline render <cmd> --help` for each command's full flag
reference.

## Session keying

scanline publishes its values under two beachcomber coordinates every
render: a session-keyed slot (so concurrent sessions sharing one directory
don't clobber each other) and a pathless "latest" mirror (what a plugin
provider or any other session-agnostic consumer reads). To read one
session's exact slice from another tool or terminal:

```sh
comb get scanline.stdin --path "<project-dir>#<session-id>"   # exact session
comb get scanline.stdin                                        # latest writer, any session
```

## Value reference

Every fact a render gathers before painting (`collect::collect`'s `ScanlineValues`), by `scanline.<path>`. The six built-in widgets consume most of these directly; a handful have no default widget and exist as raw facts for plugin widgets and `<text>` templates (see [Plugin widgets](#plugin-widgets)) to reference instead:

| Path | Meaning |
|---|---|
| `scanline.context.used_pct` / `.remaining_pct` / `.size` | Context window usage and size. |
| `scanline.context.exceeds_200k` | The fixed 200k-token ceiling has been crossed, independent of the model's actual context window size — the context bar shows a `⚠` warning and forces red when true. |
| `scanline.model.id` / `.display_name` / `.short` | Model identity; `short` is the display form the context widget uses. |
| `scanline.model.quota` | Per-model weekly quota (`pct`, `resets_at`), when the model has one. |
| `scanline.model.fast` | Fast/turbo mode is on — renders as a `⚡` glyph on the model line. |
| `scanline.model.thinking` | Extended thinking is on — renders as a `💭` glyph on the model line. |
| `scanline.model.effort` | Reasoning effort level (e.g. `"high"`) — renders as a dim `·<level>` suffix, suppressed for `"medium"`. |
| `scanline.session.id` / `.name` / `.agent` | Session identity. |
| `scanline.session.color` | The resolved session border color (also injected as `--session-color`/`--session-color-dim`, above). |
| `scanline.session.color_name` | The `/color` name when known (e.g. `"purple"`), regardless of whether it was actually used — see `[color] session` above. |
| `scanline.session.color_source` | Where `color` came from: `"color"` (a known `/color` name, `follow` mode) or `"hash"` (the session-id hash). |
| `scanline.rate.five_hour` / `.seven_day` | 5-hour/7-day rate-limit windows (`used_pct`, `resets_at`). |
| `scanline.rate.overage` / `.overage_amount` | Whether the 5-hour window is spent, and the balance/spend amount shown instead. |
| `scanline.git.*` | Branch, ahead/behind, dirty/modified/added/deleted/untracked counts, diff line counts, worktree name. |
| `scanline.workspace.*` | Project root, display path, subdir, lines changed, active tool, running-agent count. |
| `scanline.api_status.components` / `.incidents` | Anthropic statuspage component states and hourly incidents. |
| `scanline.vim_mode` | Vim mode indicator, when known. |
| `scanline.messages` | Pending notification messages. |
| `scanline.pr.number` / `.url` / `.review_state` / `.kind` | The current branch's pull/merge request, when known (`kind` is GitLab-only, `"mr"`; absent for GitHub). No default widget. |
| `scanline.remote_session_id` | Remote session id, when Claude Code reports one. No default widget. |

Run `claude-scanline eject`, uncomment that block in the ejected `style.css`, and every widget gets a bordered frame in the session's dimmed accent color.
