//! The cascade (spec §4 "Cascade"): resolving a [`Stylesheet`] plus inline
//! `style=""` attributes into one computed style per node of a parsed
//! [`Node`] tree.
//!
//! [`compute`] walks the tree pre-order, and for each node: collects every
//! rule whose selector matches the node's ancestor path, weighting a
//! `@container`-conditioned rule by whether its condition currently
//! evaluates true (tier 1 — `widths` gives the container widths known
//! before taffy runs); resolves `var()` custom properties textually against
//! an inherited `vars` map; parses the resulting values; applies the small
//! fixed set of inherited properties from the parent; and lints
//! `container-type: inline-size` nodes for a content-independent width
//! (spec §7's load-time cycle lint, the thing that makes the two-solve tier
//! cap sound).
//!
//! A rule's `@container` condition targeting a container whose width isn't
//! in `widths` yet is skipped for *this* solve and sets
//! [`CascadeOutput::needs_tier2`] — the caller re-solves once, adds that
//! container's now-known width to `widths`, and calls [`compute`] again.

use std::collections::{HashMap, HashSet};

use crate::color::Rgb;
use crate::config::ColorConfig;
use crate::markup::{Node, NodeKind};

use super::parse::{
    DeclTarget, Declaration, Rule, StyleError, StyleSource, Stylesheet, parse_declaration_list,
};
use super::value::{
    Align, BorderStyle, BoxSizing, ColorSpec, ContainerType, Display, Edges, FlexDirection,
    FlexWrap, Justify, Length, LengthAuto, Overflow, Position, Property, TextAlign, Value,
    expand_shorthand, parse_value,
};

// ─── computed style types ────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutProps {
    pub display: Display,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: LengthAuto,
    pub justify_content: Justify,
    pub align_items: Align,
    pub align_self: Option<Align>,
    pub align_content: Align,
    pub row_gap: Length,
    pub column_gap: Length,
    pub width: LengthAuto,
    pub height: LengthAuto,
    pub min_width: LengthAuto,
    pub max_width: LengthAuto,
    pub min_height: LengthAuto,
    pub max_height: LengthAuto,
    pub padding: Edges<Length>,
    pub margin: Edges<LengthAuto>,
    pub border: Edges<u8>,
    pub position: Position,
    pub overflow: Overflow,
    pub box_sizing: BoxSizing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintProps {
    pub color: Option<Rgb>,
    pub background: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub text_align: TextAlign,
    pub ellipsis: bool,
    pub border_color: Option<Rgb>,
    pub border_style: BorderStyle,
}

#[derive(Clone, Debug)]
pub struct StyledNode {
    /// A clone of the source [`Node`] with `children` emptied — tree shape
    /// lives in `parent`/`children` below, not in `Node::children`.
    pub node: Node,
    /// Copied from [`Node::slot`] (spec §6 "Binding") — which
    /// `<widgets-auto>` slot this node was expanded from, if any.
    pub slot: Option<usize>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub layout: LayoutProps,
    pub paint: PaintProps,
    pub container_type: ContainerType,
    pub container_name: Option<String>,
    /// Custom properties visible at this node, keyed with their leading
    /// `--`. Values are fully resolved: `var()` substitution runs once, the
    /// moment each entry enters this map, against the entries already in
    /// scope (parent's `vars`, then this node's own entries in cascade
    /// order) — so an entry can never itself contain an unexpanded
    /// `var(...)`, and a name can only be referenced after it is defined.
    pub vars: HashMap<String, String>,
}

/// `nodes[0]` is the root; every other index's ancestors appear earlier
/// (pre-order).
#[derive(Debug)]
pub struct StyledTree {
    pub nodes: Vec<StyledNode>,
}

impl StyledTree {
    pub fn root(&self) -> &StyledNode {
        &self.nodes[0]
    }

    /// `path(idx)` is root … idx, inclusive.
    pub fn path(&self, idx: usize) -> Vec<usize> {
        let mut p = Vec::new();
        let mut cur = Some(idx);
        while let Some(i) = cur {
            p.push(i);
            cur = self.nodes[i].parent;
        }
        p.reverse();
        p
    }

