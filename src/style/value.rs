//! Typed CSS values and the accepted/rejected property tables (spec §4).
//!
//! This module owns the leaf of the style pipeline: turning a property name
//! and a raw declaration value string into typed Rust. It knows nothing
//! about selectors, specificity, or the cascade — [`classify_property`]
//! only says whether a name is one this engine understands (and if not,
//! why), and [`parse_value`]/[`expand_shorthand`] only turn already-known
//! properties into [`Value`]s. Later tasks (`select`, `parse`, `cascade`)
//! build the stylesheet and cascade on top of these.
//!
//! `var(...)` substitution happens before any of this runs (Task 6):
//! neither `parse_value` nor `expand_shorthand` ever sees an unexpanded
//! `var()` reference.
//!
//! **`transparent` resolution:** [`parse_color`] never accepts
//! `"transparent"` — it is not a color, so teaching the color parser about
//! it would leak a background-only keyword into every color-typed
//! property. Instead [`parse_value`] special-cases it for
//! `Property::BackgroundColor` only, before falling through to
//! `parse_color` for everything else; `parse_value(Property::Color,
//! "transparent")` therefore fails with `parse_color`'s "unknown color"
//! error. See `transparent_only_for_background` in `tests/style_test.rs`.
//!
//! Matching is deliberately case-sensitive throughout — property names,
//! keywords, units and colour names are all matched lowercase, consistent
//! with the markup parser's strictness (spec §4).

use crate::color::Rgb;

