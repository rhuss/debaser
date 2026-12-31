//! Text helpers with JavaScript semantics, where 0.1.2's output depends on them (R8).

/// `Math.round`: the nearest integer, with .5 going toward positive infinity.
pub fn js_round(x: f64) -> i64 {
    if !x.is_finite() {
        return 0;
    }
    let floor = x.floor();
    // `x - floor` is exact for every double, so 0.49999999999999994 stays below .5.
    (if x - floor >= 0.5 { floor + 1.0 } else { floor }) as i64
}

/// `Number.prototype.toFixed(digits)`: rounded on the exact value of the
/// double, a tie going to the larger magnitude (`(1.25).toFixed(1)` is `1.3`,
/// where Rust's `{:.1}` gives `1.2`). Numbers of 1e21 and up, and the
/// non-finite ones, print as `String(x)` does.
pub fn to_fixed(x: f64, digits: usize) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return crate::core::json::js_number_string(x);
    }
    // Every double's decimal expansion ends within 1074 fraction digits.
    let exact = format!("{:.1100}", x.abs());
    let (int, frac) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut kept: Vec<u8> = int.bytes().chain(frac.bytes().take(digits)).map(|b| b - b'0').collect();
    if frac.as_bytes().get(digits).is_some_and(|d| *d >= b'5') {
        let mut i = kept.len();
        loop {
            if i == 0 {
                kept.insert(0, 1);
                break;
            }
            i -= 1;
            if kept[i] == 9 {
                kept[i] = 0;
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    let text: String = kept.iter().map(|d| char::from(b'0' + d)).collect();
    let (whole, part) = text.split_at(text.len() - digits);
    let sign = if x < 0.0 { "-" } else { "" };
    if digits == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{part}")
    }
}

/// Whether `String.prototype.trim` removes `c`: ECMAScript's WhiteSpace and
/// LineTerminator (the set Bun 1.4 trims; U+FEFF yes, U+0085 no).
pub fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// JavaScript's `s.trim()`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(js_space)
}

/// JavaScript's `s.trimStart()`.
pub fn js_trim_start(s: &str) -> &str {
    s.trim_start_matches(js_space)
}

/// JavaScript's `s.trimEnd()`.
pub fn js_trim_end(s: &str) -> &str {
    s.trim_end_matches(js_space)
}

/// A string's JavaScript `.length`: its UTF-16 code units.
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// JavaScript's `s.padEnd(len)`: spaces up to `len` UTF-16 code units.
pub fn pad_end_utf16(s: &str, len: usize) -> String {
    let have = utf16_len(s);
    if have >= len {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + len - have);
    out.push_str(s);
    out.extend(std::iter::repeat_n(' ', len - have));
    out
}

const ESC: char = '\u{1b}';

/// A streaming UTF-8 decoder (`new TextDecoder().decode(chunk, { stream: true })`):
/// a character split across two chunks is kept until it is whole, bytes that
/// are not UTF-8 become U+FFFD, one per maximal invalid subsequence, and a
/// byte order mark at the very start of the stream is dropped (`ignoreBOM`
/// false). An incomplete character at the very end is never flushed, as 0.1.2
/// never flushed its decoders.
#[derive(Debug, Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
    /// The stream's first character was decoded (the byte order mark is checked).
    started: bool,
}

impl Utf8Stream {
    /// Decodes `chunk` after the bytes left over from the chunks before it.
    pub fn decode(&mut self, chunk: &[u8]) -> String {
        let mut bytes = std::mem::take(&mut self.pending);
        bytes.extend_from_slice(chunk);
        let mut out = String::with_capacity(bytes.len());
        let mut rest = &bytes[..];
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    out.push_str(text);
                    break;
                }
                Err(e) => {
                    let (valid, after) = rest.split_at(e.valid_up_to());
                    // The first `valid_up_to` bytes are valid UTF-8.
                    out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    match e.error_len() {
                        Some(n) => {
                            out.push('\u{fffd}');
                            rest = &after[n..];
                        }
                        None => {
                            self.pending = after.to_vec();
                            break;
                        }
                    }
                }
            }
        }
        if !self.started && !out.is_empty() {
            self.started = true;
            if let Some(text) = out.strip_prefix('\u{feff}') {
                return text.to_string();
            }
        }
        out
    }
}

