//! The HTML dialect for `layout.html` — five whitelisted tags, parsed
//! XML-strict via `roxmltree` (spec §4).
//!
//! HTML5's parser is specified never to fail, so a typo in a hand-authored
//! layout file would silently produce a different tree instead of a load
//! error. Strictness is the point: every tag must be closed, unknown tags
//! and attributes are load errors rather than being ignored, and text is
//! content only inside `<text>` (a stray character elsewhere in the tree is
//! also an error, so indentation whitespace is the only thing that gets a
//! free pass). [`parse_layout`] turns a `layout.html` source string into a
//! [`Node`] tree or a single [`MarkupError`] carrying the 1-based line/col
//! of the first problem found — the same position convention every
//! load-time error type in this codebase uses (`render::LoadError`, Task 9,
//! prepends the `layout.html:` file prefix; this module never does).
//!
//! A namespaced tag or attribute (`<a:row>`) is always unknown: the five-tag
//! dialect has no namespaces of its own, so any prefix is foreign syntax.
//! Tags and attributes are named oppositely in the resulting message, and
//! each choice is deliberate:
//!
//! - A namespaced **tag**'s message reports its local name only —
//!   `unknown tag <row>`, not `unknown tag <a:row>` — since the qualified
//!   spelling doesn't appear anywhere else in the dialect's vocabulary and
//!   would be a needless extra shape for callers to match on. Where the
//!   local name alone could misread as a match (a namespaced `<statusline>`
//!   at the root, or a namespaced tag that happens to share a name with one
//!   of the five), the message additionally names the namespace URI so it
//!   isn't self-contradictory.
//! - A namespaced **attribute**'s message reports the qualified spelling as
//!   written (`xml:id`, `a:src`) — the opposite choice — because an
//!   attribute's local name can collide with a real member of the
//!   whitelist (`xml:id` is not `id`; the `xml:` prefix needs no
//!   declaration and is easy to write by accident), and reporting just
//!   `"id"` would misrepresent what the user actually wrote.
//!
//! Positions follow the byte range of whichever token misbehaved — an
//! attribute error points at that attribute, not at its host element — so a
//! multi-line tag never blames the wrong line.

use std::collections::HashSet;
use std::fmt;
use std::ops::Range;

use crate::style::parse::Declaration;

// ─── NodeKind ────────────────────────────────────────────────────────────

/// The five tags of the layout dialect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Statusline,
    Row,
    Box,
    Widget,
    Text,
}

impl NodeKind {
    /// The tag spelling, without angle brackets.
    pub fn tag(&self) -> &'static str {
        match self {
            NodeKind::Statusline => "statusline",
            NodeKind::Row => "row",
            NodeKind::Box => "box",
            NodeKind::Widget => "widget",
            NodeKind::Text => "text",
        }
    }

    /// Maps a local (un-namespaced) tag name to its `NodeKind`, or `None`
    /// if it isn't one of the five.
    pub fn from_tag(s: &str) -> Option<NodeKind> {
        match s {
            "statusline" => Some(NodeKind::Statusline),
            "row" => Some(NodeKind::Row),
            "box" => Some(NodeKind::Box),
            "widget" => Some(NodeKind::Widget),
            "text" => Some(NodeKind::Text),
            _ => None,
        }
    }

    /// True for the one void element, which must have no children at all
    /// (not even whitespace-only text is required to be tolerated below —
    /// see `check_no_children`).
    fn is_void(&self) -> bool {
        matches!(self, NodeKind::Widget)
    }
}

// ─── Node ────────────────────────────────────────────────────────────────

/// One element of the parsed layout tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: NodeKind,
    pub id: Option<String>,
    pub classes: Vec<String>,
    /// The comb key. `Widget` only; `None` everywhere else.
    pub src: Option<String>,
    /// The raw `style="..."` declaration list, unparsed — the cascade
    /// (a later task) parses it.
    pub inline_style: Option<String>,
    /// `Text` only: the concatenation of all of this node's text children,
    /// verbatim. `None` on every other kind; `Some("")` for an empty
    /// `<text></text>`.
    pub text: Option<String>,
    pub children: Vec<Node>,
    pub line: u32,
    pub col: u32,
    /// Plan 2's widget binder (Task 6): the index into `Bound::widgets`
    /// (`bind::bind`) this node resolved to, or `None` for a node with no
    /// resolved widget. The parser always leaves this `None`.
    pub slot: Option<usize>,
    /// Plan 2's widget binder (Task 6): true for a `template`/`renderable`
    /// widget node whose comb lookup missed this render (spec §3
    /// "Collapses"). The parser always leaves this `false`.
    pub collapsed: bool,
    /// Plan 2's widget binder (Task 6): plugin-declared style defaults
    /// (e.g. `min_width`) applied below every stylesheet rule (spec §6
    /// "Binding"). The parser always leaves this empty.
    pub defaults: Vec<Declaration>,
}

// ─── MarkupError ─────────────────────────────────────────────────────────

