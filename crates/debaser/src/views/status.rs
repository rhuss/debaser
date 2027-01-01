//! Renders `status` as one table row per patch (port of `src/views/status.ts`):
//! how it merges onto upstream, where its own branch stands, its PR and the
//! last build's results, with conflicting files and hints below.

use serde::Serialize;

use std::collections::HashMap;

use crate::core::runstate::{Divergence, Held, Review};
use crate::live::term::{Cell, TableOpts, Tone, link, paint, table, title};
use crate::live::width::width;
use crate::rebase::fix_block::{self, Entry as FixEntry};
use crate::rebase::own_block::PathStyle;
use crate::rebase::push::{retry_command, word};
use crate::views::names::Names;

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
        /// The agent fixes still on the branch (spec 013, contracts/json.md).
        #[serde(skip_serializing_if = "Option::is_none")]
        fixes: Option<Vec<String>>,
        #[serde(rename = "fixesAccepted", skip_serializing_if = "Option::is_none")]
        fixes_accepted: Option<bool>,
        /// In memory: the review the hints and the block are built from.
        #[serde(skip)]
        review: Option<Review>,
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
    /// The PATCH cell's kind color, as `list` colors it (spec 013, FR-020).
    pub tone: Option<Tone>,
    /// The PR's live state, `UNKNOWN` when gh can't say, or `None` for a patch that is no PR.
    pub pr: Option<String>,
    pub pinned: Option<String>,
    pub substitution: Option<SubstituteStatus>,
    /// The last build's results for the patch: its checks and its acceptance check.
    pub checks: Option<String>,
    pub acceptance: Option<String>,
    /// Upstream commits since the patch's base.
    pub behind: Option<u64>,
    /// Under a pin: upstream merged the patch after the pinned commit, so the
    /// build still needs it (spec 014, FR-008).
    pub merged_after_pin: bool,
}

/// The pinned base, as the `status` header names it (spec 014, FR-007).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinView {
    /// `<tag> (<short>)`, or the short commit.
    pub named: String,
    /// The pinned commit is not in the repository yet.
    pub missing: bool,
    /// Commits of the tracked tip the pin does not contain, when both are known.
    pub newer: Option<u64>,
    /// Whether the pin is on the tracked branch, when both are known.
    pub on_branch: Option<bool>,
}

impl PinView {
    /// `pinned at v1.2.3 (3f2a1b0), 12 newer upstream commits, off the tracked branch`.
    pub fn line(&self) -> String {
        let mut parts = vec![format!("pinned at {}", self.named)];
        if self.missing {
            parts.push("not fetched yet".into());
        } else if let Some(n) = self.newer {
            parts.push(format!("{n} newer upstream commit{}", if n == 1 { "" } else { "s" }));
        }
        if self.on_branch == Some(false) {
            parts.push("off the tracked branch".into());
        }
        parts.join(", ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubstituteStatus {
    pub branch: String,
    pub original_head: String,
    pub observed_head: Option<String>,
    pub freshness: &'static str,
    pub fetched: bool,
    pub fork_matches: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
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

/// An own branch that waits for a push (spec 013): a pending result, or a
/// pending branch behind upstream again, with its agent fixes when it has any.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wait {
    pub patch: String,
    pub branch: String,
    pub review: Option<Review>,
}

impl Wait {
    /// Its fixes wait for review: naming it to `debaser push` would accept them.
    fn fixes_to_review(&self) -> bool {
        self.review.as_ref().is_some_and(Review::unaccepted)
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
    /// The pin, only when the list is pinned (spec 014).
    pub pin: Option<PinView>,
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
    /// Short hints, one line per kind (a terminal without `--verbose`; spec 013, FR-021).
    pub short: bool,
    /// The build branch and its tip when it waits for a push (FR-009).
    pub unpushed_build: Option<(String, String)>,
    /// The own branches that wait for a push, in the patch list's order.
    pub waits: Vec<Wait>,
    /// Git's unique abbreviation of the commits the fix lines name.
    pub short_ids: HashMap<String, String>,
    /// How names are written: links and colors on a terminal.
    pub names: Names,
    /// Where worktrees are named from in reject commands.
    pub style: Option<PathStyle>,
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
    if r.merged_after_pin {
        return Cell::toned("merged upstream after the pin", Some(Tone::Dim));
    }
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
        Own::Pending { review: Some(v), .. } if v.unaccepted() => {
            Cell::toned("! rebased, fixes to review", Some(Tone::Yellow))
        }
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
    match &v.pin {
        Some(pin) => head.push(format!("upstream {} {}", v.upstream_name, pin.line())),
        None => {
            if let Some(tip) = &v.upstream_tip {
                head.push(format!("upstream {} @ {}", v.upstream_name, short(tip)));
            }
        }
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
        // No patch to show, but the build branch may still wait for a push.
        let hints = push_hints(v);
        if !hints.is_empty() {
            lines.push(String::new());
            lines.extend(hints.iter().map(|(h, dimmed)| if *dimmed { dim(h) } else { h.clone() }));
        }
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
                    tone: r.tone,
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
    for row in &v.rows {
        if let Some(copy) = &row.substitution {
            let freshness = match (copy.freshness, copy.fetched) {
                ("current", true) => "PR head matches",
                ("current", false) => "last fetched PR head matches",
                ("stale", _) => "PR head moved; prepare a fresh copy or clear the substitute",
                _ => "PR head could not be verified",
            };
            let fork = if copy.fork_matches {
                ""
            } else {
                "; origin no longer pushes to the recorded fork"
            };
            lines.push(format!(
                "  {} uses {} ({freshness}{fork})",
                v.names.patch(&row.patch),
                copy.branch
            ));
        }
    }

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
                paint(&link(&r.patch, r.url.as_deref(), color), r.tone, color),
                " ".repeat(w - width(&r.patch)),
                file_summary(&r.files)
            ));
        }
    }