// ─── Length ─────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Cells(u32),
    Percent(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LengthAuto {
    Auto,
    Len(Length),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edges<T> {
    pub top: T,
    pub right: T,
    pub bottom: T,
    pub left: T,
}

// ─── keyword enums ──────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    Flex,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    Column,
    RowReverse,
    ColumnReverse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexWrap {
    NoWrap,
    Wrap,
    WrapReverse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Justify {
    Start,
    End,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    End,
    Center,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Relative,
    Absolute,
}

/// `clip` parses as `Hidden` — this engine has no separate clip semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxSizing {
    BorderBox,
    ContentBox,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderStyle {
    Solid,
    Accent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerType {
    Normal,
    InlineSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSpec {
    Rgb(Rgb),
    Transparent,
}

// ─── Property ───────────────────────────────────────────────────────────────

/// Every property this engine accepts, as a closed enum. Longhands only;
/// shorthands (`padding`, `margin`, `gap`, `border`) are carried separately
/// as [`Shorthand`] and expand into these in the cascade, after `var()`
/// substitution (Task 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Property {
    Display,
    FlexDirection,
    FlexWrap,
    FlexGrow,
    FlexShrink,
    FlexBasis,
    JustifyContent,
    AlignItems,
    AlignContent,
    AlignSelf,
    RowGap,
    ColumnGap,
    Width,
    Height,
    MinWidth,
    MaxWidth,
    MinHeight,
    MaxHeight,
    PaddingTop,
    PaddingRight,
    PaddingBottom,
    PaddingLeft,
    MarginTop,
    MarginRight,
    MarginBottom,
    MarginLeft,
    Position,
    Overflow,
    BoxSizing,
    Color,
    BackgroundColor,
    FontWeight,
    FontStyle,
    TextDecoration,
    TextAlign,
    TextOverflow,
    BorderTop,
    BorderRight,
    BorderBottom,
    BorderLeft,
    BorderColor,
    BorderStyle,
    ContainerType,
    ContainerName,
}

impl Property {
    /// The kebab-case spelling `classify_property` accepts for this
    /// property — the inverse of `supported_property` below. Exhaustively
    /// matched (no wildcard arm) so a `Property` variant added without a
    /// name fails to compile rather than silently returning an empty or
    /// wrong string; `Task 6`'s error text wants this too.
    pub fn name(self) -> &'static str {
        match self {
            Property::Display => "display",
            Property::FlexDirection => "flex-direction",
            Property::FlexWrap => "flex-wrap",
            Property::FlexGrow => "flex-grow",
            Property::FlexShrink => "flex-shrink",
            Property::FlexBasis => "flex-basis",
            Property::JustifyContent => "justify-content",
            Property::AlignItems => "align-items",
            Property::AlignContent => "align-content",
            Property::AlignSelf => "align-self",
            Property::RowGap => "row-gap",
            Property::ColumnGap => "column-gap",
            Property::Width => "width",
            Property::Height => "height",
            Property::MinWidth => "min-width",
            Property::MaxWidth => "max-width",
            Property::MinHeight => "min-height",
            Property::MaxHeight => "max-height",
            Property::PaddingTop => "padding-top",
            Property::PaddingRight => "padding-right",
            Property::PaddingBottom => "padding-bottom",
            Property::PaddingLeft => "padding-left",
            Property::MarginTop => "margin-top",
            Property::MarginRight => "margin-right",
            Property::MarginBottom => "margin-bottom",
            Property::MarginLeft => "margin-left",
            Property::Position => "position",
            Property::Overflow => "overflow",
            Property::BoxSizing => "box-sizing",
            Property::Color => "color",
            Property::BackgroundColor => "background-color",
            Property::FontWeight => "font-weight",
            Property::FontStyle => "font-style",
            Property::TextDecoration => "text-decoration",
            Property::TextAlign => "text-align",
            Property::TextOverflow => "text-overflow",
            Property::BorderTop => "border-top",
            Property::BorderRight => "border-right",
            Property::BorderBottom => "border-bottom",
            Property::BorderLeft => "border-left",
            Property::BorderColor => "border-color",
            Property::BorderStyle => "border-style",
            Property::ContainerType => "container-type",
            Property::ContainerName => "container-name",
        }
    }
}

/// Every [`Property`] variant, for exhaustiveness tests (`classify_property`
/// round-trips through `name()` for each entry). The array length is the
/// variant count — a missing or extra entry is a compile error, not a
/// silent gap. (44 variants at the time this was written; the plan's task
/// text estimated 43 — the enum itself is the source of truth.)
pub const ALL: [Property; 44] = [
    Property::Display,
    Property::FlexDirection,
    Property::FlexWrap,
    Property::FlexGrow,
    Property::FlexShrink,
    Property::FlexBasis,
    Property::JustifyContent,
    Property::AlignItems,
    Property::AlignContent,
    Property::AlignSelf,
    Property::RowGap,
    Property::ColumnGap,
    Property::Width,
    Property::Height,
    Property::MinWidth,
    Property::MaxWidth,
    Property::MinHeight,
    Property::MaxHeight,
    Property::PaddingTop,
    Property::PaddingRight,
    Property::PaddingBottom,
    Property::PaddingLeft,
    Property::MarginTop,
    Property::MarginRight,
    Property::MarginBottom,
    Property::MarginLeft,
    Property::Position,
    Property::Overflow,
    Property::BoxSizing,
    Property::Color,
    Property::BackgroundColor,
    Property::FontWeight,
    Property::FontStyle,
    Property::TextDecoration,
    Property::TextAlign,
    Property::TextOverflow,
    Property::BorderTop,
    Property::BorderRight,
    Property::BorderBottom,
    Property::BorderLeft,
    Property::BorderColor,
    Property::BorderStyle,
    Property::ContainerType,
    Property::ContainerName,
];

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Length(Length),
    LengthAuto(LengthAuto),
    Number(f32),
    Display(Display),
    FlexDirection(FlexDirection),
    FlexWrap(FlexWrap),
    Justify(Justify),
    Align(Align),
    AlignSelf(Option<Align>),
    Position(Position),
    Overflow(Overflow),
    BoxSizing(BoxSizing),
    Color(ColorSpec),
    Bool(bool),
    TextAlign(TextAlign),
    TextOverflowEllipsis(bool),
    BorderWidth(u8),
    BorderStyle(BorderStyle),
    ContainerType(ContainerType),
    Ident(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shorthand {
    Padding,
    Margin,
    Gap,
    Border,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyClass {
    Supported(Property),
    Shorthand(Shorthand),
    /// A one-line reason this property is deliberately unsupported, for the
    /// load error message.
    Rejected(&'static str),
    Unknown,
}

// ─── classify_property ──────────────────────────────────────────────────────

/// Classifies a kebab-case property name (as written in a stylesheet) into
/// one this engine implements directly, one that expands via a shorthand,
/// one deliberately rejected with a reason, or unknown.
pub fn classify_property(name: &str) -> PropertyClass {
    if name.split('-').any(|seg| seg == "inline" || seg == "block") {
        return PropertyClass::Rejected(LOGICAL_PROPERTY_REASON);
    }
    if let Some(p) = supported_property(name) {
        return PropertyClass::Supported(p);
    }
    if let Some(s) = shorthand_property(name) {
        return PropertyClass::Shorthand(s);
    }
    if let Some(reason) = rejected_reason(name) {
        return PropertyClass::Rejected(reason);
    }
    PropertyClass::Unknown
}

const LOGICAL_PROPERTY_REASON: &str =
    "logical properties are not supported; use the physical top/right/bottom/left properties";

fn supported_property(name: &str) -> Option<Property> {
    Some(match name {
        "display" => Property::Display,
        "flex-direction" => Property::FlexDirection,
        "flex-wrap" => Property::FlexWrap,
        "flex-grow" => Property::FlexGrow,
        "flex-shrink" => Property::FlexShrink,
        "flex-basis" => Property::FlexBasis,
        "justify-content" => Property::JustifyContent,
        "align-items" => Property::AlignItems,
        "align-content" => Property::AlignContent,
        "align-self" => Property::AlignSelf,
        "row-gap" => Property::RowGap,
        "column-gap" => Property::ColumnGap,
        "width" => Property::Width,
        "height" => Property::Height,
        "min-width" => Property::MinWidth,
        "max-width" => Property::MaxWidth,
        "min-height" => Property::MinHeight,
        "max-height" => Property::MaxHeight,
        "padding-top" => Property::PaddingTop,
        "padding-right" => Property::PaddingRight,
        "padding-bottom" => Property::PaddingBottom,
        "padding-left" => Property::PaddingLeft,
        "margin-top" => Property::MarginTop,
        "margin-right" => Property::MarginRight,
        "margin-bottom" => Property::MarginBottom,
        "margin-left" => Property::MarginLeft,
        "position" => Property::Position,
        "overflow" => Property::Overflow,
        "box-sizing" => Property::BoxSizing,
        "color" => Property::Color,
        "background-color" => Property::BackgroundColor,
        "font-weight" => Property::FontWeight,
        "font-style" => Property::FontStyle,
        "text-decoration" => Property::TextDecoration,
        "text-align" => Property::TextAlign,
        "text-overflow" => Property::TextOverflow,
        "border-top" => Property::BorderTop,
        "border-right" => Property::BorderRight,
        "border-bottom" => Property::BorderBottom,
        "border-left" => Property::BorderLeft,
        "border-color" => Property::BorderColor,
        "border-style" => Property::BorderStyle,
        "container-type" => Property::ContainerType,
        "container-name" => Property::ContainerName,
        _ => return None,
    })
}

fn shorthand_property(name: &str) -> Option<Shorthand> {
    Some(match name {
        "padding" => Shorthand::Padding,
        "margin" => Shorthand::Margin,
        "gap" => Shorthand::Gap,
        "border" => Shorthand::Border,
        _ => return None,
    })
}

/// spec §4's rejected-at-load list, one reason each. Positioning offsets
/// (`inset`, `top`/`right`/`bottom`/`left`) are not themselves in the
/// spec's list but are rejected the same way, per plan Task 4.
fn rejected_reason(name: &str) -> Option<&'static str> {
    Some(match name {
        "font-size" => "cells-only layout has no font metrics",
        "font-family" => "terminal fonts are not selectable",
        "aspect-ratio" => "size explicitly with width/height",
        "box-shadow" => "no shadow rendering on a terminal grid",
        "filter" => "no compositing effects on a terminal grid",
        "opacity" => "no alpha compositing on a terminal grid",
        "transform" => "no geometric transforms on a terminal grid",
        "transition" => "there is no runtime animation loop",
        "animation" => "there is no runtime animation loop",
        "z-index" => {
            "layout is a single strictly-nested tree; stacking order follows document order"
        }
        "line-height" => "cell rows have a fixed height of 1",
        "cursor" => "there is no pointer in a terminal statusline",
        "pointer-events" => "there is no pointer in a terminal statusline",
        "writing-mode" => "only left-to-right, top-to-bottom is supported",
        "direction" => "only left-to-right, top-to-bottom is supported",
        "inset" | "top" | "right" | "bottom" | "left" => "use flex order and margins",
        _ => return None,
    })
}

// ─── parse_length / parse_color ─────────────────────────────────────────────

const KNOWN_BAD_UNITS: &[&str] = &["em", "px", "fr", "rem", "vw"];

/// True for a numeric-looking unit prefix — digits with at most one decimal
/// point — so `3.5px` names its unit instead of falling through to a bare
/// "invalid length" error. Not a full number grammar (a leading `-` falls
/// through on purpose; that path already produces a clear negative-length
/// error once the unit is stripped).
fn looks_numeric(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_digit() || c == '.')
        && s.matches('.').count() <= 1
}

/// `<length>`: an unsigned integer, optionally suffixed `ch` (cells); or
/// `<number>%` (percent of the parent's corresponding dimension). Any other
/// unit is an error naming the unit; a negative, `NaN` or infinite value is
/// an error.
pub fn parse_length(text: &str) -> Result<Length, String> {
    let text = text.trim();
    if let Some(pct) = text.strip_suffix('%') {
        let n: f32 = pct
            .parse()
            .map_err(|_| format!("invalid length \"{text}\""))?;
        if !n.is_finite() || n < 0.0 {
            return Err(format!(
                "invalid length \"{text}\": must be a finite, non-negative number"
            ));
        }
        return Ok(Length::Percent(n));
    }

    for &unit in KNOWN_BAD_UNITS {
        if let Some(rest) = text.strip_suffix(unit)
            && looks_numeric(rest)
        {
            return Err(format!(
                "unsupported unit \"{unit}\" in \"{text}\" (cells only; use a bare number or \"ch\")"
            ));
        }
    }

    let digits = text.strip_suffix("ch").unwrap_or(text);
    let n: i64 = digits
        .parse()
        .map_err(|_| format!("invalid length \"{text}\""))?;
    if n < 0 {
        return Err(format!("negative length \"{text}\" is not allowed"));
    }
    let cells = u32::try_from(n).map_err(|_| format!("length \"{text}\" is too large"))?;
    Ok(Length::Cells(cells))
}

fn parse_length_auto(text: &str) -> Result<LengthAuto, String> {
    if text.trim() == "auto" {
        return Ok(LengthAuto::Auto);
    }
    Ok(LengthAuto::Len(parse_length(text)?))
}

fn named_color(name: &str) -> Option<Rgb> {
    Some(match name {
        "black" => Rgb(0x00, 0x00, 0x00),
        "silver" => Rgb(0xc0, 0xc0, 0xc0),
        "gray" | "grey" => Rgb(0x80, 0x80, 0x80),
        "white" => Rgb(0xff, 0xff, 0xff),
        "maroon" => Rgb(0x80, 0x00, 0x00),
        "red" => Rgb(0xff, 0x00, 0x00),
        "purple" => Rgb(0x80, 0x00, 0x80),
        "fuchsia" | "magenta" => Rgb(0xff, 0x00, 0xff),
        "green" => Rgb(0x00, 0x80, 0x00),
        "lime" => Rgb(0x00, 0xff, 0x00),
        "olive" => Rgb(0x80, 0x80, 0x00),
        "yellow" => Rgb(0xff, 0xff, 0x00),
        "navy" => Rgb(0x00, 0x00, 0x80),
        "blue" => Rgb(0x00, 0x00, 0xff),
        "teal" => Rgb(0x00, 0x80, 0x80),
        "aqua" | "cyan" => Rgb(0x00, 0xff, 0xff),
        "orange" => Rgb(0xff, 0xa5, 0x00),
        _ => return None,
    })
}

fn hex_component(s: &str) -> Result<u8, String> {
    u8::from_str_radix(s, 16).map_err(|_| format!("invalid hex digit \"{s}\""))
}

fn parse_hex_color(hex: &str) -> Result<Rgb, String> {
    // Every char must be an ASCII hex digit before any byte-index slicing:
    // `is_ascii_hexdigit()` rules out multibyte characters (so `&hex[0..1]`
    // never lands on a non-char-boundary) and rules out the `+`/`-` signs
    // `from_str_radix` would otherwise accept.
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("invalid hex color \"#{hex}\""));
    }
    match hex.len() {
        3 => {
            let r = hex_component(&hex[0..1])?;
            let g = hex_component(&hex[1..2])?;
            let b = hex_component(&hex[2..3])?;
            Ok(Rgb(r * 17, g * 17, b * 17))
        }
        6 => {
            let r = hex_component(&hex[0..2])?;
            let g = hex_component(&hex[2..4])?;
            let b = hex_component(&hex[4..6])?;
            Ok(Rgb(r, g, b))
        }
        _ => Err(format!("invalid hex color \"#{hex}\"")),
    }
}

/// `#rgb`, `#rrggbb`, or a CSS named colour. Never accepts `"transparent"`
/// — see the module doc's "transparent resolution" note.
pub fn parse_color(text: &str) -> Result<ColorSpec, String> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        return parse_hex_color(hex).map(ColorSpec::Rgb);
    }
    named_color(text)
        .map(ColorSpec::Rgb)
        .ok_or_else(|| format!("unknown color \"{text}\""))
}

