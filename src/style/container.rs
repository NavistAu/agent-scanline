//! `@container` conditions (spec §4, §7): the query grammar CSS containers
//! use, cut down to width only —
//!
//! ```text
//! <query>      = not <in-parens> | <in-parens> ( and <in-parens> )* | <in-parens> ( or <in-parens> )*
//! <in-parens>  = ( <query> ) | ( min-width : <int> ) | ( max-width : <int> )
//! ```
//!
//! Mixing `and` and `or` at the same nesting level without parentheses is a
//! parse error, per CSS's own rule for this grammar. Height queries and
//! `cq*` container-query units are rejected — this engine only measures
//! width.
//!
//! Nested nesting inside `(...)` needs `Parser::parse_nested_block`, so
//! (unlike `select.rs`) the internal helpers here thread `cssparser`'s own
//! `ParseError<'i, StyleError>` shape rather than a bare `StyleError`; only
//! the public [`parse_container_prelude`] unwraps it back to one.

use cssparser::{ParseError, ParseErrorKind, Parser, SourceLocation, Token};

use super::parse::{StyleError, err_at, unwrap_parse_error};

// ─── types ──────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub enum Cond {
    MinWidth(u32),
    MaxWidth(u32),
    And(Vec<Cond>),
    Or(Vec<Cond>),
    Not(Box<Cond>),
}

impl Cond {
    /// `MinWidth`: `width >= n`. `MaxWidth`: `width <= n`.
    pub fn eval(&self, width: usize) -> bool {
        match self {
            Cond::MinWidth(n) => width >= *n as usize,
            Cond::MaxWidth(n) => width <= *n as usize,
            Cond::And(conds) => conds.iter().all(|c| c.eval(width)),
            Cond::Or(conds) => conds.iter().any(|c| c.eval(width)),
            Cond::Not(c) => !c.eval(width),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContainerCondition {
    pub name: Option<String>,
    pub cond: Cond,
}

// ─── parsing ──────────────────────────────────────────────────────────────

type CResult<'i, T> = Result<T, ParseError<'i, StyleError>>;

fn cerr<'i, T>(loc: SourceLocation, message: impl Into<String>) -> CResult<'i, T> {
    Err(ParseError {
        kind: ParseErrorKind::Custom(err_at(loc, message)),
        location: loc,
    })
}

/// Parses `[<name>] <query>` — the tokens of an `@container` prelude, up to
/// (not including) its `{`.
pub fn parse_container_prelude<'i, 't>(
    input: &mut Parser<'i, 't>,
) -> Result<ContainerCondition, StyleError> {
    parse_container_prelude_inner(input).map_err(unwrap_parse_error)
}

fn parse_container_prelude_inner<'i, 't>(
    input: &mut Parser<'i, 't>,
) -> CResult<'i, ContainerCondition> {
    input.skip_whitespace();
    let state = input.state();
    let name = match input.next() {
        // `not`, `and` and `or` all start (or continue) a `<query>`, never
        // a container name — a bare `@container and (...)` has no name.
        Ok(Token::Ident(id)) if !matches!(id.as_ref(), "not" | "and" | "or") => {
            Some(id.to_string())
        }
        _ => {
            input.reset(&state);
            None
        }
    };
    let cond = parse_query(input)?;
    input.skip_whitespace();
    if !input.is_exhausted() {
        let loc = input.current_source_location();
        return cerr(loc, "unexpected trailing tokens in @container condition");
    }
    Ok(ContainerCondition { name, cond })
}

/// Which boolean combinator a chain of `<in-parens>` uses — `and` and `or`
/// never mix at the same nesting level without parentheses (CSS's own rule
/// for this grammar), so a chain only ever needs to remember one.
#[derive(Clone, Copy, PartialEq)]
enum BoolOp {
    And,
    Or,
}

fn parse_query<'i, 't>(input: &mut Parser<'i, 't>) -> CResult<'i, Cond> {
    input.skip_whitespace();
    let state = input.state();
    let is_not = matches!(input.next(), Ok(Token::Ident(id)) if id.as_ref() == "not");
    if is_not {
        let inner = parse_in_parens(input)?;
        return Ok(Cond::Not(Box::new(inner)));
    }
    input.reset(&state);

    let first = parse_in_parens(input)?;
    // `chain` starts empty (a lone `<in-parens>` with no `and`/`or` at all)
    // and is filled in on the first `and`/`or` seen; the type itself then
    // makes a mismatched second operator a compile-time-exhaustive error
    // to handle, not a runtime `unreachable!()`.
    let mut chain: Option<(BoolOp, Vec<Cond>)> = None;
    loop {
        input.skip_whitespace();
        let state2 = input.state();
        let loc = input.current_source_location();
        let word = match input.next() {
            Ok(Token::Ident(id)) if id.as_ref() == "and" => Some(BoolOp::And),
            Ok(Token::Ident(id)) if id.as_ref() == "or" => Some(BoolOp::Or),
            _ => None,
        };
        let Some(op) = word else {
            input.reset(&state2);
            break;
        };
        match &mut chain {
            None => chain = Some((op, vec![parse_in_parens(input)?])),
            Some((existing, conds)) if *existing == op => conds.push(parse_in_parens(input)?),
            Some(_) => return cerr(loc, "mixing \"and\" and \"or\" requires parentheses"),
        }
    }
    Ok(match chain {
        None => first,
        Some((BoolOp::And, mut rest)) => {
            rest.insert(0, first);
            Cond::And(rest)
        }
        Some((BoolOp::Or, mut rest)) => {
            rest.insert(0, first);
            Cond::Or(rest)
        }
    })
}

fn parse_in_parens<'i, 't>(input: &mut Parser<'i, 't>) -> CResult<'i, Cond> {
    input.skip_whitespace();
    let loc = input.current_source_location();
    match input.next() {
        Ok(Token::ParenthesisBlock) => input.parse_nested_block(parse_in_parens_body),
        _ => cerr(loc, "expected \"(\""),
    }
}

