//! Renders `move --propose`'s proposal (port of `src/views/propose.ts`;
//! contracts/cli.md "Proposal"): the current and proposed order side by side,
//! a reason per moved patch, the conflicts no order avoids, and the verified
//! conflict counts.

use crate::core::order::Proposal;
use crate::live::term::{Cell, TableOpts, Tone, paint, table};

fn indent(lines: Vec<String>, by: &str) -> Vec<String> {
    lines.into_iter().map(|l| format!("{by}{l}")).collect()
}

fn section(title: &str, lines: Vec<String>, color: bool) -> Vec<String> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut inner = vec![paint(title, Some(Tone::Bold), color)];
    inner.extend(indent(lines, "  "));
    let mut out = vec![String::new()];
    out.extend(indent(inner, "  "));
    out
}

fn with_files(name: &str, files: &[String]) -> String {
    if files.is_empty() {
        name.to_string()
    } else {
        format!("{name}: {}", files.join(", "))
    }
}

pub fn render(p: &Proposal, names: &[String], color: bool) -> Vec<String> {
    let entry = |index: usize, at: usize| Cell::plain(format!("{} {}", at + 1, names[index]));
    let rows: Vec<Vec<Cell>> = p
        .current
        .iter()
        .enumerate()
        .map(|(at, &index)| vec![entry(index, at), entry(p.proposed[at], at)])
        .collect();
    let mut lines = vec![
        format!(
            "merge order proposal {}",
            paint("(merge conflicts only; checks were not run)", Some(Tone::Dim), color)
        ),
        String::new(),
    ];
    lines.extend(indent(
        table(
            &["CURRENT", "PROPOSED"],
            &rows,
            TableOpts {
                color,
                columns: None,
                gap: 8,
            },
        ),
        "  ",
    ));
    lines.extend(section("moved:", p.reasons.clone(), color));
    lines.extend(section(
        "conflicts no order avoids (the next build hands them to the harness):",
        p.unavoidable
            .iter()
            .map(|u| with_files(&format!("{} and {}", names[u.a], names[u.b]), &u.files))
            .collect(),
        color,
    ));
    lines.extend(section(
        "conflicts with upstream alone (no order avoids them; rebase or fix the patch):",
        p.upstream
            .iter()
            .map(|u| with_files(&names[u.index], &u.files))
            .collect(),
        color,
    ));
    lines.extend(section(
        "skipped (in upstream already; they keep their place):",
        p.skipped.iter().map(|&i| names[i].clone()).collect(),
        color,
    ));
    lines.push(String::new());
    lines.push(format!(
        "  conflicts: current order {}, proposed order {}",
        p.counts.current, p.counts.proposed
    ));
    lines
}