// ─── keyword parsers ─────────────────────────────────────────────────────────

fn parse_display(text: &str) -> Result<Display, String> {
    match text {
        "flex" => Ok(Display::Flex),
        "none" => Ok(Display::None),
        other => Err(format!("invalid display \"{other}\"")),
    }
}

fn parse_flex_direction(text: &str) -> Result<FlexDirection, String> {
    match text {
        "row" => Ok(FlexDirection::Row),
        "column" => Ok(FlexDirection::Column),
        "row-reverse" => Ok(FlexDirection::RowReverse),
        "column-reverse" => Ok(FlexDirection::ColumnReverse),
        other => Err(format!("invalid flex-direction \"{other}\"")),
    }
}

fn parse_flex_wrap(text: &str) -> Result<FlexWrap, String> {
    match text {
        "nowrap" => Ok(FlexWrap::NoWrap),
        "wrap" => Ok(FlexWrap::Wrap),
        "wrap-reverse" => Ok(FlexWrap::WrapReverse),
        other => Err(format!("invalid flex-wrap \"{other}\"")),
    }
}

fn parse_justify(text: &str) -> Result<Justify, String> {
    match text {
        "flex-start" | "start" => Ok(Justify::Start),
        "flex-end" | "end" => Ok(Justify::End),
        "center" => Ok(Justify::Center),
        "space-between" => Ok(Justify::SpaceBetween),
        "space-around" => Ok(Justify::SpaceAround),
        "space-evenly" => Ok(Justify::SpaceEvenly),
        other => Err(format!("invalid justify-content \"{other}\"")),
    }
}

