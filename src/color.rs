use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// A palette of 16 visually distinct colors for session identification.
const SESSION_PALETTE: [Rgb; 16] = [
    Rgb(0xe0, 0x6c, 0x75),
    Rgb(0x98, 0xc3, 0x79),
    Rgb(0xe5, 0xc0, 0x7b),
    Rgb(0x61, 0xaf, 0xef),
    Rgb(0xc6, 0x78, 0xdd),
    Rgb(0x56, 0xb6, 0xc2),
    Rgb(0xd1, 0x9a, 0x66),
    Rgb(0xbe, 0x50, 0x46),
    Rgb(0x7e, 0xc8, 0xe3),
    Rgb(0xc3, 0xe8, 0x8d),
    Rgb(0xf0, 0xc6, 0x74),
    Rgb(0xab, 0xb2, 0xbf),
    Rgb(0xff, 0x6a, 0xc1),
    Rgb(0x09, 0xf7, 0xa0),
    Rgb(0xa9, 0x8c, 0xf0),
    Rgb(0xff, 0x99, 0x40),
];

/// Returns a stable color from the palette for the given session ID.
pub fn session_color(session_id: &str) -> Rgb {
    let mut hasher = DefaultHasher::new();
    session_id.hash(&mut hasher);
    let idx = (hasher.finish() as usize) % SESSION_PALETTE.len();
    SESSION_PALETTE[idx]
}

/// Returns a color representing a threshold percentage:
/// - below 50 → green
/// - 50–80 → yellow
/// - above 80 → red
pub fn threshold_color(pct: f64) -> Rgb {
    if pct < 50.0 {
        Rgb(0x4e, 0xc9, 0xb0)
    } else if pct <= 80.0 {
        Rgb(0xd1, 0x9a, 0x66)
    } else {
        Rgb(0xf4, 0x47, 0x47)
    }
}

/// Returns an ANSI truecolor foreground escape sequence for the given RGB value.
pub fn fg_rgb(c: Rgb) -> String {
    format!("\x1b[38;2;{};{};{}m", c.0, c.1, c.2)
}

/// Returns an ANSI truecolor background escape sequence for the given RGB value.
pub fn bg_rgb(c: Rgb) -> String {
    format!("\x1b[48;2;{};{};{}m", c.0, c.1, c.2)
}

/// Returns an ANSI 256-color foreground escape sequence.
pub fn fg_256(code: u8) -> String {
    format!("\x1b[38;5;{code}m")
}

/// Returns the ANSI bold escape sequence.
pub fn bold() -> &'static str {
    "\x1b[1m"
}

/// Returns the ANSI dim escape sequence.
pub fn dim() -> &'static str {
    "\x1b[2m"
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
