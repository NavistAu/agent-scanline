//! Plan 3, Task 3: session colour resolution — `/color` names mapping to
//! fixed RGB values (`color::named_session_color`), and the `Follow`/`Hash`
//! mode resolution `collect::resolve_session_color` performs before
//! `collect()` writes `SessionValues`.

use claude_scanline::collect::resolve_session_color;
use claude_scanline::color::{Rgb, named_session_color, session_color};
use claude_scanline::config::SessionColorMode;
use claude_scanline::values::SessionColorSource;

// ── named_session_color ──────────────────────────────────────────────────────

#[test]
fn named_colors_map_to_palette() {
    assert_eq!(named_session_color("red"), Some(Rgb(0xff, 0x44, 0x44)));
    assert_eq!(named_session_color("green"), Some(Rgb(0x00, 0xcc, 0x66)));
    assert_eq!(named_session_color("yellow"), Some(Rgb(0xff, 0xcc, 0x00)));
    assert_eq!(named_session_color("blue"), Some(Rgb(0x33, 0xaa, 0xff)));
    assert_eq!(named_session_color("purple"), Some(Rgb(0xcc, 0x66, 0xff)));
    assert_eq!(named_session_color("cyan"), Some(Rgb(0x00, 0xcc, 0xcc)));
    assert_eq!(named_session_color("orange"), Some(Rgb(0xff, 0x99, 0x00)));
    assert_eq!(named_session_color("pink"), Some(Rgb(0xff, 0x33, 0x66)));
}

#[test]
fn unknown_name_is_none() {
    assert_eq!(named_session_color("chartreuse"), None);
    assert_eq!(named_session_color(""), None);
    // A palette-hash-only name (never a valid `/color` name) is still `None`.
    assert_eq!(named_session_color("lime"), None);
    // Matching is case-sensitive — an accepted behaviour, pinned explicitly.
    assert_eq!(named_session_color("Purple"), None);
}

// ── resolve_session_color ────────────────────────────────────────────────────

#[test]
fn follow_uses_record() {
    let (rgb, source) = resolve_session_color(SessionColorMode::Follow, Some("blue"), "any-id");
    assert_eq!(rgb, Rgb(0x33, 0xaa, 0xff));
    assert_eq!(source, SessionColorSource::Color);
}

#[test]
fn hash_mode_ignores_record() {
    let session_id = "hash-mode-session";
    let (rgb, source) = resolve_session_color(SessionColorMode::Hash, Some("blue"), session_id);
    assert_eq!(rgb, session_color(session_id));
    assert_eq!(source, SessionColorSource::Hash);
}

#[test]
fn follow_without_record_hashes() {
    let session_id = "follow-no-record-session";
    let (rgb, source) = resolve_session_color(SessionColorMode::Follow, None, session_id);
    assert_eq!(rgb, session_color(session_id));
    assert_eq!(source, SessionColorSource::Hash);

    // An unrecognized name is treated the same as no record at all.
    let (rgb2, source2) =
        resolve_session_color(SessionColorMode::Follow, Some("chartreuse"), session_id);
    assert_eq!(rgb2, session_color(session_id));
    assert_eq!(source2, SessionColorSource::Hash);
}

// ── SessionColorSource ───────────────────────────────────────────────────────

#[test]
fn color_source_round_trips_serde() {
    let color = serde_json::to_string(&SessionColorSource::Color).unwrap();
    assert_eq!(color, "\"color\"");
    assert_eq!(
        serde_json::from_str::<SessionColorSource>(&color).unwrap(),
        SessionColorSource::Color
    );

    let hash = serde_json::to_string(&SessionColorSource::Hash).unwrap();
    assert_eq!(hash, "\"hash\"");
    assert_eq!(
        serde_json::from_str::<SessionColorSource>(&hash).unwrap(),
        SessionColorSource::Hash
    );

    assert_eq!(SessionColorSource::default(), SessionColorSource::Hash);
}