fn parse_align(text: &str, prop: &str) -> Result<Align, String> {
    match text {
        "flex-start" | "start" => Ok(Align::Start),
        "flex-end" | "end" => Ok(Align::End),
        "center" => Ok(Align::Center),
        "stretch" => Ok(Align::Stretch),
        other => Err(format!("invalid {prop} \"{other}\"")),
    }
}

fn parse_align_self(text: &str) -> Result<Option<Align>, String> {
    if text == "auto" {
        return Ok(None);
    }
    Ok(Some(parse_align(text, "align-self")?))
}

fn parse_position(text: &str) -> Result<Position, String> {
    match text {
        "relative" => Ok(Position::Relative),
        "absolute" => Ok(Position::Absolute),
        "fixed" | "sticky" => Err(format!(
            "position: {text} is not supported; use relative or absolute"
        )),
        other => Err(format!("invalid position \"{other}\"")),
    }
}

fn parse_overflow(text: &str) -> Result<Overflow, String> {
    match text {
        "visible" => Ok(Overflow::Visible),
        "hidden" | "clip" => Ok(Overflow::Hidden),
        "scroll" | "auto" => Err(format!(
            "overflow: {text} is not supported; use hidden or visible"
        )),
        other => Err(format!("invalid overflow \"{other}\"")),
    }
}

