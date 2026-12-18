//! Renders `list` as a table of the patches in merge order, or of the retired
//! ones, with each patch linked to its page on a terminal (port of
//! `src/views/list.ts`). A marked patch (one just added or moved) reads `>N` in
//! the `#` column, bold on a terminal.

use std::collections::BTreeSet;

use crate::core::patchlist::{Patch, RetiredPatch, Source};
use crate::live::term::{Cell, TableOpts, Tone, paint, table, title};
use crate::plugins::sources::github::branch_path;
use crate::plugins::sources::parse::{display, link};

/// Where a patch can be looked at: a PR's page, or a branch on GitHub. Own
/// branches link into the fork `origin` pushes to (`host/owner/repo`), when
/// that is on GitHub; anything else has no link.
pub fn patch_link(source: &Source, fork: Option<&str>) -> Option<String> {
    match source {
        Source::Branch { name } => fork
            .filter(|f| f.starts_with("github.com/"))
            .map(|f| format!("https://{f}/tree/{}", branch_path(name))),
        _ => link(source),
    }
}

/// Each kind of patch in its own color, so a list shows at a glance which are
/// PRs, own branches and branches from other forks.
pub fn kind_tone(s: &Source) -> Tone {
    match s {
        Source::Pr { .. } => Tone::Cyan,
        Source::Branch { .. } => Tone::Blue,
        Source::ForkBranch { .. } => Tone::Magenta,
    }
}

/// How the list is shown.
#[derive(Debug, Clone, Default)]
pub struct ListOpts {
    /// Show the retired patches instead of the live ones.
    pub retired: bool,
    /// List the retired patches below the live ones (else only count them).
    pub verbose: bool,
    /// `<remote>/<branch>` the patches merge onto.
    pub upstream: String,
    /// The fork `origin` pushes to, for own branches' links (terminal only).
    pub fork: Option<String>,
    pub color: bool,
    pub columns: Option<u16>,
    /// 0-based indices of the patches to mark.
    pub marked: BTreeSet<usize>,
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "es" }
}

fn name(s: &Source, o: &ListOpts) -> Cell {
    Cell {
        text: display(s),
        tone: Some(kind_tone(s)),
        url: patch_link(s, o.fork.as_deref()),
    }
}

fn dim(text: &str) -> Cell {
    Cell::toned(text, Some(Tone::Dim))
}

fn opts(o: &ListOpts) -> TableOpts {
    TableOpts {
        color: o.color,
        columns: o.columns,
        gap: 2,
    }
}

fn retired_table(retired: &[RetiredPatch], o: &ListOpts) -> Vec<String> {
    let rows: Vec<Vec<Cell>> = retired
        .iter()
        .map(|p| vec![name(&p.patch.source, o), dim(&p.retired), Cell::plain(p.reason.clone())])
        .collect();
    table(&["PATCH", "RETIRED", "REASON"], &rows, opts(o))
}

/// The list's lines.
pub fn render(patches: &[Patch], retired: &[RetiredPatch], o: &ListOpts) -> Vec<String> {
    let title = title(o.color);
    if o.retired {
        if retired.is_empty() {
            return vec!["no retired patches".into()];
        }
        let n = retired.len();
        let mut lines = vec![format!("{title} · {n} retired patch{}", plural(n)), String::new()];
        lines.extend(retired_table(retired, o));
        return lines;
    }
    if patches.is_empty() {
        let mut lines = vec!["no patches".to_string()];
        lines.extend(retired_section(retired, o));
        return lines;
    }
    let n = patches.len();
    let rows: Vec<Vec<Cell>> = patches
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let number = if o.marked.contains(&i) {
                Cell::toned(format!(">{}", i + 1), Some(Tone::Bold))
            } else {
                dim(&(i + 1).to_string())
            };
            let pinned = p.pin.as_ref().map(|pin| format!("(pinned {})", short(pin)));
            let check = p.acceptance.as_ref().map(|_| "(with check)".to_string());
            let substitute = p.substitution.as_ref().map(|copy| format!("(using {})", copy.branch));
            let text: Vec<String> = [Some(p.description.clone()), pinned, check, substitute]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect();
            vec![number, name(&p.source, o), dim(&p.added), Cell::plain(text.join(" "))]
        })
        .collect();
    let mut lines = vec![
        format!(
            "{title} · {n} patch{}, merged in this order onto {}",
            plural(n),
            o.upstream
        ),
        String::new(),
    ];
    lines.extend(table(&["#", "PATCH", "ADDED", "DESCRIPTION"], &rows, opts(o)));
    lines.extend(retired_section(retired, o));
    lines
}

