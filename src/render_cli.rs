//! `claude-scanline render bar|spark|span` — three generic,
//! scanline-agnostic SGR fragment renderers. Pure argv → stdout: no stdin
//! read, no config/cache/`ScanlineValues` involvement. They are the
//! vocabulary a beachcomber virtual-field jinja expression uses
//! (`exec("<abs path>", "render", "bar", ...)`) to paint a widget with no
//! Rust code of its own — see
//! `docs/superpowers/plans/2026-09-01-widget-platform-revision.md` Task 6.
//!
//! Each command routes through the same cell painter the native widgets
//! paint with (`widgets::bar::paint_bar`, a bare [`Canvas::put`]/
//! [`Canvas::put_str`], [`CellGrid::to_ansi_rows`]) so its output is
//! byte-identical to a native widget's for equivalent inputs — never a
//! parallel string-formatting implementation. All three print exactly one
//! line (one `println!`) to stdout; a missing/bad flag or argument prints
//! that command's usage to stderr and exits 2, matching `main.rs`'s
//! existing usage guard.

use crate::color::{Rgb, visible_width};
use crate::config::ColorConfig;
use crate::grid::{Canvas, CellGrid, CellStyle, Rect};
use crate::widgets::api_status::spark_glyph;
use crate::widgets::bar::{BarSpec, paint_bar};

const RENDER_USAGE: &str = "\
Usage: claude-scanline render bar --width N --filled N --fill #rrggbb [flags]
       claude-scanline render spark --width N [--color #rrggbb] V [V ...]
       claude-scanline render span [--fg #rrggbb] [--bg #rrggbb] [--bold] [--dim] TEXT ...

Each prints one line of SGR-styled text to stdout, painted through the same
cell painter the statusline widgets use — no scanline-specific inputs (no
stdin, config, or cache). Run `claude-scanline render <cmd> --help` for a
command's full flag reference.
";

const BAR_USAGE: &str = "\
Usage: claude-scanline render bar --width N --filled N --fill #rrggbb [flags]

Paints one fill-bar row — the primitive src/widgets/bar.rs's paint_bar uses
for the context/rate/quota bars — and prints it as one line of SGR-styled
text.

Required:
  --width N          total bar width, in cells
  --filled N         cells filled from the fill edge (0..=width; clamped)
  --fill #rrggbb     fill color

Optional:
  --text STR             text overlaid on the bar, painted literally
                          starting at column 0 (default: none). paint_bar
                          has no alignment of its own and only recolors the
                          fill for cells STR actually reaches — pre-pad STR
                          to --width yourself (e.g. right-pad for a
                          left-aligned label, center-pad for a centered
                          one) to see the fill color across the full bar.
  --marker N              cell index (0-based) to draw as a pace marker (▏)
  --marker-char C         glyph drawn at --marker's cell (default: ▏)
  --marker-fg #rrggbb     forces the marker cell's fg to this color instead
                           of the usual filled/unfilled-region fg; the
                           marker cell's bg still follows fill state either
                           way (default: unset — matches the ▏ pace marker)
  --fill-from-right       fill from the right edge instead of the left
  --bar-empty #rrggbb     background of unfilled cells (default #3e3d32)
  --bar-dark-fg #rrggbb   text color over the FILLED region (default #1a1a14)
  --bar-label-fg #rrggbb  text color over the UNFILLED region (default #ffffff)
";

const SPARK_USAGE: &str = "\
Usage: claude-scanline render spark --width N [--color #rrggbb] V [V ...]
       claude-scanline render spark --width N -        # values on stdin

Paints one row of the 4-level sparkline glyph ramp (▁ ▃ ▅ █) api_sparkline
uses, one glyph per value. Each V is an integer 0-3 selecting the glyph
(0=▁ 1=▃ 2=▅ 3=█). The number of values must equal --width.

  --width N        number of values/cells (required; must equal the value count)
  --color #rrggbb  colors every following value up to the next --color
                    (repeatable). Values before the first --color print in
                    the terminal's default foreground.
  -                reads stdin and splices its whitespace-separated tokens in
                    at this position, parsed exactly as if they had been
                    arguments (so --color may appear among them). For a value
                    count only the caller's data knows — a caller that cannot
                    spell out N arguments because N is not a constant at its
                    own call site.
";

const SPAN_USAGE: &str = "\
Usage: claude-scanline render span [--fg #rrggbb] [--bg #rrggbb] [--bold] [--dim] TEXT ...

Paints styled text segments concatenated on one row. Each flag styles the
single TEXT immediately following it; style resets after each TEXT, so
repeat the flags you want before every segment that needs them.

  --fg #rrggbb   foreground color for the next TEXT
  --bg #rrggbb   background color for the next TEXT
  --bold         bold the next TEXT
  --dim          dim the next TEXT
";

/// Entry point for `claude-scanline render <cmd> [flags]`; `args` is
/// everything after `render`. Returns the process exit code — the caller
/// (`main.rs`) passes it straight to `std::process::exit`.
pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("bar") => run_bar(&args[1..]),
        Some("spark") => run_spark(&args[1..]),
        Some("span") => run_span(&args[1..]),
        Some("--help") | Some("-h") | Some("help") => {
            print!("{RENDER_USAGE}");
            0
        }
        _ => usage_err(RENDER_USAGE),
    }
}

