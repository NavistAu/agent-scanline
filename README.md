# claude-scanline

A Claude Code plugin that renders a rich, configurable ANSI statusline: context window usage, git status, rate limits, workspace path, and Anthropic API status — refreshed in the background so the statusline itself never blocks on the network.

## What it shows

By default, two rows:

- **Context bar** — context window usage percentage, plus the model name (or a per-model quota bar, when the current model has its own weekly quota meter).
- **Rate limits** — 5-hour / 7-day usage bars with a pace marker, or an overage countdown bar once the 5-hour window is spent.
- **Git** — diff stats and a dirty dot (or, on a clean tree, a dim branch-vs-default-branch delta), plus branch name, ahead/behind counts, and a worktree indicator. Backed by comb's own `git` provider plus a small `gitstats` provider scanline generates for the one thing comb doesn't have yet (the worktree name) — see [Value reference](#value-reference).
- **Workspace** — lines changed, the active tool (with a spinner) and running-agent count, and the project path — tracking the actual file being edited (the *activity locus*), not just the shell's cwd, so branch work in a worktree via absolute paths still shows the right place.
- **API status** — an hourly incident sparkline plus claude.ai/API/CLI component status.

All of this is driven by two editable files (`layout.html`, `style.css`) rather than hardcoded — see [Customising the layout](#customising-the-layout). Under the hood each row above is one of eleven independent widget primitives (`scanline.context_bar`, `scanline.model`, `scanline.rate_5h`/`scanline.rate_7d`, `scanline.cwd`/`scanline.git_branch`, `scanline.claude_changes`/`scanline.git_changes`, `scanline.api_sparkline`/`scanline.api_status`, plus the full-height `scanline.session_bar`) — see the `<widget src="...">` table below and [Overriding a widget's rendering](#overriding-a-widgets-rendering) to replace one independently.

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

### The five tags

`layout.html` is a small, strict HTML dialect — five whitelisted elements, every tag must close, unknown tags/attributes are load errors:

| Tag | Purpose |
|---|---|
| `<statusline>` | The root. Exactly one, forced to the terminal's usable width; `flex-direction: column` by default. |
| `<row>` / `<box>` | Flex containers, functionally identical (`flex-direction: row` by default, like everything but `<statusline>`) — pick whichever name reads better. |
| `<widget src="...">` | A native widget, or any other `src` resolved through [beachcomber](https://beachcomber.sh). Built-in `src` values: `scanline.session_bar`, `scanline.context_bar`, `scanline.model`, `scanline.rate_5h`, `scanline.rate_7d`, `scanline.git_changes`, `scanline.git_branch`, `scanline.claude_changes`, `scanline.cwd`, `scanline.api_sparkline`, `scanline.api_status`, `scanline.vim_mode`, `scanline.messages`, `scanline.cache_hit`, `scanline.cache_churn`. Anything else is looked up through beachcomber — see [Writing a widget](#writing-a-widget). `scanline.cache_hit`/`scanline.cache_churn` (prompt-cache hit rate + churn, a coupled column pair) aren't placed in the default layout — add `<widget src="scanline.cache_hit"/>` and `<widget src="scanline.cache_churn"/>` (one per row) to place them. |
| `<text>` | Literal text, or a `{{ }}` template evaluated through beachcomber's expression syntax — see [Writing a widget](#writing-a-widget). |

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

## Writing a widget

Any `<widget src="...">` whose `src` isn't one of the built-ins above
resolves through [beachcomber](https://beachcomber.sh) — scanline does no
discovery of its own; there's nothing to install or register. Two shapes,
mix as needed:

- **A virtual field** — a `{{ }}` expression in your own
  `~/.config/beachcomber/conf.d/*.toml`, evaluated widget-grade (the same
  mechanism [Overriding a widget's
  rendering](#overriding-a-widgets-rendering) uses to replace a built-in).
  Typically `exec(...)`-ing a small script and painting its stdout, or a
  pure jinja expression with no subprocess at all.
- **A provider that publishes its own data into comb** — a plugin `put`s
  its own facts (pathed or global, whichever its data warrants), and your
  `layout.html`/`conf.d` reference them like any other comb field.

Either way, place the widget by name yourself —
`<widget src="<provider>.<field>"/>` — wherever you want it in
`layout.html`. There is no auto-placement.

### Worked example: chronoclaude's last-activity clock

[chronoclaude](https://github.com/navistau/claude-chronoclaude) used to ship
via a scanline-side plugin-discovery shim; that subsystem is gone, but the
same idea is two small files plus one line in `layout.html` — this is the
actual reference example the built-in config points at.

`~/.config/claude-scanline/examples/chronoclaude-last-activity` (`chmod +x`):

```sh
#!/bin/sh
# Reads stdin (unused here) and prints the CURRENT wall-clock time, dimmed.
# Semantics: "last activity", not a live clock — this only runs when a
# render's virtual-field evaluation triggers it, so wall-clock-now AT THAT
# MOMENT is the last-activity time; it's stale the instant the render
# reaches the terminal, same as every other widget.
cat >/dev/null
printf '\033[2m %s\033[0m' "$(date +%H:%M)"
```

`~/.config/beachcomber/conf.d/20-chronoclaude.toml`:

```toml
[providers.chronoclaude.virtual]
last_activity = '{{ exec("/absolute/path/to/chronoclaude-last-activity", stdin=scanline.stdin, timeout_ms=1000) }}'
```

`layout.html`:

```html
<widget id="clock" src="chronoclaude.last_activity"/>
```

`stdin=scanline.stdin` feeds the script Claude Code's own statusline JSON,
exactly what scanline itself received — this particular script ignores it,
but a richer one could (e.g. to read the model or session id). The
expression evaluates on beachcomber's own poll schedule, not synchronously
with a render, so `scanline.stdin` there is whatever the *previous* render
last `put` — one frame of lag, the same caveat every `exec()`-based widget
carries.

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
git_branch = "{{ (\"on \" ~ (git.branch | default(\"\"))) | fg(\"#ff00ff\") | bold }}"
```

The expression is beachcomber's usual `{{ }}` syntax (`comb eval` syntax).
`fg`/`bg` wrap text in a truecolor SGR escape and `bold`/`dim` in the
matching attribute — they compose in any order, and an empty string passes
through untouched, so a conditional segment can stay a plain ternary. That
is how scanline's own generated defaults paint; every one of them is pure
jinja and spawns nothing. An override that genuinely needs a subprocess can
still call `exec(...)` (see [Writing a widget](#writing-a-widget)), but pay
attention to the cost — it is one process spawn per render, per call.
`scanline.*` refs resolve straight from scanline's own last-published
values, no round trip needed, so those keep working even if the beachcomber
daemon is down; `git.*` (as used above — git isn't published under
`scanline.*` at all, see [Session keying](#session-keying)) and any other
provider's refs are ordinary daemon fetches, so an override that reads them
needs the daemon up. A bar-shaped override that needs to know its own solved
width binds `widget.width` (e.g. `{%- set w = widget.width -%}`); scanline
detects that reference and defers evaluating the field until after layout
solves, so it paints to exactly the right cell count. An override that
fails to evaluate (or that evaluates to nothing) logs a warning — visible on
stderr with `--verbose`, or `debug = true` — and falls back to the built-in
widget instead, so a broken or momentarily-unreachable override never takes
the whole statusline down.

## Render commands

`claude-scanline render bar|spark|span` are three generic SGR fragment
renderers, usable standalone (no scanline config/stdin/cache involved) —
for a widget written as a shell script, where there is no jinja to compose
in, and handy for previewing a fragment before dropping it into a virtual
field:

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

Every render publishes scanline's own facts into beachcomber under two
comb coordinates, split by semantics rather than mirrored as a "latest"
copy:

- **Session-relevant data** (context, model, session identity, workspace,
  vim mode, messages, cache, pr/remote-session info, the raw stdin string)
  goes to a session-keyed slot, `put --path "<project-dir>#<session-id>"`,
  so concurrent sessions sharing one directory don't clobber each other.
- **Genuinely global data** — the 5h/7d rate windows, API status, and the
  resolved `[colors]` theme — goes to a separate, pathless put. It's not a
  mirror of the session data kept alive for a session-blind reader; it's a
  smaller payload of only the fields that are actually global, account- or
  config-level facts.

**git isn't part of either put.** scanline never publishes `scanline.git.*`
— comb's own built-in `git` provider owns path-keyed git facts directly
(its gitdir resolver already handles linked worktrees), so read `git.*`
straight from comb instead of looking for it under `scanline.*`.

### Reading scanline's data from comb

```sh
comb get scanline.context.used_pct --path "<project-dir>#<session-id>"   # session data — exact session, required
comb get scanline.rate.five_hour                                         # global data — pathless, no session needed
comb get git.branch --path "<project-dir>"                               # git — comb's own provider, not scanline's put at all
```

A pathless `get` for a session-only field (e.g. `scanline.context.used_pct`
with no `--path`) misses — that data was never put pathless. Conversely, a
path-scoped `get` for a global field (e.g. `scanline.rate.five_hour --path
"..."`) also misses — the global put only ever writes the pathless slot.

## Value reference

Every fact a render gathers before painting (`collect::collect`'s `ScanlineValues`), by `scanline.<path>`. The built-in widgets consume most of these directly; a handful have no default widget and exist as raw facts for a hand-written widget or `<text>` template (see [Writing a widget](#writing-a-widget)) to reference instead:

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
| *(no `scanline.git.*`)* | Git data isn't published under `scanline.*` at all (comb-model-correction plan Task 1/3) — comb's own built-in `git` provider owns it (`git.branch`, `git.ahead`, `git.lines_added`, ...); a `gitstats` provider scanline generates supplies the one thing comb still lacks, `gitstats.worktree`. See [Overriding a widget's rendering](#overriding-a-widgets-rendering) for how the built-in `git_changes`/`git_branch` widgets reference them. |
| `scanline.workspace.*` | Project root, display path, subdir, lines changed, active tool, running-agent count. |
| `scanline.api_status.components` / `.incidents` | Anthropic statuspage component states and hourly incidents. |
| `scanline.vim_mode` | Vim mode indicator, when known. |
| `scanline.messages` | Pending notification messages. |
| `scanline.cache.hit_pct` / `.churn` | Prompt-cache hit percentage and the last call's cache-write churn, from the transcript's most recent usage block; both `null` until a usage block has been seen for this session. |
| `scanline.pr.number` / `.url` / `.review_state` / `.kind` | The current branch's pull/merge request, when known (`kind` is GitLab-only, `"mr"`; absent for GitHub). No default widget. |
| `scanline.remote_session_id` | Remote session id, when Claude Code reports one. No default widget. |

Run `claude-scanline eject`, uncomment that block in the ejected `style.css`, and every widget gets a bordered frame in the session's dimmed accent color.
