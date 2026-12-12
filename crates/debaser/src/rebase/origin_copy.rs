//! Taking origin's copy of an own branch whose local copy is older (spec 008,
//! FR-001 to FR-008, research R1, R4 to R6, R10, R11).
//!
//! When an own branch and its copy on origin have diverged, [`compare`] tells
//! whether every local commit has an equivalent on origin's side (an older
//! copy) or not (a real divergence). `hold` tells whether a worktree has the
//! branch checked out, or is rebasing or bisecting it, which keeps an older
//! copy where it is; `take` moves one that is free, and `take_selected` and
//! `take_planned` move what the rebase phase, or with rebasing off the fetch,
//! planned. Every text about older copies and divergences is here too: the
//! progress and move lines, the undo command, the reasons a branch is not
//! moved, and the block that names a divergence's local-only commits with the
//! two commands that resolve it.

use std::path::Path;

use crate::core::context::{Context, signal};
use crate::core::errors::Result;
use crate::core::patchlist::Source;
use crate::core::runstate::{Divergence, RebaseResult, Replaced, RunState};
use crate::core::text::visible;
use crate::git::cherry::local_commits;
use crate::git::query::RepoSnapshot;
use crate::git::rebase::{bisecting_branch, rebase_updates_branch, rebasing_branch};
use crate::git::refs::{self, Old, RefUpdate, try_update_refs};
use crate::live::events::{ItemState, RunEvent, Stage};
use crate::plugins::sources::parse::display;
use crate::publish::target::published_own_branch;
use crate::rebase::push::word;
use crate::rebase::select::{Selection, skipped};
use crate::run::common::event;

/// How many local-only commits a divergence names.
pub const SHOWN: usize = 5;

/// How a diverged own branch relates to origin's copy (FR-001).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Comparison {
    /// Every local commit has an equivalent on origin's side.
    Older,
    /// A local commit has none, or git could not tell (SC-002: never moved).
    Diverged(Divergence),
}

/// Compares the local commit `local` with origin's commit `origin`; a
/// divergence's `worktree` is the caller's to fill in.
pub fn compare(repo: &Path, origin: &str, local: &str) -> Comparison {
    let commits = match local_commits(repo, origin, local) {
        Ok(commits) => commits,
        Err(error) => {
            return Comparison::Diverged(Divergence {
                local_only: Vec::new(),
                more: 0,
                error: Some(error),
                worktree: None,
            });
        }
    };
    let only: Vec<String> = commits
        .iter()
        .filter(|c| !c.equivalent)
        // A subject may come from someone else's commit: shown with its control characters made visible.
        .map(|c| format!("{} {}", short7(&c.sha), visible(&c.subject)))
        .collect();
    if only.is_empty() {
        return Comparison::Older;
    }
    Comparison::Diverged(Divergence {
        more: only.len().saturating_sub(SHOWN),
        local_only: only.into_iter().take(SHOWN).collect(),
        error: None,
        worktree: None,
    })
}

/// A commit's first seven characters.
fn short7(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// Whether a worktree keeps an older copy where it is (FR-003): debaser never
/// moves a branch a worktree has checked out, the main checkout included, or
/// is rebasing or bisecting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hold {
    /// No worktree has it: the branch may move.
    Free,
    /// The worktree at the path has it checked out.
    CheckedOut(String),
    /// The detached worktree at the path is in the middle of rebasing it.
    Rebasing(String),
    /// The detached worktree at the path is bisecting it.
    Bisecting(String),
}

/// Whether a worktree keeps `branch` where it is; read only, so `status` may
/// ask too (FR-003).
pub fn hold(snap: &RepoSnapshot, branch: &str) -> Hold {
    if let Some(w) = snap.checked_out_in(branch) {
        return Hold::CheckedOut(w.path.display().to_string());
    }
    // A rebase or bisect in progress detaches its worktree, yet the branch is busy there.
    for w in snap
        .worktrees()
        .iter()
        .filter(|w| w.branch.is_none() && w.head.is_some() && w.path.exists())
    {
        let shown = w.path.display().to_string();
        // A stacked rebase (`--update-refs`) rewrites the branches below its own too.
        if rebasing_branch(&w.path).as_deref() == Some(branch) || rebase_updates_branch(&w.path, branch) {
            return Hold::Rebasing(shown);
        }
        if bisecting_branch(&w.path).as_deref() == Some(branch) {
            return Hold::Bisecting(shown);
        }
    }
    Hold::Free
}