    /// The nearest ancestor container of `idx`: the walk itself starts
    /// strictly above `idx` (a node's own `container-type` is never
    /// consulted when resolving its own query) and climbs to the root.
    /// Unnamed: the nearest strict ancestor declaring `container-type:
    /// inline-size`, or `Some(0)` if none is found — the root is implicitly
    /// a container. One consequence: for `idx == 0` (the root itself) the
    /// walk has no ancestors to climb, so an unnamed query immediately
    /// falls through to that same `Some(0)` — the one case where the
    /// result *is* `idx` itself, since the root is its own implicit
    /// container. Named: the nearest strict ancestor that also carries
    /// this `container-name`, or `None` if there is no such ancestor (a
    /// named query with no matching container never matches, and never
    /// needs tier 2).
    pub fn nearest_container(&self, idx: usize, name: Option<&str>) -> Option<usize> {
        nearest_container_ancestor(&self.nodes, self.nodes[idx].parent, name)
    }

    pub fn palette(&self, idx: usize) -> ColorConfig {
        ColorConfig::from_vars(&self.nodes[idx].vars)
    }
}

/// Widths known for query containers, by node index. Always contains the
/// root (key `0`).
pub type ContainerWidths = HashMap<usize, usize>;

#[derive(Debug)]
pub struct CascadeOutput {
    pub tree: StyledTree,
    pub needs_tier2: bool,
}

// ─── compute ────────────────────────────────────────────────────────────

/// Resolves `sheet` plus every inline `style=""` in `root`'s tree into one
/// [`StyledTree`], per spec §4's cascade. `defaults` are the config-derived
/// custom properties (`AppConfig::custom_defaults`), visible as the root's
/// starting `vars`. `widths` gives the container widths already known this
/// solve — see the module doc for the two-tier `@container` protocol.
pub fn compute(
    root: &Node,
    sheet: &Stylesheet,
    defaults: &[(String, String)],
    widths: &ContainerWidths,
) -> Result<CascadeOutput, StyleError> {
    let mut nodes = Vec::new();
    let mut path: Vec<&Node> = Vec::new();
    let mut needs_tier2 = false;
    build_node(
        root,
        None,
        sheet,
        defaults,
        widths,
        &mut nodes,
        &mut path,
        &mut needs_tier2,
    )?;
    Ok(CascadeOutput {
        tree: StyledTree { nodes },
        needs_tier2,
    })
}

/// The nearest ancestor container walking up from `start` (a node's
/// `parent`, so the node itself is never considered). Shared by the
/// in-progress cascade (where `nodes` doesn't yet hold the node being
/// built) and [`StyledTree::nearest_container`] once the tree is complete.
fn nearest_container_ancestor(
    nodes: &[StyledNode],
    start: Option<usize>,
    name: Option<&str>,
) -> Option<usize> {
    let mut cur = start;
    while let Some(i) = cur {
        let n = &nodes[i];
        let name_ok = match name {
            None => true,
            Some(nm) => n.container_name.as_deref() == Some(nm),
        };
        if n.container_type == ContainerType::InlineSize && name_ok {
            return Some(i);
        }
        cur = n.parent;
    }
    match name {
        None => Some(0),
        Some(_) => None,
    }
}

/// `weight = specificity + 1000` for a rule with a (matching) `@container`
/// condition, else `specificity` — used to sort rules that already passed
/// the container filter in [`build_node`].
fn weight(rule: &Rule) -> u32 {
    let specificity = rule.selector.specificity();
    match &rule.container {
        Some(_) => specificity + 1000,
        None => specificity,
    }
}

