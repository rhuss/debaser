//! Renders `status` as one table row per patch (port of `src/views/status.ts`):
//! how it merges onto upstream, where its own branch stands, its PR and the
//! last build's results, with conflicting files and hints below.

use serde::Serialize;

use crate::core::runstate::{Divergence, Held};
use crate::live::term::{Cell, TableOpts, Tone, link, paint, table, title};
use crate::live::width::width;

/// Where an own branch stands; `None` in a row for patches that aren't own branches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Own {
    Current {
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    Pending {
        command: String,
    },
    Behind {
        conflicts: bool,
    },
    Worktree {
        path: String,
        #[serde(rename = "rebasableThere")]
        rebasable_there: bool,
    },
    /// The local branch and origin's copy have diverged; in memory, what the
    /// end block needs (spec 011).
    Diverged {
        #[serde(skip)]
        divergence: Option<Divergence>,
    },
    /// The local branch is an older copy of origin's (spec 008): the next run
    /// takes origin's copy, unless a worktree has it checked out, rebases or
    /// bisects it (`held`, where and why, for the end block; spec 011).
    Stale {
        #[serde(skip)]
        held: Option<Held>,
    },
    Checking,
    Other {
        reason: String,
    },
}

impl Own {
    pub fn kind(&self) -> &'static str {
        match self {
            Own::Current { .. } => "current",
            Own::Pending { .. } => "pending",
            Own::Behind { .. } => "behind",
            Own::Worktree { .. } => "worktree",
            Own::Diverged { .. } => "diverged",
            Own::Stale { .. } => "stale",
            Own::Checking => "checking",
            Own::Other { .. } => "other",
        }
    }
}

/// One patch's row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub patch: String,
    /// `None`: not fetched yet.
    pub clean: Option<bool>,
    pub files: Vec<String>,
    pub own: Option<Own>,
    /// The patch's page (PR or branch), linked from its name on a terminal.
    pub url: Option<String>,
    /// The PR's live state, `UNKNOWN` when gh can't say, or `None` for a patch that is no PR.
    pub pr: Option<String>,
    pub pinned: Option<String>,
    /// The last build's results for the patch: its checks and its acceptance check.
    pub checks: Option<String>,
    pub acceptance: Option<String>,
    /// Upstream commits since the patch's base.
    pub behind: Option<u64>,
}

/// A stopped or running run, as `status --json` prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInfo {
    #[serde(rename = "where")]
    pub place: String,
    pub next: String,
    pub started_at: String,
    pub report: String,
}

/// The command holding the lock right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Running {
    pub command: String,
    pub pid: i64,
    pub started_at: String,
}

/// The published branch as of the last fetch (spec 009, FR-019).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Published {
    /// `<remote>/<branch>`.
    pub target: String,
    /// The head's short commit and age, when the branch was fetched and exists.
    pub head: Option<(String, String)>,
    /// The short head debaser recorded, when its commit is not in the repository.
    pub missing: Option<String>,
    /// The last fetch found that the branch does not exist.
    pub absent: bool,
    /// The head's content is the last build's.
    pub holds: bool,
    /// Commits on it debaser did not publish.
    pub foreign: usize,
}

impl Published {
    /// The one line `status` shows under its header.
    pub fn line(&self) -> String {
        let Some((short, age)) = &self.head else {
            return if let Some(short) = &self.missing {
                format!("published {short} (not in this repository; status --fetch fetches it)")
            } else if self.absent {
                format!("published: {} does not exist yet", self.target)
            } else {
                format!("published: {} not fetched yet; status --fetch fetches it", self.target)
            };
        };
        let mut parts = vec![
            format!("published {short} ({age})"),
            if self.holds {
                "holds the last build".to_string()
            } else {
                "differs from the last build".to_string()
            },
        ];
        if self.foreign > 0 {
            parts.push(format!(
                "{} {} debaser did not publish",
                self.foreign,
                if self.foreign == 1 { "commit" } else { "commits" }
            ));
        }
        parts.join(" · ")
    }
}

