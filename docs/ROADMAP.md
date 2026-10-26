# Roadmap

## External statusline widgets (chronoclaude et al.)

[chronoclaude](https://github.com/pleasedodisturb/chronoclaude)'s timing
fragment is a beachcomber client template today — a drop-in's
`[client.providers.chronoclaude] template.last_activity` that `exec`s a
script with the render's stdin, placed by name in `layout.html` (README,
"Writing a widget"). Open:

- **No process per render.** The template spawns its script on every
  render. beachcomber's `now()` and `strftime` make a clock like
  chronoclaude's pure jinja, with no process:
  `{{ (' ' ~ (now() | strftime('%H:%M'))) | dim }}`.
- **Several widgets of one plugin** → one `<widget>` with joined fragments,
  or one `<widget>` each with its own `@container` breakpoint to hide it on
  a narrow terminal — decide when a second widget shows up.