/// A single load-time error, positioned at the 1-based line/col of the
/// offending token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkupError {
    pub line: u32,
    pub col: u32,
    pub message: String,
}

impl fmt::Display for MarkupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.message)
    }
}

impl std::error::Error for MarkupError {}

// ─── parse_layout ────────────────────────────────────────────────────────

/// Parses a `layout.html` source string into a [`Node`] tree.
///
/// Fails on the first problem found, walking the tree in document order:
/// a malformed-XML error from `roxmltree` itself, then (checked on the root
/// element only) a root tag other than `<statusline>`, then — recursively,
/// depth-first — unknown tags, unknown or misused attributes, duplicate
/// `id`s, disallowed children, and stray text.
pub fn parse_layout(src: &str) -> Result<Node, MarkupError> {
    let doc = roxmltree::Document::parse(src).map_err(|e| {
        let pos = e.pos();
        MarkupError {
            line: pos.row,
            col: pos.col,
            message: e.to_string(),
        }
    })?;

    let root = doc.root_element();
    let tag = root.tag_name();
    if tag.namespace().is_some() || tag.name() != NodeKind::Statusline.tag() {
        return Err(error_at(
            &doc,
            root,
            format!(
                "root element must be <statusline>, found <{}>{}",
                tag.name(),
                namespace_suffix(tag.namespace())
            ),
        ));
    }

    let mut seen_ids = HashSet::new();
    build_node(&doc, root, NodeKind::Statusline, &mut seen_ids)
}

// ─── internals ───────────────────────────────────────────────────────────

/// Builds a [`MarkupError`] positioned at the start of `range` — the one
/// call site of `Document::text_pos_at` in this module.
fn error_at_range(doc: &roxmltree::Document, range: Range<usize>, message: String) -> MarkupError {
    let pos = doc.text_pos_at(range.start);
    MarkupError {
        line: pos.row,
        col: pos.col,
        message,
    }
}

/// Thin wrapper: positions the error at `node`'s own range.
fn error_at(doc: &roxmltree::Document, node: roxmltree::Node, message: String) -> MarkupError {
    error_at_range(doc, node.range(), message)
}

/// `" in namespace \"URI\""`, or `""` when `ns` is `None` — the suffix that
/// keeps a namespaced tag's message from reporting a local name that reads
/// as a match when it isn't one (see the module doc).
fn namespace_suffix(ns: Option<&str>) -> String {
    match ns {
        Some(uri) => format!(" in namespace \"{}\"", uri),
        None => String::new(),
    }
}

/// Resolves an element's local tag name to a [`NodeKind`], or an
/// `unknown tag <X>` error. A namespaced tag is always unknown, reported
/// under its local name plus the namespace URI.
///
/// `<widgets-auto>` gets its own message rather than falling into the
/// generic "unknown tag" case: it was a real tag before the
/// comb-model-correction plan's plugin-subsystem decommission (Task 2)
/// removed plugin discovery out from under it, and a user's ejected layout
/// may still have one — silently ignoring it would hide *why* the plugin
/// widgets it used to place stopped appearing.
fn resolve_kind(doc: &roxmltree::Document, node: roxmltree::Node) -> Result<NodeKind, MarkupError> {
    let tag = node.tag_name();
    if tag.namespace().is_none() && tag.name() == "widgets-auto" {
        return Err(error_at(
            doc,
            node,
            "widgets-auto was removed; place widgets by name — see README's plugin section"
                .to_string(),
        ));
    }
    match NodeKind::from_tag(tag.name()) {
        Some(kind) if tag.namespace().is_none() => Ok(kind),
        _ => Err(error_at(
            doc,
            node,
            format!(
                "unknown tag <{}>{}",
                tag.name(),
                namespace_suffix(tag.namespace())
            ),
        )),
    }
}

/// The four whitelisted attributes, collected off one element.
struct Attrs {
    id: Option<String>,
    classes: Vec<String>,
    src: Option<String>,
    inline_style: Option<String>,
}

