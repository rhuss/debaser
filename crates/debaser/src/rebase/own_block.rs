//! The end block of own branches (spec 011, FR-013 to FR-017, research R6):
//! one list, at the end of a run, in `report.md` and in `status`, of what is
//! left to do for older copies a run did not move and for real divergences,
//! and of the undo commands of the run's moves to origin's copy. Each way out
//! is a label line followed by the command alone on a line of its own, so it
//! can be copied as it is.
//!
//! The block is built from the run state's structured fields (`held`,
//! `divergence`, `replaced`), never by parsing text. It returns lines; the
//! callers print them.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::core::context::Context;
use crate::core::patchlist::{PatchList, Source};
use crate::core::runstate::{Divergence, Held, HeldWhy, Phase, PlannedPatch, Replaced, RunState};
use crate::git::git::short_ids;
use crate::plugins::sources::parse::display;
use crate::rebase::origin_copy::{keep_command, take_command};
use crate::views::names::Names;

/// Which run the block ends: its headlines say what the build used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    /// A build: "the build used".
    Build,
    /// A `rebase` run, which builds nothing: "a build uses".
    Rebase,
    /// `debaser status`: "the next build uses".
    Status,
}

/// How a command names a worktree (FR-015).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathStyle {
    /// Terminal output: relative to the directory debaser was run from when
    /// the worktree lies inside it, absolute otherwise.
    Relative(PathBuf),
    /// `report.md`, read from anywhere: always absolute.
    Absolute,
}

/// One branch of the block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// The run moved the branch to origin's copy: its undo.
    Moved {
        branch: String,
        patch: String,
        replaced: Replaced,
    },
    /// An older copy the run did not move: the command that updates it.
    /// `in_worktree_hint`: `status` says `--in-worktree` updates it too.
    Held {
        branch: String,
        patch: String,
        held: Held,
        in_worktree_hint: bool,
    },
    /// A real divergence: the local-only commits and both ways out.
    Diverged {
        branch: String,
        patch: String,
        divergence: Divergence,
    },
}

impl Entry {
    fn branch(&self) -> &str {
        match self {
            Entry::Moved { branch, .. } | Entry::Held { branch, .. } | Entry::Diverged { branch, .. } => branch,
        }
    }

    fn patch(&self) -> &str {
        match self {
            Entry::Moved { patch, .. } | Entry::Held { patch, .. } | Entry::Diverged { patch, .. } => patch,
        }
    }
}

/// The own branch a branch patch names.
fn branch_of(p: &PlannedPatch) -> Option<&str> {
    match &p.source {
        Source::Branch { name } => Some(name),
        _ => None,
    }
}

/// The entries of a run: from the rebase phase's results, a stopped rebase
/// run's targets from its cursor on, and the plan, in patch-list order, one
/// per branch; the rebase phase's entry wins over the merge phase's (FR-013a).
/// A run without a plan (a `rebase` run) keeps the order the rebase phase
/// handled its branches in; [`in_list_order`] puts it in the list's.
pub fn entries_of_run(run: &RunState) -> Vec<Entry> {
    let mut found: Vec<Entry> = Vec::new();
    let mut add = |e: Entry| {
        if !found.iter().any(|x| x.branch() == e.branch()) {
            found.push(e);
        }
    };
    for r in run.rebased.iter().flatten() {
        let (branch, patch) = (r.branch.clone(), r.patch.clone());
        if let Some(replaced) = &r.replaced {
            add(Entry::Moved {
                branch,
                patch,
                replaced: replaced.clone(),
            });
        } else if let Some(held) = &r.held {
            add(Entry::Held {
                branch,
                patch,
                held: held.clone(),
                in_worktree_hint: false,
            });
        } else if let Some(d) = r.divergence.as_ref().filter(|_| r.diverged == Some(true)) {
            let mut divergence = d.clone();
            // A run state from before spec 011: the lease is the commit the rebase phase compared with.
            if divergence.origin.is_empty() {
                divergence.origin = r.lease.clone();
            }
            add(Entry::Diverged {
                branch,
                patch,
                divergence,
            });
        }
    }
    // Moved, not yet rebased: earlier targets have results that carry the move.
    if let Phase::Rebase { targets, cursor, .. } = &run.phase {
        for t in targets.iter().skip(*cursor) {
            if let Some(replaced) = &t.replaced {
                add(Entry::Moved {
                    branch: t.branch.clone(),
                    patch: t.patch.clone(),
                    replaced: replaced.clone(),
                });
            }
        }
    }
    for p in &run.plan {
        // An own PR names its branch through the rebase phase's result for it.
        let by_result = || {
            run.rebased
                .iter()
                .flatten()
                .find(|r| r.patch == p.display)
                .map(|r| r.branch.clone())
        };
        let Some(branch) = branch_of(p).map(String::from).or_else(by_result) else {
            continue;
        };
        let patch = p.display.clone();
        if let Some(replaced) = &p.replaced {
            add(Entry::Moved {
                branch,
                patch,
                replaced: replaced.clone(),
            });
        } else if let Some(held) = &p.held {
            add(Entry::Held {
                branch,
                patch,
                held: held.clone(),
                in_worktree_hint: false,
            });
        } else if let Some(divergence) = &p.divergence {
            add(Entry::Diverged {
                branch,
                patch,
                divergence: divergence.clone(),
            });
        }
    }
    let at = |e: &Entry| {
        run.plan
            .iter()
            .position(|p| p.display == e.patch())
            .unwrap_or(usize::MAX)
    };
    found.sort_by_key(at);
    found
}

