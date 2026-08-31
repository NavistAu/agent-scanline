// Shared style-engine test file: Task 4 lands the typed-value tests below;
// Task 5 appends the selector/stylesheet-parser tests under its own header.

use claude_scanline::color::Rgb;
use claude_scanline::style::value::{
    ALL, Align, BorderStyle, ColorSpec, Justify, Length, LengthAuto, Property, PropertyClass,
    Shorthand, Value, classify_property, expand_shorthand, parse_color, parse_length, parse_value,
};

use claude_scanline::markup::{Node, NodeKind};
use claude_scanline::style::container::{Cond, ContainerCondition, parse_container_prelude};
use claude_scanline::style::parse::{
    DeclTarget, StyleError, StyleSource, parse_declaration_list, parse_stylesheet,
};
use claude_scanline::style::select::{Selector, parse_selector_list};
use cssparser::{Parser, ParserInput};

// ─── Task 4: values ─────────────────────────────────────────────────────────

#[test]
fn length_bare_ch_percent() {
    assert_eq!(parse_length("3").unwrap(), Length::Cells(3));
    assert_eq!(parse_length("3ch").unwrap(), Length::Cells(3));
    assert_eq!(parse_length("0").unwrap(), Length::Cells(0));
    assert_eq!(parse_length("50%").unwrap(), Length::Percent(50.0));
}

#[test]
fn length_rejects_px_em_negative() {
    for bad in ["3px", "3em", "3fr", "3rem", "3vw"] {
        let err = parse_length(bad).unwrap_err();
        assert!(
            err.contains(&bad[1..]),
            "error {err:?} should name the unit in {bad:?}"
        );
    }
    assert!(parse_length("-1").is_err());
    assert!(parse_length("-1%").is_err());
}

#[test]
fn padding_shorthand_1_2_3_4() {
    let one = expand_shorthand(Shorthand::Padding, "2").unwrap();
    assert_eq!(
        one,
        vec![
            (Property::PaddingTop, Value::Length(Length::Cells(2))),
            (Property::PaddingRight, Value::Length(Length::Cells(2))),
            (Property::PaddingBottom, Value::Length(Length::Cells(2))),
            (Property::PaddingLeft, Value::Length(Length::Cells(2))),
        ]
    );

    let two = expand_shorthand(Shorthand::Padding, "1 2").unwrap();
    assert_eq!(
        two,
        vec![
            (Property::PaddingTop, Value::Length(Length::Cells(1))),
            (Property::PaddingRight, Value::Length(Length::Cells(2))),
            (Property::PaddingBottom, Value::Length(Length::Cells(1))),
            (Property::PaddingLeft, Value::Length(Length::Cells(2))),
        ]
    );

    let three = expand_shorthand(Shorthand::Padding, "1 2 3").unwrap();
    assert_eq!(
        three,
        vec![
            (Property::PaddingTop, Value::Length(Length::Cells(1))),
            (Property::PaddingRight, Value::Length(Length::Cells(2))),
            (Property::PaddingBottom, Value::Length(Length::Cells(3))),
            (Property::PaddingLeft, Value::Length(Length::Cells(2))),
        ]
    );

    let four = expand_shorthand(Shorthand::Padding, "1 2 3 4").unwrap();
    assert_eq!(
        four,
        vec![
            (Property::PaddingTop, Value::Length(Length::Cells(1))),
            (Property::PaddingRight, Value::Length(Length::Cells(2))),
            (Property::PaddingBottom, Value::Length(Length::Cells(3))),
            (Property::PaddingLeft, Value::Length(Length::Cells(4))),
        ]
    );

    // margin allows `auto` and expands the same way, but to LengthAuto values.
    let margin = expand_shorthand(Shorthand::Margin, "1 auto").unwrap();
    assert_eq!(
        margin,
        vec![
            (
                Property::MarginTop,
                Value::LengthAuto(LengthAuto::Len(Length::Cells(1)))
            ),
            (Property::MarginRight, Value::LengthAuto(LengthAuto::Auto)),
            (
                Property::MarginBottom,
                Value::LengthAuto(LengthAuto::Len(Length::Cells(1)))
            ),
            (Property::MarginLeft, Value::LengthAuto(LengthAuto::Auto)),
        ]
    );
}

