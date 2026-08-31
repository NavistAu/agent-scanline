//! Selectors: tag/id/class compounds joined by descendant or child
//! combinators, plus the `:root` selector (spec §4). No pseudo-classes, no
//! `*`, no attribute or sibling selectors — any of those is a load error
//! naming the construct.
//!
//! [`Selector::matches`] walks a selector right-to-left against a
//! candidate node's ancestor path (`path[0]` the tree root, `path.last()`
//! the candidate), backtracking over `Combinator::Descendant` the way the
//! classic CSS matching algorithm does; `Combinator::Child` steps exactly
//! one ancestor with no backtracking.

use cssparser::{Parser, Token};

use crate::markup::{Node, NodeKind};

use super::parse::{StyleError, err_at};

// ─── types ──────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compound {
    pub tag: Option<NodeKind>,
    pub ids: Vec<String>,
    pub classes: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
}

/// `root == true` is `:root` — the only selector that matches the tree
/// root (spec §4) — and always carries empty `parts`/`combinators`;
/// `:root` combined with anything else (`:root .x`) is rejected at parse
/// time rather than given a combined-selector meaning the plan doesn't
/// define.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selector {
    pub root: bool,
    pub parts: Vec<Compound>,
    pub combinators: Vec<Combinator>,
}

impl Selector {
    /// `100·ids + 10·classes + 1·tags`, summed over every compound;
    /// `:root` counts 10 (spec §4's cascade rules).
    pub fn specificity(&self) -> u32 {
        if self.root {
            return 10;
        }
        self.parts
            .iter()
            .map(|c| {
                100 * c.ids.len() as u32 + 10 * c.classes.len() as u32 + u32::from(c.tag.is_some())
            })
            .sum()
    }

    /// `path[0]` is the tree root, `path.last()` the candidate node being
    /// tested. `:root` matches only the root itself (`path.len() == 1`).
    ///
    /// The backtracking search in `matches_from` is exponential in
    /// compounds × depth in the worst case; it is safe here only because
    /// this dialect's layout trees run a handful of levels deep and its
    /// selectors a handful of compounds — do not reuse this matcher for a
    /// larger or attacker-controlled tree/selector shape.
    pub fn matches(&self, path: &[&Node]) -> bool {
        if self.root {
            return path.len() == 1;
        }
        if self.parts.is_empty() || path.is_empty() {
            return false;
        }
        self.matches_from(path, self.parts.len() - 1, path.len() - 1)
    }

    fn matches_from(&self, path: &[&Node], part_idx: usize, path_idx: usize) -> bool {
        if !compound_matches(&self.parts[part_idx], path[path_idx]) {
            return false;
        }
        if part_idx == 0 {
            return true;
        }
        match self.combinators[part_idx - 1] {
            Combinator::Child => {
                path_idx > 0 && self.matches_from(path, part_idx - 1, path_idx - 1)
            }
            Combinator::Descendant => (0..path_idx)
                .rev()
                .any(|i| self.matches_from(path, part_idx - 1, i)),
        }
    }
}

fn compound_matches(compound: &Compound, node: &Node) -> bool {
    if let Some(tag) = compound.tag
        && node.kind != tag
    {
        return false;
    }
    if !compound
        .ids
        .iter()
        .all(|id| node.id.as_deref() == Some(id.as_str()))
    {
        return false;
    }
    compound
        .classes
        .iter()
        .all(|class| node.classes.iter().any(|nc| nc == class))
}

// ─── parsing ──────────────────────────────────────────────────────────────

/// `<selector-list> = <selector> (',' <selector>)*`. Driven on tokens
/// already delimited to end just before the rule's `{` (the caller uses
/// `parse_until_before(Delimiter::CurlyBracketBlock, ...)`).
pub fn parse_selector_list<'i, 't>(
    input: &mut Parser<'i, 't>,
) -> Result<Vec<Selector>, StyleError> {
    let mut selectors = vec![parse_selector(input)?];
    loop {
        input.skip_whitespace();
        let state = input.state();
        match input.next() {
            Ok(Token::Comma) => selectors.push(parse_selector(input)?),
            _ => {
                input.reset(&state);
                return Ok(selectors);
            }
        }
    }
}

