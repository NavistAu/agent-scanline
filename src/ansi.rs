//! Control-character sanitisation and SGR-to-[`Cell`] fragment parsing.
//!
//! [`sanitize_text`] is the text-grade rule: it strips every
//! `char::is_control()` character and nothing else — the same control-char
//! skip `Canvas::put_str` applies before it measures width, so measured
//! display width and painted width always agree (spec §5). `put_str` also
//! skips zero-width characters, which `sanitize_text` does not filter; the
//! width reading is the true one. [`parse_fragment`] is the typed sibling
//! that actually understands ANSI escape sequences — SGR (`m`) changes
//! style state, every other sequence is discarded whole — so `grid`'s
//! `to_ansi_rows` output can be parsed back and checked cell-for-cell.

use crate::color::Rgb;
use crate::grid::{Cell, CellStyle};

// ─── sanitize_text ──────────────────────────────────────────────────────────

/// Removes every `char::is_control()` character (C0 incl. `\x1b`/`\t`/`\n`,
/// DEL, and C1 `U+0080..=U+009F`). Nothing else changes.
pub fn sanitize_text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

// ─── 16-colour table ────────────────────────────────────────────────────────

const ANSI_16: [Rgb; 16] = [
    Rgb(0x00, 0x00, 0x00), // 0 black
    Rgb(0xcd, 0x00, 0x00), // 1 red
    Rgb(0x00, 0xcd, 0x00), // 2 green
    Rgb(0xcd, 0xcd, 0x00), // 3 yellow
    Rgb(0x00, 0x00, 0xee), // 4 blue
    Rgb(0xcd, 0x00, 0xcd), // 5 magenta
    Rgb(0x00, 0xcd, 0xcd), // 6 cyan
    Rgb(0xe5, 0xe5, 0xe5), // 7 white
    Rgb(0x7f, 0x7f, 0x7f), // 8 bright black
    Rgb(0xff, 0x00, 0x00), // 9 bright red
    Rgb(0x00, 0xff, 0x00), // 10 bright green
    Rgb(0xff, 0xff, 0x00), // 11 bright yellow
    Rgb(0x5c, 0x5c, 0xff), // 12 bright blue
    Rgb(0xff, 0x00, 0xff), // 13 bright magenta
    Rgb(0x00, 0xff, 0xff), // 14 bright cyan
    Rgb(0xff, 0xff, 0xff), // 15 bright white
];

const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// Maps an xterm-256 palette index to RGB: 0..=15 the named table, 16..=231
/// the 6x6x6 colour cube, 232..=255 the 24-step grey ramp.
fn color_256(n: u8) -> Rgb {
    match n {
        0..=15 => ANSI_16[n as usize],
        16..=231 => {
            let i = n - 16;
            let r = i / 36;
            let g = (i / 6) % 6;
            let b = i % 6;
            Rgb(
                CUBE_LEVELS[r as usize],
                CUBE_LEVELS[g as usize],
                CUBE_LEVELS[b as usize],
            )
        }
        232..=255 => {
            let grey = 8 + 10 * (n as u16 - 232);
            let grey = grey as u8;
            Rgb(grey, grey, grey)
        }
    }
}

// ─── parse_fragment ─────────────────────────────────────────────────────────

/// Parses one fragment of text carrying ANSI escape sequences into styled
/// [`Cell`]s. Only CSI SGR (`ESC [ ... m`) sequences affect style; every
/// other recognized escape class (CSI non-`m`, OSC, DCS/SOS/PM/APC, nF, and
/// plain two-byte escapes) is discarded whole. A truncated sequence at end
/// of input is discarded silently — for an unterminated OSC or
/// DCS/SOS/PM/APC sequence (no BEL/ST before the fragment ends), that
/// silently swallows the rest of the input, not just a trailing fragment,
/// since there is no terminator left to resume scanning from. Never
/// produces a `'\0'` cell.
pub fn parse_fragment(s: &str) -> Vec<Cell> {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    let mut style = CellStyle::default();
    let mut cells = Vec::new();

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\x1b' {
            match classify_escape(&chars, i) {
                Some(EscapeSeq::Csi { end, final_byte }) => {
                    if final_byte == 'm' {
                        // params are chars[i+2..end-1] (between '[' and final byte)
                        let param_str: String = chars[i + 2..end - 1].iter().collect();
                        apply_sgr(&param_str, &mut style);
                    }
                    i = end;
                }
                Some(EscapeSeq::Other { end }) => {
                    i = end;
                }
                None => {
                    // Truncated/malformed: drop the rest of the input.
                    break;
                }
            }
            continue;
        }
        if ch.is_control() {
            i += 1;
            continue;
        }
        cells.push(Cell { ch, style });
        i += 1;
    }

    cells
}

/// Parses each row string with [`parse_fragment`] — the golden tests'
/// comparator against `CellGrid::to_ansi_rows` output.
pub fn parse_rows(ansi_rows: &[String]) -> Vec<Vec<Cell>> {
    ansi_rows.iter().map(|r| parse_fragment(r)).collect()
}