#[test]
fn gap_shorthand() {
    let one = expand_shorthand(Shorthand::Gap, "2").unwrap();
    assert_eq!(
        one,
        vec![
            (Property::RowGap, Value::Length(Length::Cells(2))),
            (Property::ColumnGap, Value::Length(Length::Cells(2))),
        ]
    );

    let two = expand_shorthand(Shorthand::Gap, "1 2").unwrap();
    assert_eq!(
        two,
        vec![
            (Property::RowGap, Value::Length(Length::Cells(1))),
            (Property::ColumnGap, Value::Length(Length::Cells(2))),
        ]
    );
}

#[test]
fn border_shorthand_and_sides() {
    let all = expand_shorthand(Shorthand::Border, "1").unwrap();
    assert_eq!(
        all,
        vec![
            (Property::BorderTop, Value::BorderWidth(1)),
            (Property::BorderRight, Value::BorderWidth(1)),
            (Property::BorderBottom, Value::BorderWidth(1)),
            (Property::BorderLeft, Value::BorderWidth(1)),
        ]
    );

    let none = expand_shorthand(Shorthand::Border, "0").unwrap();
    assert_eq!(none[0], (Property::BorderTop, Value::BorderWidth(0)));

    assert_eq!(
        parse_value(Property::BorderTop, "1").unwrap(),
        Value::BorderWidth(1)
    );
    assert_eq!(
        parse_value(Property::BorderColor, "red").unwrap(),
        Value::Color(ColorSpec::Rgb(Rgb(0xff, 0x00, 0x00)))
    );
    assert_eq!(
        parse_value(Property::BorderStyle, "accent").unwrap(),
        Value::BorderStyle(BorderStyle::Accent)
    );

    assert!(expand_shorthand(Shorthand::Border, "2").is_err());
}

#[test]
fn named_and_hex_colors() {
    assert_eq!(
        parse_color("red").unwrap(),
        ColorSpec::Rgb(Rgb(0xff, 0x00, 0x00))
    );
    assert_eq!(
        parse_color("orange").unwrap(),
        ColorSpec::Rgb(Rgb(0xff, 0xa5, 0x00))
    );
    assert_eq!(
        parse_color("cyan").unwrap(),
        ColorSpec::Rgb(Rgb(0x00, 0xff, 0xff))
    );
    assert_eq!(
        parse_color("#f00").unwrap(),
        ColorSpec::Rgb(Rgb(0xff, 0x00, 0x00))
    );
    assert_eq!(
        parse_color("#ff8800").unwrap(),
        ColorSpec::Rgb(Rgb(0xff, 0x88, 0x00))
    );
    assert!(parse_color("bogus").is_err());
}

#[test]
fn transparent_only_for_background() {
    assert_eq!(
        parse_value(Property::BackgroundColor, "transparent").unwrap(),
        Value::Color(ColorSpec::Transparent)
    );
    assert!(parse_value(Property::Color, "transparent").is_err());
}

#[test]
fn rejected_property_has_reason() {
    match classify_property("font-size") {
        PropertyClass::Rejected(reason) => assert!(!reason.is_empty()),
        other => panic!("expected Rejected, got {other:?}"),
    }
    match classify_property("margin-inline-start") {
        PropertyClass::Rejected(reason) => assert!(!reason.is_empty()),
        other => panic!("expected Rejected, got {other:?}"),
    }
    match classify_property("top") {
        PropertyClass::Rejected(reason) => assert!(!reason.is_empty()),
        other => panic!("expected Rejected, got {other:?}"),
    }
}

#[test]
fn unknown_property_is_unknown() {
    assert!(matches!(
        classify_property("frobnicate"),
        PropertyClass::Unknown
    ));
}

#[test]
fn keyword_aliases() {
    assert_eq!(
        parse_value(Property::JustifyContent, "start").unwrap(),
        Value::Justify(Justify::Start)
    );
    assert_eq!(
        parse_value(Property::JustifyContent, "flex-start").unwrap(),
        Value::Justify(Justify::Start)
    );
    assert_eq!(
        parse_value(Property::AlignItems, "flex-end").unwrap(),
        Value::Align(Align::End)
    );
    assert_eq!(
        parse_value(Property::AlignSelf, "auto").unwrap(),
        Value::AlignSelf(None)
    );
}