/// Puts `entries` in the patch list's order (stable; a patch the list no
/// longer has goes last).
pub fn in_list_order(entries: &mut [Entry], list: &PatchList) {
    entries.sort_by_key(|e| {
        list.patches
            .iter()
            .position(|p| display(&p.source) == e.patch())
            .unwrap_or(usize::MAX)
    });
}

/// How a command names the worktree at `path` (FR-015): with
/// [`PathStyle::Relative`], `.` for the directory debaser was run from and a
/// path below it relative to it, comparing real paths (git lists worktrees by
/// theirs, the directory may be reached through a symlink); anything else,
/// and a path either of which cannot be resolved, as it is given. Never a
/// `..` path.
pub fn shown_path(path: &str, style: &PathStyle) -> String {
    let PathStyle::Relative(cwd) = style else {
        return path.to_string();
    };
    let (Ok(real), Ok(cwd)) = (std::fs::canonicalize(path), std::fs::canonicalize(cwd)) else {
        return path.to_string();
    };
    match real.strip_prefix(&cwd) {
        Ok(rest) if rest.as_os_str().is_empty() => ".".into(),
        Ok(rest) => rest.display().to_string(),
        Err(_) => path.to_string(),
    }
}

/// Every commit id the block's commands and headlines name, for
/// [`crate::git::git::short_ids`].
pub fn commits_of(entries: &[Entry]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in entries {
        match e {
            Entry::Moved { replaced, .. } => out.extend([replaced.local.clone(), replaced.origin.clone()]),
            Entry::Held { held, .. } => out.push(held.origin.clone()),
            Entry::Diverged { divergence, .. } => out.push(divergence.origin.clone()),
        }
    }
    out.retain(|c| !c.is_empty());
    out
}

/// One line of an entry below its branch line.
enum Item {
    /// Said as it is (a local-only commit).
    Text(String),
    /// A way out: what the command does, then the command alone.
    Way(String, String),
}