fn parse_selector<'i, 't>(input: &mut Parser<'i, 't>) -> Result<Selector, StyleError> {
    input.skip_whitespace();
    let root_loc = input.current_source_location();
    let state = input.state();
    if matches!(input.next_including_whitespace(), Ok(Token::Colon)) {
        let ident_loc = input.current_source_location();
        return match input.next_including_whitespace() {
            Ok(Token::Ident(name)) if name.as_ref() == "root" => {
                input.skip_whitespace();
                if !at_selector_end(input) {
                    return Err(err_at(
                        root_loc,
                        "\":root\" cannot be combined with other selectors",
                    ));
                }
                Ok(Selector {
                    root: true,
                    parts: Vec::new(),
                    combinators: Vec::new(),
                })
            }
            Ok(Token::Ident(name)) => Err(err_at(
                ident_loc,
                format!("pseudo-class \":{name}\" is not supported"),
            )),
            _ => Err(err_at(ident_loc, "pseudo-class \":\" is not supported")),
        };
    }
    input.reset(&state);

    let mut parts = vec![parse_compound(input)?];
    let mut combinators = Vec::new();
    loop {
        let (saw_ws, tok) = peek_non_ws(input);
        match tok {
            Some(Token::Delim('>')) => {
                input.next().ok();
                combinators.push(Combinator::Child);
                parts.push(parse_compound(input)?);
            }
            Some(Token::Delim(c @ ('+' | '~'))) => {
                let loc = input.current_source_location();
                return Err(err_at(loc, format!("combinator \"{c}\" is not supported")));
            }
            Some(_) if saw_ws => {
                combinators.push(Combinator::Descendant);
                parts.push(parse_compound(input)?);
            }
            _ => break,
        }
    }
    Ok(Selector {
        root: false,
        parts,
        combinators,
    })
}

/// True when the selector-list parser has nothing left to read for the
/// current selector: end of the delimited input, or a `,` starting the
/// next selector in the list.
fn at_selector_end<'i, 't>(input: &mut Parser<'i, 't>) -> bool {
    let state = input.state();
    let result = matches!(input.next(), Err(_) | Ok(Token::Comma));
    input.reset(&state);
    result
}

/// Consumes whitespace tokens, then peeks (without consuming) the next
/// significant token, reporting whether any whitespace preceded it — the
/// signal that distinguishes a descendant combinator from two tokens of
/// the same compound.
fn peek_non_ws<'i, 't>(input: &mut Parser<'i, 't>) -> (bool, Option<Token<'i>>) {
    let mut saw_ws = false;
    loop {
        let state = input.state();
        match input.next_including_whitespace() {
            Ok(Token::WhiteSpace(_)) => saw_ws = true,
            Ok(tok) => {
                let tok = tok.clone();
                input.reset(&state);
                return (saw_ws, Some(tok));
            }
            Err(_) => {
                input.reset(&state);
                return (saw_ws, None);
            }
        }
    }
}

fn parse_compound<'i, 't>(input: &mut Parser<'i, 't>) -> Result<Compound, StyleError> {
    // The child combinator's `>` may be followed by whitespace before the
    // next compound (`row > box`); the descendant path already leaves the
    // cursor sitting right before the next compound (see `peek_non_ws`),
    // so this is a no-op there.
    input.skip_whitespace();
    let start_loc = input.current_source_location();
    let mut tag = None;
    let mut ids = Vec::new();
    let mut classes = Vec::new();
    let mut any = false;

    loop {
        let state = input.state();
        let tok_loc = input.current_source_location();
        match input.next_including_whitespace() {
            Ok(Token::Ident(name)) if !any => {
                let name = name.to_string();
                match NodeKind::from_tag(&name) {
                    Some(kind) => {
                        tag = Some(kind);
                        any = true;
                    }
                    None => {
                        return Err(err_at(
                            tok_loc,
                            format!("unknown tag \"{name}\" in selector"),
                        ));
                    }
                }
            }
            Ok(Token::IDHash(name)) => {
                ids.push(name.to_string());
                any = true;
            }
            Ok(Token::Hash(name)) => {
                return Err(err_at(
                    tok_loc,
                    format!(
                        "invalid id selector \"#{name}\" (must start with a letter, \"_\" or \"-\")"
                    ),
                ));
            }
            Ok(Token::Delim('.')) => {
                let class_loc = input.current_source_location();
                match input.next_including_whitespace() {
                    Ok(Token::Ident(class)) => {
                        classes.push(class.to_string());
                        any = true;
                    }
                    _ => return Err(err_at(class_loc, "expected a class name after \".\"")),
                }
            }
            Ok(Token::Delim('*')) => {
                return Err(err_at(tok_loc, "universal selector \"*\" is not supported"));
            }
            Ok(Token::Colon) => {
                let ident_loc = input.current_source_location();
                let name = match input.next_including_whitespace() {
                    Ok(Token::Ident(name)) => name.to_string(),
                    _ => String::new(),
                };
                if name == "root" {
                    return Err(err_at(
                        ident_loc,
                        "\":root\" is only valid as the sole selector",
                    ));
                }
                return Err(err_at(
                    ident_loc,
                    format!("pseudo-class \":{name}\" is not supported"),
                ));
            }
            Ok(Token::SquareBracketBlock) => {
                return Err(err_at(tok_loc, "attribute selectors are not supported"));
            }
            _ => {
                input.reset(&state);
                break;
            }
        }
    }

    if !any {
        return Err(err_at(start_loc, "expected a selector"));
    }
    Ok(Compound { tag, ids, classes })
}