// ─── Task 4 fixups: quality-review pins ─────────────────────────────────────

#[test]
fn hex_color_rejects_multibyte_and_signs() {
    // "é1" is 2 chars but 3 BYTES — the pre-fix code took the 3-digit hex
    // arm and sliced `&hex[0..1]` at a non-char-boundary, panicking. The
    // ascii-hexdigit guard must reject it before any byte slicing happens.
    assert!(parse_color("#é1").is_err());
    // `from_str_radix` accepts a leading `+`; the same guard closes that
    // leniency too.
    assert!(parse_color("#+ab").is_err());
    assert!(parse_color("#-12345").is_err());
}

#[test]
fn length_rejects_u32_overflow() {
    // One past u32::MAX must not silently truncate to 0 via `as u32`.
    let err = parse_length("4294967296").unwrap_err();
    assert!(
        err.contains("large") || err.contains("4294967296"),
        "expected an overflow message, got {err:?}"
    );
    assert_ne!(parse_length("4294967296"), Ok(Length::Cells(0)));
}

#[test]
fn numeric_values_reject_nan_and_infinity() {
    // NaN and infinity both pass `n < 0.0` (false for NaN, false for +inf),
    // so all four call sites need the `!n.is_finite()` guard.
    assert!(parse_length("NaN%").is_err());
    assert!(parse_length("inf%").is_err());
    assert!(parse_value(Property::FlexGrow, "NaN").is_err());
    assert!(parse_value(Property::FlexGrow, "inf").is_err());
}

#[test]
fn logical_property_segments_are_rejected() {
    // Segment matching (not substring matching) catches names with no
    // trailing "-inline-"/"-block-" run, e.g. a shorthand-style
    // `margin-inline` or the bare `inline-size`.
    assert!(matches!(
        classify_property("margin-inline"),
        PropertyClass::Rejected(_)
    ));
    assert!(matches!(
        classify_property("inline-size"),
        PropertyClass::Rejected(_)
    ));
    assert!(matches!(
        classify_property("padding-block"),
        PropertyClass::Rejected(_)
    ));
    // No accepted property has an "inline" or "block" segment, so this must
    // not shadow anything real.
    assert!(matches!(
        classify_property("block-size"),
        PropertyClass::Rejected(_)
    ));
}

#[test]
fn property_all_round_trips_through_classify() {
    for p in ALL {
        assert_eq!(classify_property(p.name()), PropertyClass::Supported(p));
    }
    for (name, sh) in [
        ("padding", Shorthand::Padding),
        ("margin", Shorthand::Margin),
        ("gap", Shorthand::Gap),
        ("border", Shorthand::Border),
    ] {
        assert_eq!(classify_property(name), PropertyClass::Shorthand(sh));
    }
}

#[test]
fn border_shorthand_two_values_reports_expected_one() {
    let err = expand_shorthand(Shorthand::Border, "1 1").unwrap_err();
    assert!(
        err.contains("expected"),
        "expected an 'expected N value(s)' message, got {err:?}"
    );
    assert!(
        !err.contains("border width"),
        "should not fall through to the bad-width message for extra values, got {err:?}"
    );
}

#[test]
fn length_unit_error_names_unit_for_decimal_values() {
    let err = parse_length("3.5px").unwrap_err();
    assert!(err.contains("px"), "error {err:?} should name px");
}

// ─── Task 5: stylesheet ─────────────────────────────────────────────────────

fn node(kind: NodeKind, id: Option<&str>, classes: &[&str]) -> Node {
    Node {
        kind,
        id: id.map(str::to_string),
        classes: classes.iter().map(|s| s.to_string()).collect(),
        src: None,
        inline_style: None,
        text: None,
        children: Vec::new(),
        line: 1,
        col: 1,
    }
}

fn selectors_of(src: &str) -> Result<Vec<Selector>, StyleError> {
    let mut input = ParserInput::new(src);
    let mut parser = Parser::new(&mut input);
    parse_selector_list(&mut parser)
}

fn one_selector(src: &str) -> Selector {
    let mut list = selectors_of(src).unwrap();
    assert_eq!(list.len(), 1, "expected exactly one selector in {src:?}");
    list.remove(0)
}