fn parse_box_sizing(text: &str) -> Result<BoxSizing, String> {
    match text {
        "border-box" => Ok(BoxSizing::BorderBox),
        "content-box" => Ok(BoxSizing::ContentBox),
        other => Err(format!("invalid box-sizing \"{other}\"")),
    }
}

fn parse_bool_keyword(
    text: &str,
    true_kw: &str,
    false_kw: &str,
    prop: &str,
) -> Result<bool, String> {
    if text == true_kw {
        Ok(true)
    } else if text == false_kw {
        Ok(false)
    } else {
        Err(format!("invalid {prop} \"{text}\""))
    }
}

fn parse_text_align(text: &str) -> Result<TextAlign, String> {
    match text {
        "left" => Ok(TextAlign::Left),
        "center" => Ok(TextAlign::Center),
        "right" => Ok(TextAlign::Right),
        other => Err(format!("invalid text-align \"{other}\"")),
    }
}

fn parse_text_overflow(text: &str) -> Result<bool, String> {
    match text {
        "ellipsis" => Ok(true),
        "clip" => Ok(false),
        other => Err(format!("invalid text-overflow \"{other}\"")),
    }
}

fn parse_border_style(text: &str) -> Result<BorderStyle, String> {
    match text {
        "solid" => Ok(BorderStyle::Solid),
        "accent" => Ok(BorderStyle::Accent),
        other => Err(format!("invalid border-style \"{other}\"")),
    }
}