/// The progress line of a move, printed right before it.
pub fn progress_line(branch: &str, r: &Replaced) -> String {
    format!(
        "taking origin's copy of {branch} ({} to {})",
        short7(&r.local),
        short7(&r.origin)
    )
}

/// The line that reports a move, with its undo (FR-004).
pub fn move_line(branch: &str, r: &Replaced) -> String {
    format!(
        "took origin's copy of {branch} ({} to {}); undo: {}",
        short7(&r.local),
        short7(&r.origin),
        undo_command(branch, r)
    )
}

/// The command that puts a moved branch back at its old commit, which git's
/// reflog keeps (FR-005).
pub fn undo_command(branch: &str, r: &Replaced) -> String {
    format!("git branch -f {} {}", word(branch), word(&r.local))
}

/// A move's detail on the live view's row.
pub fn live_detail(r: &Replaced) -> String {
    format!("took origin's copy ({} to {})", short7(&r.local), short7(&r.origin))
}

/// Why a worktree keeps `branch` where it is, with the command that updates
/// the branch and the worktree that has it checked out (`origin`: origin's
/// commit); empty for a free branch.
fn hold_why(branch: &str, origin: &str, h: &Hold) -> String {
    match h {
        Hold::Free => String::new(),
        Hold::CheckedOut(w) => format!(
            "it is checked out in {w}; update both with: {}",
            take_command(branch, origin, Some(w))
        ),
        Hold::Rebasing(w) => format!("{w} is rebasing it"),
        Hold::Bisecting(w) => format!("{w} is bisecting it"),
    }
}

const OLDER: &str = "the local branch is an older copy of origin/";

/// The reason the rebase phase gives an older copy a worktree keeps, which
/// `status` shows too (FR-003, FR-009).
pub fn held_reason(branch: &str, origin: &str, h: &Hold) -> String {
    format!(
        "{OLDER}{branch}; a build merges origin's copy and leaves the branch and its worktree as they are: {}",
        hold_why(branch, origin, h)
    )
}

/// The reason the rebase phase gives an older copy whose move failed (FR-005a).
pub fn failed_reason(branch: &str, error: &str) -> String {
    format!("{OLDER}{branch}, but taking origin's copy failed: {error}")
}

/// The note of an older copy the build merges at origin's commit without
/// moving it; `why` says why it was not moved, `None` when nothing looked at it.
pub fn unmoved_note(branch: &str, why: Option<&str>) -> String {
    let note = format!("local branch is an older copy of origin/{branch}; using origin/{branch}");
    match why {
        Some(why) => format!("{note} without moving the local branch: {why}"),
        None => note,
    }
}

/// Moves `branch`, which no worktree has checked out, from its older local
/// copy to origin's commit, as `r` was planned (FR-002): one compare-and-swap
/// of the branch's ref, so it moves only if it still holds the old commit.
/// Git's first error line, or the worktree that holds the branch now, when it
/// does not move; nothing is changed then.
pub fn take(ctx: &Context, branch: &str, r: &Replaced) -> std::result::Result<(), String> {
    // `update-ref` reads an empty value as "delete": never without both commits.
    if r.local.is_empty() || r.origin.is_empty() {
        return Err(format!("no commit known for {branch} or its copy on origin"));
    }
    ctx.progress(&progress_line(branch, r));
    let repo = ctx.repo.as_path();
    // Checked out, rebased or bisected somewhere since the selection:
    // `update-ref` would not notice.
    let snap = ctx.snapshot().map_err(|e| e.to_string())?.fresh();
    match hold(&snap, branch) {
        Hold::Free => {}
        Hold::CheckedOut(w) => return Err(format!("{branch} is checked out in {w} now")),
        Hold::Rebasing(w) => return Err(format!("{w} is rebasing {branch} now")),
        Hold::Bisecting(w) => return Err(format!("{w} is bisecting {branch} now")),
    }
    let update = RefUpdate {
        name: refs::branch(branch),
        value: r.origin.clone(),
        old: Old::Is(r.local.clone()),
    };
    try_update_refs(repo, &[update], &format!("debaser: took origin's copy of {branch}"))
}

