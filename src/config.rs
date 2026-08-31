use serde::Deserialize;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::color::Rgb;
use crate::style::value::{ColorSpec, parse_color};

#[derive(Debug, Default, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub debug: bool,
    #[serde(default)]
    pub auth: AuthConfig,
    #[serde(default)]
    pub currency: CurrencyConfig,
    #[serde(default)]
    pub credits: CreditsConfig,
    #[serde(default)]
    pub colors: ColorConfig,
}

#[derive(Debug, Deserialize, Default)]
pub struct AuthConfig {
    #[serde(default)]
    pub anthropic_admin_key: String,
    #[serde(default)]
    pub anthropic_org_id: String,
}

#[derive(Debug, Deserialize)]
pub struct CurrencyConfig {
    #[serde(default = "default_currency_code")]
    pub code: String,
    pub fixed_rate: Option<f64>,
}

fn default_currency_code() -> String {
    "AUD".to_string()
}

impl Default for CurrencyConfig {
    fn default() -> Self {
        Self {
            code: default_currency_code(),
            fixed_rate: None,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct CreditsConfig {
    #[serde(default = "default_credits_limit")]
    pub limit: f64,
}

fn default_credits_limit() -> f64 {
    0.0
}

impl Default for CreditsConfig {
    fn default() -> Self {
        Self {
            limit: default_credits_limit(),
        }
    }
}

// ─── Color configuration ─────────────────────────────────────────────────────

/// A hex color string like "#ff4444" that deserializes to an Rgb.
fn parse_hex(s: &str) -> Option<Rgb> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Rgb(r, g, b))
}

fn deserialize_hex_color<'de, D>(deserializer: D) -> Result<Rgb, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let s = String::deserialize(deserializer)?;
    parse_hex(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid hex color: {s}")))
}

macro_rules! hex_field {
    ($name:ident, $default_fn:ident, $hex:expr) => {
        fn $default_fn() -> Rgb {
            parse_hex($hex).unwrap()
        }
    };
}

// Monokai-inspired defaults — pushed vibrant
hex_field!(green, default_green, "#a6e22e");
hex_field!(yellow, default_yellow, "#e6db74");
hex_field!(orange, default_orange, "#fd971f");
hex_field!(red, default_red, "#f92672");
hex_field!(blue, default_blue, "#66d9ef");
hex_field!(purple, default_purple, "#ae81ff");
hex_field!(cyan, default_cyan, "#a1efe4");
hex_field!(dir, default_dir, "#a0a090");
hex_field!(bar_empty, default_bar_empty, "#3e3d32");
hex_field!(bar_dark_fg, default_bar_dark_fg, "#1a1a14");
hex_field!(bar_label_fg, default_bar_label_fg, "#ffffff");

#[derive(Debug, Deserialize)]
pub struct ColorConfig {
    #[serde(default = "default_green", deserialize_with = "deserialize_hex_color")]
    pub green: Rgb,
    #[serde(default = "default_yellow", deserialize_with = "deserialize_hex_color")]
    pub yellow: Rgb,
    #[serde(default = "default_orange", deserialize_with = "deserialize_hex_color")]
    pub orange: Rgb,
    #[serde(default = "default_red", deserialize_with = "deserialize_hex_color")]
    pub red: Rgb,
    #[serde(default = "default_blue", deserialize_with = "deserialize_hex_color")]
    pub blue: Rgb,
    #[serde(default = "default_purple", deserialize_with = "deserialize_hex_color")]
    pub purple: Rgb,
    #[serde(default = "default_cyan", deserialize_with = "deserialize_hex_color")]
    pub cyan: Rgb,
    #[serde(default = "default_dir", deserialize_with = "deserialize_hex_color")]
    pub dir: Rgb,
    #[serde(
        default = "default_bar_empty",
        deserialize_with = "deserialize_hex_color"
    )]
    pub bar_empty: Rgb,
    #[serde(
        default = "default_bar_dark_fg",
        deserialize_with = "deserialize_hex_color"
    )]
    pub bar_dark_fg: Rgb,
    #[serde(
        default = "default_bar_label_fg",
        deserialize_with = "deserialize_hex_color"
    )]
    pub bar_label_fg: Rgb,
}

impl Default for ColorConfig {
    fn default() -> Self {
        Self {
            green: default_green(),
            yellow: default_yellow(),
            orange: default_orange(),
            red: default_red(),
            blue: default_blue(),
            purple: default_purple(),
            cyan: default_cyan(),
            dir: default_dir(),
            bar_empty: default_bar_empty(),
            bar_dark_fg: default_bar_dark_fg(),
            bar_label_fg: default_bar_label_fg(),
        }
    }
}

impl ColorConfig {
    /// Threshold color for bar fill: green < 50%, orange 50–80%, red > 80%.
    pub fn threshold(&self, pct: f64) -> Rgb {
        if pct < 50.0 {
            self.green
        } else if pct <= 80.0 {
            self.orange
        } else {
            self.red
        }
    }