/// An entry's branch line and the lines under it, with `path` naming worktrees
/// and `short` commits; `names` link the branch, the patch and origin's
/// commit in the branch line (spec 013), the commands stay plain.
fn shown(
    e: &Entry,
    kind: RunKind,
    path: &dyn Fn(&str) -> String,
    short: &HashMap<String, String>,
    names: &Names,
) -> (String, Vec<Item>) {
    let id = |sha: &str| short.get(sha).cloned().unwrap_or_else(|| sha.to_string());
    let used = match kind {
        RunKind::Build => "the build used",
        RunKind::Rebase => "a build uses",
        RunKind::Status => "the next build uses",
    };
    let (branch, patch) = (e.branch(), e.patch());
    let name = if patch == branch {
        names.branch(branch)
    } else {
        format!("{} ({})", names.branch(branch), names.patch(patch))
    };
    let (head, items) = match e {
        Entry::Moved { replaced: r, .. } => (
            format!(
                "took origin's copy ({} to {})",
                id(&r.local),
                names.commit(&r.origin, &id(&r.origin))
            ),
            vec![Item::Way(
                "undo".into(),
                take_command(branch, &id(&r.local), r.worktree.as_deref().map(path).as_deref()),
            )],
        ),
        Entry::Held {
            held: h,
            in_worktree_hint,
            ..
        } => {
            let reason = match &h.why {
                HeldWhy::Dirty => "; uncommitted changes in the worktree",
                HeldWhy::Rebasing => "; the worktree is rebasing it",
                HeldWhy::Bisecting => "; the worktree is bisecting it",
                HeldWhy::CheckedOut | HeldWhy::MoveFailed(_) => "",
            };
            // Without a worktree (a free branch, or one a stacked rebase in
            // another worktree rewrites), the command updates the branch by name.
            let free = h.worktree.is_empty();
            let what = if free { "branch" } else { "worktree" };
            let label = match &h.why {
                HeldWhy::CheckedOut if *in_worktree_hint => {
                    "update the worktree, or build with --in-worktree once it has no uncommitted changes".to_string()
                }
                HeldWhy::CheckedOut => "update the worktree".into(),
                // Not "commit": a commit made there would drop off the branch
                // with the command (SC-004); stashed changes can be applied after it.
                HeldWhy::Dirty => "stash the changes, then update the worktree".into(),
                HeldWhy::Rebasing => format!("finish or abort that rebase, then update the {what}"),
                HeldWhy::Bisecting => "finish the bisect (git bisect reset), then update the worktree".into(),
                HeldWhy::MoveFailed(error) => format!("taking origin's copy failed: {error}; then update the {what}"),
            };
            let worktree = (!free).then(|| path(&h.worktree));
            (
                format!("older copy, {used} origin's copy{reason}"),
                vec![Item::Way(
                    label,
                    take_command(branch, &id(&h.origin), worktree.as_deref()),
                )],
            )
        }
        Entry::Diverged { divergence: d, .. } => {
            let mut items: Vec<Item> = match &d.error {
                Some(error) => vec![Item::Text(format!("cannot list the local-only commits: {error}"))],
                None => d
                    .local_only
                    .iter()
                    .map(|c| Item::Text(format!("local only: {c}")))
                    .collect(),
            };
            match d.more {
                0 => {}
                1 => items.push(Item::Text("and 1 more local-only commit".into())),
                n => items.push(Item::Text(format!("and {n} more local-only commits"))),
            }
            let origin = id(&d.origin);
            items.push(Item::Way(
                "take origin's copy (drops the local-only commits)".into(),
                take_command(branch, &origin, d.worktree.as_deref().map(path).as_deref()),
            ));
            items.push(Item::Way(
                "keep the local commits (replaces origin's)".into(),
                keep_command(branch, &origin),
            ));
            (format!("diverged, {used} your local copy"), items)
        }
    };
    (format!("{name}: {head}"), items)
}

/// The block in terminal output: the heading two spaces in, each branch at
/// four, labels at six, commands at eight; no lines without an entry.
pub fn lines(
    entries: &[Entry],
    kind: RunKind,
    style: &PathStyle,
    short: &HashMap<String, String>,
    names: &Names,
) -> Vec<String> {
    if entries.is_empty() {
        return Vec::new();
    }
    let path = |w: &str| shown_path(w, style);
    let mut out = vec!["  own branches:".to_string()];
    for e in entries {
        let (head, items) = shown(e, kind, &path, short, names);
        out.push(format!("    {head}"));
        for item in items {
            match item {
                Item::Text(text) => out.push(format!("      {text}")),
                Item::Way(label, command) => {
                    out.push(format!("      {label}:"));
                    out.push(format!("        {command}"));
                }
            }
        }
    }
    out
}

/// The body of `report.md`'s "Own branches" section: absolute paths, each
/// command a fenced code line; no lines without an entry.
pub fn markdown(entries: &[Entry], kind: RunKind, short: &HashMap<String, String>, names: &Names) -> Vec<String> {
    let path = |w: &str| w.to_string();
    let mut out: Vec<String> = Vec::new();
    for e in entries {
        let (head, items) = shown(e, kind, &path, short, names);
        out.push(format!("- {head}"));
        for item in items {
            match item {
                Item::Text(text) => out.push(format!("  - {text}")),
                Item::Way(label, command) => {
                    out.push(format!("  - {label}:"));
                    out.push("    ```".into());
                    out.push(format!("    {command}"));
                    out.push("    ```".into());
                }
            }
        }
    }
    out
}

/// A run's entries in patch-list order, with the short ids their lines name
/// (one git call when there is an entry).
fn of_run(ctx: &Context, run: &RunState) -> (Vec<Entry>, HashMap<String, String>) {
    let mut entries = entries_of_run(run);
    if let Some(list) = ctx.list.as_ref() {
        in_list_order(&mut entries, list);
    }
    let commits = commits_of(&entries);
    let refs: Vec<&str> = commits.iter().map(String::as_str).collect();
    let short = short_ids(&ctx.repo, &refs);
    (entries, short)
}

