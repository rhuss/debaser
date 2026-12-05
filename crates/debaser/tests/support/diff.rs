//! Readable diffs for parity failures: bytes shown with escapes, lines
//! compared with a longest-common-subsequence diff.

/// `bytes` as text: printable UTF-8 kept, escape and control characters and
/// invalid bytes written as escapes, line breaks kept.
pub fn escape(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '\n' => out.push('\n'),
                '\x1b' => out.push_str("\\e"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\\' => out.push_str("\\\\"),
                c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
                c => out.push(c),
            }
        }
        for b in chunk.invalid() {
            out.push_str(&format!("\\x{b:02x}"));
        }
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
enum Op {
    Same(usize),
    Del(usize),
    Ins(usize),
}

/// The edit script from `a` to `b`.
fn script(a: &[&str], b: &[&str]) -> Vec<Op> {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (am, bm) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    let mut ops: Vec<Op> = (0..prefix).map(Op::Same).collect();
    if am.len().saturating_mul(bm.len()) <= 4_000_000 {
        // lcs[i][j]: the common subsequence length of am[i..] and bm[j..].
        let w = bm.len() + 1;
        let mut lcs = vec![0u32; (am.len() + 1) * w];
        for i in (0..am.len()).rev() {
            for j in (0..bm.len()).rev() {
                lcs[i * w + j] = if am[i] == bm[j] {
                    lcs[(i + 1) * w + j + 1] + 1
                } else {
                    lcs[(i + 1) * w + j].max(lcs[i * w + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < am.len() || j < bm.len() {
            if i < am.len() && j < bm.len() && am[i] == bm[j] {
                ops.push(Op::Same(prefix + i));
                i += 1;
                j += 1;
            } else if i < am.len() && (j == bm.len() || lcs[(i + 1) * w + j] >= lcs[i * w + j + 1]) {
                ops.push(Op::Del(prefix + i));
                i += 1;
            } else {
                ops.push(Op::Ins(prefix + j));
                j += 1;
            }
        }
    } else {
        ops.extend((0..am.len()).map(|i| Op::Del(prefix + i)));
        ops.extend((0..bm.len()).map(|j| Op::Ins(prefix + j)));
    }
    ops.extend((0..suffix).map(|k| Op::Same(a.len() - suffix + k)));
    ops
}

/// The longest line a diff shows, in characters.
const LINE_MAX: usize = 300;

fn cut(line: &str) -> String {
    match line.char_indices().nth(LINE_MAX) {
        Some((at, _)) => format!("{} ... ({} more characters)", &line[..at], line[at..].chars().count()),
        None => line.to_string(),
    }
}

/// Escaped terminal output with a line break before each synchronized frame,
/// so a diff shows frame by frame.
pub fn escape_frames(bytes: &[u8]) -> String {
    escape(bytes).replace("\\e[?2026h", "\n\\e[?2026h")
}

/// A diff of `a` (expected, `-`) and `b` (actual, `+`) with `context` lines
/// around each change, at most `max` lines long.
pub fn lines(a: &str, b: &str, context: usize, max: usize) -> String {
    let al: Vec<&str> = a.split('\n').collect();
    let bl: Vec<&str> = b.split('\n').collect();
    let ops = script(&al, &bl);
    let changed: Vec<bool> = ops.iter().map(|op| !matches!(op, Op::Same(_))).collect();
    let mut show = vec![false; ops.len()];
    for (k, _) in changed.iter().enumerate().filter(|(_, c)| **c) {
        for s in show
            .iter_mut()
            .take((k + context + 1).min(ops.len()))
            .skip(k.saturating_sub(context))
        {
            *s = true;
        }
    }
    let mut out = Vec::new();
    let mut gap = false;
    for (k, op) in ops.iter().enumerate() {
        if !show[k] {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() {
            out.push("  ...".to_string());
        }
        gap = false;
        out.push(match op {
            Op::Same(i) => format!("  {}", cut(al[*i])),
            Op::Del(i) => format!("- {}", cut(al[*i])),
            Op::Ins(j) => format!("+ {}", cut(bl[*j])),
        });
    }
    if out.len() > max {
        let more = out.len() - max;
        out.truncate(max);
        out.push(format!("  ... ({more} more lines)"));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    // The parity binary compiles this module without its #[test] functions.
    #[allow(unused_imports)]
    use super::*;

    #[test]
    fn escapes_show_control_characters_and_bad_bytes() {
        assert_eq!(escape(b"a\x1b[1mb\r\n\xff\x07"), "a\\e[1mb\\r\n\\xff\\u{7}");
    }

    #[test]
    fn a_changed_line_shows_with_context() {
        let a = "1\n2\n3\n4\n5\n6\n7";
        let b = "1\n2\n3\nfour\n5\n6\n7";
        assert_eq!(lines(a, b, 1, 50), "  3\n- 4\n+ four\n  5");
    }

    #[test]
    fn separate_changes_are_split_by_a_gap() {
        let a = "a\nb\nc\nd\ne\nf\ng";
        let b = "x\nb\nc\nd\ne\nf\ny";
        assert_eq!(lines(a, b, 1, 50), "- a\n+ x\n  b\n  ...\n  f\n- g\n+ y");
    }

    #[test]
    fn long_lines_are_cut_and_frames_start_lines() {
        let long = "x".repeat(LINE_MAX + 5);
        assert_eq!(
            lines(&long, "", 0, 10).lines().next().unwrap(),
            format!("- {} ... (5 more characters)", "x".repeat(LINE_MAX))
        );
        assert_eq!(escape_frames(b"a\x1b[?2026hb\x1b[?2026l"), "a\n\\e[?2026hb\\e[?2026l");
    }

    #[test]
    fn long_diffs_are_cut() {
        let a = (0..100).map(|i| i.to_string()).collect::<Vec<_>>().join("\n");
        let out = lines(&a, "", 0, 10);
        assert_eq!(out.lines().count(), 11);
        assert!(out.ends_with("(91 more lines)"));
    }
}
