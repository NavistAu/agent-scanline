# claude-scanline

A Claude Code plugin that renders a rich, configurable ANSI statusline: context window usage, git status, rate limits, workspace path, and Anthropic API status — refreshed in the background so the statusline itself never blocks on the network.

## What it shows

By default, two rows:

- **Context bar** — context window usage percentage, plus the model name (or a per-model quota bar, when the current model has its own weekly quota meter).
- **Rate limits** — 5-hour / 7-day usage bars with a pace marker, or an overage countdown bar once the 5-hour window is spent.
- **Git** — diff stats and a dirty dot, plus branch name, ahead/behind counts, and a worktree indicator.
- **Workspace** — lines changed, the active tool (with a spinner) and running-agent count, and the project path — tracking the actual file being edited (the *activity locus*), not just the shell's cwd, so branch work in a worktree via absolute paths still shows the right place.
- **API status** — an hourly incident sparkline plus claude.ai/API/CLI component status.

All of this is driven by two editable files (`layout.html`, `style.css`) rather than hardcoded — see [Customising the layout](#customising-the-layout).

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

Building from source instead: `cargo build --release`, then point `statusLine.command` at `target/release/claude-scanline`.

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
| `<widget src="...">` | A native or plugin widget. Built-in `src` values: `scanline.context`, `scanline.rate`, `scanline.git`, `scanline.workspace`, `scanline.api_status`, `scanline.vim_mode`, `scanline.messages`. |
| `<text>` | Literal text content. |
| `<widgets-auto>` | Reserved for future plugin-contributed widgets; currently parses but renders as an empty container. |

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

## Value reference

Every fact a render gathers before painting (`collect::collect`'s `ScanlineValues`), by `scanline.<path>`. The six built-in widgets consume most of these directly; a handful have no default widget and exist as raw facts — reserved for plugin widgets and templating (plan 2), not rendered by anything today:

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