    // Hints, each dim unless it holds a command to copy (spec 011's block).
    let mut hints: Vec<(String, bool)> = push_hints(v);
    if v.rows.iter().any(|r| matches!(r.own, Some(Own::Behind { .. }))) {
        hints.push(("Branches behind upstream: `rebase` updates them.".into(), true));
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
        hints.push((
            "Branches in a worktree: `rebase --in-worktree` rebases them there.".into(),
            true,
        ));
    }
    if v.rows.iter().any(|r| matches!(r.own, Some(Own::Stale { held: None }))) {
        hints.push((
            "Older copies of origin: the next build or rebase takes origin's copy.".into(),
            true,
        ));
    }
    if let Some(note) = &v.note {
        hints.push((format!("Own branches: {note}"), true));
    }
    // The agent fixes' block with its reject commands (verbose, FR-021a).
    let fix_block = if v.short { Vec::new() } else { fix_lines(v) };
    if !hints.is_empty() || !fix_block.is_empty() || !v.own_block.is_empty() {
        lines.push(String::new());
        lines.extend(hints.iter().map(|(h, dimmed)| if *dimmed { dim(h) } else { h.clone() }));
        // Commands to copy: as they are, never dimmed or cut.
        lines.extend(fix_block);
        lines.extend(v.own_block.iter().cloned());
    }
    lines
}

/// The agent fixes' block of `status` (indented 0, 2, 4, 6).
fn fix_lines(v: &View) -> Vec<String> {
    let entries: Vec<FixEntry> = v
        .waits
        .iter()
        .filter(|w| w.fixes_to_review())
        .filter_map(|w| {
            Some(FixEntry {
                branch: w.branch.clone(),
                review: w.review.clone()?,
                waits: true,
            })
        })
        .collect();
    let style = v.style.clone().unwrap_or(PathStyle::Absolute);
    fix_block::lines(&entries, &style, &v.short_ids, &v.names)
}

