# agent-scanline

**A fast, HTML/CSS-driven ANSI statusline for Claude Code and Antigravity CLI (`agy`).**

Context window usage, 5h/7d rate limits with pace markers, git diff & worktree status, live activity locus, API incident sparklines, and Antigravity execution telemetry — refreshed in the background via [beachcomber](https://beachcomber.sh) (`comb`) so your statusline never blocks on the network.

*Named **scanline** after a CRT's horizontal sweep across the bottom of the screen — painting live session telemetry across a fixed-width row on every tick without ever stalling the prompt.*

![agent-scanline showing Claude Code, Antigravity CLI, and responsive container query layouts](docs/assets/scanline-hero.png)

## Live Demo

Context growth, Antigravity CLI (`agy`) mode detection, and responsive `@container` width breakpoints in action:

![agent-scanline live demo](docs/assets/scanline-demo.gif)

## Why agent-scanline?

- **Never blocks your prompt** — heavy work (git stats, API status, rate quotas) refreshes asynchronously through `beachcomber`; without a daemon, every built-in widget still renders natively.
- **Claude Code & Antigravity CLI (`agy`) out of the box** — automatically detects the host from stdin and switches to the `agy` layout (`PLAN`/`EDITS`/`AUTO`, confirmation alerts, sandbox badge, subagents, artifacts, cost, and plan tier).
- **Real flexbox + `@container` queries in the terminal** — run `agent-scanline eject` to edit `layout.html` and `style.css` directly; narrow split panes shed low-priority widgets gracefully instead of wrapping or truncating.
- **Composable telemetry** — publishes live session facts to `comb` so companion tools like [pulse](https://github.com/NavistAu/agent-pulse) and shell prompts can reuse them without re-parsing transcripts.

## What it shows

By default, two rows:

- **Context bar** — context window usage percentage, plus the model name (or a per-model quota bar, when the current model has its own weekly quota meter).
- **Rate limits** — 5-hour / 7-day usage bars with a pace marker, or an overage countdown bar once the 5-hour window is spent.
- **Git** — diff stats and a dirty dot (or, on a clean tree, the branch's delta against its parent branch), plus branch name, ahead/behind counts, the parent branch, a worktree indicator, and a dirty-subdir badge (`scanline.dirty_subdirs`) that lights up when any child git repository under the current directory has uncommitted changes (and collapses to nothing when clean). Backed by comb's own `git` provider plus `gitstats` Sources scanline generates (`gitstats.worktree` and `gitstats.dirty_subdirs`) — see [Value reference](#value-reference).
- **Workspace** — lines changed, the active tool (with a spinner) and running-agent count, and the project path — tracking the actual file being edited (the *activity locus*), not just the shell's cwd, so branch work in a worktree via absolute paths still shows the right place.
- **API status / Antigravity activity** — on Claude Code, an hourly incident sparkline plus claude.ai/API/CLI component status from the Claude status page (fetched by beachcomber's `claude_status` Source for every session at once). On Antigravity CLI (`agy`), automatically switches to the `agy` default layout showing execution mode (`PLAN` / `EDITS` / `AUTO`), tool confirmation alerts, sandbox badge, background tasks/artifacts/queued inputs, session cost, and plan tier.

All of this is driven by two editable files (`layout.html`, `style.css`) rather than hardcoded — see [Customising the layout](#customising-the-layout). Under the hood each row above is one of eleven independent widget primitives (`scanline.context_bar`, `scanline.model`, `scanline.rate_5h`/`scanline.rate_7d`, `scanline.cwd`/`scanline.git_branch`, `scanline.claude_changes`/`scanline.git_changes`, `scanline.api_sparkline`/`scanline.api_status`, plus the full-height `scanline.session_bar`) — see the `<widget src="...">` table below and [Overriding a widget's rendering](#overriding-a-widgets-rendering) to replace one independently.

## Installation

### Multi-harness plugin manifests

`plugin/` ships native manifests for five agent harnesses:

| Harness | Manifest | Install / setup |
| --- | --- | --- |
| **Claude Code** | `plugin/.claude-plugin/plugin.json` | Add via plugin marketplace; the `SessionStart` hook (`plugin/hooks/ensure-binary.sh`) downloads `agent-scanline` into `${CLAUDE_PLUGIN_DATA}/bin/agent-scanline` |
| **Antigravity CLI (`agy`)** | `plugin/.antigravity-plugin/plugin.json` | Install the plugin directory and point `statusLine.command` in `~/.gemini/antigravity-cli/settings.json` at `agent-scanline` |
| **Gemini CLI** | `plugin/gemini-extension.json` | `gemini extensions install https://github.com/NavistAu/agent-scanline` (or install from local `plugin/`) |
| **Codex** | `plugin/.codex-plugin/plugin.json` | Register `plugin/` as a Codex plugin |
| **Cursor** | `plugin/.cursor-plugin/plugin.json` | Register `plugin/` as a Cursor plugin |

### Claude Code statusline wiring

1. Install the plugin and start a session — the `SessionStart` hook (`plugin/hooks/ensure-binary.sh`) downloads the `agent-scanline` binary from GitHub Releases into `${CLAUDE_PLUGIN_DATA}/bin/agent-scanline`.
2. Set `statusLine.command` in Claude Code's `settings.json` to that path:

   ```json
   {
     "statusLine": {
       "command": "~/.claude/plugins/data/agent-scanline/bin/agent-scanline"
     }
   }
   ```

   (The exact `${CLAUDE_PLUGIN_DATA}` path is printed by the install hook on first run.)

### Prebuilt binaries & building from source

Prebuilt tarballs (macOS arm64/x86\_64, Linux glibc/musl) plus `.deb` and `.rpm` packages (with `SHA256SUMS`) are attached to every [GitHub Release](https://github.com/NavistAu/agent-scanline/releases).

Building from source instead: `cargo build --release`, then point `statusLine.command` at `target/release/agent-scanline`. Requires [beachcomber](https://beachcomber.sh) (`comb` ≥ 0.11) for template resolution; without a running `comb` daemon, scanline still draws every built-in widget natively.

### Antigravity CLI (`agy`)

Point `statusLine.command` in `~/.gemini/antigravity-cli/settings.json` at the same `agent-scanline` binary. Host detection is automatic (`"product": "antigravity"`): scanline selects its built-in `agy` layout (`scanline.agy_activity` + `scanline.agy_meta`), maps `agy`'s quota buckets onto the 5h/7d rate bars, and publishes live telemetry to `agy_statusline.<conversation_id>` in comb.

Unix-targeted (macOS/Linux). It builds and mostly runs elsewhere, but a couple of `terminal_width()`'s fallback probes (`/dev/tty`, borrowed-fd `stderr`) are `#[cfg(unix)]`-gated and silently skipped on other platforms, falling back further down the detection order (`$COLUMNS`, then the `terminal_size` crate, then a hardcoded 80).

## `config.toml`

Optional, at `$XDG_CONFIG_HOME/agent-scanline/config.toml` (usually `~/.config/agent-scanline/config.toml`). Every field has a default — the file (and every section in it) can be partial or absent entirely:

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
muted = "#b4b4a4"   # quiet text (cache gauge, churn): 7:1+ on a dark terminal, unlike dim
```

`[colors]` doubles as the starting point for the twelve `--green`/`--bar-empty`/... custom properties available in `style.css` — see below. Two more custom properties are injected the same way but aren't configurable from `[colors]`: `--session-color` and `--session-color-dim` (half-brightness), the resolved session border color — the built-in `style.css` uses them for `border-color` on the root and (commented out) on widgets. `[color] session`, below, controls how that color is resolved.

```toml
[color]
session = "follow"   # or "hash"
```

`[color] session` picks how the session border color (`--session-color`/`--session-color-dim`, above) is chosen: `"follow"` (the default) uses the name from Claude Code's `/color` slash command when it's a known name (`red`, `green`, `yellow`, `blue`, `purple`, `cyan`, `orange`, `pink`), falling back to a hash of the session id otherwise; `"hash"` always uses the hash, ignoring `/color`. This is read-only — scanline reads the `/color` record left in the session transcript and never writes one or drives Claude Code's own colour state; it has no way to change what `/color` shows in the input box, only what its own border renders.

`debug = true` (or `agent-scanline --verbose` for a one-off run) turns on debug logging. Output is intentionally loud: a line per widget plus render timing, on **every** render — sent to both stderr (which Claude Code captures) and `$XDG_CACHE_HOME/agent-scanline/debug.log`. Leave it off unless you're actively diagnosing something.

## Customising the layout

The statusline is two files, both optional:

```
agent-scanline eject
```

writes the built-in defaults to `$XDG_CONFIG_HOME/agent-scanline/{layout.html,style.css}` (`--force` to overwrite existing ones). Either file missing falls back to its built-in default independently, so you can customize just one. Edit them, save, and the next render picks up the change — no restart needed.

### The five tags

`layout.html` is a small, strict HTML dialect — five whitelisted elements, every tag must close, unknown tags/attributes are load errors:

| Tag | Purpose |
|---|---|
| `<statusline>` | The root. Exactly one, forced to the terminal's usable width; `flex-direction: column` by default. |
| `<row>` / `<box>` | Flex containers, functionally identical (`flex-direction: row` by default, like everything but `<statusline>`) — pick whichever name reads better. |
| `<widget src="...">` | A native widget, or any other `src` resolved through [beachcomber](https://beachcomber.sh). Built-in `src` values: `scanline.session_bar`, `scanline.context_bar`, `scanline.model`, `scanline.rate_5h`, `scanline.rate_7d`, `scanline.git_changes`, `scanline.git_branch`, `scanline.dirty_subdirs`, `scanline.claude_changes`, `scanline.cwd`, `scanline.api_sparkline`, `scanline.api_status`, `scanline.agy_activity`, `scanline.agy_meta`, `scanline.vim_mode`, `scanline.messages`, `scanline.cache_hit`, `scanline.cache_churn`. Anything else is looked up through beachcomber — see [Writing a widget](#writing-a-widget). `scanline.cache_hit`/`scanline.cache_churn` (prompt-cache hit rate + churn, a coupled column pair) aren't placed in the default layout — add `<widget src="scanline.cache_hit"/>` and `<widget src="scanline.cache_churn"/>` (one per row) to place them. |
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

- **A template** — `[client.providers.<provider>] template.<field>` in your
  own `~/.config/beachcomber/conf.d/*.toml`: what `comb get
  <provider>.<field>` prints, drawn with its colours kept. scanline resolves
  it with libbeachcomber's resolver, the one `comb get` uses, so `comb get`
  from a shell shows exactly what the widget draws. Typically pure jinja
  over comb's providers, or `_.exec([...])` of a small script.
- **A provider's data** — a Source or a `put` of a provider's own facts,
  placed as text: a string draws as plain text, and an object with
  `"kind": "renderable"` and a `fragment` (or `"kind": "template"` and a
  `text`) draws as such.

Either way, place the widget by name yourself —
`<widget src="<provider>.<field>"/>` — wherever you want it in
`layout.html`. There is no auto-placement.

### Worked example: chronoclaude's last-activity clock

[chronoclaude](https://github.com/navistau/claude-chronoclaude)'s clock is
one script, one drop-in and one line in `layout.html`.

`~/.config/agent-scanline/examples/chronoclaude-last-activity` (`chmod +x`):

```sh
#!/bin/sh
# Reads stdin (unused here) and prints the CURRENT wall-clock time, dimmed.
# Semantics: "last activity", not a live clock — this only runs when a
# render draws the widget, so wall-clock-now AT THAT MOMENT is the
# last-activity time; it's stale the instant the render reaches the
# terminal, same as every other widget.
cat >/dev/null
printf '\033[2m %s\033[0m' "$(date +%H:%M)"
```

`~/.config/beachcomber/conf.d/20-chronoclaude.toml`:

```toml
[client.providers.chronoclaude]
template.last_activity = "{{ _.exec(['/absolute/path/to/chronoclaude-last-activity'], stdin=scanline.stdin, timeout='1s') }}"
```

`layout.html`:

```html
<widget id="clock" src="chronoclaude.last_activity"/>
```

A template runs in scanline's own process, once per render, so
`stdin=scanline.stdin` feeds the script the Claude Code statusline JSON of
*this* render — this particular script ignores it, but a richer one could
(e.g. to read the model or session id). The argv form of `exec` runs the
script with no shell in between; each call is one process per render.

## Overriding a widget's rendering

Every built-in widget but `session_bar`, `vim_mode` and `messages` is drawn
by a template in scanline's generated
`~/.config/beachcomber/conf.d/10-scanline.toml`, and the native Rust widget
only stands in when that template can't be drawn. To replace one, set the
same leaf in a later drop-in (e.g. `~/.config/beachcomber/conf.d/20-mine.toml`,
which sorts after `10-scanline.toml`): beachcomber layers leaf by leaf, so
the override names only what it changes, machine-wide, for scanline and
`comb get` alike — no Rust change, no rebuild:

```toml
# ~/.config/beachcomber/conf.d/20-mine.toml
[client.providers.scanline]
template.git_branch = "{{ ('on ' ~ (git.branch | default(''))) | fg('#ff00ff') | bold }}"
# one colour of the palette (generated from [colors])
template.theme.green = "#9ece6a"
```

The template is beachcomber's usual `{{ }}` syntax, with its library:
`fg`/`bg`/`bold`/`dim` style text, `_.bar()` draws a fill bar, `pad`,
`width`, `ramp`, `duration` and the rest are beachcomber's documentation.
The generated file's own templates are the worked examples, and its
`[client.providers.scanline.macro]` libraries (`usage`, `rate`) can be
imported by an override. `scanline.*` refs read scanline's own facts of
this render, never a daemon round trip; `git.*` (git isn't published under
`scanline.*` at all, see [Session keying](#session-keying)) and any other
provider's refs are daemon reads. A template reads its own solved width as
`env.SCANLINE_WIDTH`, and the rest of `env` is scanline's environment —
`TERM` and `COLORTERM` set the colour depth, as they do for `comb get` —
which is also what an `_.exec()` child runs with. A built-in widget's
template is drawn at its solved width and laid out as its native measures;
another provider's widget is drawn at its own content's size, unless its
template names `SCANLINE_WIDTH` (or imports a macro library), in which case
it takes the width the layout gives it (28 columns unless `style.css` says
otherwise). An
override that fails to draw logs a warning — visible on stderr with
`--verbose`, or `debug = true` — and the built-in native widget draws
instead, so a broken override, or a daemon that went away, never takes the
whole statusline down. An override that draws nothing shows nothing.

A leaf set in beachcomber's `config.toml` (which composes *before* conf.d)
is left out of the generated file, so it isn't overridden back.

## Render commands

`agent-scanline render bar|spark|span` are three generic SGR fragment
renderers, usable standalone (no scanline config/stdin/cache involved) —
for a widget written as a shell script, where there is no jinja to compose
in:

```sh
# a 20-cell usage bar, 65% filled, green
agent-scanline render bar --width 20 --filled 13 --fill '#a6e22e' --text ' 65% '

# a 4-glyph severity sparkline (quiet, minor, major, critical)
agent-scanline render spark --width 4 --color '#a6e22e' 0 --color '#e6db74' 1 --color '#fd971f' 2 --color '#f92672' 3

# styled text segments
agent-scanline render span --fg '#66d9ef' --bold 'main' ' ' --fg '#a0a090' '(clean)'
```

Run `agent-scanline render <cmd> --help` for each command's full flag
reference.

## Session keying

Every render publishes scanline's own facts into beachcomber, each put with
a `5s` ttl so a closed session's facts are evicted:

- **Session data** (context, model, session identity, workspace, vim mode,
  messages, cache, pr/remote-session info, the raw stdin string) goes to the
  activity locus root, a real directory — so `comb get scanline` from
  inside the project reads it. Two sessions in the same directory share
  that slot, the later render's put winning; scanline itself never reads
  its put back (it draws from this render's own facts), so only other
  readers see the last writer.
- **Global data** — the 5h/7d rate windows and the session colour pair —
  goes to the global entry.

**git isn't part of either put.** scanline never publishes `scanline.git.*`
— comb's own built-in `git` provider owns path-keyed git facts directly, so
read `git.*` straight from comb instead of looking for it under
`scanline.*`. Nor is the status page: that is the daemon's own
`claude_status`.

### Reading scanline's data from comb

```sh
cd <project-dir>
comb get scanline.context.used_pct      # session data, at the project
comb get scanline.rate.five_hour        # global data
SCANLINE_WIDTH=24 comb get scanline.api_status   # a widget, as scanline draws it at 24 columns
comb get git.branch                     # git — comb's own provider
comb get claude_status.status           # the status page — the daemon's Source
```

## Value reference

Every fact a render gathers before painting (`collect::collect`'s `ScanlineValues`), by `scanline.<path>`. The built-in widgets consume most of these directly; a handful have no default widget and exist as raw facts for a hand-written widget or `<text>` template (see [Writing a widget](#writing-a-widget)) to reference instead:

| Path | Meaning |
|---|---|
| `scanline.context.used_pct` / `.remaining_pct` / `.size` | Context window usage and size. |
| `scanline.context.exceeds_200k` | The fixed 200k-token ceiling has been crossed, independent of the model's actual context window size — the context bar shows a `⚠` warning and forces red when true. |
| `scanline.model.id` / `.display_name` / `.short` | Model identity; `short` is the display form the context widget uses. |
| `scanline.model.quota` | Per-model weekly quota (`pct`, `resets_at`), when the model has one. |
| `scanline.model.fast` | Fast/turbo mode is on — renders as a trailing ` ⚡` on the model line. |
| `scanline.model.thinking` | Extended thinking is on — renders as a leading `💭 ` on the model line. |
| `scanline.model.effort` | Reasoning effort level (e.g. `"high"`) — a dim `/<form>` after the name, in its mid (`Med`, `Xhi`) or letter (`M`, `X`) form, never the full word. |
| `scanline.model.output_style` | stdin's `output_style.name`, absent when it is `"default"` — a dim `/<style>` after the effort. The model line reads `💭 Sonnet4.6/Med/Learning ⚡`; under width pressure it gives up, in order, the style (ellipsised to 3 characters, then dropped), `⚡`, the effort (mid, letter, dropped), `💭`, and last the name truncates. The quota bar draws the same text over the bar. |
| `scanline.session.id` / `.name` / `.agent` | Session identity. |
| `scanline.session.color` | The resolved session border color (also injected as `--session-color`/`--session-color-dim`, above). |
| `scanline.session.color_name` | The `/color` name when known (e.g. `"purple"`), regardless of whether it was actually used — see `[color] session` above. |
| `scanline.session.color_source` | Where `color` came from: `"color"` (a known `/color` name, `follow` mode) or `"hash"` (the session-id hash). |
| `scanline.rate.five_hour` / `.seven_day` | 5-hour/7-day rate-limit windows (`used_pct`, `resets_at`). |
| `scanline.rate.overage` / `.overage_amount` | Whether the 5-hour window is spent, and the balance/spend amount shown instead. |
| *(no `scanline.git.*`)* | Git data isn't published under `scanline.*` at all — comb's own built-in `git` provider owns it (`git.branch`, `git.ahead`, `git.lines_added`, ...); `gitstats` Sources scanline generates supply `gitstats.worktree` and `gitstats.dirty_subdirs` (`{count, names}` of dirty child git repos up to depth 3 under cwd). See [Overriding a widget's rendering](#overriding-a-widgets-rendering) for how the built-in `git_changes`/`git_branch`/`dirty_subdirs` widgets reference them. |
| `scanline.workspace.*` | Project root, display path, subdir, lines changed, active tool, running-agent count. |
| *(no `scanline.api_status`)* | The Claude status page is the daemon's: `claude_status.status` (each component's status, by status-page id) and `claude_status.incidents` (`impact`, `start`, `end` in epoch seconds), fetched by a `claude_status` Source scanline generates. |
| `scanline.theme.*` | The palette (`green`, `bar_empty`, `muted`, ...: the generated drop-in's, from `[colors]`) merged with the session colour pair (`session_color`, `session_color_dim`: the put's). |
| `scanline.vim_mode` | Vim mode indicator, when known. |
| `scanline.messages` | Pending notification messages. |
| `scanline.cache.hit_pct` / `.churn` | Prompt-cache hit percentage (session-wide `prompt_cache.hit_ratio` when Claude Code sends it, else the last call's) and the last call's cache-write churn, from stdin's `context_window.current_usage` (the transcript's last usage block when that is null or all zeros); both `null` until something has been seen for this session. |
| `scanline.cache.prompt` | stdin's `prompt_cache`, reduced (`warm`, `caching_observed`, `ttl_secs`, `expires_at`, `cold_tokens`, `misses`, `last_miss_at`, `miss_label`); absent until the first API response. `cache_hit` appends `⏲ 47m` (time left, green; yellow in the last fifth of the TTL) while warm, else `❄ 220.0k` (tokens a cold start would rewrite, blue); `cache_churn` appends `✗ tools` (orange) for a miss in the last 10 minutes. |
| `scanline.pr.number` / `.url` / `.review_state` / `.kind` | The current branch's pull/merge request, when known (`kind` is GitLab-only, `"mr"`; absent for GitHub). No default widget. |
| `scanline.remote_session_id` | Remote session id, when Claude Code reports one. No default widget. |
| `scanline.agy.*` | Antigravity CLI telemetry (`agent_state`, `cycle_mode`, `sandbox_enabled`, `tool_confirmation_pending`, `task_count`, `artifact_count`, `pending_input_count`, `subagents_running`, `cost_usd`, `subagent_cost_usd`, `plan_tier`, `vcs_type`), rendered by `scanline.agy_activity` and `scanline.agy_meta`. |

Run `agent-scanline eject`, uncomment that block in the ejected `style.css`, and every widget gets a bordered frame in the session's dimmed accent color.

## Publishing session facts for comb consumers

After each render scanline puts the statusline-only facts to comb (ttl `5m`, renewed by every render):
- On Claude Code: `claude_statusline.<session_id>` (for `beachcomber` templates and `pulse`), carrying `prompt_cache`, `rate_limits`, `context_window`, `model`, `effort`, `output_style`, `thinking`, `fast_mode`, and `vim`.
- On Antigravity CLI (`agy`): `agy_statusline.<conversation_id>` (for `pulse` and other comb consumers), carrying `conversation_title`, `agent_state`, `cycle_mode`, `tool_confirmation_pending`, `task_count`, `model`, `context_window`, `cost`, and `subagents`.

Both ride the render's own comb connection; a failed put is only debug-logged and never affects the rendered line.

## Related projects

- **[beachcomber (`comb`)](https://beachcomber.sh)** — local pub/sub state store and template engine powering background refresh and cross-tool widgets.
- **[pulse](https://github.com/NavistAu/agent-pulse)** — live tmux sidebar, popup tree, and window badges for all running Claude Code and Antigravity CLI sessions.

---

Built by **[Navist](https://navist.com.au)** — part of the [NavistAu](https://github.com/NavistAu) agent & terminal tooling suite.

## License

MIT — see [LICENSE](LICENSE).