/// Builds the `LayoutProps`/`PaintProps` UA defaults for `kind` (spec §4
/// step 1): `<statusline>` is `flex-direction: column`; every other kind —
/// including `<row>`/`<box>` explicitly, and `<widget>`/`<text>`/
/// `<widgets-auto>` by the same "everything here is flexbox" default — is
/// `flex-direction: row`.
fn ua_layout_defaults(kind: NodeKind) -> LayoutProps {
    let (display, flex_direction) = match kind {
        NodeKind::Statusline => (Display::Flex, FlexDirection::Column),
        _ => (Display::Flex, FlexDirection::Row),
    };
    let zero = Length::Cells(0);
    let zero_auto = LengthAuto::Len(zero);
    LayoutProps {
        display,
        flex_direction,
        flex_wrap: FlexWrap::NoWrap,
        flex_grow: 0.0,
        flex_shrink: 1.0,
        flex_basis: LengthAuto::Auto,
        justify_content: Justify::Start,
        align_items: Align::Stretch,
        align_self: None,
        align_content: Align::Stretch,
        row_gap: zero,
        column_gap: zero,
        width: LengthAuto::Auto,
        height: LengthAuto::Auto,
        min_width: LengthAuto::Auto,
        max_width: LengthAuto::Auto,
        min_height: LengthAuto::Auto,
        max_height: LengthAuto::Auto,
        padding: Edges {
            top: zero,
            right: zero,
            bottom: zero,
            left: zero,
        },
        margin: Edges {
            top: zero_auto,
            right: zero_auto,
            bottom: zero_auto,
            left: zero_auto,
        },
        border: Edges {
            top: 0,
            right: 0,
            bottom: 0,
            left: 0,
        },
        position: Position::Relative,
        overflow: Overflow::Visible,
        box_sizing: BoxSizing::BorderBox,
    }
}

