// Shared style-engine test file: Task 4 lands the typed-value tests below;
// Task 5 appends the selector/stylesheet-parser tests under its own header.

use claude_scanline::color::Rgb;
use claude_scanline::style::value::{
    Align, BorderStyle, ColorSpec, Justify, Length, LengthAuto, Property, PropertyClass, Shorthand,
    Value, classify_property, expand_shorthand, parse_color, parse_length, parse_value,
};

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