/// Moves every branch the selection planned to move, in patch-list order
/// (FR-002). A failed move leaves the branch alone: its target or result
/// becomes a skipped result at origin's commit, with git's error (FR-005a).
pub fn take_selected(ctx: &Context, sel: &mut Selection) {
    let position = |patch: &str| {
        ctx.list_of()
            .ok()
            .and_then(|l| l.patches.iter().position(|p| display(&p.source) == patch))
            .unwrap_or(usize::MAX)
    };
    // (list position, a target?, index)
    let mut planned: Vec<(usize, bool, usize)> = Vec::new();
    for (i, t) in sel.targets.iter().enumerate() {
        if t.replaced.is_some() {
            planned.push((position(&t.patch), true, i));
        }
    }
    for (i, r) in sel.results.iter().enumerate() {
        if r.replaced.is_some() {
            planned.push((position(&r.patch), false, i));
        }
    }
    planned.sort();
    let mut failed_targets: Vec<(usize, RebaseResult)> = Vec::new();
    for (_, target, i) in planned {
        let (patch, branch, lease, r) = if target {
            let t = &sel.targets[i];
            (&t.patch, &t.branch, &t.lease, t.replaced.as_ref())
        } else {
            let x = &sel.results[i];
            (&x.patch, &x.branch, &x.lease, x.replaced.as_ref())
        };
        let Some(r) = r else { continue };
        let Err(error) = take(ctx, branch, r) else { continue };
        let mut left = skipped(patch, branch, &r.origin, lease, failed_reason(branch, &error));
        left.stale = Some(true);
        if target {
            failed_targets.push((i, left));
        } else {
            sel.results[i] = left;
        }
    }
    failed_targets.sort_by_key(|(i, _)| std::cmp::Reverse(*i));
    let mut left: Vec<RebaseResult> = Vec::new();
    for (i, r) in failed_targets {
        sel.targets.remove(i);
        left.insert(0, r);
    }
    sel.results.extend(left);
}

/// With rebasing off (research R8): after every patch was fetched, moves the
/// local branches the fetch found to be older copies of what it fetched, before
/// the integration branch is reset. A branch a worktree has checked out,
/// rebases or bisects, or whose move fails, is merged at origin's commit with
/// a note saying why (with the command that updates a checked-out one); one nothing
/// looks at (skipped, pinned, published) gets the plain note.
pub fn take_planned(ctx: &Context, run: &mut RunState) -> Result<()> {
    if !run.plan.iter().any(|p| p.older.is_some()) {
        return Ok(());
    }
    let list = ctx.list_of()?;
    let published = published_own_branch(&ctx.repo, list).map(String::from);
    let snap = ctx.snapshot()?.fresh();
    for i in 0..run.plan.len() {
        let p = &run.plan[i];
        let (Some(local), Source::Branch { name }) = (p.older.clone(), &p.source) else {
            continue;
        };
        let (name, patch) = (name.clone(), p.display.clone());
        let looked_at = p.pin.is_none() && p.skip.is_none() && published.as_deref() != Some(name.as_str());
        let why = if looked_at {
            let origin = p.commit.clone().unwrap_or_default();
            match hold(&snap, &name) {
                Hold::Free => {
                    let r = Replaced { local, origin };
                    match take(ctx, &name, &r) {
                        Ok(()) => {
                            signal(
                                ctx,
                                RunEvent::Item {
                                    stage: Stage::Fetch,
                                    id: patch.clone(),
                                    state: ItemState::Done,
                                    outcome: Some("fetched".into()),
                                    detail: Some(live_detail(&r)),
                                    ms: None,
                                },
                            );
                            run.plan[i].replaced = Some(r);
                            continue;
                        }
                        Err(error) => Some(format!("taking origin's copy failed: {error}")),
                    }
                }
                held => Some(hold_why(&name, &origin, &held)),
            }
        } else {
            None
        };
        event(
            &mut run.events,
            "note",
            Some(&patch),
            None,
            Some(unmoved_note(&name, why.as_deref())),
        );
    }
    Ok(())
}