/// The first seven characters of a commit id (`slice(0, 7)`).
fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// The retired patches below the live ones: listed with `--verbose`, else only counted.
fn retired_section(retired: &[RetiredPatch], o: &ListOpts) -> Vec<String> {
    if retired.is_empty() {
        return Vec::new();
    }
    let n = retired.len();
    if !o.verbose {
        return vec![
            String::new(),
            paint(
                &format!("{n} retired patch{}; list --verbose shows them", plural(n)),
                Some(Tone::Dim),
                o.color,
            ),
        ];
    }
    let mut lines = vec![String::new(), format!("{n} retired patch{}", plural(n)), String::new()];
    lines.extend(retired_table(retired, o));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(name: &str) -> Patch {
        Patch {
            source: Source::Branch { name: name.into() },
            description: format!("about {name}"),
            added: "2026-11-26".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        }
    }

    fn o() -> ListOpts {
        ListOpts {
            upstream: "upstream/main".into(),
            ..ListOpts::default()
        }
    }

    #[test]
    fn a_marked_row_reads_n_in_the_column_in_plain_output_too() {
        let patches = vec![patch("a"), patch("b"), patch("c")];
        let marked = ListOpts {
            marked: [1].into(),
            ..o()
        };
        assert_eq!(
            render(&patches, &[], &marked)[2..],
            [
                "#   PATCH  ADDED       DESCRIPTION",
                "1   a      2026-11-26  about a",
                ">2  b      2026-11-26  about b",
                "3   c      2026-11-26  about c",
            ]
        );
        // Without marks the column is as before.
        assert_eq!(render(&patches, &[], &o())[2], "#  PATCH  ADDED       DESCRIPTION");
    }

    #[test]
    fn a_marked_row_is_bold_on_a_terminal() {
        let patches = vec![patch("a"), patch("b"), patch("c")];
        let marked = ListOpts {
            marked: [0].into(),
            color: true,
            ..o()
        };
        let rows = render(&patches, &[], &marked);
        assert!(
            rows.iter()
                .find(|l| l.contains("about a"))
                .unwrap()
                .contains("\x1b[1m>1\x1b[0m")
        );
    }

    #[test]
    fn retired_patches_are_counted_below_the_list_and_listed_with_verbose() {
        let retired = vec![RetiredPatch {
            patch: patch("old"),
            retired: "2026-11-27".into(),
            reason: "merged upstream".into(),
        }];
        let plain = render(&[patch("a")], &retired, &o());
        assert_eq!(
            plain[plain.len() - 2..],
            ["", "1 retired patch; list --verbose shows them"]
        );
        let verbose = render(&[patch("a")], &retired, &ListOpts { verbose: true, ..o() });
        assert_eq!(
            verbose[verbose.len() - 5..],
            [
                "",
                "1 retired patch",
                "",
                "PATCH  RETIRED     REASON",
                "old    2026-11-27  merged upstream",
            ]
        );
        assert_eq!(render(&[], &[], &o()), ["no patches"]);
        assert_eq!(
            render(&[], &[], &ListOpts { retired: true, ..o() }),
            ["no retired patches"]
        );
    }
}