fn parse_container_type(text: &str) -> Result<ContainerType, String> {
    match text {
        "normal" => Ok(ContainerType::Normal),
        "inline-size" => Ok(ContainerType::InlineSize),
        other => Err(format!("invalid container-type \"{other}\"")),
    }
}

fn parse_ident(text: &str) -> Result<String, String> {
    let mut chars = text.chars();
    let first = match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '-' => c,
        _ => return Err(format!("invalid identifier \"{text}\"")),
    };
    // CSS requires a leading `-` to be followed by a non-digit (and not by
    // nothing at all — a bare "-" is not an identifier).
    if first == '-' {
        match chars.clone().next() {
            None => return Err(format!("invalid identifier \"{text}\"")),
            Some(c2) if c2.is_ascii_digit() => {
                return Err(format!("invalid identifier \"{text}\""));
            }
            _ => {}
        }
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err(format!("invalid identifier \"{text}\""));
    }
    Ok(text.to_string())
}

fn parse_non_negative_number(text: &str) -> Result<f32, String> {
    let n: f32 = text
        .parse()
        .map_err(|_| format!("invalid number \"{text}\""))?;
    if !n.is_finite() || n < 0.0 {
        return Err(format!(
            "invalid number \"{text}\": must be a finite, non-negative number"
        ));
    }
    Ok(n)
}