fn usage_err(usage: &str) -> i32 {
    eprint!("{usage}");
    2
}

fn next<'a>(it: &mut std::slice::Iter<'a, String>) -> Option<&'a str> {
    it.next().map(String::as_str)
}

fn parse_usize(s: &str) -> Option<usize> {
    s.parse().ok()
}

/// Parses `#rrggbb` — the one color form documented for every flag in this
/// module. Deliberately not `style::value::parse_color`: that also accepts
/// named CSS-ish colors and `transparent`, a bigger surface than the
/// `#rrggbb`-only contract these flags document.
fn parse_rgb(s: &str) -> Option<Rgb> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Rgb(r, g, b))
}

fn run_bar(args: &[String]) -> i32 {
    let mut width: Option<usize> = None;
    let mut filled: Option<usize> = None;
    let mut fill: Option<Rgb> = None;
    let mut text = String::new();
    let mut marker: Option<usize> = None;
    let mut marker_char: Option<char> = None;
    let mut marker_fg: Option<Rgb> = None;
    let mut fill_from_right = false;
    let mut palette = ColorConfig::default();

    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--help" | "-h" => {
                print!("{BAR_USAGE}");
                return 0;
            }
            "--width" => match next(&mut it).and_then(parse_usize) {
                Some(v) => width = Some(v),
                None => return usage_err(BAR_USAGE),
            },
            "--filled" => match next(&mut it).and_then(parse_usize) {
                Some(v) => filled = Some(v),
                None => return usage_err(BAR_USAGE),
            },
            "--fill" => match next(&mut it).and_then(parse_rgb) {
                Some(v) => fill = Some(v),
                None => return usage_err(BAR_USAGE),
            },
            "--text" => match next(&mut it) {
                Some(v) => text = v.to_string(),
                None => return usage_err(BAR_USAGE),
            },
            "--marker" => match next(&mut it).and_then(parse_usize) {
                Some(v) => marker = Some(v),
                None => return usage_err(BAR_USAGE),
            },
            "--marker-char" => match next(&mut it).and_then(|s| s.chars().next()) {
                Some(v) => marker_char = Some(v),
                None => return usage_err(BAR_USAGE),
            },
            "--marker-fg" => match next(&mut it).and_then(parse_rgb) {
                Some(v) => marker_fg = Some(v),
                None => return usage_err(BAR_USAGE),
            },
            "--fill-from-right" => fill_from_right = true,
            "--bar-empty" => match next(&mut it).and_then(parse_rgb) {
                Some(v) => palette.bar_empty = v,
                None => return usage_err(BAR_USAGE),
            },
            "--bar-dark-fg" => match next(&mut it).and_then(parse_rgb) {
                Some(v) => palette.bar_dark_fg = v,
                None => return usage_err(BAR_USAGE),
            },
            "--bar-label-fg" => match next(&mut it).and_then(parse_rgb) {
                Some(v) => palette.bar_label_fg = v,
                None => return usage_err(BAR_USAGE),
            },
            _ => return usage_err(BAR_USAGE),
        }
    }

    let (width, filled, fill) = match (width, filled, fill) {
        (Some(w), Some(f), Some(c)) => (w, f, c),
        _ => return usage_err(BAR_USAGE),
    };

    let mut grid = CellGrid::new(width, 1);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: width,
                h: 1,
            },
        );
        paint_bar(
            &mut canvas,
            0,
            &BarSpec {
                text: &text,
                filled,
                fill,
                fill_from_right,
                marker,
                marker_char: marker_char.unwrap_or('▏'),
                marker_fg,
            },
            &palette,
        );
    }
    println!("{}", grid.to_ansi_rows()[0]);
    0
}

