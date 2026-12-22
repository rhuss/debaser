//! Renders `move --propose`'s proposal (port of `src/views/propose.ts`;
//! contracts/cli.md "Proposal"): the current and proposed order side by side,
//! a reason per moved patch, the conflicts no order avoids, and the verified
//! conflict counts. On a terminal the moved patches stand out, the rest is
//! dimmed, each section has its color, and the counts and the verdict line are
//! green when they are good; plain output is unchanged.

use crate::core::order::Proposal;
use crate::live::render::{AMBER, GREEN, RED};
use crate::live::term::{Cell, TableOpts, Tone, paint, rgb, table};

fn indent(lines: Vec<String>, by: &str) -> Vec<String> {
    lines.into_iter().map(|l| format!("{by}{l}")).collect()
}

/// `text` bold and in `tone` on a terminal.
fn strong(text: &str, tone: Option<Tone>, color: bool) -> String {
    paint(&paint(text, Some(Tone::Bold), color), tone, color)
}

/// A section under its title: `head` in `tone`, then `(note)` dimmed.
fn section(head: &str, note: Option<&str>, tone: Option<Tone>, lines: Vec<String>, color: bool) -> Vec<String> {
    if lines.is_empty() {
        return Vec::new();
    }
    let title = match note {
        Some(note) => format!(
            "{} {}",
            strong(head, tone, color),
            paint(&format!("({note}):"), Some(Tone::Dim), color)
        ),
        None => strong(&format!("{head}:"), tone, color),
    };
    let mut inner = vec![title];
    inner.extend(indent(lines, "  "));
    let mut out = vec![String::new()];
    out.extend(indent(inner, "  "));
    out
}

fn with_files(name: &str, files: &[String], color: bool) -> String {
    if files.is_empty() {
        name.to_string()
    } else {
        format!("{name}: {}", paint(&files.join(", "), Some(Tone::Dim), color))
    }
}

/// A count of conflicts in green when there are none, else amber.
fn conflicts(n: usize, hex: &str, color: bool) -> String {
    let text = n.to_string();
    if !color {
        return text;
    }
    paint(
        &rgb(&text, if n == 0 { GREEN } else { hex }, true),
        Some(Tone::Bold),
        true,
    )
}

/// The counts line: the proposed count is green when it is lower, red when higher.
fn counts(current: usize, proposed: usize, color: bool) -> String {
    let better = match proposed.cmp(&current) {
        std::cmp::Ordering::Less => GREEN,
        std::cmp::Ordering::Equal => AMBER,
        std::cmp::Ordering::Greater => RED,
    };
    let dim = |t: &str| paint(t, Some(Tone::Dim), color);
    format!(
        "  {} {} {}{} {} {}",
        strong("conflicts:", None, color),
        dim("current order"),
        conflicts(current, AMBER, color),
        dim(","),
        dim("proposed order"),
        conflicts(proposed, better, color)
    )
}

pub fn render(p: &Proposal, names: &[String], color: bool) -> Vec<String> {
    let entry = |index: usize, at: usize, tone: Option<Tone>| Cell::toned(format!("{} {}", at + 1, names[index]), tone);
    // A patch that conflicts with upstream is red: it needs a rebase whatever the order.
    let tone = |index: usize, otherwise: Option<Tone>| {
        if p.upstream.iter().any(|u| u.index == index) {
            Some(Tone::Red)
        } else {
            otherwise
        }
    };
    // On a terminal an unchanged order is one column: two equal ones only hide that nothing moved.
    let unchanged = color && p.proposed == p.current;
    let rows: Vec<Vec<Cell>> = p
        .current
        .iter()
        .enumerate()
        .map(|(at, &index)| {
            if unchanged {
                return vec![entry(index, at, tone(index, None))];
            }
            let proposed = p.proposed[at];
            // Rows that kept their place are dimmed; a moved patch is cyan on the proposed side.
            let (current_tone, proposed_tone) = if proposed == index {
                (Some(Tone::Dim), Some(Tone::Dim))
            } else {
                (None, Some(Tone::Cyan))
            };
            vec![
                entry(index, at, tone(index, current_tone)),
                entry(proposed, at, tone(proposed, proposed_tone)),
            ]
        })
        .collect();
    let mut lines = vec![
        format!(
            "{} {}",
            strong("merge order proposal", None, color),
            paint("(merge conflicts only; checks were not run)", Some(Tone::Dim), color)
        ),
        String::new(),
    ];
    let header: &[&str] = if unchanged {
        &["ORDER (unchanged)"]
    } else {
        &["CURRENT", "PROPOSED"]
    };
    lines.extend(indent(
        table(
            header,
            &rows,
            TableOpts {
                color,
                columns: None,
                gap: 8,
            },
        ),
        "  ",
    ));
    lines.extend(section("moved", None, Some(Tone::Cyan), p.reasons.clone(), color));
    lines.extend(section(
        "conflicts no order avoids",
        Some("the next build hands them to the harness"),
        Some(Tone::Yellow),
        p.unavoidable
            .iter()
            .map(|u| with_files(&format!("{} and {}", names[u.a], names[u.b]), &u.files, color))
            .collect(),
        color,
    ));
    lines.extend(section(
        "conflicts with upstream alone",
        Some("no order avoids them; rebase or fix the patch"),
        Some(Tone::Red),
        p.upstream
            .iter()
            .map(|u| with_files(&names[u.index], &u.files, color))
            .collect(),
        color,
    ));
    lines.extend(section(
        "skipped",
        Some("in upstream already; they keep their place"),
        Some(Tone::Dim),
        p.skipped
            .iter()
            .map(|&i| paint(&names[i], Some(Tone::Dim), color))
            .collect(),
        color,
    ));
    lines.push(String::new());
    lines.push(counts(p.counts.current, p.counts.proposed, color));
    lines
}