fn parse_border_width(text: &str) -> Result<u8, String> {
    match text {
        "0" => Ok(0),
        "1" => Ok(1),
        other => Err(format!("border width must be 0 or 1, got \"{other}\"")),
    }
}

// ─── parse_value ─────────────────────────────────────────────────────────────

/// Parses `text` as the value of `prop`. `prop` must already be a
/// [`Property`] — a caller resolves the property name via
/// [`classify_property`] first, expanding any [`Shorthand`] separately.
pub fn parse_value(prop: Property, text: &str) -> Result<Value, String> {
    let text = text.trim();
    match prop {
        Property::Display => Ok(Value::Display(parse_display(text)?)),
        Property::FlexDirection => Ok(Value::FlexDirection(parse_flex_direction(text)?)),
        Property::FlexWrap => Ok(Value::FlexWrap(parse_flex_wrap(text)?)),
        Property::FlexGrow | Property::FlexShrink => {
            Ok(Value::Number(parse_non_negative_number(text)?))
        }
        Property::FlexBasis => Ok(Value::LengthAuto(parse_length_auto(text)?)),
        Property::JustifyContent => Ok(Value::Justify(parse_justify(text)?)),
        Property::AlignItems => Ok(Value::Align(parse_align(text, "align-items")?)),
        Property::AlignContent => Ok(Value::Align(parse_align(text, "align-content")?)),
        Property::AlignSelf => Ok(Value::AlignSelf(parse_align_self(text)?)),
        Property::RowGap | Property::ColumnGap => Ok(Value::Length(parse_length(text)?)),
        Property::Width
        | Property::Height
        | Property::MinWidth
        | Property::MaxWidth
        | Property::MinHeight
        | Property::MaxHeight => Ok(Value::LengthAuto(parse_length_auto(text)?)),
        Property::PaddingTop
        | Property::PaddingRight
        | Property::PaddingBottom
        | Property::PaddingLeft => Ok(Value::Length(parse_length(text)?)),
        Property::MarginTop
        | Property::MarginRight
        | Property::MarginBottom
        | Property::MarginLeft => Ok(Value::LengthAuto(parse_length_auto(text)?)),
        Property::Position => Ok(Value::Position(parse_position(text)?)),
        Property::Overflow => Ok(Value::Overflow(parse_overflow(text)?)),
        Property::BoxSizing => Ok(Value::BoxSizing(parse_box_sizing(text)?)),
        Property::Color => Ok(Value::Color(parse_color(text)?)),
        Property::BackgroundColor => {
            if text == "transparent" {
                Ok(Value::Color(ColorSpec::Transparent))
            } else {
                Ok(Value::Color(parse_color(text)?))
            }
        }
        Property::FontWeight => Ok(Value::Bool(parse_bool_keyword(
            text,
            "bold",
            "normal",
            "font-weight",
        )?)),
        Property::FontStyle => Ok(Value::Bool(parse_bool_keyword(
            text,
            "italic",
            "normal",
            "font-style",
        )?)),
        Property::TextDecoration => Ok(Value::Bool(parse_bool_keyword(
            text,
            "underline",
            "none",
            "text-decoration",
        )?)),
        Property::TextAlign => Ok(Value::TextAlign(parse_text_align(text)?)),
        Property::TextOverflow => Ok(Value::TextOverflowEllipsis(parse_text_overflow(text)?)),
        Property::BorderTop
        | Property::BorderRight
        | Property::BorderBottom
        | Property::BorderLeft => Ok(Value::BorderWidth(parse_border_width(text)?)),
        Property::BorderColor => Ok(Value::Color(parse_color(text)?)),
        Property::BorderStyle => Ok(Value::BorderStyle(parse_border_style(text)?)),
        Property::ContainerType => Ok(Value::ContainerType(parse_container_type(text)?)),
        Property::ContainerName => Ok(Value::Ident(parse_ident(text)?)),
    }
}