/// What `status` shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    /// Set while a run is stopped or in progress.
    pub run: Option<RunInfo>,
    /// The command holding the lock right now, when its process is alive.
    pub running: Option<Running>,
    /// The upstream ref's name and its tip; tip `None` when not fetched yet.
    pub upstream_name: String,
    pub upstream_tip: Option<String>,
    pub rows: Vec<Row>,
    /// Upstream commits since the last build: outer `None` when not known at
    /// all (no upstream), inner `None` without a build.
    pub since_build: Option<Option<u64>>,
    /// Why own branches aren't rebased at all, if so.
    pub note: Option<String>,
    pub home: String,
    /// The published branch, only with a publish target.
    pub publish: Option<Published>,
    /// The own-branch block (spec 011, FR-017): what is left to do for held
    /// older copies and divergences, below the hints.
    pub own_block: Vec<String>,
}

/// How many conflicting files a row lists before it counts the rest.
const SHOWN_FILES: usize = 3;

/// A worktree under `.claude/worktrees/` by its name, anything else with `~` for home.
pub fn short_path(path: &str, home: &str) -> String {
    let marker = "/.claude/worktrees/";
    if let Some(at) = path.rfind(marker) {
        let rest = &path[at + marker.len()..];
        if !rest.contains('/') {
            return rest.to_string();
        }
    }
    if !home.is_empty() && (path == home || path.starts_with(&format!("{home}/"))) {
        return format!("~{}", &path[home.len()..]);
    }
    path.to_string()
}

/// A file derived from others: a translation or a generated file.
fn derived(f: &str) -> bool {
    f.starts_with("locales/") || f.contains("/locales/") || f.contains(".generated.")
}

/// Source files before translations and generated files, which follow from them.
fn by_interest(files: &[String]) -> Vec<&str> {
    let (mut first, rest): (Vec<&str>, Vec<&str>) = files.iter().map(String::as_str).partition(|f| !derived(f));
    first.extend(rest);
    first
}

pub fn file_summary(files: &[String]) -> String {
    let ordered = by_interest(files);
    let shown = ordered.iter().take(SHOWN_FILES).copied().collect::<Vec<_>>().join(", ");
    if ordered.len() > SHOWN_FILES {
        format!("{shown}, … +{}", ordered.len() - SHOWN_FILES)
    } else {
        shown
    }
}

fn upstream_cell(r: &Row) -> Cell {
    match r.clean {
        None => Cell::toned("? not fetched", Some(Tone::Dim)),
        Some(true) => Cell::toned("✓ clean", Some(Tone::Green)),
        Some(false) => {
            let n = r.files.len();
            Cell::toned(
                format!("✗ {n} conflict{}", if n == 1 { "" } else { "s" }),
                Some(Tone::Red),
            )
        }
    }
}

