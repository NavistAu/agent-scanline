//! The stylesheet: qualified rules, `@container` blocks and declaration
//! lists, driven directly on `cssparser`'s tokenizer (spec §4). The
//! trait-based `StyleSheetParser` machinery is not used — it exists to
//! recover from malformed input, and this dialect wants to stop at the
//! first problem instead.
//!
//! **Positions.** `cssparser::SourceLocation::line` is 0-based; every
//! [`StyleError`] and [`Rule`]/[`Declaration`] position built from a
//! stylesheet position adds 1, all through the one conversion point
//! ([`line_of`]) — matching the 1-based convention `markup::MarkupError`
//! already uses. An inline `style="..."` attribute has no stylesheet
//! position of its own — every [`Declaration`] and [`StyleError`] parsed
//! from one instead carries the *owning element's* line/col, verbatim,
//! regardless of where inside the attribute string the actual problem is
//! ([`parse_declaration_list`]).

use cssparser::{
    Delimiter, ParseError, ParseErrorKind, Parser, ParserInput, SourceLocation, SourcePosition,
    Token,
};

use crate::style::value::{
    Property, PropertyClass, Shorthand, classify_property, expand_shorthand, parse_value,
};

use super::container::{self, ContainerCondition};
use super::select::{self, Selector};

// ─── errors ─────────────────────────────────────────────────────────────

/// Which file a [`StyleError`]'s position refers to: `style.css`, or an
/// inline `style=""` in `layout.html`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleSource {
    Stylesheet,
    Inline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleError {
    pub source: StyleSource,
    pub line: u32,
    pub col: u32,
    pub message: String,
}

impl std::fmt::Display for StyleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.message)
    }
}

impl std::error::Error for StyleError {}

/// The one place `cssparser`'s 0-based [`SourceLocation::line`] becomes
/// this module's 1-based line — every stylesheet position ([`err_at`],
/// [`PosMode::resolve`]'s `FromCss` arm, and [`parse_qualified_rule`]'s
/// `Rule::line`) routes through here so the convention can't drift between
/// call sites.
fn line_of(loc: SourceLocation) -> u32 {
    loc.line + 1
}

/// Builds a [`StyleError`] from a `cssparser` position (see [`line_of`]).
/// Always [`StyleSource::Stylesheet`] — selectors and `@container`
/// conditions never appear in an inline `style` attribute.
pub(super) fn err_at(loc: SourceLocation, message: impl Into<String>) -> StyleError {
    StyleError {
        source: StyleSource::Stylesheet,
        line: line_of(loc),
        col: loc.column,
        message: message.into(),
    }
}

/// Lifts a plain [`StyleError`] result into the `ParseError` shape
/// `parse_nested_block`/`parse_until_before` closures must return. The
/// `location` field is a placeholder that is never read back —
/// [`unwrap_parse_error`] only looks at `.kind`, since every error this
/// module produces already carries its own real, already-1-based position
/// inside the `StyleError` it wraps.
pub(super) fn lift<'i, T>(r: Result<T, StyleError>) -> Result<T, ParseError<'i, StyleError>> {
    r.map_err(|se| ParseError {
        kind: ParseErrorKind::Custom(se),
        location: SourceLocation { line: 0, column: 1 },
    })
}

/// The inverse of [`lift`], also converting a `cssparser`-native basic
/// error that escaped without ever becoming a [`StyleError`] (an unclosed
/// block, an unexpected token this grammar didn't name explicitly, ...).
pub(super) fn unwrap_parse_error(e: ParseError<'_, StyleError>) -> StyleError {
    match e.kind {
        ParseErrorKind::Custom(se) => se,
        ParseErrorKind::Basic(kind) => err_at(e.location, kind.to_string()),
    }
}

// ─── stylesheet types ─────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeclTarget {
    Prop(Property),
    Shorthand(Shorthand),
    /// The full custom-property name, including the leading `--` —
    /// `vars` maps, config defaults and `var()` lookups (Task 6) all use
    /// this same spelling.
    Custom(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub property: DeclTarget,
    pub raw: String,
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub selector: Selector,
    pub declarations: Vec<Declaration>,
    pub container: Option<ContainerCondition>,
    pub order: usize,
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
}

// ─── parse_stylesheet ───────────────────────────────────────────────────

pub fn parse_stylesheet(src: &str) -> Result<Stylesheet, StyleError> {
    let mut parser_input = ParserInput::new(src);
    let mut parser = Parser::new(&mut parser_input);
    let mut order = 0usize;
    let rules = parse_rule_list(&mut parser, &mut order, None)?;
    Ok(Stylesheet { rules })
}