    /// Color for usage bar based on how usage tracks against time elapsed.
    /// Both values on 0–100 scale. Thresholds tighten as the session progresses —
    /// early deviations are noise, late deviations matter.
    pub fn usage_color(&self, usage_pct: f64, time_pct: f64) -> Rgb {
        let remaining = ((100.0 - time_pct) / 100.0).clamp(0.0, 1.0);
        let green_band = 10.0 * remaining;
        let warn_band = 20.0 * remaining;
        let deviation = usage_pct - time_pct;
        if deviation.abs() < green_band {
            self.green
        } else if deviation > 0.0 {
            if deviation < warn_band {
                self.orange
            } else {
                self.red
            }
        } else if deviation > -warn_band {
            self.cyan
        } else {
            self.purple
        }
    }

    /// Color for time-remaining bar — green near reset, red when far from reset.
    pub fn time_remaining_color(&self, remaining_pct: f64) -> Rgb {
        if remaining_pct < 20.0 {
            self.green
        } else if remaining_pct < 50.0 {
            self.yellow
        } else if remaining_pct < 80.0 {
            self.orange
        } else {
            self.red
        }
    }

    /// Builds a palette from a node's resolved custom properties (cascade
    /// Task 6, spec §4). The eleven [`PALETTE_VAR_NAMES`] are looked up
    /// with their leading `--`; a missing or unparsable one falls back to
    /// that field's `ColorConfig::default()` value. A `transparent`-valued
    /// entry (never produced by `parse_color`, but `ColorSpec` has the
    /// variant) also falls back — a palette entry can't be transparent.
    pub fn from_vars(vars: &HashMap<String, String>) -> Self {
        let default = ColorConfig::default();
        let get = |name: &str, fallback: Rgb| -> Rgb {
            vars.get(name)
                .and_then(|raw| parse_color(raw).ok())
                .and_then(|c| match c {
                    ColorSpec::Rgb(rgb) => Some(rgb),
                    ColorSpec::Transparent => None,
                })
                .unwrap_or(fallback)
        };
        let [
            green,
            yellow,
            orange,
            red,
            blue,
            purple,
            cyan,
            dir,
            bar_empty,
            bar_dark_fg,
            bar_label_fg,
        ] = PALETTE_VAR_NAMES;
        Self {
            green: get(green, default.green),
            yellow: get(yellow, default.yellow),
            orange: get(orange, default.orange),
            red: get(red, default.red),
            blue: get(blue, default.blue),
            purple: get(purple, default.purple),
            cyan: get(cyan, default.cyan),
            dir: get(dir, default.dir),
            bar_empty: get(bar_empty, default.bar_empty),
            bar_dark_fg: get(bar_dark_fg, default.bar_dark_fg),
            bar_label_fg: get(bar_label_fg, default.bar_label_fg),
        }
    }
}

/// The eleven palette custom-property names, with their leading `--` —
/// shared between `ColorConfig::from_vars` (read) and
/// `AppConfig::custom_defaults` (write) so the two lists can't drift apart.
const PALETTE_VAR_NAMES: [&str; 11] = [
    "--green",
    "--yellow",
    "--orange",
    "--red",
    "--blue",
    "--purple",
    "--cyan",
    "--dir",
    "--bar-empty",
    "--bar-dark-fg",
    "--bar-label-fg",
];

impl AppConfig {
    /// The eleven palette custom properties (spec §4's `config.toml`:
    /// "`[colors]` is read and becomes the default values of the matching
    /// CSS custom properties"), as `("--name", "#rrggbb")` pairs — the
    /// cascade's `defaults` argument for the root node.
    pub fn custom_defaults(&self) -> Vec<(String, String)> {
        let c = &self.colors;
        let values = [
            c.green,
            c.yellow,
            c.orange,
            c.red,
            c.blue,
            c.purple,
            c.cyan,
            c.dir,
            c.bar_empty,
            c.bar_dark_fg,
            c.bar_label_fg,
        ];
        PALETTE_VAR_NAMES
            .iter()
            .zip(values)
            .map(|(name, rgb)| (name.to_string(), rgb.to_hex()))
            .collect()
    }
}

/// The `--session-color`/`--session-color-dim` custom-property pair the
/// engine supplies before `:root`, derived from `collect`'s `session.color`
/// (spec §4's cascade defaults, plan Task 12). `--session-color-dim` halves
/// each channel — the same computation `main.rs` used to do inline for the
/// `column_borders` frame's dim border color.
pub fn session_color_defaults(color: Rgb) -> Vec<(String, String)> {
    let dim = Rgb(color.0 / 2, color.1 / 2, color.2 / 2);
    vec![
        ("--session-color".to_string(), color.to_hex()),
        ("--session-color-dim".to_string(), dim.to_hex()),
    ]
}

// ─── Config loading ──────────────────────────────────────────────────────────

pub fn load_config_from_str(s: &str) -> Result<AppConfig, toml::de::Error> {
    toml::from_str(s)
}

pub fn config_path() -> Option<PathBuf> {
    let xdg_dirs = xdg::BaseDirectories::with_prefix("claude-scanline");
    Some(xdg_dirs.get_config_home()?.join("config.toml"))
}