/// Parses `id`/`class`/`src`/`style` off `node`'s attributes, enforcing the
/// whitelist and the `src` presence rule for `kind`. Registers `id` in
/// `seen_ids`, erroring on a duplicate.
fn parse_attrs(
    doc: &roxmltree::Document,
    node: roxmltree::Node,
    kind: NodeKind,
    seen_ids: &mut HashSet<String>,
) -> Result<Attrs, MarkupError> {
    let mut id = None;
    let mut id_range = None;
    let mut classes = Vec::new();
    let mut src = None;
    let mut src_range = None;
    let mut inline_style = None;

    for attr in node.attributes() {
        if attr.namespace().is_some() {
            // Qualified spelling as written — see the module doc for why
            // attributes, unlike tags, are named this way.
            let qualified = &doc.input_text()[attr.range_qname()];
            return Err(error_at_range(
                doc,
                attr.range(),
                format!("unknown attribute \"{}\" on <{}>", qualified, kind.tag()),
            ));
        }
        match attr.name() {
            "id" => {
                id = Some(attr.value().to_string());
                id_range = Some(attr.range());
            }
            "class" => {
                classes = attr
                    .value()
                    .split_ascii_whitespace()
                    .map(str::to_string)
                    .collect()
            }
            "src" => {
                src = Some(attr.value().to_string());
                src_range = Some(attr.range());
            }
            "style" => inline_style = Some(attr.value().to_string()),
            other => {
                return Err(error_at_range(
                    doc,
                    attr.range(),
                    format!("unknown attribute \"{}\" on <{}>", other, kind.tag()),
                ));
            }
        }
    }

    match kind {
        NodeKind::Widget if src.is_none() => {
            return Err(error_at(
                doc,
                node,
                "src is required on <widget>".to_string(),
            ));
        }
        NodeKind::Widget => {}
        _ if src.is_some() => {
            return Err(error_at_range(
                doc,
                src_range.expect("src_range is set whenever src is Some"),
                format!("src is not allowed on <{}>", kind.tag()),
            ));
        }
        _ => {}
    }

    if let Some(ref id_val) = id
        && !seen_ids.insert(id_val.clone())
    {
        return Err(error_at_range(
            doc,
            id_range.expect("id_range is set whenever id is Some"),
            format!("duplicate id \"{}\"", id_val),
        ));
    }

    Ok(Attrs {
        id,
        classes,
        src,
        inline_style,
    })
}

/// Builds one [`Node`], given its already-resolved `kind`, then recurses
/// into its children per the rules for that kind.
fn build_node(
    doc: &roxmltree::Document,
    element: roxmltree::Node,
    kind: NodeKind,
    seen_ids: &mut HashSet<String>,
) -> Result<Node, MarkupError> {
    let pos = doc.text_pos_at(element.range().start);
    let attrs = parse_attrs(doc, element, kind, seen_ids)?;

    let (text, children) = if kind == NodeKind::Text {
        (Some(collect_text(doc, element)?), Vec::new())
    } else if kind.is_void() {
        check_no_children(doc, element, kind)?;
        (None, Vec::new())
    } else {
        (None, collect_structural_children(doc, element, seen_ids)?)
    };

    Ok(Node {
        kind,
        id: attrs.id,
        classes: attrs.classes,
        src: attrs.src,
        inline_style: attrs.inline_style,
        text,
        children,
        line: pos.row,
        col: pos.col,
        slot: None,
        collapsed: false,
        defaults: Vec::new(),
    })
}

/// `<text>` content: the concatenation of all text children, verbatim.
/// Comment children are skipped; any element or processing-instruction
/// child is an error.
fn collect_text(
    doc: &roxmltree::Document,
    element: roxmltree::Node,
) -> Result<String, MarkupError> {
    let mut out = String::new();
    for child in element.children() {
        if child.is_element() {
            return Err(error_at(
                doc,
                child,
                "<text> cannot contain elements".to_string(),
            ));
        }
        if child.is_pi() {
            return Err(error_at(
                doc,
                child,
                "processing instructions are not allowed".to_string(),
            ));
        }
        if child.is_comment() {
            continue;
        }
        if let Some(t) = child.text() {
            out.push_str(t);
        }
    }
    Ok(out)
}

/// `<widget>` must have no children: no elements, and no non-whitespace
/// text. Whitespace-only text and comments are tolerated (same free pass
/// structural tags give indentation).
fn check_no_children(
    doc: &roxmltree::Document,
    element: roxmltree::Node,
    kind: NodeKind,
) -> Result<(), MarkupError> {
    for child in element.children() {
        if child.is_element() {
            return Err(error_at(
                doc,
                child,
                format!("<{}> cannot have children", kind.tag()),
            ));
        }
        if child.is_pi() {
            return Err(error_at(
                doc,
                child,
                "processing instructions are not allowed".to_string(),
            ));
        }
        if child.is_comment() {
            continue;
        }
        if let Some(t) = child.text()
            && !t.trim().is_empty()
        {
            return Err(error_at(
                doc,
                child,
                "text is only allowed inside <text>".to_string(),
            ));
        }
    }
    Ok(())
}

/// Children of `<statusline>`/`<row>`/`<box>`: known-tag elements recurse;
/// whitespace-only text and comments are ignored (indentation); anything
/// else — non-whitespace text or a processing instruction — is an error.
fn collect_structural_children(
    doc: &roxmltree::Document,
    element: roxmltree::Node,
    seen_ids: &mut HashSet<String>,
) -> Result<Vec<Node>, MarkupError> {
    let mut children = Vec::new();
    for child in element.children() {
        if child.is_element() {
            let kind = resolve_kind(doc, child)?;
            children.push(build_node(doc, child, kind, seen_ids)?);
            continue;
        }
        if child.is_pi() {
            return Err(error_at(
                doc,
                child,
                "processing instructions are not allowed".to_string(),
            ));
        }
        if child.is_comment() {
            continue;
        }
        if let Some(t) = child.text()
            && !t.trim().is_empty()
        {
            return Err(error_at(
                doc,
                child,
                "text is only allowed inside <text>".to_string(),
            ));
        }
    }
    Ok(children)
}