/// Whether JavaScript's `.` (without the `s` flag) refuses `c`.
fn line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Control and bidi characters made visible as `\u....`, so a question shows
/// what really runs or what really goes (the trust question, the publish
/// consent): no escape sequence in text from outside can redraw it.
pub fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let n = c as u32;
        if n <= 0x1f || (0x7f..=0x9f).contains(&n) || (0x202a..=0x202e).contains(&n) || (0x2066..=0x2069).contains(&n) {
            out.push_str(&format!("\\u{n:04x}"));
        } else {
            out.push(c);
        }
    }
    out
}

/// Text from outside (step output, harness text) without escape sequences, and
/// with control characters turned into spaces (`src/live/render.ts:43-45`):
/// CSI sequences, OSC sequences (to BEL, ST or the next escape) and any other
/// two-character escape are dropped.
pub fn clean(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ESC
            && let Some(end) = escape_end(&chars, i)
        {
            i = end;
            continue;
        }
        let c = chars[i];
        out.push(if (c as u32) < 0x20 || c == '\u{7f}' { ' ' } else { c });
        i += 1;
    }
    out
}

/// The index just past the escape sequence starting at `start`, by the
/// alternatives of render.ts's `escapes` pattern in order; `None` when no
/// alternative matches (a lone escape at the end, or before a line break).
fn escape_end(chars: &[char], start: usize) -> Option<usize> {
    let at = |i: usize| chars.get(i).copied();
    match at(start + 1) {
        // \x1b\[[0-?]*[ -/]*[@-~]
        Some('[') => {
            let mut i = start + 2;
            while at(i).is_some_and(|c| ('0'..='?').contains(&c)) {
                i += 1;
            }
            while at(i).is_some_and(|c| (' '..='/').contains(&c)) {
                i += 1;
            }
            if at(i).is_some_and(|c| ('@'..='~').contains(&c)) {
                return Some(i + 1);
            }
            // Falls through to \x1b. : the escape and the bracket go.
            Some(start + 2)
        }
        // \x1b\][^\x07\x1b]*(?:\x07|\x1b\\)?
        Some(']') => {
            let mut i = start + 2;
            while at(i).is_some_and(|c| c != '\u{7}' && c != ESC) {
                i += 1;
            }
            match at(i) {
                Some('\u{7}') => Some(i + 1),
                Some(ESC) if at(i + 1) == Some('\\') => Some(i + 2),
                _ => Some(i),
            }
        }
        // \x1b.
        Some(c) if !line_terminator(c) => Some(start + 2),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_fixed_rounds_ties_up_as_javascript_does() {
        assert_eq!(to_fixed(1.25, 1), "1.3");
        assert_eq!(to_fixed(51.04, 1), "51.0");
        assert_eq!(to_fixed(51.05, 1), "51.0");
        assert_eq!(to_fixed(9.96, 1), "10.0");
        assert_eq!(to_fixed(1.0, 1), "1.0");
        assert_eq!(to_fixed(0.05, 1), "0.1");
        assert_eq!(to_fixed(2.5, 0), "3");
        assert_eq!(to_fixed(-1.25, 1), "-1.3");
        assert_eq!(to_fixed(1e21, 1), "1e+21");
    }

    #[test]
    fn js_round_sends_halves_toward_positive_infinity() {
        assert_eq!(js_round(2.5), 3);
        assert_eq!(js_round(-2.5), -2);
        assert_eq!(js_round(-2.6), -3);
        assert_eq!(js_round(0.49999999999999994), 0);
        assert_eq!(js_round(-0.5), 0);
        assert_eq!(js_round(1.4), 1);
        assert_eq!(js_round(f64::NAN), 0);
    }

    #[test]
    fn lengths_and_padding_count_utf16_code_units() {
        assert_eq!(utf16_len("abc"), 3);
        assert_eq!(utf16_len("é"), 1);
        assert_eq!(utf16_len("😀"), 2);
        assert_eq!(utf16_len("漢字"), 2);
        assert_eq!(pad_end_utf16("😀", 4), "😀  ");
        assert_eq!(pad_end_utf16("abcdef", 3), "abcdef");
        assert_eq!(pad_end_utf16("", 2), "  ");
    }

    #[test]
    fn clean_drops_escapes_and_turns_controls_into_spaces() {
        assert_eq!(clean("\x1b[1;31mred\x1b[0m"), "red");
        assert_eq!(clean("a\tb\rc\x7fd"), "a b c d");
        assert_eq!(clean("\x1b]8;;https://x\x1b\\link\x1b]8;;\x07"), "link");
        assert_eq!(clean("\x1b]title"), "");
        assert_eq!(clean("\x1b]t\x1bXrest"), "rest", "an OSC ended by another escape");
        assert_eq!(clean("\x1b7saved\x1b8"), "saved");
        assert_eq!(clean("\x1b[12"), "12", "an unfinished CSI loses only its introducer");
        assert_eq!(clean("end\x1b"), "end ");
        assert_eq!(
            clean("a\x1b\nb"),
            "a  b",
            "an escape before a line break stays a control"
        );
    }

    #[test]
    fn visible_shows_controls_escapes_and_bidi_overrides_as_their_escape_text() {
        // An ANSI color and an OSC hyperlink sequence: nothing can redraw the line.
        assert_eq!(visible("a\u{1b}[31mb"), "a\\u001b[31mb");
        assert_eq!(
            visible("\u{1b}]8;;https://x\u{1b}\\link\u{1b}]8;;\u{7}"),
            "\\u001b]8;;https://x\\u001b\\link\\u001b]8;;\\u0007"
        );
        // DEL and C1 controls, and the bidi overrides that reorder text.
        assert_eq!(visible("v1\u{202e} (now 0000000"), "v1\\u202e (now 0000000");
        assert_eq!(visible("\u{7f}\u{9b}\u{2066}"), "\\u007f\\u009b\\u2066");
        // Everything else passes through as it is.
        assert_eq!(visible("plain é text"), "plain é text");
        assert_eq!(visible(""), "");
    }

    #[test]
    fn the_stream_decoder_joins_split_characters_and_replaces_invalid_bytes() {
        let mut d = Utf8Stream::default();
        // "é" is C3 A9, split across two chunks.
        assert_eq!(d.decode(b"caf\xc3"), "caf");
        assert_eq!(d.decode(b"\xa9 ok"), "\u{e9} ok");
        assert_eq!(d.decode(b"caf\xe9 \xff\xfe ok"), "caf\u{fffd} \u{fffd}\u{fffd} ok");
        // A truncated three-byte sequence followed by ASCII is one replacement.
        assert_eq!(d.decode(b"\xe2\x82x"), "\u{fffd}x");
        assert_eq!(d.decode(b"\xf0\x9f"), "");
        assert_eq!(d.decode(b"\x98\x80!"), "\u{1f600}!");
        // An incomplete character at the end is never flushed.
        assert_eq!(d.decode(b"\xe2\x82"), "");
    }

    #[test]
    fn the_stream_decoder_drops_a_byte_order_mark_only_at_the_start_of_the_stream() {
        let mut d = Utf8Stream::default();
        // Split across chunks, as a pipe may deliver it.
        assert_eq!(d.decode(b"\xef\xbb"), "");
        assert_eq!(d.decode(b"\xbfhi \xef\xbb\xbf"), "hi \u{feff}");
        assert_eq!(d.decode(b"\xef\xbb\xbfagain"), "\u{feff}again");
        let mut invalid_first = Utf8Stream::default();
        assert_eq!(invalid_first.decode(b"\xff\xef\xbb\xbf"), "\u{fffd}\u{feff}");
    }
}