/// Top-level rule list, also used for the content of one `@container`
/// block (`container` is `Some` there). Qualified rules and `@container`
/// at-rules are accepted; any other at-rule, or a nested `@container`, is
/// an error.
fn parse_rule_list<'i, 't>(
    input: &mut Parser<'i, 't>,
    order: &mut usize,
    container: Option<&ContainerCondition>,
) -> Result<Vec<Rule>, StyleError> {
    let mut rules = Vec::new();
    loop {
        input.skip_whitespace();
        if input.is_exhausted() {
            return Ok(rules);
        }
        let loc = input.current_source_location();
        let state = input.state();
        match input.next() {
            Ok(Token::AtKeyword(name)) => {
                let name = name.to_string();
                if name != "container" {
                    return Err(err_at(loc, format!("unsupported at-rule @{name}")));
                }
                if container.is_some() {
                    return Err(err_at(loc, "@container cannot be nested inside @container"));
                }
                let cond = input
                    .parse_until_before(Delimiter::CurlyBracketBlock, |input| {
                        lift(container::parse_container_prelude(input))
                    })
                    .map_err(unwrap_parse_error)?;
                input
                    .expect_curly_bracket_block()
                    .map_err(|e| err_at(e.location, e.kind.to_string()))?;
                let inner = input
                    .parse_nested_block(|input| lift(parse_rule_list(input, order, Some(&cond))))
                    .map_err(unwrap_parse_error)?;
                rules.extend(inner);
            }
            Ok(_) => {
                input.reset(&state);
                if container.is_some() && looks_like_declaration(input) {
                    return Err(err_at(
                        loc,
                        "a declaration cannot appear directly inside @container; wrap it in a rule",
                    ));
                }
                parse_qualified_rule(input, &mut rules, order, container)?;
            }
            // Unreachable in practice: the `is_exhausted()` guard above
            // already established there is a token to read, and nothing
            // between there and here consumes input. Kept because `next()`
            // is fallible by type, not because this path can actually run.
            Err(_) => return Ok(rules),
        }
    }
}

/// Peeks (without consuming) whether the upcoming tokens look like
/// `<ident> :` — the shape of a bare declaration, which `@container` only
/// allows wrapped in a rule.
fn looks_like_declaration<'i, 't>(input: &mut Parser<'i, 't>) -> bool {
    let state = input.state();
    let is_decl = (|| -> bool {
        if !matches!(input.next(), Ok(Token::Ident(_))) {
            return false;
        }
        matches!(input.next(), Ok(Token::Colon))
    })();
    input.reset(&state);
    is_decl
}

fn parse_qualified_rule<'i, 't>(
    input: &mut Parser<'i, 't>,
    rules: &mut Vec<Rule>,
    order: &mut usize,
    container: Option<&ContainerCondition>,
) -> Result<(), StyleError> {
    let rule_loc = input.current_source_location();
    let selectors = input
        .parse_until_before(Delimiter::CurlyBracketBlock, |input| {
            lift(select::parse_selector_list(input))
        })
        .map_err(unwrap_parse_error)?;
    input
        .expect_curly_bracket_block()
        .map_err(|e| err_at(e.location, e.kind.to_string()))?;
    let declarations = input
        .parse_nested_block(|input| lift(parse_decl_list(input, &PosMode::FromCss)))
        .map_err(unwrap_parse_error)?;

    let this_order = *order;
    *order += 1;
    for selector in selectors {
        rules.push(Rule {
            selector,
            declarations: declarations.clone(),
            container: container.cloned(),
            order: this_order,
            line: line_of(rule_loc),
            col: rule_loc.column,
        });
    }
    Ok(())
}

// ─── declarations ─────────────────────────────────────────────────────────

/// Where a [`Declaration`]'s position comes from: a real `cssparser`
/// position inside `style.css`, or the fixed position of the element that
/// owns an inline `style=""` attribute.
enum PosMode {
    FromCss,
    Fixed(u32, u32),
}

impl PosMode {
    fn resolve(&self, loc: SourceLocation) -> (u32, u32) {
        match self {
            PosMode::FromCss => (line_of(loc), loc.column),
            PosMode::Fixed(line, col) => (*line, *col),
        }
    }

    fn source(&self) -> StyleSource {
        match self {
            PosMode::FromCss => StyleSource::Stylesheet,
            PosMode::Fixed(..) => StyleSource::Inline,
        }
    }
}

fn decl_err(pos: &PosMode, loc: SourceLocation, message: impl Into<String>) -> StyleError {
    let (line, col) = pos.resolve(loc);
    StyleError {
        source: pos.source(),
        line,
        col,
        message: message.into(),
    }
}

/// `(name: value ;)*` up to end of input, skipping stray semicolons
/// between declarations. Shared by a stylesheet rule body (`pos ==
/// FromCss`) and [`parse_declaration_list`] (`pos == Fixed`).
fn parse_decl_list<'i, 't>(
    input: &mut Parser<'i, 't>,
    pos: &PosMode,
) -> Result<Vec<Declaration>, StyleError> {
    let mut decls = Vec::new();
    loop {
        skip_stray_semicolons(input);
        if input.is_exhausted() {
            return Ok(decls);
        }
        decls.push(parse_one_declaration(input, pos)?);
    }
}

fn skip_stray_semicolons<'i, 't>(input: &mut Parser<'i, 't>) {
    loop {
        input.skip_whitespace();
        let state = input.state();
        match input.next() {
            Ok(Token::Semicolon) => {}
            _ => {
                input.reset(&state);
                return;
            }
        }
    }
}