enum EscapeSeq {
    /// A CSI sequence `ESC [ ... final_byte`. `end` is the index just past
    /// the final byte.
    Csi { end: usize, final_byte: char },
    /// Any other recognized (and discarded) escape sequence. `end` is the
    /// index just past it.
    Other { end: usize },
}

/// Classifies the escape sequence starting at `chars[start]` (which must be
/// `\x1b`). Returns `None` if the sequence is truncated/malformed (runs off
/// the end of `chars` before completing).
fn classify_escape(chars: &[char], start: usize) -> Option<EscapeSeq> {
    let next = *chars.get(start + 1)?;
    match next {
        '[' => {
            // CSI: consume parameter/intermediate bytes until a final byte
            // in 0x40..=0x7E.
            let mut j = start + 2;
            loop {
                let c = *chars.get(j)?;
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    return Some(EscapeSeq::Csi {
                        end: j + 1,
                        final_byte: c,
                    });
                }
                j += 1;
            }
        }
        ']' => {
            // OSC: terminated by BEL (\x07) or ST (ESC \).
            let mut j = start + 2;
            loop {
                let c = *chars.get(j)?;
                if c == '\x07' {
                    return Some(EscapeSeq::Other { end: j + 1 });
                }
                if c == '\x1b' {
                    let term = *chars.get(j + 1)?;
                    if term == '\\' {
                        return Some(EscapeSeq::Other { end: j + 2 });
                    }
                }
                j += 1;
            }
        }
        'P' | 'X' | '^' | '_' => {
            // DCS/SOS/PM/APC: terminated by ST (ESC \).
            let mut j = start + 2;
            loop {
                let c = *chars.get(j)?;
                if c == '\x1b' {
                    let term = *chars.get(j + 1)?;
                    if term == '\\' {
                        return Some(EscapeSeq::Other { end: j + 2 });
                    }
                }
                j += 1;
            }
        }
        c if ('\u{20}'..='\u{2f}').contains(&c) => {
            // nF sequence: ESC, one or more intermediate bytes (0x20-0x2F),
            // then a final byte (0x30-0x7E) — e.g. `tput sgr0`'s `ESC ( B`.
            let mut j = start + 2;
            loop {
                let c = *chars.get(j)?;
                if ('\u{20}'..='\u{2f}').contains(&c) {
                    j += 1;
                    continue;
                }
                if ('\u{30}'..='\u{7e}').contains(&c) {
                    return Some(EscapeSeq::Other { end: j + 1 });
                }
                return None;
            }
        }
        _ => {
            // Two-byte escape: ESC + one char (whose second byte is not an
            // intermediate byte, so it can't be the start of an nF sequence).
            Some(EscapeSeq::Other { end: start + 2 })
        }
    }
}

/// Applies a `;`-separated SGR parameter string to `style`, mutating it in
/// place. An empty param list means `0` (reset). Unknown params are ignored.
fn apply_sgr(param_str: &str, style: &mut CellStyle) {
    let params: Vec<&str> = if param_str.is_empty() {
        vec![""]
    } else {
        param_str.split(';').collect()
    };

    let mut i = 0usize;
    while i < params.len() {
        let p = params[i];
        let n: Option<u32> = if p.is_empty() {
            Some(0)
        } else {
            p.parse().ok()
        };
        match n {
            Some(0) => *style = CellStyle::default(),
            Some(1) => style.bold = true,
            Some(2) => style.dim = true,
            Some(3) => style.italic = true,
            Some(4) => style.underline = true,
            Some(22) => {
                style.bold = false;
                style.dim = false;
            }
            Some(23) => style.italic = false,
            Some(24) => style.underline = false,
            Some(39) => style.fg = None,
            Some(49) => style.bg = None,
            Some(v @ 30..=37) => style.fg = Some(ANSI_16[(v - 30) as usize]),
            Some(v @ 90..=97) => style.fg = Some(ANSI_16[(v - 90 + 8) as usize]),
            Some(v @ 40..=47) => style.bg = Some(ANSI_16[(v - 40) as usize]),
            Some(v @ 100..=107) => style.bg = Some(ANSI_16[(v - 100 + 8) as usize]),
            Some(38) | Some(48) => {
                let is_fg = n == Some(38);
                if let Some(mode) = params.get(i + 1).and_then(|p| p.parse::<u32>().ok()) {
                    match mode {
                        5 => {
                            if let Some(idx) = params.get(i + 2).and_then(|p| p.parse::<u8>().ok())
                            {
                                let rgb = color_256(idx);
                                if is_fg {
                                    style.fg = Some(rgb);
                                } else {
                                    style.bg = Some(rgb);
                                }
                            }
                            i += 2;
                        }
                        2 => {
                            let r = params.get(i + 2).and_then(|p| p.parse::<u8>().ok());
                            let g = params.get(i + 3).and_then(|p| p.parse::<u8>().ok());
                            let b = params.get(i + 4).and_then(|p| p.parse::<u8>().ok());
                            if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                                let rgb = Some(Rgb(r, g, b));
                                if is_fg {
                                    style.fg = rgb;
                                } else {
                                    style.bg = rgb;
                                }
                            }
                            i += 4;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
}