fn parse_in_parens_body<'i, 't>(input: &mut Parser<'i, 't>) -> CResult<'i, Cond> {
    input.skip_whitespace();
    let state = input.state();
    let loc = input.current_source_location();
    let ident = match input.next() {
        Ok(Token::Ident(id)) => Some(id.to_string()),
        _ => None,
    };
    match ident.as_deref() {
        Some("min-width") | Some("max-width") => {
            let is_min = ident.as_deref() == Some("min-width");
            input.skip_whitespace();
            input.expect_colon()?;
            input.skip_whitespace();
            let num_loc = input.current_source_location();
            let n = expect_nonneg_int(input, num_loc)?;
            input.skip_whitespace();
            if !input.is_exhausted() {
                let trail = input.current_source_location();
                return cerr(trail, "unexpected tokens after container query value");
            }
            Ok(if is_min {
                Cond::MinWidth(n)
            } else {
                Cond::MaxWidth(n)
            })
        }
        Some(name @ ("min-height" | "max-height" | "height")) => cerr(
            loc,
            format!("container height queries are not supported (\"{name}\")"),
        ),
        _ => {
            input.reset(&state);
            parse_query(input)
        }
    }
}

fn expect_nonneg_int<'i, 't>(input: &mut Parser<'i, 't>, loc: SourceLocation) -> CResult<'i, u32> {
    match input.next() {
        Ok(Token::Number {
            int_value: Some(n), ..
        }) => {
            let n = *n;
            if n < 0 {
                return cerr(loc, format!("negative width \"{n}\" is not allowed"));
            }
            Ok(n as u32)
        }
        Ok(Token::Number { value, .. }) => cerr(loc, format!("invalid integer \"{value}\"")),
        Ok(Token::Dimension { unit, .. }) => cerr(
            loc,
            format!("unsupported unit \"{unit}\" in container query (cells only)"),
        ),
        Ok(other) => {
            let other = other.clone();
            cerr(loc, format!("expected an integer, found {other:?}"))
        }
        Err(_) => cerr(loc, "expected an integer"),
    }
}
