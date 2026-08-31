//! The HTML dialect for `layout.html` — six whitelisted tags, parsed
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
//! A namespaced tag or attribute (`<a:row>`) is always unknown: the six-tag
//! dialect has no namespaces of its own, so any prefix is foreign syntax.
//! The error message for a namespaced tag reports its local name rather
//! than the qualified spelling — `unknown tag <row>`, not `unknown tag
//! <a:row>` — since the qualified form doesn't appear anywhere else in the
//! dialect's vocabulary and would be a needless extra shape for callers to
//! match on.

use std::collections::HashSet;
use std::fmt;

// ─── NodeKind ────────────────────────────────────────────────────────────

/// The six tags of the layout dialect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Statusline,
    Row,
    Box,
    Widget,
    Text,
    WidgetsAuto,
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
            NodeKind::WidgetsAuto => "widgets-auto",
        }
    }

    /// Maps a local (un-namespaced) tag name to its `NodeKind`, or `None`
    /// if it isn't one of the six.
    pub fn from_tag(s: &str) -> Option<NodeKind> {
        match s {
            "statusline" => Some(NodeKind::Statusline),
            "row" => Some(NodeKind::Row),
            "box" => Some(NodeKind::Box),
            "widget" => Some(NodeKind::Widget),
            "text" => Some(NodeKind::Text),
            "widgets-auto" => Some(NodeKind::WidgetsAuto),
            _ => None,
        }
    }

    /// True for the two void elements, which must have no children at all
    /// (not even whitespace-only text is required to be tolerated below —
    /// see `check_no_children`).
    fn is_void(&self) -> bool {
        matches!(self, NodeKind::Widget | NodeKind::WidgetsAuto)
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
            format!("root element must be <statusline>, found <{}>", tag.name()),
        ));
    }

    let mut seen_ids = HashSet::new();
    build_node(&doc, root, NodeKind::Statusline, &mut seen_ids)
}

// ─── internals ───────────────────────────────────────────────────────────

/// Builds a [`MarkupError`] positioned at `node`'s start.
fn error_at(doc: &roxmltree::Document, node: roxmltree::Node, message: String) -> MarkupError {
    let pos = doc.text_pos_at(node.range().start);
    MarkupError {
        line: pos.row,
        col: pos.col,
        message,
    }
}

/// Resolves an element's local tag name to a [`NodeKind`], or an
/// `unknown tag <X>` error. A namespaced tag is always unknown, reported
/// under its local name.
fn resolve_kind(doc: &roxmltree::Document, node: roxmltree::Node) -> Result<NodeKind, MarkupError> {
    let tag = node.tag_name();
    match NodeKind::from_tag(tag.name()) {
        Some(kind) if tag.namespace().is_none() => Ok(kind),
        _ => Err(error_at(doc, node, format!("unknown tag <{}>", tag.name()))),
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
    let mut classes = Vec::new();
    let mut src = None;
    let mut inline_style = None;

    for attr in node.attributes() {
        match attr.name() {
            "id" => id = Some(attr.value().to_string()),
            "class" => {
                classes = attr
                    .value()
                    .split_ascii_whitespace()
                    .map(str::to_string)
                    .collect()
            }
            "src" => src = Some(attr.value().to_string()),
            "style" => inline_style = Some(attr.value().to_string()),
            other => {
                return Err(error_at(
                    doc,
                    node,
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
            return Err(error_at(
                doc,
                node,
                format!("src is not allowed on <{}>", kind.tag()),
            ));
        }
        _ => {}
    }

    if let Some(ref id_val) = id
        && !seen_ids.insert(id_val.clone())
    {
        return Err(error_at(doc, node, format!("duplicate id \"{}\"", id_val)));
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

/// `<widget>`/`<widgets-auto>` must have no children: no elements, and no
/// non-whitespace text. Whitespace-only text and comments are tolerated
/// (same free pass structural tags give indentation).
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