fn container_of(src: &str) -> Result<ContainerCondition, StyleError> {
    let mut input = ParserInput::new(src);
    let mut parser = Parser::new(&mut input);
    parse_container_prelude(&mut parser)
}

#[test]
fn selector_specificity_table() {
    // id + class on the first compound, a lone tag selector on the second:
    // 100 + 10 + 1 = 111 (the classic CSS specificity mnemonic's "id,
    // class, type" counts — this dialect's tags are full words, not single
    // letters, so a real tag from the six-tag vocabulary stands in for it).
    let sel = one_selector("#a.b box");
    assert_eq!(sel.specificity(), 111);

    let root = one_selector(":root");
    assert_eq!(root.specificity(), 10);
}

#[test]
fn selector_matches_descendant_and_child() {
    let root = node(NodeKind::Statusline, None, &[]);
    let row = node(NodeKind::Row, None, &[]);
    let box_node = node(NodeKind::Box, Some("workspace"), &[]);
    let path = [&root, &row, &box_node];

    assert!(one_selector("statusline box").matches(&path));
    assert!(one_selector("row box").matches(&path));
    assert!(one_selector("row > box").matches(&path));
    assert!(one_selector("#workspace").matches(&path));
    // `box` is a grandchild of `statusline`, not a direct child — the
    // child combinator must not skip the intervening `row`.
    assert!(!one_selector("statusline > box").matches(&path));
}

#[test]
fn selector_child_does_not_match_grandchild() {
    let root = node(NodeKind::Statusline, None, &[]);
    let row = node(NodeKind::Row, None, &[]);
    let box_node = node(NodeKind::Box, None, &[]);
    let text_node = node(NodeKind::Text, None, &[]);

    let direct = [&root, &row, &text_node];
    let grandchild = [&root, &row, &box_node, &text_node];

    let sel = one_selector("row > text");
    assert!(sel.matches(&direct));
    assert!(!sel.matches(&grandchild));

    // the descendant combinator still reaches through the extra `box`.
    assert!(one_selector("row text").matches(&grandchild));
}

#[test]
fn selector_rejects_pseudo_star_attr() {
    assert!(selectors_of(":hover").is_err());
    assert!(selectors_of("*").is_err());
    assert!(selectors_of("[href]").is_err());
    assert!(selectors_of("box + text").is_err());
    assert!(selectors_of("box ~ text").is_err());
}

#[test]
fn selector_list_splits_rules_same_order() {
    let sheet = parse_stylesheet(".a, .b { color: red; }").unwrap();
    assert_eq!(sheet.rules.len(), 2);
    assert_eq!(sheet.rules[0].order, sheet.rules[1].order);
    assert_eq!(sheet.rules[0].declarations, sheet.rules[1].declarations);
    assert_ne!(sheet.rules[0].selector, sheet.rules[1].selector);
}

#[test]
fn declaration_raw_and_position() {
    let src = "\
.a {
    color: red;
    background-color:   blue  ;
}
";
    let sheet = parse_stylesheet(src).unwrap();
    let rule = &sheet.rules[0];
    assert_eq!(rule.line, 1);
    assert_eq!(rule.col, 1);

    assert_eq!(rule.declarations[0].raw, "red");
    assert_eq!(rule.declarations[0].line, 2);
    assert_eq!(rule.declarations[0].col, 5);

    assert_eq!(rule.declarations[1].raw, "blue");
    assert_eq!(rule.declarations[1].line, 3);
}

#[test]
fn shorthand_kept_whole_with_var() {
    let sheet = parse_stylesheet(".a { padding: var(--pad); }").unwrap();
    let decl = &sheet.rules[0].declarations[0];
    assert_eq!(decl.property, DeclTarget::Shorthand(Shorthand::Padding));
    assert_eq!(decl.raw, "var(--pad)");
}

#[test]
fn shorthand_without_var_validated_at_parse() {
    let err = parse_stylesheet(".a { padding: banana; }").unwrap_err();
    assert_eq!(err.source, StyleSource::Stylesheet);
    assert!(!err.message.is_empty());
}