pub fn load_config() -> AppConfig {
    let path = match config_path() {
        Some(p) => p,
        None => return AppConfig::default(),
    };

    let contents = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => return AppConfig::default(),
    };

    load_config_from_str(&contents).unwrap_or_default()
}

// ─── Layout/style loading ────────────────────────────────────────────────────

/// The built-in default layout markup — see `src/defaults/layout.html`.
pub const DEFAULT_LAYOUT: &str = include_str!("defaults/layout.html");
/// The built-in default stylesheet — see `src/defaults/style.css`.
pub const DEFAULT_STYLE: &str = include_str!("defaults/style.css");

pub fn layout_path() -> Option<PathBuf> {
    let xdg_dirs = xdg::BaseDirectories::with_prefix("claude-scanline");
    Some(xdg_dirs.get_config_home()?.join("layout.html"))
}

pub fn style_path() -> Option<PathBuf> {
    let xdg_dirs = xdg::BaseDirectories::with_prefix("claude-scanline");
    Some(xdg_dirs.get_config_home()?.join("style.css"))
}

/// The two source strings `render::render` runs, per the load rule: both
/// user files present → both; neither → both built-in defaults; exactly one
/// present → that one plus the other's built-in default. `from_files` is
/// true when at least one of the two came from a user file on disk —
/// Task 13's render-error path reads it to say "your style.css" instead of
/// "the built-in default" when attributing a load error to a source.
pub struct LayoutSources {
    pub layout: Cow<'static, str>,
    pub style: Cow<'static, str>,
    pub from_files: bool,
}

/// Reads `path` for [`load_layout_sources`], logging a debug line when the
/// file exists but couldn't be read (permissions, encoding, ...) — that case
/// silently falls back to the built-in default otherwise, same as a file
/// that was never there at all.
fn read_source_file(path: &Path, name: &str) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(s) => Some(s),
        Err(e) if path.exists() => {
            crate::debug_log!(
                "config: {name} exists at {} but could not be read: {e}",
                path.display()
            );
            None
        }
        Err(_) => None,
    }
}

pub fn load_layout_sources() -> LayoutSources {
    let layout_file = layout_path().and_then(|p| read_source_file(&p, "layout.html"));
    let style_file = style_path().and_then(|p| read_source_file(&p, "style.css"));
    let from_files = layout_file.is_some() || style_file.is_some();
    LayoutSources {
        layout: layout_file
            .map(Cow::Owned)
            .unwrap_or(Cow::Borrowed(DEFAULT_LAYOUT)),
        style: style_file
            .map(Cow::Owned)
            .unwrap_or(Cow::Borrowed(DEFAULT_STYLE)),
        from_files,
    }
}

// ─── eject ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EjectStatus {
    Wrote,
    Skipped,
}

/// The per-file outcome of [`eject`]. Each field carries its target path
/// alongside its own `io::Result` — one file failing (e.g. a permissions
/// error on `style.css`) never hides whether the other file succeeded, so a
/// caller can report both instead of stopping at the first error.
pub struct EjectOutcome {
    pub layout: (PathBuf, std::io::Result<EjectStatus>),
    pub style: (PathBuf, std::io::Result<EjectStatus>),
}

/// Writes `contents` to `path` unless it already exists and `force` is
/// false. Every I/O error is rewrapped to carry `path` in its message —
/// `create_dir_all` and `write`'s own errors don't otherwise name which of
/// the two ejected files they came from.
fn eject_one(path: &Path, contents: &str, force: bool) -> std::io::Result<EjectStatus> {
    if path.exists() && !force {
        return Ok(EjectStatus::Skipped);
    }
    let with_path =
        |e: std::io::Error| std::io::Error::new(e.kind(), format!("{}: {e}", path.display()));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(with_path)?;
    }
    std::fs::write(path, contents).map_err(with_path)?;
    Ok(EjectStatus::Wrote)
}

/// Writes [`DEFAULT_LAYOUT`] and [`DEFAULT_STYLE`] to [`layout_path`] and
/// [`style_path`], creating the config directory as needed. Each file is
/// skipped (left untouched) if it already exists, unless `force` is set.
/// The two writes are independent: a failure on one is reported in its own
/// `EjectOutcome` field rather than aborting the other. Only the case where
/// the config directory itself can't be determined (no `$XDG_CONFIG_HOME`
/// and no `$HOME`) is a hard `Err` for the whole call, since neither file
/// even has a path to try.
pub fn eject(force: bool) -> std::io::Result<EjectOutcome> {
    let layout = layout_path()
        .ok_or_else(|| std::io::Error::other("could not determine the config directory"))?;
    let style = style_path()
        .ok_or_else(|| std::io::Error::other("could not determine the config directory"))?;
    let layout_result = eject_one(&layout, DEFAULT_LAYOUT, force);
    let style_result = eject_one(&style, DEFAULT_STYLE, force);
    Ok(EjectOutcome {
        layout: (layout, layout_result),
        style: (style, style_result),
    })
}