/// Replaces every bare `-` in `args` with the whitespace-separated tokens
/// read from stdin, which are then parsed exactly as if they had been
/// arguments. Stdin is read at most once, and only when a `-` is actually
/// present — so `--help` (and every ordinary invocation) never blocks on a
/// terminal. `None` on a read failure, which the caller turns into the usage
/// error.
fn splice_stdin_args(args: &[String]) -> Option<Vec<String>> {
    if !args.iter().any(|a| a == "-") {
        return Some(args.to_vec());
    }
    let mut buf = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf).ok()?;
    let mut out = Vec::with_capacity(args.len());
    for a in args {
        if a == "-" {
            out.extend(buf.split_whitespace().map(str::to_string));
        } else {
            out.push(a.clone());
        }
    }
    Some(out)
}

fn run_spark(args: &[String]) -> i32 {
    let mut width: Option<usize> = None;
    let mut cur_color: Option<Rgb> = None;
    let mut cells: Vec<(u8, Option<Rgb>)> = Vec::new();

    let args = match splice_stdin_args(args) {
        Some(v) => v,
        None => return usage_err(SPARK_USAGE),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--help" | "-h" => {
                print!("{SPARK_USAGE}");
                return 0;
            }
            "--width" => match next(&mut it).and_then(parse_usize) {
                Some(v) => width = Some(v),
                None => return usage_err(SPARK_USAGE),
            },
            "--color" => match next(&mut it).and_then(parse_rgb) {
                Some(v) => cur_color = Some(v),
                None => return usage_err(SPARK_USAGE),
            },
            s if s.starts_with("--") => return usage_err(SPARK_USAGE),
            s => match s.parse::<u8>() {
                Ok(level) if level <= 3 => cells.push((level, cur_color)),
                _ => return usage_err(SPARK_USAGE),
            },
        }
    }

    let width = match width {
        Some(w) => w,
        None => return usage_err(SPARK_USAGE),
    };
    if cells.len() != width {
        return usage_err(SPARK_USAGE);
    }

    let mut grid = CellGrid::new(width, 1);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: width,
                h: 1,
            },
        );
        for (i, (level, color)) in cells.iter().enumerate() {
            let style = CellStyle {
                fg: *color,
                ..Default::default()
            };
            canvas.put(i, 0, spark_glyph(*level), style);
        }
    }
    println!("{}", grid.to_ansi_rows()[0]);
    0
}

fn run_span(args: &[String]) -> i32 {
    let mut segments: Vec<(String, CellStyle)> = Vec::new();
    let mut cur = CellStyle::default();
    let mut pending = false;

    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--help" | "-h" => {
                print!("{SPAN_USAGE}");
                return 0;
            }
            "--fg" => match next(&mut it).and_then(parse_rgb) {
                Some(v) => {
                    cur.fg = Some(v);
                    pending = true;
                }
                None => return usage_err(SPAN_USAGE),
            },
            "--bg" => match next(&mut it).and_then(parse_rgb) {
                Some(v) => {
                    cur.bg = Some(v);
                    pending = true;
                }
                None => return usage_err(SPAN_USAGE),
            },
            "--bold" => {
                cur.bold = true;
                pending = true;
            }
            "--dim" => {
                cur.dim = true;
                pending = true;
            }
            s if s.starts_with("--") => return usage_err(SPAN_USAGE),
            text => {
                segments.push((text.to_string(), cur));
                cur = CellStyle::default();
                pending = false;
            }
        }
    }
    if pending {
        // Style flags with no TEXT to apply to — nothing consumed them.
        return usage_err(SPAN_USAGE);
    }

    let total_width: usize = segments.iter().map(|(t, _)| visible_width(t)).sum();
    let mut grid = CellGrid::new(total_width, 1);
    {
        let mut canvas = Canvas::new(
            &mut grid,
            Rect {
                x: 0,
                y: 0,
                w: total_width,
                h: 1,
            },
        );
        let mut x = 0;
        for (text, style) in &segments {
            x += canvas.put_str(x, 0, text, *style);
        }
    }
    println!("{}", grid.to_ansi_rows()[0]);
    0
}