fn ua_paint_defaults() -> PaintProps {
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

fn color_spec_to_option(c: ColorSpec) -> Option<Rgb> {
    match c {
        ColorSpec::Rgb(rgb) => Some(rgb),
        ColorSpec::Transparent => None,
    }
}

/// Applies one already-parsed, already-`var()`-substituted `(Property,
/// Value)` pair to the node's layout/paint props, and records `prop` as
/// explicitly set (spec §4 step 5's inheritance check). Never called with
/// `Property::ContainerType`/`ContainerName` — [`apply_decl`] handles those
/// two separately, since they land on `StyledNode` fields outside both
/// structs.
///
/// Matches on `prop` alone (not `(prop, value)`), one arm per variant with
/// no wildcard — the same exhaustiveness precedent `Property::name()` sets
/// — so a `Property` variant added later fails to *compile* here instead of
/// silently falling through; each arm then destructures the `Value` it
/// expects with `let ... else { unreachable!() }`, since `parse_value`
/// guarantees the pairing.
fn apply_value(
    layout: &mut LayoutProps,
    paint: &mut PaintProps,
    explicit: &mut HashSet<Property>,
    prop: Property,
    value: Value,
) {
    explicit.insert(prop);
    match prop {
        Property::Display => {
            let Value::Display(d) = value else {
                unreachable!()
            };
            layout.display = d;
        }
        Property::FlexDirection => {
            let Value::FlexDirection(d) = value else {
                unreachable!()
            };
            layout.flex_direction = d;
        }
        Property::FlexWrap => {
            let Value::FlexWrap(w) = value else {
                unreachable!()
            };
            layout.flex_wrap = w;
        }
        Property::FlexGrow => {
            let Value::Number(n) = value else {
                unreachable!()
            };
            layout.flex_grow = n;
        }
        Property::FlexShrink => {
            let Value::Number(n) = value else {
                unreachable!()
            };
            layout.flex_shrink = n;
        }
        Property::FlexBasis => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.flex_basis = l;
        }
        Property::JustifyContent => {
            let Value::Justify(j) = value else {
                unreachable!()
            };
            layout.justify_content = j;
        }
        Property::AlignItems => {
            let Value::Align(a) = value else {
                unreachable!()
            };
            layout.align_items = a;
        }
        Property::AlignContent => {
            let Value::Align(a) = value else {
                unreachable!()
            };
            layout.align_content = a;
        }
        Property::AlignSelf => {
            let Value::AlignSelf(a) = value else {
                unreachable!()
            };
            layout.align_self = a;
        }
        Property::RowGap => {
            let Value::Length(l) = value else {
                unreachable!()
            };
            layout.row_gap = l;
        }
        Property::ColumnGap => {
            let Value::Length(l) = value else {
                unreachable!()
            };
            layout.column_gap = l;
        }
        Property::Width => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.width = l;
        }
        Property::Height => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.height = l;
        }
        Property::MinWidth => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.min_width = l;
        }
        Property::MaxWidth => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.max_width = l;
        }
        Property::MinHeight => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.min_height = l;
        }
        Property::MaxHeight => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.max_height = l;
        }
        Property::PaddingTop => {
            let Value::Length(l) = value else {
                unreachable!()
            };
            layout.padding.top = l;
        }
        Property::PaddingRight => {
            let Value::Length(l) = value else {
                unreachable!()
            };
            layout.padding.right = l;
        }
        Property::PaddingBottom => {
            let Value::Length(l) = value else {
                unreachable!()
            };
            layout.padding.bottom = l;
        }
        Property::PaddingLeft => {
            let Value::Length(l) = value else {
                unreachable!()
            };
            layout.padding.left = l;
        }
        Property::MarginTop => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.margin.top = l;
        }
        Property::MarginRight => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.margin.right = l;
        }
        Property::MarginBottom => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.margin.bottom = l;
        }
        Property::MarginLeft => {
            let Value::LengthAuto(l) = value else {
                unreachable!()
            };
            layout.margin.left = l;
        }
        Property::Position => {
            let Value::Position(p) = value else {
                unreachable!()
            };
            layout.position = p;
        }
        Property::Overflow => {
            let Value::Overflow(o) = value else {
                unreachable!()
            };
            layout.overflow = o;
        }
        Property::BoxSizing => {
            let Value::BoxSizing(b) = value else {
                unreachable!()
            };
            layout.box_sizing = b;
        }
        Property::Color => {
            let Value::Color(c) = value else {
                unreachable!()
            };
            paint.color = color_spec_to_option(c);
        }
        Property::BackgroundColor => {
            let Value::Color(c) = value else {
                unreachable!()
            };
            paint.background = color_spec_to_option(c);
        }
        Property::FontWeight => {
            let Value::Bool(b) = value else {
                unreachable!()
            };
            paint.bold = b;
        }
        Property::FontStyle => {
            let Value::Bool(b) = value else {
                unreachable!()
            };
            paint.italic = b;
        }
        Property::TextDecoration => {
            let Value::Bool(b) = value else {
                unreachable!()
            };
            paint.underline = b;
        }
        Property::TextAlign => {
            let Value::TextAlign(t) = value else {
                unreachable!()
            };
            paint.text_align = t;
        }
        Property::TextOverflow => {
            let Value::TextOverflowEllipsis(b) = value else {
                unreachable!()
            };
            paint.ellipsis = b;
        }
        Property::BorderTop => {
            let Value::BorderWidth(w) = value else {
                unreachable!()
            };
            layout.border.top = w;
        }
        Property::BorderRight => {
            let Value::BorderWidth(w) = value else {
                unreachable!()
            };
            layout.border.right = w;
        }
        Property::BorderBottom => {
            let Value::BorderWidth(w) = value else {
                unreachable!()
            };
            layout.border.bottom = w;
        }
        Property::BorderLeft => {
            let Value::BorderWidth(w) = value else {
                unreachable!()
            };
            layout.border.left = w;
        }
        Property::BorderColor => {
            let Value::Color(c) = value else {
                unreachable!()
            };
            paint.border_color = color_spec_to_option(c);
        }
        Property::BorderStyle => {
            let Value::BorderStyle(s) = value else {
                unreachable!()
            };
            paint.border_style = s;
        }
        Property::ContainerType | Property::ContainerName => {
            unreachable!("apply_decl handles these two before ever calling apply_value")
        }
    }
}