#[test]
fn important_is_error_with_position() {
    let src = ".a {\n  color: red !important;\n}\n";
    let err = parse_stylesheet(src).unwrap_err();
    assert!(err.message.contains("important"));
    assert_eq!(err.line, 2);
    assert_eq!(err.col, 14);
}

#[test]
fn unknown_and_rejected_property_errors() {
    let err = parse_stylesheet(".a { frobnicate: 1; }").unwrap_err();
    assert!(err.message.contains("unknown property"));

    let err = parse_stylesheet(".a { font-size: 12; }").unwrap_err();
    assert!(err.message.contains("font"));
}

#[test]
fn container_condition_and_or_not_precedence() {
    let and_cond = container_of("(min-width: 10) and (max-width: 20)").unwrap();
    assert_eq!(
        and_cond.cond,
        Cond::And(vec![Cond::MinWidth(10), Cond::MaxWidth(20)])
    );
    assert!(and_cond.cond.eval(15));
    assert!(!and_cond.cond.eval(25));

    let or_cond = container_of("(min-width: 10) or (max-width: 5)").unwrap();
    assert_eq!(
        or_cond.cond,
        Cond::Or(vec![Cond::MinWidth(10), Cond::MaxWidth(5)])
    );
    assert!(or_cond.cond.eval(3));
    assert!(or_cond.cond.eval(50));
    assert!(!or_cond.cond.eval(7));

    let not_cond = container_of("not (min-width: 10)").unwrap();
    assert_eq!(not_cond.cond, Cond::Not(Box::new(Cond::MinWidth(10))));
    assert!(not_cond.cond.eval(5));
    assert!(!not_cond.cond.eval(15));
}

#[test]
fn container_mixed_and_or_without_parens_is_error() {
    let err = container_of("(min-width: 10) and (max-width: 20) or (min-width: 5)").unwrap_err();
    assert!(err.message.contains("and") && err.message.contains("or"));

    // parenthesised mixing disambiguates and is fine.
    assert!(container_of("((min-width: 10) and (max-width: 20)) or (min-width: 5)").is_ok());
}

#[test]
fn container_named() {
    let cc = container_of("sidebar (min-width: 30)").unwrap();
    assert_eq!(cc.name.as_deref(), Some("sidebar"));
    assert_eq!(cc.cond, Cond::MinWidth(30));

    let unnamed = container_of("(min-width: 30)").unwrap();
    assert_eq!(unnamed.name, None);
}

#[test]
fn nested_container_is_error() {
    let src = "\
@container (min-width: 10) {
  @container (max-width: 5) {
    .a { color: red; }
  }
}
";
    let err = parse_stylesheet(src).unwrap_err();
    assert!(err.message.contains("@container"));
}

#[test]
fn unsupported_at_rule_is_error() {
    let err = parse_stylesheet("@media (min-width: 10) { .a { color: red; } }").unwrap_err();
    assert!(err.message.contains("@media"));
}

#[test]
fn spec_example_stylesheet_parses() {
    // §4's example stylesheet, verbatim.
    let src = "\
:root      { --session-color: #7aa2f7; --green: #9ece6a; }
#workspace { flex-grow: 1; min-width: 20 }
.branch    { color: cyan }
.plugin    { flex-shrink: 1; min-width: 6 }

@container (max-width: 100) { #status { display: none } }
@container (max-width: 80)  { .plugin { display: none } }
";
    let sheet = parse_stylesheet(src).unwrap();
    assert_eq!(sheet.rules.len(), 6);

    let containered: Vec<_> = sheet
        .rules
        .iter()
        .filter_map(|r| r.container.as_ref())
        .collect();
    assert_eq!(containered.len(), 2);
    assert_eq!(containered[0].cond, Cond::MaxWidth(100));
    assert_eq!(containered[1].cond, Cond::MaxWidth(80));
}

#[test]
fn inline_declaration_list_uses_element_position() {
    let decls = parse_declaration_list("color: red", 7, 3).unwrap();
    assert_eq!(decls[0].line, 7);
    assert_eq!(decls[0].col, 3);

    let err = parse_declaration_list("padding: banana", 7, 3).unwrap_err();
    assert_eq!(err.source, StyleSource::Inline);
    assert_eq!(err.line, 7);
    assert_eq!(err.col, 3);
}