/// How a verdict line of `move --propose` reads on a terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// A good end: a green check.
    Good,
    /// The proposal was not taken: amber.
    Warn,
    /// Nothing happened: dimmed.
    Quiet,
}

/// The line that ends the proposal, marked on a terminal.
pub fn verdict(text: &str, v: Verdict, color: bool) -> String {
    if !color {
        return text.to_string();
    }
    match v {
        Verdict::Good => format!("{} {}", rgb("✓", GREEN, true), paint(text, Some(Tone::Bold), true)),
        Verdict::Warn => format!("{} {}", rgb("◐", AMBER, true), rgb(text, AMBER, true)),
        Verdict::Quiet => paint(text, Some(Tone::Dim), true),
    }
}

/// Why the current order stays when nothing moved, dimmed after the verdict on
/// a terminal: the pairs that conflict whatever the order. Empty off a terminal.
pub fn why_unchanged(p: &Proposal, color: bool) -> String {
    let n = p.unavoidable.len();
    if !color || n == 0 {
        return String::new();
    }
    let pairs = if n == 1 {
        "1 pair conflicts whatever the order".to_string()
    } else {
        format!("{n} pairs conflict whatever the order")
    };
    paint(&format!(" ({pairs})"), Some(Tone::Dim), true)
}

/// `before`, the command `command` in bold, then `after`; the rest dimmed.
pub fn hint(before: &str, command: &str, after: &str, color: bool) -> String {
    format!(
        "{}{}{}",
        paint(before, Some(Tone::Dim), color),
        paint(command, Some(Tone::Bold), color),
        paint(after, Some(Tone::Dim), color)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::order::{Counts, Unavoidable, UpstreamConflict};

    fn proposal() -> Proposal {
        Proposal {
            current: vec![0, 1, 2],
            proposed: vec![1, 0, 2],
            reasons: vec!["b before a: fewer conflicts".into()],
            unavoidable: vec![Unavoidable {
                a: 0,
                b: 2,
                files: vec!["x.rs".into()],
            }],
            upstream: vec![UpstreamConflict {
                index: 2,
                files: vec!["u.rs".into()],
            }],
            skipped: vec![],
            counts: Counts {
                current: 2,
                proposed: 1,
            },
            kept: false,
        }
    }

    fn names() -> Vec<String> {
        ["a", "b", "c"].map(String::from).to_vec()
    }

    #[test]
    fn an_unchanged_order_is_one_column_on_a_terminal_and_two_in_plain_output() {
        let mut p = proposal();
        p.proposed = p.current.clone();
        let colored = render(&p, &names(), true);
        assert!(colored.iter().any(|l| l.contains("ORDER (unchanged)")));
        assert!(!colored.iter().any(|l| l.contains("PROPOSED")));
        assert!(colored.iter().any(|l| l.contains("1 a") && !l.contains("1 a        ")));
        assert_eq!(why_unchanged(&p, false), "");
        assert!(why_unchanged(&p, true).contains("(1 pair conflicts whatever the order)"));
        let plain = render(&p, &names(), false);
        assert!(plain.contains(&"  CURRENT        PROPOSED".to_string()), "{plain:?}");
    }

    #[test]
    fn plain_output_has_no_escape_codes_and_reads_as_before() {
        let lines = render(&proposal(), &names(), false);
        assert!(lines.iter().all(|l| !l.contains('\x1b')));
        assert_eq!(
            lines[0],
            "merge order proposal (merge conflicts only; checks were not run)"
        );
        assert!(lines.contains(&"  conflicts no order avoids (the next build hands them to the harness):".to_string()));
        assert!(lines.contains(&"    a and c: x.rs".to_string()));
        assert!(lines.contains(&"  moved:".to_string()));
        assert_eq!(lines.last().unwrap(), "  conflicts: current order 2, proposed order 1");
        assert_eq!(
            verdict("the order is unchanged", Verdict::Quiet, false),
            "the order is unchanged"
        );
        assert_eq!(hint("next: ", "debaser build", "", false), "next: debaser build");
    }

    #[test]
    fn on_a_terminal_moved_patches_stand_out_and_a_lower_count_is_green() {
        let lines = render(&proposal(), &names(), true);
        // Row 3 kept its place but conflicts with upstream: red on both sides.
        let kept = lines.iter().find(|l| l.contains("3 c")).unwrap();
        assert!(kept.contains("\x1b[31m3 c"), "{kept:?}");
        // Row 1 moved: plain on the current side, cyan on the proposed side.
        let moved = lines.iter().find(|l| l.contains("1 a")).unwrap();
        assert!(moved.contains("1 a") && !moved.contains("\x1b[2m1 a"), "{moved:?}");
        assert!(moved.contains("\x1b[36m1 b"), "{moved:?}");
        // The proposed count, lower than the current one, is green (#9ece6a).
        assert!(lines.last().unwrap().contains("\x1b[38;2;158;206;106m1"));
        assert!(verdict("done", Verdict::Good, true).contains('✓'));
    }
}