/// Applies one declaration — after `var()` substitution and
/// `parse_value`/`expand_shorthand` — to the node being built. Custom
/// property declarations are a no-op here; they were already folded into
/// `vars` in a separate pass before this one runs (spec §4 step 4).
#[allow(clippy::too_many_arguments)]
fn apply_decl(
    decl: &Declaration,
    source: StyleSource,
    vars: &HashMap<String, String>,
    layout: &mut LayoutProps,
    paint: &mut PaintProps,
    explicit: &mut HashSet<Property>,
    container_type: &mut ContainerType,
    container_type_source: &mut StyleSource,
    container_name: &mut Option<String>,
) -> Result<(), StyleError> {
    let target = match &decl.property {
        DeclTarget::Custom(_) => return Ok(()),
        other => other,
    };
    let mk_err = |message: String| StyleError {
        source,
        line: decl.line,
        col: decl.col,
        message,
    };
    let resolved = substitute_vars(&decl.raw, vars).map_err(mk_err)?;
    match target {
        DeclTarget::Prop(Property::ContainerType) => {
            let v = parse_value(Property::ContainerType, &resolved).map_err(mk_err)?;
            let Value::ContainerType(ct) = v else {
                unreachable!("parse_value(ContainerType, ..) always returns Value::ContainerType")
            };
            *container_type = ct;
            *container_type_source = source;
        }
        DeclTarget::Prop(Property::ContainerName) => {
            let v = parse_value(Property::ContainerName, &resolved).map_err(mk_err)?;
            let Value::Ident(name) = v else {
                unreachable!("parse_value(ContainerName, ..) always returns Value::Ident")
            };
            *container_name = Some(name);
        }
        DeclTarget::Prop(p) => {
            let v = parse_value(*p, &resolved).map_err(mk_err)?;
            apply_value(layout, paint, explicit, *p, v);
        }
        DeclTarget::Shorthand(sh) => {
            let pairs = expand_shorthand(*sh, &resolved).map_err(mk_err)?;
            for (p, v) in pairs {
                apply_value(layout, paint, explicit, p, v);
            }
        }
        DeclTarget::Custom(_) => unreachable!("returned above"),
    }
    Ok(())
}

/// Textually substitutes every `var(--x)`/`var(--x, fallback)` in `raw`
/// from `vars`, re-scanning the result for up to 8 levels (spec §4 step 4).
/// An unresolved name with no fallback, or an unterminated `var(`, errors
/// immediately; a value that still contains `var(` after 8 rounds — a
/// genuine cycle, or simply too deep — errors too.
fn substitute_vars(raw: &str, vars: &HashMap<String, String>) -> Result<String, String> {
    let mut current = raw.to_string();
    for _ in 0..8 {
        if find_var_call(&current, 0).is_none() {
            return Ok(current);
        }
        current = substitute_one_pass(&current, vars)?;
    }
    if find_var_call(&current, 0).is_some() {
        Err("cycle or too many levels of var() substitution".to_string())
    } else {
        Ok(current)
    }
}

/// True for a CSS identifier-continuation character — used only to tell a
/// real `var(` call boundary from a `var(` substring that's part of a
/// longer identifier (`notavar(--x)` is a function call named `notavar`,
/// not a `var()` reference with garbage in front of it).
fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// Finds the next `var(` in `input` starting at or after `from` whose
/// preceding character (if any) is not an identifier character — skipping
/// past any false match (e.g. the `var(` inside `notavar(`) to keep
/// looking.
fn find_var_call(input: &str, from: usize) -> Option<usize> {
    let mut search_from = from;
    loop {
        let rel = input[search_from..].find("var(")?;
        let start = search_from + rel;
        let boundary_ok = match input[..start].chars().next_back() {
            None => true,
            Some(c) => !is_ident_char(c),
        };
        if boundary_ok {
            return Some(start);
        }
        search_from = start + 1;
    }
}

/// One left-to-right textual replacement of every top-level `var(...)` call
/// in `input`. A call's argument list is split at its first depth-0 comma
/// (`split_top_level_comma`) so a fallback containing nested parens/commas
/// — including a nested `var(...)` — passes through untouched, to be
/// resolved on a later pass.
fn substitute_one_pass(input: &str, vars: &HashMap<String, String>) -> Result<String, String> {
    let mut out = String::new();
    let mut i = 0;
    while let Some(start) = find_var_call(input, i) {
        out.push_str(&input[i..start]);
        let args_start = start + 4;
        let mut depth = 1i32;
        let mut close_rel = None;
        for (offset, c) in input[args_start..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        close_rel = Some(offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close_rel = close_rel.ok_or_else(|| "unterminated var()".to_string())?;
        let args = &input[args_start..args_start + close_rel];
        let end = args_start + close_rel + 1;
        let (name_part, fallback_part) = split_top_level_comma(args);
        let name = name_part.trim();
        let replacement = match vars.get(name) {
            Some(v) => v.clone(),
            None => match fallback_part {
                Some(fb) => fb.trim().to_string(),
                None => return Err(format!("unresolved custom property {name}")),
            },
        };
        out.push_str(&replacement);
        i = end;
    }
    out.push_str(&input[i..]);
    Ok(out)
}

/// Resolves `raw` against `vars` (the entries already in scope) and inserts
/// it under `name` — the single point where a `--x` declaration's value
/// enters the map, so every stored entry is a plain literal (see the
/// `StyledNode::vars` doc). Errors, positioned at this declaration, if
/// `raw` references a name not yet in scope: a var can only reference a
/// name already defined, so this also makes a genuine cycle between two
/// custom properties impossible — whichever is inserted first fails as an
/// unresolved forward reference before the second ever gets defined.
fn insert_resolved_var(
    vars: &mut HashMap<String, String>,
    name: &str,
    raw: &str,
    source: StyleSource,
    line: u32,
    col: u32,
) -> Result<(), StyleError> {
    let resolved = substitute_vars(raw, vars).map_err(|message| StyleError {
        source,
        line,
        col,
        message,
    })?;
    vars.insert(name.to_string(), resolved);
    Ok(())
}

/// Splits a `var(...)` argument list at its first paren-depth-0 comma.
fn split_top_level_comma(args: &str) -> (&str, Option<&str>) {
    let mut depth = 0i32;
    for (idx, c) in args.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => return (&args[..idx], Some(&args[idx + 1..])),
            _ => {}
        }
    }
    (args, None)
}