/// The command that makes the local branch origin's, dropping its local-only
/// commits (FR-008): `reset --keep` in the worktree that has it checked out.
pub fn take_command(branch: &str, origin: &str, worktree: Option<&str>) -> String {
    match worktree {
        Some(w) => format!("git -C {} reset --keep {}", word(w), word(origin)),
        None => format!("git branch -f {} {}", word(branch), word(origin)),
    }
}

/// The command that pushes the local branch over origin's copy, leasing the
/// commit the run compared with so a newer push is not overwritten (FR-008).
pub fn keep_command(branch: &str, origin: &str) -> String {
    format!(
        "git push --force-with-lease={} origin {}",
        word(&format!("refs/heads/{branch}:{origin}")),
        word(&format!("{branch}:refs/heads/{branch}"))
    )
}

/// The lines that follow a divergence's note: its local-only commits, then
/// the two ways out (FR-008, research R10). One line per entry, none indented.
pub fn divergence_block(branch: &str, origin: &str, d: &Divergence) -> Vec<String> {
    let mut out: Vec<String> = match &d.error {
        Some(error) => vec![format!("cannot list the local-only commits: {error}")],
        None => d.local_only.iter().map(|c| format!("local only: {c}")).collect(),
    };
    match d.more {
        0 => {}
        1 => out.push("and 1 more local-only commit".into()),
        n => out.push(format!("and {n} more local-only commits")),
    }
    out.push(format!(
        "take origin's copy (drops the local-only commits): {}",
        take_command(branch, origin, d.worktree.as_deref())
    ));
    out.push(format!(
        "keep the local commits (replaces origin's): {}",
        keep_command(branch, origin)
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    fn commit(r: &Repo, file: &str, text: &str, message: &str) -> String {
        r.write(file, text);
        r.run(&["add", file]);
        r.run(&["commit", "-q", "-m", message]);
        r.run(&["rev-parse", "HEAD"])
    }

    /// `local` with two commits; `main` moved on; `origin` is `local` rebased onto it.
    fn rebased_elsewhere() -> Repo {
        let r = Repo::new("origin-copy");
        commit(&r, "a.txt", "a\n", "base");
        r.run(&["checkout", "-q", "-b", "local"]);
        commit(&r, "x.txt", "x\n", "A");
        commit(&r, "y.txt", "y\n", "B");
        r.run(&["checkout", "-q", "main"]);
        commit(&r, "u.txt", "u\n", "U");
        r.run(&["checkout", "-q", "-b", "origin", "local"]);
        r.run(&["rebase", "-q", "main"]);
        r.run(&["checkout", "-q", "main"]);
        r
    }

    #[test]
    fn a_branch_whose_every_commit_origin_holds_is_an_older_copy() {
        let r = rebased_elsewhere();
        assert_eq!(compare(&r.dir, "origin", "local"), Comparison::Older);
    }

    #[test]
    fn local_only_commits_make_a_divergence_listing_five_newest_first_and_counting_the_rest() {
        let r = rebased_elsewhere();
        r.run(&["checkout", "-q", "local"]);
        let mut made = Vec::new();
        for i in 1..=7 {
            made.push(commit(&r, &format!("c{i}.txt"), "c\n", &format!("C{i}\n\nbody")));
        }
        r.run(&["checkout", "-q", "main"]);
        let Comparison::Diverged(d) = compare(&r.dir, "origin", "local") else {
            panic!("not diverged");
        };
        let expected: Vec<String> = (3..=7).rev().map(|i| format!("{} C{i}", &made[i - 1][..7])).collect();
        assert_eq!(d.local_only, expected);
        assert_eq!((d.more, &d.error, &d.worktree), (2, &None, &None));
        // One local-only commit: listed alone, nothing more.
        r.run(&["branch", "-f", "one", "local~6"]);
        let Comparison::Diverged(d) = compare(&r.dir, "origin", "one") else {
            panic!("not diverged");
        };
        assert_eq!(d.local_only, [format!("{} C1", &made[0][..7])]);
        assert_eq!(d.more, 0);
    }

    #[test]
    fn a_comparison_git_cannot_make_is_a_divergence_never_an_older_copy() {
        let r = rebased_elsewhere();
        let Comparison::Diverged(d) = compare(&r.dir, "nope", "local") else {
            panic!("not diverged");
        };
        assert!(d.local_only.is_empty() && d.more == 0);
        assert!(
            d.error.as_deref().is_some_and(|e| e.starts_with("fatal: ")),
            "{:?}",
            d.error
        );
    }

    // --- T017: texts, hold and take -----------------------------------------

    use crate::core::context::Context;
    use crate::core::runstate::Replaced;
    use crate::git::query::RepoSnapshot;

    const OLD: &str = "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b";
    const NEW: &str = "9f8e7d6c5b4a39281706f5e4d3c2b1a098765432";

    fn replaced() -> Replaced {
        Replaced {
            local: OLD.into(),
            origin: NEW.into(),
        }
    }

    #[test]
    fn the_move_texts_name_the_branch_both_commits_and_the_undo() {
        let b = "fix-jump-to-blocked";
        assert_eq!(
            progress_line(b, &replaced()),
            "taking origin's copy of fix-jump-to-blocked (1a2b3c4 to 9f8e7d6)"
        );
        assert_eq!(
            move_line(b, &replaced()),
            format!(
                "took origin's copy of fix-jump-to-blocked (1a2b3c4 to 9f8e7d6); undo: git branch -f fix-jump-to-blocked {OLD}"
            )
        );
        assert_eq!(
            undo_command("it's", &replaced()),
            format!("git branch -f 'it'\\''s' {OLD}")
        );
        assert_eq!(live_detail(&replaced()), "took origin's copy (1a2b3c4 to 9f8e7d6)");
    }

    #[test]
    fn the_reasons_an_older_copy_is_not_moved_say_why_and_what_to_do() {
        let w = "/home/me/src/widget-fix".to_string();
        let older = "the local branch is an older copy of origin/b; a build merges origin's copy and leaves the branch and its worktree as they are: ";
        let cases = [
            (
                Hold::CheckedOut(w.clone()),
                format!("it is checked out in {w}; update both with: git -C {w} reset --keep {NEW}"),
            ),
            (Hold::Rebasing(w.clone()), format!("{w} is rebasing it")),
            (Hold::Bisecting(w.clone()), format!("{w} is bisecting it")),
        ];
        for (hold, text) in cases {
            assert_eq!(hold_why("b", NEW, &hold), text);
            assert_eq!(held_reason("b", NEW, &hold), format!("{older}{text}"));
        }
        assert_eq!(hold_why("b", NEW, &Hold::Free), "");
        // The worktree's path is shell-quoted in the command.
        assert_eq!(
            hold_why("b", NEW, &Hold::CheckedOut("/tmp/my tree".into())),
            format!("it is checked out in /tmp/my tree; update both with: git -C '/tmp/my tree' reset --keep {NEW}")
        );
        assert_eq!(
            failed_reason("b", "fatal: cannot lock ref"),
            "the local branch is an older copy of origin/b, but taking origin's copy failed: fatal: cannot lock ref"
        );
        assert_eq!(
            unmoved_note("b", None),
            "local branch is an older copy of origin/b; using origin/b"
        );
        assert_eq!(
            unmoved_note("b", Some("why")),
            "local branch is an older copy of origin/b; using origin/b without moving the local branch: why"
        );
    }

    /// `rebased_elsewhere` with `local` checked out in a worktree `wt` inside
    /// the repository; the worktree's path as git lists it.
    fn in_worktree(r: &Repo) -> (std::path::PathBuf, String) {
        let wt = r.dir.join("wt");
        r.run(&["worktree", "add", "-q", &wt.display().to_string(), "local"]);
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let shown = snap.checked_out_in("local").unwrap().path.display().to_string();
        (wt, shown)
    }

    fn tips(r: &Repo) -> (String, String) {
        (r.run(&["rev-parse", "local"]), r.run(&["rev-parse", "origin"]))
    }

    fn held(r: &Repo) -> Hold {
        hold(&RepoSnapshot::load(&r.dir).unwrap(), "local")
    }

    #[test]
    fn hold_tells_a_free_branch_from_one_a_worktree_has_checked_out_rebases_or_bisects() {
        let r = rebased_elsewhere();
        assert_eq!(held(&r), Hold::Free);
        // The main checkout counts like any other worktree.
        r.run(&["checkout", "-q", "local"]);
        let main = RepoSnapshot::load(&r.dir)
            .unwrap()
            .checked_out_in("local")
            .unwrap()
            .path
            .display()
            .to_string();
        assert_eq!(held(&r), Hold::CheckedOut(main));
        r.run(&["checkout", "-q", "main"]);
        let (wt, shown) = in_worktree(&r);
        let git = |args: &[&str]| {
            let mut all = vec!["-C", wt.to_str().unwrap()];
            all.extend_from_slice(args);
            r.run(&all)
        };
        assert_eq!(held(&r), Hold::CheckedOut(shown.clone()));
        // Rebasing it onto a commit that clashes, stopped at the conflict.
        r.run(&["branch", "clash", "local~2"]);
        r.run(&["checkout", "-q", "clash"]);
        commit(&r, "x.txt", "clash\n", "clash");
        r.run(&["checkout", "-q", "main"]);
        let out = std::process::Command::new("git")
            .args(["-C", wt.to_str().unwrap(), "rebase", "clash"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(held(&r), Hold::Rebasing(shown.clone()));
        git(&["rebase", "--abort"]);
        git(&["bisect", "start", "HEAD", "HEAD~2"]);
        assert_eq!(held(&r), Hold::Bisecting(shown.clone()));
        git(&["bisect", "reset"]);
        // A bisect that checks nothing out leaves the branch checked out.
        git(&["bisect", "start", "--no-checkout", "HEAD", "HEAD~2"]);
        assert_eq!(held(&r), Hold::CheckedOut(shown.clone()));
        git(&["bisect", "reset"]);
        r.run(&["worktree", "remove", "--force", &shown]);
        assert_eq!(held(&r), Hold::Free);
    }

    fn context(r: &Repo) -> Context {
        use crate::ask::NoTerminalAsker;
        use crate::cli::output::Output;
        use crate::core::paths::Env;
        Context::new(
            r.dir.clone(),
            r.dir.join(".git/debaser"),
            Env::new(),
            Output::capture().0,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        )
    }

    #[test]
    fn take_moves_a_branch_that_is_not_checked_out_only_from_the_commit_it_planned_with() {
        let r = rebased_elsewhere();
        let (local, origin) = tips(&r);
        let ctx = context(&r);
        let planned = Replaced {
            local: local.clone(),
            origin: origin.clone(),
        };
        assert_eq!(take(&ctx, "local", &planned), Ok(()));
        assert_eq!(tips(&r).0, origin);
        assert_eq!(
            r.run(&["reflog", "show", "-1", "--format=%gs", "refs/heads/local"]),
            "debaser: took origin's copy of local"
        );
        // No ref of its own: the reflog keeps the old commit for the undo.
        assert_eq!(r.run(&["for-each-ref", "refs/debaser"]), "");
        // The branch is no longer at the commit planned with: nothing changes.
        r.run(&["branch", "-f", "local", "main"]);
        let main = r.run(&["rev-parse", "main"]);
        let err = take(&ctx, "local", &planned).unwrap_err();
        assert!(!err.is_empty() && !err.contains('\n'), "{err}");
        assert_eq!(tips(&r).0, main);
        // An empty commit would read as "delete the branch": refused before git sees it.
        let empty = Replaced {
            local: main.clone(),
            origin: String::new(),
        };
        let err = take(&ctx, "local", &empty).unwrap_err();
        assert_eq!(err, "no commit known for local or its copy on origin");
        assert_eq!(tips(&r).0, main);
    }

    /// Checked out in a worktree since the plan: nothing moves (FR-003, SC-002).
    #[test]
    fn take_refuses_a_branch_checked_out_since_the_plan() {
        let r = rebased_elsewhere();
        let (local, origin) = tips(&r);
        let ctx = context(&r);
        let planned = Replaced {
            local: local.clone(),
            origin,
        };
        let (wt, _) = in_worktree(&r);
        let err = take(&ctx, "local", &planned).unwrap_err();
        assert!(err.contains("is checked out in"), "{err}");
        assert_eq!(tips(&r).0, local);
        assert_eq!(r.run(&["-C", wt.to_str().unwrap(), "rev-parse", "HEAD"]), local);
    }

    /// A worktree started a stacked rebase (`--update-refs`) that rewrites the
    /// branch since the plan: the branch counts as rebased there, and nothing
    /// moves (FR-003).
    #[test]
    fn take_refuses_a_branch_a_stacked_rebase_started_rewriting_since_the_plan() {
        let r = rebased_elsewhere();
        let (local, origin) = tips(&r);
        let ctx = context(&r);
        let planned = Replaced {
            local: local.clone(),
            origin,
        };
        // `top` on top of `local`, rebased in a worktree onto a commit that clashes.
        r.run(&["checkout", "-q", "-b", "top", "local"]);
        commit(&r, "z.txt", "z\n", "T");
        r.run(&["checkout", "-q", "-b", "clash", "main"]);
        commit(&r, "x.txt", "clash\n", "clash");
        r.run(&["checkout", "-q", "main"]);
        let wt = r.dir.join("wt");
        r.run(&["worktree", "add", "-q", wt.to_str().unwrap(), "top"]);
        let out = std::process::Command::new("git")
            .args(["-C", wt.to_str().unwrap(), "rebase", "--update-refs", "clash"])
            .output()
            .unwrap();
        assert!(!out.status.success(), "stops at the clash");
        assert!(matches!(held(&r), Hold::Rebasing(_)), "{:?}", held(&r));
        let err = take(&ctx, "local", &planned).unwrap_err();
        assert!(err.ends_with("is rebasing local now"), "{err}");
        assert_eq!(tips(&r).0, local);
    }

    // --- T037: the block of a real divergence --------------------------------

    fn divergence(n: usize, more: usize) -> Divergence {
        Divergence {
            local_only: (1..=n).map(|i| format!("{i}{i}{i}{i}{i}{i}{i} local {i}")).collect(),
            more,
            error: None,
            worktree: None,
        }
    }

    #[test]
    fn a_divergence_lists_its_local_only_commits_then_both_ways_out() {
        let take = format!("take origin's copy (drops the local-only commits): git branch -f b {NEW}");
        let keep = format!(
            "keep the local commits (replaces origin's): git push --force-with-lease=refs/heads/b:{NEW} origin b:refs/heads/b"
        );
        let local = |i: usize| format!("local only: {i}{i}{i}{i}{i}{i}{i} local {i}");
        assert_eq!(
            divergence_block("b", NEW, &divergence(1, 0)),
            [local(1), take.clone(), keep.clone()]
        );
        let five: Vec<String> = (1..=5).map(local).collect();
        let mut want = five.clone();
        want.extend([take.clone(), keep.clone()]);
        assert_eq!(divergence_block("b", NEW, &divergence(5, 0)), want);
        for (more, rest) in [
            (1, "and 1 more local-only commit"),
            (3, "and 3 more local-only commits"),
        ] {
            let mut want = five.clone();
            want.extend([rest.to_string(), take.clone(), keep.clone()]);
            assert_eq!(divergence_block("b", NEW, &divergence(5, more)), want);
        }
        // The comparison failed: the error in place of the commits, the commands still follow.
        let failed = Divergence {
            error: Some("fatal: bad revision".into()),
            ..divergence(0, 0)
        };
        assert_eq!(
            divergence_block("b", NEW, &failed),
            [
                "cannot list the local-only commits: fatal: bad revision".to_string(),
                take.clone(),
                keep.clone()
            ]
        );
        // Checked out in a worktree: the branch moves there.
        let there = Divergence {
            worktree: Some("/home/me/src/widget-fix".into()),
            ..divergence(1, 0)
        };
        assert_eq!(
            divergence_block("b", NEW, &there)[1],
            format!(
                "take origin's copy (drops the local-only commits): git -C /home/me/src/widget-fix reset --keep {NEW}"
            )
        );
    }

    #[test]
    fn the_commands_quote_what_the_shell_needs() {
        assert_eq!(
            take_command("it's", NEW, Some("/tmp/my tree")),
            format!("git -C '/tmp/my tree' reset --keep {NEW}")
        );
        assert_eq!(
            take_command("it's", NEW, None),
            format!("git branch -f 'it'\\''s' {NEW}")
        );
        assert_eq!(
            keep_command("it's", NEW),
            format!("git push --force-with-lease='refs/heads/it'\\''s:{NEW}' origin 'it'\\''s:refs/heads/it'\\''s'")
        );
    }
}