/// A run's block in terminal output, worktrees named from the directory
/// debaser was run from (FR-015).
pub fn run_lines(ctx: &Context, run: &RunState, kind: RunKind, names: &Names) -> Vec<String> {
    let (entries, short) = of_run(ctx, run);
    lines(&entries, kind, &PathStyle::Relative(ctx.cwd.clone()), &short, names)
}

/// A run's block as `report.md`'s "Own branches" section body.
pub fn run_markdown(ctx: &Context, run: &RunState, kind: RunKind, names: &Names) -> Vec<String> {
    let (entries, short) = of_run(ctx, run);
    markdown(&entries, kind, &short, names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::Source;
    use crate::core::runstate::{HeldWhy, Phase, PlannedPatch, RebaseOutcome, RebaseTarget, Start, UpstreamTip};
    use crate::rebase::select::skipped;
    use crate::timings::Command;

    const OLD: &str = "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b";
    const NEW: &str = "9f8e7d6c5b4a39281706f5e4d3c2b1a098765432";

    fn short() -> HashMap<String, String> {
        [(OLD, "1a2b3c4"), (NEW, "9f8e7d6")]
            .into_iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    fn held(branch: &str, worktree: &str, why: HeldWhy) -> Entry {
        Entry::Held {
            branch: branch.into(),
            patch: branch.into(),
            held: Held {
                worktree: worktree.into(),
                origin: NEW.into(),
                why,
            },
            in_worktree_hint: false,
        }
    }

    fn divergence(n: usize, more: usize, worktree: Option<&str>) -> Divergence {
        Divergence {
            local_only: (1..=n).map(|i| format!("{i}{i}{i}{i}{i}{i}{i} local {i}")).collect(),
            more,
            error: None,
            worktree: worktree.map(String::from),
            origin: NEW.into(),
        }
    }

    fn diverged(branch: &str, d: Divergence) -> Entry {
        Entry::Diverged {
            branch: branch.into(),
            patch: branch.into(),
            divergence: d,
        }
    }

    fn moved(branch: &str, worktree: Option<&str>) -> Entry {
        Entry::Moved {
            branch: branch.into(),
            patch: branch.into(),
            replaced: Replaced {
                local: OLD.into(),
                origin: NEW.into(),
                worktree: worktree.map(String::from),
            },
        }
    }

    fn build(entries: &[Entry]) -> Vec<String> {
        lines(entries, RunKind::Build, &PathStyle::Absolute, &short(), &Names::plain())
    }

    /// Spec 013, FR-018: on a terminal the branch is blue and linked, and
    /// origin's commit links to its page; the command stays plain; in the
    /// report they are Markdown links.
    #[test]
    fn names_link_the_branch_and_origins_commit_but_never_the_command() {
        use crate::core::patchlist::{Upstream, create};
        use crate::views::names::NameMode;
        let list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        let names = Names::of_target(NameMode::Terminal, "github.com/me/widget", &list);
        let got = lines(
            &[moved("b", None)],
            RunKind::Build,
            &PathStyle::Absolute,
            &short(),
            &names,
        );
        assert!(
            got[1].starts_with("    \x1b[34m\x1b]8;;https://github.com/me/widget/tree/b\x1b\\"),
            "{got:?}"
        );
        assert!(
            got[1].contains(&format!("\x1b]8;;https://github.com/me/widget/commit/{NEW}\x1b\\")),
            "{got:?}"
        );
        assert_eq!(got[3], "        git branch -f b 1a2b3c4");
        let md = markdown(
            &[moved("b", None)],
            RunKind::Build,
            &short(),
            &names.with_mode(NameMode::Markdown),
        );
        assert_eq!(
            md[0],
            format!(
                "- [b](https://github.com/me/widget/tree/b): took origin's copy (1a2b3c4 to [9f8e7d6](https://github.com/me/widget/commit/{NEW}))"
            )
        );
        assert_eq!(md[2..5], ["    ```", "    git branch -f b 1a2b3c4", "    ```"]);
        // Plain: as before, byte for byte.
        assert_eq!(
            build(&[moved("b", None)])[1],
            "    b: took origin's copy (1a2b3c4 to 9f8e7d6)"
        );
    }

    /// contracts/cli.md "The end block": the build run example.
    #[test]
    fn every_kind_of_entry_reads_as_the_contract_shows_for_a_build() {
        let entries = [
            held("fix-jump-to-blocked", "/w/fix", HeldWhy::CheckedOut),
            held("status-indicator-room", "/w/room", HeldWhy::Dirty),
            diverged("004-tint", divergence(1, 0, Some("/w/tint"))),
            moved("sidebar-teammates", Some("/w/team")),
        ];
        assert_eq!(
            build(&entries),
            [
                "  own branches:",
                "    fix-jump-to-blocked: older copy, the build used origin's copy",
                "      update the worktree:",
                "        git -C /w/fix reset --keep 9f8e7d6",
                "    status-indicator-room: older copy, the build used origin's copy; uncommitted changes in the worktree",
                "      stash the changes, then update the worktree:",
                "        git -C /w/room reset --keep 9f8e7d6",
                "    004-tint: diverged, the build used your local copy",
                "      local only: 1111111 local 1",
                "      take origin's copy (drops the local-only commits):",
                "        git -C /w/tint reset --keep 9f8e7d6",
                "      keep the local commits (replaces origin's):",
                "        git push --force-with-lease=refs/heads/004-tint:9f8e7d6 origin 004-tint:refs/heads/004-tint",
                "    sidebar-teammates: took origin's copy (1a2b3c4 to 9f8e7d6)",
                "      undo:",
                "        git -C /w/team reset --keep 1a2b3c4",
            ]
        );
    }

    #[test]
    fn the_headlines_say_what_a_build_used_or_uses_per_run_kind() {
        let entries = [
            held("b", "/w", HeldWhy::CheckedOut),
            diverged("d", divergence(1, 0, None)),
        ];
        for (kind, used) in [
            (RunKind::Build, "the build used"),
            (RunKind::Rebase, "a build uses"),
            (RunKind::Status, "the next build uses"),
        ] {
            let got = lines(&entries, kind, &PathStyle::Absolute, &short(), &Names::plain());
            assert_eq!(got[1], format!("    b: older copy, {used} origin's copy"));
            assert_eq!(got[4], format!("    d: diverged, {used} your local copy"));
        }
    }

    #[test]
    fn each_reason_an_older_copy_was_not_moved_has_its_headline_and_label() {
        let cases = [
            (HeldWhy::CheckedOut, "", "update the worktree:"),
            (
                HeldWhy::Dirty,
                "; uncommitted changes in the worktree",
                "stash the changes, then update the worktree:",
            ),
            (
                HeldWhy::Rebasing,
                "; the worktree is rebasing it",
                "finish or abort that rebase, then update the worktree:",
            ),
            (
                HeldWhy::Bisecting,
                "; the worktree is bisecting it",
                "finish the bisect (git bisect reset), then update the worktree:",
            ),
            (
                HeldWhy::MoveFailed("fatal: cannot lock ref".into()),
                "",
                "taking origin's copy failed: fatal: cannot lock ref; then update the worktree:",
            ),
        ];
        for (why, reason, label) in cases {
            assert_eq!(
                build(&[held("b", "/w", why)]),
                [
                    "  own branches:".to_string(),
                    format!("    b: older copy, the build used origin's copy{reason}"),
                    format!("      {label}"),
                    "        git -C /w reset --keep 9f8e7d6".into(),
                ]
            );
        }
        // A free branch whose move failed: the command updates the branch.
        assert_eq!(
            build(&[held("b", "", HeldWhy::MoveFailed("fatal: x".into()))])[2..],
            [
                "      taking origin's copy failed: fatal: x; then update the branch:",
                "        git branch -f b 9f8e7d6",
            ]
        );
        // A stacked rebase in another worktree rewrites it: that worktree holds
        // another branch, so the command updates this one by name.
        assert_eq!(
            build(&[held("b", "", HeldWhy::Rebasing)])[2..],
            [
                "      finish or abort that rebase, then update the branch:",
                "        git branch -f b 9f8e7d6",
            ]
        );
    }

    #[test]
    fn status_says_in_worktree_updates_a_checked_out_older_copy() {
        let Entry::Held {
            branch, patch, held: h, ..
        } = held("b", "/w", HeldWhy::CheckedOut)
        else {
            unreachable!()
        };
        let hinted = Entry::Held {
            branch,
            patch,
            held: h,
            in_worktree_hint: true,
        };
        assert_eq!(
            lines(
                &[hinted],
                RunKind::Status,
                &PathStyle::Absolute,
                &short(),
                &Names::plain()
            )[1..],
            [
                "    b: older copy, the next build uses origin's copy",
                "      update the worktree, or build with --in-worktree once it has no uncommitted changes:",
                "        git -C /w reset --keep 9f8e7d6",
            ]
        );
    }

    #[test]
    fn a_branch_line_names_the_patch_when_it_is_not_the_branch() {
        let entry = Entry::Moved {
            branch: "feature".into(),
            patch: "acme/widget#5".into(),
            replaced: Replaced {
                local: OLD.into(),
                origin: NEW.into(),
                worktree: None,
            },
        };
        assert_eq!(
            build(&[entry])[1],
            "    feature (acme/widget#5): took origin's copy (1a2b3c4 to 9f8e7d6)"
        );
    }

    #[test]
    fn a_divergence_lists_five_local_only_commits_then_counts_the_rest_or_says_why_not() {
        let got = build(&[diverged("b", divergence(5, 2, None))]);
        assert_eq!(got[2..7].len(), 5);
        assert_eq!(got[2], "      local only: 1111111 local 1");
        assert_eq!(got[6], "      local only: 5555555 local 5");
        assert_eq!(got[7], "      and 2 more local-only commits");
        assert_eq!(
            build(&[diverged("b", divergence(5, 1, None))])[7],
            "      and 1 more local-only commit"
        );
        let failed = Divergence {
            error: Some("fatal: bad revision".into()),
            ..divergence(0, 0, None)
        };
        assert_eq!(
            build(&[diverged("b", failed)])[2..],
            [
                "      cannot list the local-only commits: fatal: bad revision",
                "      take origin's copy (drops the local-only commits):",
                "        git branch -f b 9f8e7d6",
                "      keep the local commits (replaces origin's):",
                "        git push --force-with-lease=refs/heads/b:9f8e7d6 origin b:refs/heads/b",
            ]
        );
    }

    #[test]
    fn a_free_branch_is_moved_and_put_back_with_branch_f() {
        assert_eq!(
            build(&[moved("b", None)])[2..],
            ["      undo:", "        git branch -f b 1a2b3c4"]
        );
    }

    #[test]
    fn commits_without_a_short_id_are_named_in_full() {
        let got = lines(
            &[moved("b", None)],
            RunKind::Build,
            &PathStyle::Absolute,
            &HashMap::new(),
            &Names::plain(),
        );
        assert_eq!(got[1], format!("    b: took origin's copy ({OLD} to {NEW})"));
        assert_eq!(got[3], format!("        git branch -f b {OLD}"));
    }

    #[test]
    fn commits_of_lists_every_commit_the_block_names() {
        let mut got = commits_of(&[
            moved("a", None),
            held("b", "/w", HeldWhy::CheckedOut),
            diverged("c", divergence(1, 0, None)),
        ]);
        got.sort();
        got.dedup();
        assert_eq!(got, [OLD.to_string(), NEW.to_string()]);
        assert!(commits_of(&[]).is_empty());
    }

    #[test]
    fn a_command_line_holds_the_command_alone_and_shell_quotes_a_path_with_a_space() {
        let got = build(&[
            held("it's", "/w/my tree", HeldWhy::CheckedOut),
            diverged("d", divergence(2, 0, Some("/w/my tree"))),
        ]);
        assert_eq!(got[3], "        git -C '/w/my tree' reset --keep 9f8e7d6");
        for line in &got {
            let indent = line.len() - line.trim_start().len();
            assert!([2, 4, 6, 8].contains(&indent), "{line:?}");
            if indent == 8 {
                assert!(line.trim_start().starts_with("git "), "{line:?}");
                assert!(!line.ends_with(' ') && !line.contains(": git"), "{line:?}");
            } else {
                assert!(!line.contains("git -C") && !line.contains("git push"), "{line:?}");
            }
        }
    }

    #[test]
    fn no_entry_gives_no_lines() {
        assert!(build(&[]).is_empty());
        assert!(markdown(&[], RunKind::Build, &short(), &Names::plain()).is_empty());
    }

    #[test]
    fn the_report_names_worktrees_by_absolute_paths_and_fences_each_command() {
        let got = markdown(
            &[
                held("b", "/w/b", HeldWhy::CheckedOut),
                diverged("d", divergence(1, 1, Some("/w/d"))),
            ],
            RunKind::Rebase,
            &short(),
            &Names::plain(),
        );
        assert_eq!(
            got,
            [
                "- b: older copy, a build uses origin's copy",
                "  - update the worktree:",
                "    ```",
                "    git -C /w/b reset --keep 9f8e7d6",
                "    ```",
                "- d: diverged, a build uses your local copy",
                "  - local only: 1111111 local 1",
                "  - and 1 more local-only commit",
                "  - take origin's copy (drops the local-only commits):",
                "    ```",
                "    git -C /w/d reset --keep 9f8e7d6",
                "    ```",
                "  - keep the local commits (replaces origin's):",
                "    ```",
                "    git push --force-with-lease=refs/heads/d:9f8e7d6 origin d:refs/heads/d",
                "    ```",
            ]
        );
    }

    /// A scratch directory with `wt/fix` below it and a symlink `link` to
    /// it, removed on drop; its real path.
    struct Dirs(PathBuf);
    impl Dirs {
        fn new() -> Dirs {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let p = std::env::temp_dir().join(format!("debaser-own-block-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(p.join("top/wt/fix")).unwrap();
            std::fs::create_dir_all(p.join("elsewhere")).unwrap();
            std::os::unix::fs::symlink(p.join("top"), p.join("link")).unwrap();
            Dirs(p)
        }
        fn real(&self, rel: &str) -> String {
            std::fs::canonicalize(self.0.join(rel)).unwrap().display().to_string()
        }
    }
    impl Drop for Dirs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_path_inside_the_directory_debaser_ran_from_is_relative_anything_else_absolute() {
        let d = Dirs::new();
        let top = PathStyle::Relative(d.0.join("top"));
        let fix = d.real("top/wt/fix");
        assert_eq!(shown_path(&fix, &top), "wt/fix");
        assert_eq!(shown_path(&d.real("top"), &top), ".");
        // Outside: absolute as given, never a `..` path.
        let elsewhere = d.real("elsewhere");
        assert_eq!(shown_path(&elsewhere, &top), elsewhere);
        let below = PathStyle::Relative(d.0.join("top/wt"));
        assert_eq!(shown_path(&d.real("top"), &below), d.real("top"));
        // Run from a path through a symlink, the worktree listed by its real path.
        let linked = PathStyle::Relative(d.0.join("link"));
        assert_eq!(shown_path(&fix, &linked), "wt/fix");
        // A path that cannot be canonicalized stays absolute.
        let gone = format!("{}/gone", d.real("top"));
        assert_eq!(shown_path(&gone, &top), gone);
        assert_eq!(shown_path(&fix, &PathStyle::Relative(d.0.join("nope"))), fix);
        assert_eq!(shown_path(&fix, &PathStyle::Absolute), fix);
        // In a command, the shown path.
        let got = lines(
            &[held("b", &fix, HeldWhy::CheckedOut)],
            RunKind::Build,
            &top,
            &short(),
            &Names::plain(),
        );
        assert_eq!(got[3], "        git -C wt/fix reset --keep 9f8e7d6");
    }

    fn planned(name: &str) -> PlannedPatch {
        PlannedPatch {
            substitution: None,
            source: Source::Branch { name: name.into() },
            display: name.into(),
            description: String::new(),
            commit: Some(NEW.into()),
            r#ref: format!("refs/heads/{name}"),
            pr_link: None,
            pr_body: None,
            pr_state: None,
            pin: None,
            acceptance: None,
            skip: None,
            merge: None,
            older: None,
            replaced: None,
            held: None,
            divergence: None,
        }
    }

    fn run_of(plan: Vec<PlannedPatch>) -> RunState {
        let mut run = RunState::new(
            Command::Build,
            "t".into(),
            Start::default(),
            UpstreamTip::default(),
            Phase::Report,
        );
        run.plan = plan;
        run
    }

    fn replaced() -> Replaced {
        Replaced {
            local: OLD.into(),
            origin: NEW.into(),
            worktree: None,
        }
    }

    #[test]
    fn a_run_gives_one_entry_per_branch_in_patch_list_order_the_rebase_phases_first() {
        let held_of = |w: &str| Held {
            worktree: w.into(),
            origin: NEW.into(),
            why: HeldWhy::CheckedOut,
        };
        let (mut a, mut b, mut c, mut d, e) = (planned("a"), planned("b"), planned("c"), planned("d"), planned("e"));
        a.held = Some(held_of("/w/a"));
        // Copied from the rebase phase's result by the merge phase's plan.
        b.replaced = Some(replaced());
        c.divergence = Some(divergence(1, 0, None));
        d.divergence = Some(divergence(2, 0, None));
        let mut run = run_of(vec![a, b, c, d, e]);
        // The rebase phase saw c and b, in that order.
        let mut rc = skipped("c", "c", OLD, NEW, "the local branch and origin/c have diverged".into());
        rc.diverged = Some(true);
        rc.divergence = Some(divergence(3, 0, Some("/w/c")));
        let mut rb = skipped("b", "b", NEW, NEW, String::new());
        rb.outcome = RebaseOutcome::Current;
        rb.reason = None;
        rb.replaced = Some(replaced());
        let re = skipped("e", "e", NEW, NEW, "checked out in /w/e".into());
        run.rebased = Some(vec![rc, rb, re]);
        let got = entries_of_run(&run);
        assert_eq!(
            got,
            [
                Entry::Held {
                    branch: "a".into(),
                    patch: "a".into(),
                    held: held_of("/w/a"),
                    in_worktree_hint: false,
                },
                Entry::Moved {
                    branch: "b".into(),
                    patch: "b".into(),
                    replaced: replaced(),
                },
                Entry::Diverged {
                    branch: "c".into(),
                    patch: "c".into(),
                    divergence: divergence(3, 0, Some("/w/c")),
                },
                Entry::Diverged {
                    branch: "d".into(),
                    patch: "d".into(),
                    divergence: divergence(2, 0, None),
                },
            ]
        );
        // A result held by a worktree carries its data; a divergence from a
        // run state without `origin` names the lease, the commit compared with.
        let mut held_result = skipped("a", "a", NEW, NEW, "x".into());
        held_result.stale = Some(true);
        held_result.held = Some(held_of("/w/a2"));
        let mut old = skipped("b", "b", OLD, NEW, "x".into());
        old.diverged = Some(true);
        old.divergence = Some(Divergence {
            origin: String::new(),
            ..divergence(1, 0, None)
        });
        let mut run = run_of(Vec::new());
        run.command = Command::Rebase;
        run.rebased = Some(vec![held_result, old]);
        let got = entries_of_run(&run);
        assert!(
            matches!(&got[0], Entry::Held { held, .. } if held.worktree == "/w/a2"),
            "{got:?}"
        );
        assert!(
            matches!(&got[1], Entry::Diverged { divergence, .. } if divergence.origin == NEW),
            "{got:?}"
        );
    }

    /// An own PR's plan names its branch through its rebase result: one entry
    /// for the branch, never one for the PR's display; and a rebase run's
    /// entries go in the list's order.
    #[test]
    fn an_own_pr_counts_as_its_branch_and_entries_follow_the_list() {
        use crate::core::patchlist::{Patch, Upstream, create};
        let mut feature = planned("feature");
        feature.replaced = Some(replaced());
        let mut pr = planned("x");
        pr.source = Source::Pr {
            repo: "acme/widget".into(),
            number: 5,
        };
        pr.display = "acme/widget#5".into();
        pr.replaced = Some(replaced());
        let mut lonely = planned("y");
        lonely.source = pr.source.clone();
        lonely.display = "acme/widget#6".into();
        lonely.held = Some(Held {
            worktree: "/w".into(),
            origin: NEW.into(),
            why: HeldWhy::CheckedOut,
        });
        let mut run = run_of(vec![pr, feature, lonely]);
        let same = skipped(
            "acme/widget#5",
            "feature",
            "",
            "",
            "the same branch as feature, handled with it".into(),
        );
        let mut first = skipped("feature", "feature", NEW, NEW, String::new());
        first.outcome = RebaseOutcome::Current;
        first.replaced = Some(replaced());
        run.rebased = Some(vec![first, same]);
        let got = entries_of_run(&run);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].branch(), got[0].patch()), ("feature", "feature"));
        let mut list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        let patch = |name: &str| Patch {
            source: Source::Branch { name: name.into() },
            description: String::new(),
            added: "2026-12-12".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        };
        list.patches = vec![patch("a"), patch("b"), patch("c")];
        let mut entries = vec![moved("c", None), moved("gone", None), moved("a", None)];
        in_list_order(&mut entries, &list);
        let order: Vec<&str> = entries.iter().map(Entry::branch).collect();
        assert_eq!(order, ["a", "c", "gone"]);
    }

    #[test]
    fn a_stopped_rebase_run_adds_the_moves_of_its_targets_from_the_cursor_on() {
        let target = |b: &str| RebaseTarget {
            patch: b.into(),
            branch: b.into(),
            from: NEW.into(),
            lease: NEW.into(),
            local: Some(NEW.into()),
            conflicts: true,
            worktree: None,
            pending: None,
            replaced: Some(replaced()),
        };
        let mut run = run_of(Vec::new());
        run.command = Command::Rebase;
        let mut done = crate::rebase::rebase::result_of(&target("one"), RebaseOutcome::Rebased, None);
        done.to = Some(OLD.into());
        run.rebased = Some(vec![done]);
        run.phase = Phase::Rebase {
            targets: vec![target("one"), target("two"), target("three")],
            cursor: 1,
            stop: None,
        };
        let got: Vec<String> = entries_of_run(&run)
            .iter()
            .map(|e| match e {
                Entry::Moved { branch, .. } => branch.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(got, ["one", "two", "three"]);
    }
}