/// Builds the `StyledNode` for `node` (spec §4's per-node cascade steps
/// 1–6) and pushes it into `nodes` before recursing into its children —
/// children need this node's index, `container_type` and computed `vars`
/// already present in `nodes` for their own `nearest_container`/var
/// inheritance to see. Returns the index this node was pushed at.
#[allow(clippy::too_many_arguments)]
fn build_node<'a>(
    node: &'a Node,
    parent: Option<usize>,
    sheet: &Stylesheet,
    defaults: &[(String, String)],
    widths: &ContainerWidths,
    nodes: &mut Vec<StyledNode>,
    path: &mut Vec<&'a Node>,
    needs_tier2: &mut bool,
) -> Result<usize, StyleError> {
    path.push(node);

    // Step 2: collect matching contributions, weighting @container rules.
    let mut contributions: Vec<&Rule> = Vec::new();
    for rule in &sheet.rules {
        if !rule.selector.matches(path) {
            continue;
        }
        match &rule.container {
            None => contributions.push(rule),
            Some(cond) => {
                match nearest_container_ancestor(nodes, parent, cond.name.as_deref()) {
                    None => {} // named container absent: skip silently, no tier2
                    Some(c) => match widths.get(&c) {
                        None => *needs_tier2 = true,
                        Some(&w) => {
                            if cond.cond.eval(w) {
                                contributions.push(rule);
                            }
                        }
                    },
                }
            }
        }
    }
    contributions.sort_by_cached_key(|r| (weight(r), r.order));

    let inline_decls = match &node.inline_style {
        Some(src) => parse_declaration_list(src, node.line, node.col)?,
        None => Vec::new(),
    };

    // Step 4: custom properties, fully resolved before any var() reads them.
    let mut vars = parent.map(|p| nodes[p].vars.clone()).unwrap_or_default();
    if parent.is_none() {
        for (k, v) in defaults {
            vars.insert(k.clone(), v.clone());
        }
    }
    for rule in &contributions {
        for decl in &rule.declarations {
            if let DeclTarget::Custom(name) = &decl.property {
                insert_resolved_var(
                    &mut vars,
                    name,
                    &decl.raw,
                    StyleSource::Stylesheet,
                    decl.line,
                    decl.col,
                )?;
            }
        }
    }
    for decl in &inline_decls {
        if let DeclTarget::Custom(name) = &decl.property {
            insert_resolved_var(
                &mut vars,
                name,
                &decl.raw,
                StyleSource::Inline,
                decl.line,
                decl.col,
            )?;
        }
    }

    // Steps 1 & 3: UA defaults, then apply declarations in cascade order.
    let mut layout = ua_layout_defaults(node.kind);
    let mut paint = ua_paint_defaults();
    let mut explicit: HashSet<Property> = HashSet::new();
    let mut container_type = ContainerType::Normal;
    let mut container_name: Option<String> = None;
    // Only meaningful once `container_type` has actually been set away from
    // its default by some declaration — which the lint below never fires
    // without.
    let mut container_type_source = StyleSource::Stylesheet;

    // Spec §6 "Binding": a widget-declared default (e.g. a plugin's
    // `min_width`) applies right after the UA defaults, below every
    // stylesheet rule and inline declaration that touches the same
    // property — so a stylesheet rule always beats it.
    for decl in &node.defaults {
        apply_decl(
            decl,
            StyleSource::Stylesheet,
            &vars,
            &mut layout,
            &mut paint,
            &mut explicit,
            &mut container_type,
            &mut container_type_source,
            &mut container_name,
        )?;
    }

    for rule in &contributions {
        for decl in &rule.declarations {
            apply_decl(
                decl,
                StyleSource::Stylesheet,
                &vars,
                &mut layout,
                &mut paint,
                &mut explicit,
                &mut container_type,
                &mut container_type_source,
                &mut container_name,
            )?;
        }
    }
    for decl in &inline_decls {
        apply_decl(
            decl,
            StyleSource::Inline,
            &vars,
            &mut layout,
            &mut paint,
            &mut explicit,
            &mut container_type,
            &mut container_type_source,
            &mut container_name,
        )?;
    }

    // Step 5: inheritance.
    if let Some(p) = parent {
        let parent_paint = &nodes[p].paint;
        if !explicit.contains(&Property::Color) {
            paint.color = parent_paint.color;
        }
        if !explicit.contains(&Property::FontWeight) {
            paint.bold = parent_paint.bold;
        }
        if !explicit.contains(&Property::FontStyle) {
            paint.italic = parent_paint.italic;
        }
        if !explicit.contains(&Property::TextDecoration) {
            paint.underline = parent_paint.underline;
        }
        if !explicit.contains(&Property::TextAlign) {
            paint.text_align = parent_paint.text_align;
        }
    }

    // Spec §3 "Collapses": a `template`/`renderable` widget whose comb
    // lookup missed this render collapses to `display: none` — unless a
    // stylesheet rule reserved space for it by setting `width` or
    // `min-width` explicitly. A missed widget carries no `node.defaults`
    // (Task 6 only pushes a `min_width` default on `Resolution::Found`), so
    // only a stylesheet rule can leave either property non-`Auto` here.
    if node.collapsed && layout.width == LengthAuto::Auto && layout.min_width == LengthAuto::Auto {
        layout.display = Display::None;
    }

    // Step 6: the load-time cycle lint.
    if container_type == ContainerType::InlineSize {
        let width_ok = matches!(layout.width, LengthAuto::Len(_))
            || (matches!(layout.flex_basis, LengthAuto::Len(_)) && layout.flex_grow == 0.0);
        if !width_ok {
            return Err(StyleError {
                source: container_type_source,
                line: node.line,
                col: node.col,
                message:
                    "container-type: inline-size requires a width that does not depend on content"
                        .to_string(),
            });
        }
    }

    // Field-by-field, not `node.clone()` — a deep clone would drag the
    // whole subtree along just to empty it back out again, which is O(n²)
    // over the full tree.
    let node_shallow = Node {
        kind: node.kind,
        id: node.id.clone(),
        classes: node.classes.clone(),
        src: node.src.clone(),
        inline_style: node.inline_style.clone(),
        text: node.text.clone(),
        children: Vec::new(),
        line: node.line,
        col: node.col,
        slot: node.slot,
        collapsed: node.collapsed,
        defaults: node.defaults.clone(),
    };
    // Unconditional: every node reaches this push exactly once, in preorder,
    // regardless of kind or `display`. `bind.rs`'s `Bound::misses` node
    // indices are computed by mimicking this exact walk before the cascade
    // ever runs — changing this to skip or reorder any node would silently
    // desync those indices from the ones assigned here.
    let idx = nodes.len();
    nodes.push(StyledNode {
        node: node_shallow,
        slot: node.slot,
        parent,
        children: Vec::new(),
        layout,
        paint,
        container_type,
        container_name,
        vars,
    });

    let mut child_indices = Vec::with_capacity(node.children.len());
    for child in &node.children {
        let cidx = build_node(
            child,
            Some(idx),
            sheet,
            defaults,
            widths,
            nodes,
            path,
            needs_tier2,
        )?;
        child_indices.push(cidx);
    }
    nodes[idx].children = child_indices;

    path.pop();
    Ok(idx)
}
