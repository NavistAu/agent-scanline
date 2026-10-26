//! Shared by the tests that render through the drop-in: a daemon holding
//! the generated drop-in's templates, and painting a widget to cells.

#![allow(dead_code)]

use std::collections::HashMap;

use claude_scanline::comb::MapDaemon;
use claude_scanline::config::ColorConfig;
use claude_scanline::grid::{Canvas, Cell, CellGrid, Rect};
use claude_scanline::materialise;
use claude_scanline::style::cascade::PaintProps;
use claude_scanline::style::value::{BorderStyle, TextAlign};
use claude_scanline::widgets::{PaintCtx, Widget};

/// A daemon holding what the generated drop-in (default `[colors]`) gives
/// the client: `scanline`'s template tree and macro libraries.
pub fn drop_in_daemon() -> MapDaemon {
    let text = materialise::generate(&[], &ColorConfig::default());
    let doc: toml::Table = text.parse().expect("the drop-in parses");
    let json = serde_json::to_value(doc).unwrap();
    let scanline = &json["client"]["providers"]["scanline"];
    let mut daemon = MapDaemon::default();
    daemon
        .templates
        .insert("scanline".into(), scanline["template"].clone());
    daemon
        .macros
        .insert("scanline".into(), scanline["macro"].clone());
    daemon
}

pub fn paint_props() -> PaintProps {
    PaintProps {
        color: None,
        background: None,
        bold: false,
        italic: false,
        underline: false,
        text_align: TextAlign::Left,
        ellipsis: false,
        border_color: None,
        border_style: BorderStyle::Solid,
    }
}

/// `widget` painted into one row `width` cells wide, as the engine paints it
/// into its rect.
pub fn paint_row(widget: &dyn Widget, width: usize, palette: &ColorConfig) -> Vec<Cell> {
    let props = paint_props();
    let vars: HashMap<String, String> = HashMap::new();
    let ctx = PaintCtx {
        paint: &props,
        palette,
        vars: &vars,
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
        widget.paint(&mut canvas, &ctx);
    }
    grid.row_cells(0).to_vec()
}

/// A cell's look as beachcomber's scanline fixture writes it:
/// `b d i u fg=#rrggbb bg=#rrggbb`, each part only when set.
pub fn look(cell: &Cell) -> String {
    let s = &cell.style;
    let mut parts: Vec<String> = [
        (s.bold, "b"),
        (s.dim, "d"),
        (s.italic, "i"),
        (s.underline, "u"),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .map(|(_, f)| f.to_string())
    .collect();
    parts.extend(s.fg.map(|c| format!("fg={}", c.to_hex())));
    parts.extend(s.bg.map(|c| format!("bg={}", c.to_hex())));
    parts.join(" ")
}

/// Each character of `cells` with its look, a wide character's continuation
/// half left out.
pub fn chars(cells: &[Cell]) -> Vec<(char, String)> {
    cells
        .iter()
        .filter(|c| c.ch != '\0')
        .map(|c| (c.ch, look(c)))
        .collect()
}

/// The characters of `cells`, for a failure message.
pub fn text(cells: &[(char, String)]) -> String {
    cells.iter().map(|(c, _)| *c).collect()
}