/// The hints of the branches that wait for a push (spec 013, FR-021,
/// FR-021a): on a terminal one line per kind with one command; otherwise
/// one line per branch with `debaser push <b>`. `true`: shown dim.
fn push_hints(v: &View) -> Vec<(String, bool)> {
    let id = |sha: &str| crate::git::git::short_of(&v.short_ids, sha);
    let names = &v.names;
    let free: Vec<&Wait> = v.waits.iter().filter(|w| !w.fixes_to_review()).collect();
    let held: Vec<&Wait> = v.waits.iter().filter(|w| w.fixes_to_review()).collect();
    let build = v.unpushed_build.as_ref().map(|(b, _)| b.as_str());
    // Linked when the names know the build branch.
    let build_shown = |b: &str| {
        if names.build_name() == b {
            names.build_branch()
        } else {
            b.to_string()
        }
    };
    let mut out: Vec<(String, bool)> = Vec::new();
    if !v.short {
        for w in &free {
            out.push((
                format!(
                    "{} was rebased earlier; push it with: {}",
                    names.patch(&w.patch),
                    retry_command(&w.branch)
                ),
                true,
            ));
        }
        if let Some(b) = build {
            out.push((
                format!(
                    "the build branch {} was not pushed by the last build; push it with: {}",
                    build_shown(b),
                    retry_command(b)
                ),
                true,
            ));
        }
        return out;
    }
    let n = free.len();
    let branches = if n == 1 { "rebased branch" } else { "rebased branches" };
    match (n, build) {
        (0, None) => {}
        (0, Some(b)) => out.push((
            format!("the build branch {} waits for a push: debaser push", build_shown(b)),
            true,
        )),
        (n, Some(_)) => out.push((
            format!("{n} {branches} and the build branch wait for a push: debaser push"),
            true,
        )),
        (1, None) => out.push(("1 rebased branch waits for a push: debaser push".into(), true)),
        (n, None) => out.push((format!("{n} {branches} wait for a push: debaser push"), true)),
    }
    if !held.is_empty() {
        let n = held.len();
        out.push((
            if n == 1 {
                "1 rebased branch has agent fixes to review before it is pushed:".to_string()
            } else {
                format!("{n} rebased branches have agent fixes to review before they are pushed:")
            },
            true,
        ));
        for w in &held {
            for f in w.review.iter().flat_map(|r| r.fixes.iter()) {
                out.push((format!("  {}: git show {}", names.branch(&w.branch), id(f)), false));
            }
        }
        let all: Vec<String> = held.iter().map(|w| word(&w.branch)).collect();
        out.push((format!("  accept and push: debaser push {}", all.join(" ")), false));
        out.push(("  status --verbose shows how to reject them".into(), true));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec 013, FR-020: the PATCH column and the Conflicts section color a
    /// patch by its kind, as `list` does; without colors no escape.
    #[test]
    fn a_patch_has_its_kinds_color_in_the_table_and_the_conflicts() {
        let v = View {
            upstream_name: "upstream/main".into(),
            upstream_tip: Some("a".repeat(40)),
            rows: vec![Row {
                patch: "acme/widget#12".into(),
                clean: Some(false),
                files: vec!["a.ts".into()],
                url: Some("https://github.com/acme/widget/pull/12".into()),
                tone: Some(Tone::Cyan),
                ..Row::default()
            }],
            ..View::default()
        };
        let colored = render(&v, true);
        let row = colored
            .iter()
            .find(|l| l.contains("acme/widget#12") && l.contains("conflict"))
            .unwrap();
        assert!(
            row.starts_with("\x1b[36m\x1b]8;;https://github.com/acme/widget/pull/12"),
            "{row:?}"
        );
        let conflict = colored.iter().find(|l| l.contains("a.ts")).unwrap();
        assert!(conflict.starts_with("  \x1b[36m\x1b]8;;"), "{conflict:?}");
        assert!(render(&v, false).iter().all(|l| !l.contains('\x1b')));
    }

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

    const FIX: &str = "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b";
    const BASE: &str = "9f8e7d6c5b4a39281706f5e4d3c2b1a098765432";

    fn review(accepted: bool) -> Review {
        Review {
            fixes: vec![FIX.into()],
            accepted,
            base: BASE.into(),
            newest: true,
            worktree: None,
        }
    }

    fn pending(review: Option<Review>) -> Own {
        Own::Pending {
            command: "git push x".into(),
            fixes: review.as_ref().map(|v| v.fixes.clone()),
            fixes_accepted: review.as_ref().map(|v| v.accepted),
            review,
        }
    }

    fn wait(branch: &str, review: Option<Review>) -> Wait {
        Wait {
            patch: branch.into(),
            branch: branch.into(),
            review,
        }
    }

    /// The hints after the table, from the first one on.
    fn hints_of(v: &View) -> Vec<String> {
        let lines = render(v, false);
        let at = lines.iter().rposition(String::is_empty).map_or(0, |i| i + 1);
        lines[at..].to_vec()
    }

    fn waiting_view(waits: Vec<Wait>, build: bool, short: bool) -> View {
        View {
            upstream_name: "upstream/main".into(),
            upstream_tip: Some("a".repeat(40)),
            rows: vec![Row {
                patch: "z".into(),
                clean: Some(true),
                ..Row::default()
            }],
            waits,
            unpushed_build: build.then(|| ("debaser".to_string(), "b".repeat(40))),
            short,
            short_ids: [
                (FIX.to_string(), "1a2b3c4".to_string()),
                (BASE.to_string(), "9f8e7d6".to_string()),
            ]
            .into(),
            ..View::default()
        }
    }

    /// contracts/cli.md "`debaser status`": the cell of a branch with
    /// unaccepted fixes, and `fixes`/`fixesAccepted` only with fixes.
    #[test]
    fn a_pending_branch_with_unaccepted_fixes_has_its_own_cell_and_json_keys() {
        let cell = own_cell(Some(&pending(Some(review(false)))), "");
        assert_eq!(
            (cell.text.as_str(), cell.tone),
            ("! rebased, fixes to review", Some(Tone::Yellow))
        );
        for own in [pending(Some(review(true))), pending(None)] {
            let cell = own_cell(Some(&own), "");
            assert_eq!(cell.text, "! rebased, push pending");
        }
        assert_eq!(
            serde_json::to_value(pending(Some(review(false)))).unwrap(),
            serde_json::json!({ "kind": "pending", "command": "git push x", "fixes": [FIX], "fixesAccepted": false })
        );
        assert_eq!(
            serde_json::to_value(pending(None)).unwrap(),
            serde_json::json!({ "kind": "pending", "command": "git push x" })
        );
    }

    /// FR-021: the short hints' variants, one line with one command.
    #[test]
    fn short_hints_count_what_waits_with_one_command() {
        let cases: [(Vec<Wait>, bool, &str); 5] = [
            (
                vec![wait("a", None)],
                false,
                "1 rebased branch waits for a push: debaser push",
            ),
            (
                vec![wait("a", None), wait("b", None)],
                false,
                "2 rebased branches wait for a push: debaser push",
            ),
            (
                vec![wait("a", None), wait("b", None), wait("c", None)],
                true,
                "3 rebased branches and the build branch wait for a push: debaser push",
            ),
            (
                vec![wait("a", None)],
                true,
                "1 rebased branch and the build branch wait for a push: debaser push",
            ),
            (vec![], true, "the build branch debaser waits for a push: debaser push"),
        ];
        for (waits, build, want) in cases {
            assert_eq!(hints_of(&waiting_view(waits, build, true)), [want]);
        }
        // An accepted fix waits like any branch.
        assert_eq!(
            hints_of(&waiting_view(vec![wait("a", Some(review(true)))], false, true)),
            ["1 rebased branch waits for a push: debaser push"]
        );
        assert!(
            render(&waiting_view(vec![], false, true), false)
                .iter()
                .all(|l| !l.contains("push"))
        );
    }

    /// FR-021a: held branches get their `git show` lines and the accept
    /// command, undimmed; the rest of the hint is dim.
    #[test]
    fn short_hints_name_each_fix_and_the_accept_command() {
        let v = waiting_view(
            vec![
                wait("a", None),
                wait("held", Some(review(false))),
                wait("two", Some(review(false))),
            ],
            false,
            true,
        );
        assert_eq!(
            hints_of(&v),
            [
                "1 rebased branch waits for a push: debaser push",
                "2 rebased branches have agent fixes to review before they are pushed:",
                "  held: git show 1a2b3c4",
                "  two: git show 1a2b3c4",
                "  accept and push: debaser push held two",
                "  status --verbose shows how to reject them",
            ]
        );
        let one = waiting_view(vec![wait("held", Some(review(false)))], false, true);
        assert_eq!(
            hints_of(&one)[0],
            "1 rebased branch has agent fixes to review before it is pushed:"
        );
        let colored = render(&one, true);
        let undimmed: Vec<&String> = colored.iter().filter(|l| l.starts_with("  held: git show")).collect();
        assert_eq!(undimmed.len(), 1, "{colored:?}");
        assert!(colored.iter().any(|l| l == "  accept and push: debaser push held"));
        assert!(
            colored
                .iter()
                .any(|l| l.contains("\x1b[2m1 rebased branch has agent fixes"))
        );
    }

    /// FR-021, FR-021a: with `--verbose` or without a terminal, one line per
    /// branch with `debaser push <b>`, the build branch's line, and the
    /// fixes' block with its reject command; no line for the held branch.
    #[test]
    fn verbose_hints_name_each_branch_and_the_fix_block() {
        let v = waiting_view(vec![wait("mine", None), wait("held", Some(review(false)))], true, false);
        assert_eq!(
            hints_of(&v),
            [
                "mine was rebased earlier; push it with: debaser push mine",
                "the build branch debaser was not pushed by the last build; push it with: debaser push debaser",
                "  agent fixes to review:",
                "    held: not pushed until you accept the agent's fixes",
                "      look at them:",
                "        git show 1a2b3c4",
                "      accept them and push:",
                "        debaser push held",
                "      reject them and keep the rebase:",
                "        git branch -f held 9f8e7d6",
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
