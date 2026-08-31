use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// `#rrggbb`, lowercase — the inverse of `style::value::parse_color`'s
    /// hex-color arm.
    pub fn to_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }

    /// Parses `#rrggbb` — the leading `#` is required, matching `to_hex`'s
    /// output exactly (the serde contract is "#rrggbb", not bare hex).
    fn from_hex(s: &str) -> Option<Rgb> {
        let s = s.strip_prefix('#')?;
        if s.len() != 6 {
            return None;
        }
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        Some(Rgb(r, g, b))
    }
}

impl serde::Serialize for Rgb {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> serde::Deserialize<'de> for Rgb {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        Rgb::from_hex(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid hex color: {s}")))
    }
}

/// A palette of 16 visually distinct colors for session identification.
/// The first eight entries (red..orange, "hot pink") happen to share their
/// values with `named_session_color` below, but that's coincidental, not a
/// coupling: the `/color` names are spec-fixed and independent of this hash
/// palette, so the two tables are free to evolve separately with no sync
/// obligation.
const SESSION_PALETTE: [Rgb; 16] = [
    Rgb(0xff, 0x44, 0x44), // red
    Rgb(0x00, 0xcc, 0x66), // green
    Rgb(0xff, 0xcc, 0x00), // yellow
    Rgb(0x33, 0xaa, 0xff), // blue
    Rgb(0xcc, 0x66, 0xff), // purple
    Rgb(0x00, 0xcc, 0xcc), // cyan
    Rgb(0xff, 0x99, 0x00), // orange
    Rgb(0xff, 0x33, 0x66), // hot pink
    Rgb(0x33, 0xdd, 0xff), // sky blue
    Rgb(0x66, 0xff, 0x66), // lime
    Rgb(0xff, 0xdd, 0x33), // gold
    Rgb(0x99, 0xaa, 0xbb), // steel
    Rgb(0xff, 0x66, 0xcc), // magenta
    Rgb(0x00, 0xff, 0x99), // mint
    Rgb(0xaa, 0x77, 0xff), // violet
    Rgb(0xff, 0x88, 0x33), // tangerine
];

/// Returns a stable color from the palette for the given session ID.
pub fn session_color(session_id: &str) -> Rgb {
    let mut hasher = DefaultHasher::new();
    session_id.hash(&mut hasher);
    let idx = (hasher.finish() as usize) % SESSION_PALETTE.len();
    SESSION_PALETTE[idx]
}

/// Maps a `/color` name to its fixed RGB value. These eight names happen to
/// share their values with eight of the sixteen `SESSION_PALETTE` hash
/// entries (by coincidence of the palette's original design, not by
/// reference from here) — anything outside the eight is `None`, including
/// names that only exist as a palette hash target (e.g. "lime", "mint").
pub fn named_session_color(name: &str) -> Option<Rgb> {
    match name {
        "red" => Some(Rgb(0xff, 0x44, 0x44)),
        "green" => Some(Rgb(0x00, 0xcc, 0x66)),
        "yellow" => Some(Rgb(0xff, 0xcc, 0x00)),
        "blue" => Some(Rgb(0x33, 0xaa, 0xff)),
        "purple" => Some(Rgb(0xcc, 0x66, 0xff)),
        "cyan" => Some(Rgb(0x00, 0xcc, 0xcc)),
        "orange" => Some(Rgb(0xff, 0x99, 0x00)),
        "pink" => Some(Rgb(0xff, 0x33, 0x66)),
        _ => None,
    }
}

/// Halves each channel — the dim variant used for the bordered look
/// (formerly computed inline in `main.rs`, then in
/// `config::session_color_defaults`). Named `dim_rgb` rather than `dim` to
/// avoid clashing with `color::dim() -> &'static str` if that ANSI SGR-2
/// helper still existed; it doesn't (removed in plan 1's close-out), but the
/// name stays for clarity.
pub fn dim_rgb(c: Rgb) -> Rgb {
    Rgb(c.0 / 2, c.1 / 2, c.2 / 2)
}

/// Returns an ANSI truecolor foreground escape sequence for the given RGB value.
pub fn fg_rgb(c: Rgb) -> String {
    format!("\x1b[38;2;{};{};{}m", c.0, c.1, c.2)
}

/// Returns the ANSI reset escape sequence.
pub fn reset() -> &'static str {
    "\x1b[0m"
}

/// Strips ANSI escape sequences from a string, returning the visible text.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // Consume the escape sequence.
            // CSI sequences: ESC '[' followed by parameter/intermediate bytes, ending with a
            // final byte in 0x40–0x7E. Other sequences: ESC followed by a single non-'[' byte.
            if chars.peek() == Some(&'[') {
                chars.next(); // consume '['
                // consume until we hit a final byte (0x40–0x7E, i.e. '@'–'~')
                for ch in chars.by_ref() {
                    if ('@'..='~').contains(&ch) {
                        break;
                    }
                }
            } else {
                // Non-CSI: consume one more character (e.g. ESC c)
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Returns the visible display width of a string, ignoring ANSI escape sequences.
pub fn visible_width(s: &str) -> usize {
    UnicodeWidthStr::width(strip_ansi(s).as_str())
}