// ─── expand_shorthand ────────────────────────────────────────────────────────

/// Expands a 1–4 value box shorthand (`padding`/`margin`) in CSS order:
/// 1 value sets all four sides; 2 = vertical horizontal; 3 = top horizontal
/// bottom; 4 = top right bottom left.
fn expand_box_values<T: Copy>(
    text: &str,
    parse_one: impl Fn(&str) -> Result<T, String>,
) -> Result<[T; 4], String> {
    let values = text
        .split_whitespace()
        .map(parse_one)
        .collect::<Result<Vec<T>, String>>()?;
    match values.len() {
        1 => Ok([values[0], values[0], values[0], values[0]]),
        2 => Ok([values[0], values[1], values[0], values[1]]),
        3 => Ok([values[0], values[1], values[2], values[1]]),
        4 => Ok([values[0], values[1], values[2], values[3]]),
        n => Err(format!("expected 1 to 4 values, got {n}")),
    }
}

fn expand_padding(text: &str) -> Result<Vec<(Property, Value)>, String> {
    let [top, right, bottom, left] = expand_box_values(text, parse_length)?;
    Ok(vec![
        (Property::PaddingTop, Value::Length(top)),
        (Property::PaddingRight, Value::Length(right)),
        (Property::PaddingBottom, Value::Length(bottom)),
        (Property::PaddingLeft, Value::Length(left)),
    ])
}

fn expand_margin(text: &str) -> Result<Vec<(Property, Value)>, String> {
    let [top, right, bottom, left] = expand_box_values(text, parse_length_auto)?;
    Ok(vec![
        (Property::MarginTop, Value::LengthAuto(top)),
        (Property::MarginRight, Value::LengthAuto(right)),
        (Property::MarginBottom, Value::LengthAuto(bottom)),
        (Property::MarginLeft, Value::LengthAuto(left)),
    ])
}

fn expand_gap(text: &str) -> Result<Vec<(Property, Value)>, String> {
    let lengths = text
        .split_whitespace()
        .map(parse_length)
        .collect::<Result<Vec<Length>, String>>()?;
    let (row, column) = match lengths.len() {
        1 => (lengths[0], lengths[0]),
        2 => (lengths[0], lengths[1]),
        n => return Err(format!("expected 1 or 2 values, got {n}")),
    };
    Ok(vec![
        (Property::RowGap, Value::Length(row)),
        (Property::ColumnGap, Value::Length(column)),
    ])
}

fn expand_border(text: &str) -> Result<Vec<(Property, Value)>, String> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.len() != 1 {
        return Err(format!("expected exactly one value, got {}", tokens.len()));
    }
    let w = parse_border_width(tokens[0])?;
    Ok(vec![
        (Property::BorderTop, Value::BorderWidth(w)),
        (Property::BorderRight, Value::BorderWidth(w)),
        (Property::BorderBottom, Value::BorderWidth(w)),
        (Property::BorderLeft, Value::BorderWidth(w)),
    ])
}

/// Expands a shorthand declaration into its longhand `(Property, Value)`
/// pairs. Called by the cascade after `var()` substitution — never at
/// parse time, since a shorthand's value can itself contain `var()`
/// references that only the cascade can resolve.
pub fn expand_shorthand(sh: Shorthand, text: &str) -> Result<Vec<(Property, Value)>, String> {
    match sh {
        Shorthand::Padding => expand_padding(text),
        Shorthand::Margin => expand_margin(text),
        Shorthand::Gap => expand_gap(text),
        Shorthand::Border => expand_border(text),
    }
}
