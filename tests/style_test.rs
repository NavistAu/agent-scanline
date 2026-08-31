// Shared style-engine test file: Task 4 lands the typed-value tests below;
// Task 5 appends the selector/stylesheet-parser tests under its own header.

use claude_scanline::color::Rgb;
use claude_scanline::style::value::{
    ALL, Align, BorderStyle, ColorSpec, Justify, Length, LengthAuto, Property, PropertyClass,
    Shorthand, Value, classify_property, expand_shorthand, parse_color, parse_length, parse_value,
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