fn parse_one_declaration<'i, 't>(
    input: &mut Parser<'i, 't>,
    pos: &PosMode,
) -> Result<Declaration, StyleError> {
    let name_loc = input.current_source_location();
    let name = match input.next() {
        Ok(Token::Ident(name)) => name.to_string(),
        Ok(other) => {
            return Err(decl_err(
                pos,
                name_loc,
                format!("expected a property name, found {other:?}"),
            ));
        }
        Err(_) => return Err(decl_err(pos, name_loc, "expected a property name")),
    };
    input.skip_whitespace();
    input
        .expect_colon()
        .map_err(|e| decl_err(pos, name_loc, e.kind.to_string()))?;
    input.skip_whitespace();

    let value_start = input.position();
    let mut important_loc = None;
    let mut value_end = None;
    input
        .parse_until_before(Delimiter::Semicolon, |input| {
            scan_value(input, &mut important_loc, &mut value_end)
        })
        .map_err(unwrap_parse_error)?;
    let raw = input
        .slice(value_start..value_end.unwrap_or(value_start))
        .trim()
        .to_string();

    if let Some(bang_loc) = important_loc {
        return Err(decl_err(pos, bang_loc, "!important is not supported"));
    }

    let (line, col) = pos.resolve(name_loc);

    if name.starts_with("--") {
        return Ok(Declaration {
            property: DeclTarget::Custom(name),
            raw,
            line,
            col,
        });
    }

    // `var(` is matched case-sensitively, like every other keyword in this
    // dialect (`style::value`'s module doc: matching is deliberately
    // case-sensitive throughout) — `VAR(` here is not a var() reference,
    // it's a typo, and gets validated (and rejected) like any other value.
    let target = match classify_property(&name) {
        PropertyClass::Supported(p) => {
            if !raw.contains("var(") {
                parse_value(p, &raw).map_err(|msg| decl_err(pos, name_loc, msg))?;
            }
            DeclTarget::Prop(p)
        }
        PropertyClass::Shorthand(sh) => {
            if !raw.contains("var(") {
                expand_shorthand(sh, &raw).map_err(|msg| decl_err(pos, name_loc, msg))?;
            }
            DeclTarget::Shorthand(sh)
        }
        PropertyClass::Rejected(reason) => return Err(decl_err(pos, name_loc, reason)),
        PropertyClass::Unknown => {
            return Err(decl_err(
                pos,
                name_loc,
                format!("unknown property \"{name}\""),
            ));
        }
    };
    Ok(Declaration {
        property: target,
        raw,
        line,
        col,
    })
}

/// Drains a declaration's value tokens (already delimited to the next
/// top-level `;` or end of block), recording:
///
/// - the position of a `!` that turns out to start `!important`;
/// - in `value_end`, the position right after the last non-whitespace,
///   non-comment token seen — so a *trailing* comment (`color: red /* x
///   */`) never leaks into `raw` (the caller slices `value_start..value_end`,
///   not all the way to the delimiter). A comment *inside* the value
///   (`border: 1 /* c */ 2`) is not caught by this: `raw` is one
///   contiguous source slice, not a token-by-token reconstruction, so the
///   comment's bytes still sit between the two real tokens it separates.
fn scan_value<'i, 't>(
    input: &mut Parser<'i, 't>,
    important_loc: &mut Option<SourceLocation>,
    value_end: &mut Option<SourcePosition>,
) -> Result<(), ParseError<'i, StyleError>> {
    loop {
        let bang_loc = input.current_source_location();
        match input.next_including_whitespace_and_comments() {
            Ok(Token::WhiteSpace(_)) | Ok(Token::Comment(_)) => {}
            Ok(
                Token::Function(_)
                | Token::ParenthesisBlock
                | Token::SquareBracketBlock
                | Token::CurlyBracketBlock,
            ) => {
                // `next*` silently skips a block's interior on the call
                // *after* the one returning its opening token (see that
                // method's doc), so `position()` taken right here would
                // land just inside `var(` rather than after the whole
                // `var(--pad)` run. Drain the block ourselves so the
                // position recorded below is the real end.
                input.parse_nested_block(|input| {
                    while input.next_including_whitespace_and_comments().is_ok() {}
                    Ok(())
                })?;
                *value_end = Some(input.position());
            }
            Ok(Token::Delim('!')) => {
                if input
                    .try_parse(|input| input.expect_ident_matching("important"))
                    .is_ok()
                {
                    *important_loc = Some(bang_loc);
                }
                *value_end = Some(input.position());
            }
            Ok(_) => *value_end = Some(input.position()),
            Err(_) => return Ok(()),
        }
    }
}

/// Parses an inline `style="..."` attribute's declaration list. Every
/// resulting [`Declaration`] and [`StyleError`] carries `(line, col)`
/// verbatim — the owning element's position, not a position within the
/// attribute string.
pub fn parse_declaration_list(
    src: &str,
    line: u32,
    col: u32,
) -> Result<Vec<Declaration>, StyleError> {
    let mut parser_input = ParserInput::new(src);
    let mut parser = Parser::new(&mut parser_input);
    parse_decl_list(&mut parser, &PosMode::Fixed(line, col))
}
