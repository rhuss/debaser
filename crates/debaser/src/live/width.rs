//! Display widths of text on a terminal (R8): how many cells `Bun.stringWidth`
//! gives a string, and cutting text to a number of cells with `…`.
//!
//! Escape sequences take no cells: CSI sequences (`ESC [` … final byte) and
//! OSC sequences (`ESC ]` … BEL or `ESC \`, as in OSC 8 links). The rest is
//! measured per grapheme cluster: control characters and zero-width characters
//! take none, East Asian wide and fullwidth characters and emoji presentations
//! take two, everything else one.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthChar;

const ESC: char = '\u{1b}';

/// `text` without its CSI and OSC escape sequences.
fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        if c != ESC {
            out.push(c);
            continue;
        }
        match it.peek() {
            Some('[') => {
                it.next();
                // Parameters and intermediates, up to the final byte.
                for c in it.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                it.next();
                while let Some(c) = it.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == ESC {
                        if it.peek() == Some(&'\\') {
                            it.next();
                        }
                        break;
                    }
                }
            }
            // A lone escape, or one this view never writes: it takes no cell.
            _ => {}
        }
    }
    out
}

/// Characters that take no cell although they are not combining marks.
fn zero_width(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{e0000}'..='\u{e0fff}'
    ) || (c as u32) < 0x20
        || ('\u{7f}'..='\u{9f}').contains(&c)
}

fn regional_indicator(c: char) -> bool {
    ('\u{1f1e6}'..='\u{1f1ff}').contains(&c)
}

/// The cells one grapheme cluster takes.
fn cluster_width(g: &str) -> usize {
    let mut chars = g.chars();
    let Some(first) = chars.next() else { return 0 };
    let rest: Vec<char> = chars.collect();
    // An emoji presentation (VS16), a flag or a ZWJ sequence is one wide picture.
    if rest.contains(&'\u{fe0f}') {
        return 2;
    }
    if regional_indicator(first) && rest.first().is_some_and(|c| regional_indicator(*c)) {
        return 2;
    }
    if zero_width(first) {
        // A cluster led by a zero-width character: what follows it may still show.
        return rest.iter().map(|c| char_width(*c)).sum();
    }
    let base = char_width(first);
    // A ZWJ sequence joins pictures into one (`👁‍🗨` even joins two text-style
    // ones); a ZWJ at the end joins nothing.
    if rest
        .iter()
        .position(|c| *c == '\u{200d}')
        .is_some_and(|i| i + 1 < rest.len())
    {
        return 2;
    }
    // A text presentation (VS15) takes one cell.
    if rest.contains(&'\u{fe0e}') {
        return 1;
    }
    base
}

fn char_width(c: char) -> usize {
    match c {
        // Where Bun's tables differ from `unicode-width`'s: line and paragraph
        // separators and the halfwidth Hangul filler take a cell, the Hangul
        // tone marks two.
        '\u{2028}' | '\u{2029}' | '\u{ffa0}' => return 1,
        '\u{302e}' | '\u{302f}' => return 2,
        _ => {}
    }
    if zero_width(c) {
        return 0;
    }
    c.width().unwrap_or(0)
}

/// The cells `text` takes on screen: wide characters count two, combining
/// marks and escape sequences none.
pub fn width(text: &str) -> usize {
    let shown = visible(text);
    shown.graphemes(true).map(cluster_width).sum()
}

/// `text` cut to at most `room` cells, ending in `…` when cut.
pub fn fit(text: &str, room: usize) -> String {
    if width(text) <= room {
        return text.to_string();
    }
    cut(text, room)
}

/// `text` cut at `room - 1` cells plus `…`, whole grapheme clusters only.
pub fn cut(text: &str, room: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for g in text.graphemes(true) {
        let w = width(g);
        if used + w > room.saturating_sub(1) {
            break;
        }
        out.push_str(g);
        used += w;
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_sequences_take_no_cells_and_wide_characters_two() {
        assert_eq!(width("plain"), 5);
        assert_eq!(width("\x1b[2mdim\x1b[0m"), 3);
        assert_eq!(width("\x1b]8;;https://x\x1b\\\x1b[4mlink\x1b[24m\x1b]8;;\x1b\\"), 4);
        assert_eq!(width("日本語"), 6);
        assert_eq!(width("café"), 4);
        assert_eq!(width("✓ clean"), 7);
    }

    /// Every entry of the corpus recorded from `Bun.stringWidth` (T009).
    #[test]
    fn widths_match_bun_on_the_whole_corpus() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/width-corpus.json");
        let data: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let wrong: Vec<String> = data
            .iter()
            .filter_map(|e| {
                let text = e["text"].as_str().unwrap();
                let want = e["width"].as_u64().unwrap() as usize;
                let got = width(text);
                (got != want).then(|| format!("{text:?}: Bun {want}, here {got}"))
            })
            .collect();
        assert!(
            wrong.is_empty(),
            "{} of {} differ:\n{}",
            wrong.len(),
            data.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn fit_cuts_with_an_ellipsis_only_when_needed() {
        assert_eq!(fit("abcdef", 6), "abcdef");
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("日本語", 4), "日…");
    }
}