fn own_cell(own: Option<&Own>, home: &str) -> Cell {
    let Some(own) = own else {
        return Cell::toned("-", Some(Tone::Dim));
    };
    match own {
        Own::Current { reason } => Cell::toned(
            reason.as_ref().map_or("✓ up to date".to_string(), |r| format!("✓ {r}")),
            Some(Tone::Green),
        ),
        Own::Pending { .. } => Cell::toned("! rebased, push pending", Some(Tone::Yellow)),
        Own::Behind { conflicts: true } => Cell::toned("✗ behind, conflicts", Some(Tone::Red)),
        Own::Behind { conflicts: false } => Cell::toned("! behind upstream", Some(Tone::Yellow)),
        Own::Worktree { path, rebasable_there } => Cell::plain(format!(
            "· in worktree {}{}",
            short_path(path, home),
            if *rebasable_there { "" } else { " (origin is ahead)" }
        )),
        Own::Diverged { .. } => Cell::toned("! diverged from origin", Some(Tone::Yellow)),
        // No warning: the next build uses origin's copy (spec 011, FR-017).
        Own::Stale { held: None } => Cell::toned("older copy of origin", Some(Tone::Dim)),
        Own::Stale { held: Some(_) } => Cell::toned("older copy, checked out", Some(Tone::Dim)),
        Own::Checking => Cell::plain("· rebasing, checking"),
        Own::Other { reason } => Cell::toned(format!("! {reason}"), Some(Tone::Yellow)),
    }
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

pub fn render(v: &View, color: bool) -> Vec<String> {
    let dim = |text: &str| paint(text, Some(Tone::Dim), color);
    let home = v.home.as_str();
    let mut lines: Vec<String> = Vec::new();

    // A live lock holder means the run is still going: no continue or rollback hint.
    let running = v.running.as_ref();
    let state = match (running, &v.run) {
        (Some(r), run) => format!(
            "running: {} (pid {}){}",
            r.command,
            r.pid,
            run.as_ref().map(|x| format!(" while {}", x.place)).unwrap_or_default()
        ),
        (None, Some(run)) => format!("stopped while {}", run.place),
        (None, None) => "no run in progress".into(),
    };
    let tone = if running.is_some() {
        Some(Tone::Cyan)
    } else if v.run.is_some() {
        Some(Tone::Yellow)
    } else {
        None
    };
    let mut head = vec![title(color), paint(&state, tone, color)];
    if let Some(tip) = &v.upstream_tip {
        head.push(format!("upstream {} @ {}", v.upstream_name, short(tip)));
    }
    lines.push(head.join(" · "));
    if let Some(started) = running.map(|r| &r.started_at).or(v.run.as_ref().map(|r| &r.started_at)) {
        lines.push(format!("  {}  {started}", dim("started")));
    }
    if let Some(run) = &v.run {
        lines.push(format!("  {}  {}", dim("report "), short_path(&run.report, home)));
        if running.is_none() {
            lines.push(format!("  {}  {}", dim("next   "), run.next));
        }
    }
    if let Some(p) = &v.publish {
        lines.push(p.line());
    }
    if v.upstream_tip.is_none() {
        lines.push(String::new());
        lines.push(format!("{} not fetched yet; build to check patches", v.upstream_name));
        return lines;
    }
    if v.rows.is_empty() {
        return lines;
    }
    if let Some(since) = v.since_build {
        lines.push(match since {
            None => "no build yet".into(),
            Some(n) => format!(
                "{n} upstream commit{} since the last build",
                if n == 1 { "" } else { "s" }
            ),
        });
    }
    // One row per patch: how it merges, its own branch, its PR and the last build's results.
    let pinned = v.rows.iter().any(|r| r.pinned.is_some());
    let rows: Vec<Vec<Cell>> = v
        .rows
        .iter()
        .map(|r| {
            let pr_tone = match r.pr.as_deref() {
                Some("MERGED") => Some(Tone::Green),
                Some("CLOSED") => Some(Tone::Red),
                Some(pr) if pr != "UNKNOWN" => None,
                _ => Some(Tone::Dim),
            };
            let checks_tone = match r.checks.as_deref() {
                Some("pass") => Some(Tone::Green),
                Some("fail") => Some(Tone::Red),
                _ => Some(Tone::Dim),
            };
            let acceptance = r.acceptance.as_deref().filter(|a| !a.is_empty() && *a != "none");
            let acceptance_tone = match acceptance {
                Some("pass" | "fixed") => Some(Tone::Green),
                Some("fail") => Some(Tone::Red),
                _ => Some(Tone::Dim),
            };
            let mut cells = vec![
                Cell {
                    text: r.patch.clone(),
                    tone: None,
                    url: r.url.clone(),
                },
                upstream_cell(r),
                own_cell(r.own.as_ref(), home),
                Cell::toned(r.pr.as_ref().map_or("not a PR".into(), |p| p.to_lowercase()), pr_tone),
                Cell::toned(r.behind.map_or("?".into(), |b| b.to_string()), Some(Tone::Dim)),
                Cell::toned(r.checks.clone().unwrap_or_else(|| "-".into()), checks_tone),
                Cell::toned(acceptance.unwrap_or("-"), acceptance_tone),
            ];
            if pinned {
                cells.push(Cell::toned(
                    r.pinned
                        .as_deref()
                        .map_or(String::new(), |p| format!("pinned {}", short(p))),
                    Some(Tone::Dim),
                ));
            }
            cells
        })
        .collect();
    let mut header = vec![
        "PATCH",
        "UPSTREAM",
        "OWN BRANCH",
        "PR",
        "BEHIND",
        "CHECKS",
        "PATCH CHECK",
    ];
    if pinned {
        header.push("");
    }
    lines.push(String::new());
    lines.extend(table(&header, &rows, TableOpts::new(color)));

    let conflicting: Vec<&Row> = v
        .rows
        .iter()
        .filter(|r| r.clean == Some(false) && !r.files.is_empty())
        .collect();
    if !conflicting.is_empty() {
        let w = conflicting.iter().map(|r| width(&r.patch)).max().unwrap_or(0) + 2;
        lines.push(String::new());
        lines.push(paint("Conflicts", Some(Tone::Bold), color));
        for r in conflicting {
            lines.push(format!(
                "  {}{}{}",
                link(&r.patch, r.url.as_deref(), color),
                " ".repeat(w - width(&r.patch)),
                file_summary(&r.files)
            ));
        }
    }

    let mut hints: Vec<String> = Vec::new();
    for r in &v.rows {
        if let Some(Own::Pending { command }) = &r.own {
            hints.push(format!("{} was rebased earlier; push it with: {command}", r.patch));
        }
    }
    if v.rows.iter().any(|r| matches!(r.own, Some(Own::Behind { .. }))) {
        hints.push("Branches behind upstream: `rebase` updates them.".into());
    }
    if v.rows.iter().any(|r| {
        matches!(
            r.own,
            Some(Own::Worktree {
                rebasable_there: true,
                ..
            })
        )
    }) {
        hints.push("Branches in a worktree: `rebase --in-worktree` rebases them there.".into());
    }
    if v.rows.iter().any(|r| matches!(r.own, Some(Own::Stale { held: None }))) {
        hints.push("Older copies of origin: the next build or rebase takes origin's copy.".into());
    }
    if let Some(note) = &v.note {
        hints.push(format!("Own branches: {note}"));
    }
    if !hints.is_empty() || !v.own_block.is_empty() {
        lines.push(String::new());
        lines.extend(hints.iter().map(|h| dim(h)));
        // Commands to copy: as they are, never dimmed or cut.
        lines.extend(v.own_block.iter().cloned());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_shortened_to_its_worktree_name_or_home() {
        assert_eq!(short_path("/r/.claude/worktrees/fix", "/home/me"), "fix");
        assert_eq!(short_path("/home/me/src/x", "/home/me"), "~/src/x");
        assert_eq!(short_path("/home/me", "/home/me"), "~");
        assert_eq!(short_path("/home/meier/x", "/home/me"), "/home/meier/x");
    }

    #[test]
    fn conflicting_files_list_sources_first_and_count_the_rest() {
        let files: Vec<String> = ["locales/de.json", "a.ts", "x.generated.ts", "b.ts", "c.ts"]
            .map(String::from)
            .to_vec();
        assert_eq!(file_summary(&files), "a.ts, b.ts, c.ts, … +2");
        assert_eq!(file_summary(&files[..2]), "a.ts, locales/de.json");
    }

    #[test]
    fn the_published_line_says_where_the_published_branch_stands() {
        let mut p = Published {
            target: "downstream/main".into(),
            ..Published::default()
        };
        assert_eq!(
            p.line(),
            "published: downstream/main not fetched yet; status --fetch fetches it"
        );
        p.absent = true;
        assert_eq!(p.line(), "published: downstream/main does not exist yet");
        p.absent = false;
        p.missing = Some("1b2c3d4".into());
        assert_eq!(
            p.line(),
            "published 1b2c3d4 (not in this repository; status --fetch fetches it)"
        );
        p.missing = None;
        p.head = Some(("1b2c3d4".into(), "12m ago".into()));
        p.holds = true;
        assert_eq!(p.line(), "published 1b2c3d4 (12m ago) · holds the last build");
        p.holds = false;
        assert_eq!(p.line(), "published 1b2c3d4 (12m ago) · differs from the last build");
        p.foreign = 2;
        assert_eq!(
            p.line(),
            "published 1b2c3d4 (12m ago) · differs from the last build · 2 commits debaser did not publish"
        );
        p.foreign = 1;
        assert!(p.line().ends_with(" · 1 commit debaser did not publish"));
        // Shown right under the header, before anything about upstream.
        let v = View {
            upstream_name: "upstream/main".into(),
            publish: Some(p.clone()),
            ..View::default()
        };
        assert_eq!(render(&v, false)[1], p.line());
    }

    #[test]
    fn a_status_without_a_fetched_upstream_says_so() {
        let v = View {
            upstream_name: "upstream/main".into(),
            ..View::default()
        };
        assert_eq!(
            render(&v, false),
            [
                "debaser · no run in progress",
                "",
                "upstream/main not fetched yet; build to check patches"
            ]
        );
    }

    /// Spec 008 and 011: an own branch that is an older copy of origin's is
    /// shown dim, a divergence keeps its warning; the block below the hints
    /// gives what to do, and `--json` keeps its shape.
    #[test]
    fn an_older_copy_shows_dim_with_the_hint_and_the_block_below() {
        use crate::core::runstate::{Divergence, Held, HeldWhy};
        let free = Own::Stale { held: None };
        let held = Own::Stale {
            held: Some(Held {
                worktree: "/w".into(),
                origin: "2".repeat(40),
                why: HeldWhy::CheckedOut,
            }),
        };
        let diverged = Own::Diverged {
            divergence: Some(Divergence {
                local_only: vec!["4c5d6e7 Fix".into()],
                more: 0,
                error: None,
                worktree: None,
                origin: "2".repeat(40),
            }),
        };
        let cell = own_cell(Some(&free), "");
        assert_eq!(
            (cell.text.as_str(), cell.tone),
            ("older copy of origin", Some(Tone::Dim))
        );
        let cell = own_cell(Some(&held), "");
        assert_eq!(
            (cell.text.as_str(), cell.tone),
            ("older copy, checked out", Some(Tone::Dim))
        );
        let cell = own_cell(Some(&diverged), "");
        assert_eq!(
            (cell.text.as_str(), cell.tone),
            ("! diverged from origin", Some(Tone::Yellow))
        );
        assert_eq!(
            (free.kind(), held.kind(), diverged.kind()),
            ("stale", "stale", "diverged")
        );
        for (own, kind) in [(&free, "stale"), (&held, "stale"), (&diverged, "diverged")] {
            assert_eq!(serde_json::to_value(own).unwrap(), serde_json::json!({ "kind": kind }));
        }
        let row = |patch: &str, own: Own| Row {
            patch: patch.into(),
            clean: Some(true),
            own: Some(own),
            ..Row::default()
        };
        let block = vec![
            "  own branches:".to_string(),
            "    b: older copy, the next build uses origin's copy".into(),
            "      update the worktree, or build with --in-worktree once it has no uncommitted changes:".into(),
            "        git -C /w reset --keep 2222222".into(),
        ];
        let v = View {
            upstream_name: "upstream/main".into(),
            upstream_tip: Some("a".repeat(40)),
            rows: vec![
                row("a", free.clone()),
                row("b", held),
                row("c", Own::Behind { conflicts: false }),
                row("d", free),
                row("e", diverged),
            ],
            note: Some("a note".into()),
            own_block: block.clone(),
            ..View::default()
        };
        let lines = render(&v, false);
        let hints: Vec<&str> = lines
            .iter()
            .map(String::as_str)
            .skip_while(|l| !l.starts_with("Branches behind upstream"))
            .collect();
        let mut want = vec![
            "Branches behind upstream: `rebase` updates them.",
            "Older copies of origin: the next build or rebase takes origin's copy.",
            "Own branches: a note",
        ];
        want.extend(block.iter().map(String::as_str));
        assert_eq!(hints, want);
    }
}
