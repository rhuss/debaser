//! Taking origin's copy of an own branch whose local copy is older (spec 008,
//! FR-001 to FR-008, research R1, R4 to R6, R10, R11).
//!
//! When an own branch and its copy on origin have diverged, [`compare`] tells
//! whether every local commit has an equivalent on origin's side (an older
//! copy) or not (a real divergence). `hold` tells whether a worktree has the
//! branch checked out, or is rebasing or bisecting it, which keeps an older
//! copy where it is; `take` moves one that is free, or with `--in-worktree`
//! one checked out together with its worktree (spec 011, FR-004), and
//! `take_selected` and `take_planned` move what the rebase phase, or with
//! rebasing off the fetch, planned. The progress and move lines, the reasons
//! a branch is not moved and the commands that update, undo or resolve one
//! are here too; the end block (`own_block`) gives the commands.

use std::path::Path;

use crate::core::context::{Context, signal};
use crate::core::errors::Result;
use crate::core::patchlist::Source;
use crate::core::runstate::{Divergence, Held, HeldWhy, RebaseResult, Replaced, RunState};
use crate::core::text::visible;
use crate::git::cherry::local_commits;
use crate::git::git::{current_branch, failure, first_line, git, lines, modified_files, rev_parse};
use crate::git::query::RepoSnapshot;
use crate::git::rebase::{bisecting_branch, rebase_updates_branch, rebasing_branch};
use crate::git::refs::{self, Old, RefUpdate, try_update_refs};
use crate::live::events::{ItemState, RunEvent, Stage};
use crate::live::state::fetch_row;
use crate::plugins::sources::parse::display;
use crate::publish::target::published_own_branch;
use crate::rebase::own_block::{PathStyle, shown_path};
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
/// divergence names `origin` for its commands, its `worktree` is the caller's
/// to fill in.
pub fn compare(repo: &Path, origin: &str, local: &str) -> Comparison {
    let commits = match local_commits(repo, origin, local) {
        Ok(commits) => commits,
        Err(error) => {
            return Comparison::Diverged(Divergence {
                local_only: Vec::new(),
                more: 0,
                error: Some(error),
                worktree: None,
                origin: origin.to_string(),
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
        origin: origin.to_string(),
    })
}

/// A commit's first seven characters.
fn short7(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// Whether a worktree keeps an older copy where it is (FR-003): debaser moves
/// a branch a worktree has checked out, the main checkout included, only with
/// `--in-worktree` (spec 011, FR-004), and one a worktree is rebasing or
/// bisecting never.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hold {
    /// No worktree has it: the branch may move.
    Free,
    /// The worktree at the path has it checked out.
    CheckedOut(String),
    /// The detached worktree at the path is in the middle of rebasing it, or of
    /// a stacked rebase (`--update-refs`) that rewrites it too.
    Rebasing(String),
    /// The worktree at the path is bisecting it: detached, or with the branch
    /// still checked out (`git bisect start --no-checkout`).
    Bisecting(String),
}

/// Whether a worktree keeps `branch` where it is; read only, so `status` may
/// ask too (FR-003).
pub fn hold(snap: &RepoSnapshot, branch: &str) -> Hold {
    if let Some(w) = snap.checked_out_in(branch) {
        let shown = w.path.display().to_string();
        // `git bisect start --no-checkout` keeps the branch checked out, yet
        // it is busy there as with any bisect (spec 011, Edge Cases).
        if w.path.exists() && bisecting_branch(&w.path).as_deref() == Some(branch) {
            return Hold::Bisecting(shown);
        }
        return Hold::CheckedOut(shown);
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

/// The line that reports a move (FR-004); its undo is in the end block (spec
/// 011, FR-013a).
pub fn move_line(branch: &str, r: &Replaced) -> String {
    format!(
        "took origin's copy of {branch} ({} to {})",
        short7(&r.local),
        short7(&r.origin)
    )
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

/// The reason the rebase phase gives an older copy a worktree keeps (FR-003,
/// FR-009), self-contained for run.json; the views use `held` (spec 011).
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
/// moving it, one nothing looked at (skipped, pinned, published).
pub fn unmoved_note(branch: &str) -> String {
    format!("local branch is an older copy of origin/{branch}; using origin/{branch}")
}

/// Where and why a worktree keeps the older copy `branch`, with origin's
/// commit, for the end block (spec 011); `None` for a free branch. A stacked
/// rebase in another worktree that only rewrites `branch` below its own keeps
/// no worktree: that worktree holds another branch, so the update command is
/// `git branch -f`, which git refuses until the rebase is over.
pub fn held_of(h: &Hold, branch: &str, origin: &str) -> Option<Held> {
    let (worktree, why) = match h {
        Hold::Free => return None,
        Hold::CheckedOut(w) => (w.clone(), HeldWhy::CheckedOut),
        Hold::Rebasing(w) if rebasing_branch(Path::new(w)).as_deref() == Some(branch) => (w.clone(), HeldWhy::Rebasing),
        Hold::Rebasing(_) => (String::new(), HeldWhy::Rebasing),
        Hold::Bisecting(w) => (w.clone(), HeldWhy::Bisecting),
    };
    Some(Held {
        worktree,
        origin: origin.to_string(),
        why,
    })
}

/// An older copy whose planned move `r` of `branch` failed with `error`
/// (FR-006), for the end block, by where the branch is now: checked out in a
/// worktree, git's first error line with that worktree, so the block's
/// command updates both (SC-003); rebased or bisected somewhere since, held
/// as such, as its command must wait for that (Edge Cases); free, git's error
/// without a worktree.
pub fn failed_held(ctx: &Context, branch: &str, r: &Replaced, error: &str) -> Held {
    let failed = |worktree: String| Held {
        worktree,
        origin: r.origin.clone(),
        why: HeldWhy::MoveFailed(first_line(error).to_string()),
    };
    match ctx.snapshot().ok().map(|s| hold(&s.fresh(), branch)) {
        Some(Hold::CheckedOut(w)) => failed(w),
        Some(Hold::Free) => failed(String::new()),
        Some(busy) => held_of(&busy, branch, &r.origin).unwrap_or_else(|| failed(String::new())),
        None => failed(r.worktree.clone().unwrap_or_default()),
    }
}

/// Moves `branch` from its older local copy to origin's commit, as `r` was
/// planned (FR-002): one compare-and-swap of the branch's ref, so it moves
/// only if it still holds the old commit; with `r.worktree` (spec 011,
/// FR-004), together with that worktree's files. Git's first error line, or
/// what changed since the plan, when it does not move; nothing is changed then.
pub fn take(ctx: &Context, branch: &str, r: &Replaced) -> std::result::Result<(), String> {
    // `update-ref` reads an empty value as "delete": never without both commits.
    if r.local.is_empty() || r.origin.is_empty() {
        return Err(format!("no commit known for {branch} or its copy on origin"));
    }
    if let Some(w) = &r.worktree {
        return take_in_worktree(ctx, branch, r, w);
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

/// Moves `branch` and the worktree `w` that has it checked out to origin's
/// commit (spec 011, FR-004 to FR-006): only while `w` still has the branch
/// checked out at the commit planned with, its tracked files are committed
/// and no bisect runs there; then `git reset --keep`, which keeps untracked
/// files and refuses to overwrite them. `reset --keep` moves from wherever
/// the branch is when it runs: the commit is checked last, and a commit made
/// there in between is put back (SC-004).
fn take_in_worktree(ctx: &Context, branch: &str, r: &Replaced, w: &str) -> std::result::Result<(), String> {
    let shown = shown_path(w, &PathStyle::Relative(ctx.cwd.clone()));
    ctx.progress(&format!(
        "taking origin's copy of {branch} in {shown} ({} to {})",
        short7(&r.local),
        short7(&r.origin)
    ));
    let snap = ctx.snapshot().map_err(|e| e.to_string())?.fresh();
    match hold(&snap, branch) {
        Hold::CheckedOut(at) if at == w => {}
        Hold::CheckedOut(at) => return Err(format!("{branch} is checked out in {at} now")),
        Hold::Free => return Err(format!("{branch} is no longer checked out in {w}")),
        Hold::Rebasing(at) => return Err(format!("{at} is rebasing {branch} now")),
        Hold::Bisecting(at) => return Err(format!("{at} is bisecting {branch} now")),
    }
    let tree = Path::new(w);
    // Without optional locks: an agent working there never finds its index locked.
    match modified_files(tree) {
        Ok(files) if files.is_empty() => {}
        Ok(_) => return Err(format!("{w} has uncommitted changes to tracked files")),
        Err(e) => return Err(first_line(&e.to_string()).to_string()),
    }
    if bisecting_branch(tree).is_some() {
        return Err(format!("{w} is in the middle of a bisect"));
    }
    if current_branch(tree).as_deref() != Some(branch) {
        return Err(format!("{branch} is no longer checked out in {w}"));
    }
    if rev_parse(tree, "HEAD").as_deref() != Some(r.local.as_str()) {
        return Err(format!("{branch} is no longer at {} in {w}", short7(&r.local)));
    }
    let out = git(tree, &["reset", "--quiet", "--keep", &r.origin]);
    if !out.success() {
        return Err(first_line(&failure(&out, "git reset --keep")).to_string());
    }
    put_back_if_moved_on(tree, branch, r, w)
}

/// After `reset --keep` moved `branch` in the worktree `w` to origin's commit:
/// when it moved from another commit than planned (one made there after the
/// last check), puts it back on that commit, so it never drops off the branch
/// (SC-004). The commit it moved from comes from HEAD's reflog, written with
/// the move itself (ORIG_HEAD may be left stale when git cannot lock it), read
/// with HEAD in one git call. It goes back only while the branch is still
/// where the move left it and the entry before is not origin's commit itself:
/// a commit made there since the move is never reset over. git cannot move a
/// worktree only from a given commit, so a commit made within the moment
/// between that read and the put-back stays a risk; it stays in the reflog.
/// Without a reflog, nothing is checked.
fn put_back_if_moved_on(tree: &Path, branch: &str, r: &Replaced, w: &str) -> std::result::Result<(), String> {
    let out = git(tree, &["rev-parse", "HEAD", "HEAD@{1}"]);
    let read = if out.success() {
        lines(&out.stdout_text())
    } else {
        Vec::new()
    };
    let [now, before] = read.as_slice() else {
        return Ok(());
    };
    if *now != r.origin || *before == r.local || *before == r.origin {
        return Ok(());
    }
    let before = before.clone();
    let back = git(tree, &["reset", "--quiet", "--keep", &before]);
    if back.success() {
        Err(format!(
            "{branch} moved on in {w} during the move; it stays at {}",
            short7(&before)
        ))
    } else {
        Err(format!(
            "{branch} moved on in {w} during the move, and putting it back at {before} failed: {}",
            first_line(&failure(&back, "git reset --keep"))
        ))
    }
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
        left.held = Some(failed_held(ctx, branch, r, &error));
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
/// rebases or bisects, or whose move fails, is merged at origin's commit and
/// keeps where and why in `held`, for the end block (spec 011); one nothing
/// looks at (skipped, pinned, published) gets the plain note, without a
/// command.
pub fn take_planned(ctx: &Context, run: &mut RunState) -> Result<()> {
    // A divergence the fetch found says on its fetch row what the build uses (spec 011).
    for p in run.plan.iter().filter(|p| p.divergence.is_some()) {
        if let Some(row) = fetch_row(p) {
            signal(ctx, row);
        }
    }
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
        if !looked_at {
            event(&mut run.events, "note", Some(&patch), None, Some(unmoved_note(&name)));
            continue;
        }
        let origin = p.commit.clone().unwrap_or_default();
        let held = match hold(&snap, &name) {
            Hold::Free => {
                let r = Replaced {
                    local,
                    origin,
                    worktree: None,
                };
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
                    Err(error) => failed_held(ctx, &name, &r, &error),
                }
            }
            held => {
                let Some(held) = held_of(&held, &name, &origin) else {
                    continue;
                };
                held
            }
        };
        run.plan[i].held = Some(held);
        if let Some(row) = fetch_row(&run.plan[i]) {
            signal(ctx, row);
        }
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
            worktree: None,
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
            "took origin's copy of fix-jump-to-blocked (1a2b3c4 to 9f8e7d6)"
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
            unmoved_note("b"),
            "local branch is an older copy of origin/b; using origin/b"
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
        // Its own rebase: the end block's command names that worktree.
        assert_eq!(
            held_of(&held(&r), "local", NEW).map(|h| (h.worktree, h.why)),
            Some((shown.clone(), HeldWhy::Rebasing))
        );
        git(&["rebase", "--abort"]);
        git(&["bisect", "start", "HEAD", "HEAD~2"]);
        assert_eq!(held(&r), Hold::Bisecting(shown.clone()));
        git(&["bisect", "reset"]);
        // A bisect that checks nothing out leaves the branch checked out, yet
        // the worktree is busy bisecting it (spec 011, Edge Cases).
        git(&["bisect", "start", "--no-checkout", "HEAD", "HEAD~2"]);
        assert_eq!(held(&r), Hold::Bisecting(shown.clone()));
        git(&["bisect", "reset"]);
        assert_eq!(held(&r), Hold::CheckedOut(shown.clone()));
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
            worktree: None,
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
            worktree: None,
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
            worktree: None,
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
            origin: origin.clone(),
            worktree: None,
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
        // That worktree holds `top`: the end block's command must not reset it
        // there, but update `local` by name once the rebase is over (spec 011).
        let busy = (String::new(), HeldWhy::Rebasing);
        assert_eq!(
            held_of(&held(&r), "local", &origin).map(|h| (h.worktree, h.why)),
            Some(busy.clone())
        );
        let failed = failed_held(&ctx, "local", &planned, &err);
        assert_eq!((failed.worktree, failed.why, failed.origin), (busy.0, busy.1, origin));
    }

    // --- spec 011, T007: held data for the end block -------------------------

    /// A move that fails leaves the branch alone, with git's error and
    /// origin's commit for the end block (FR-006).
    #[test]
    fn a_failed_move_is_held_with_its_error_and_origins_commit() {
        use crate::core::runstate::{Held, HeldWhy, RebaseTarget};
        let r = rebased_elsewhere();
        let (local, origin) = tips(&r);
        let ctx = context(&r);
        // The branch moved on since the selection: the move is refused.
        r.run(&["branch", "-f", "local", "main"]);
        let target = RebaseTarget {
            patch: "local".into(),
            branch: "local".into(),
            from: origin.clone(),
            lease: origin.clone(),
            local: Some(origin.clone()),
            conflicts: false,
            worktree: None,
            pending: None,
            replaced: Some(Replaced {
                local: local.clone(),
                origin: origin.clone(),
                worktree: None,
            }),
        };
        let mut sel = Selection {
            targets: vec![target],
            ..Selection::default()
        };
        take_selected(&ctx, &mut sel);
        assert!(sel.targets.is_empty());
        let left = &sel.results[0];
        assert_eq!(left.stale, Some(true));
        let Some(Held {
            worktree,
            origin: o,
            why,
        }) = &left.held
        else {
            panic!("{left:?}");
        };
        assert_eq!((worktree.as_str(), o), ("", &origin));
        assert!(
            matches!(why, HeldWhy::MoveFailed(e) if !e.is_empty() && !e.contains('\n')),
            "{why:?}"
        );
        // Checked out in a worktree since the selection: the block's command
        // updates that worktree, as `git branch -f` would be refused there.
        r.run(&["branch", "-f", "local", &local]);
        let (_, listed) = in_worktree(&r);
        let mut sel = Selection {
            targets: vec![RebaseTarget {
                patch: "local".into(),
                branch: "local".into(),
                from: origin.clone(),
                lease: origin.clone(),
                local: Some(origin.clone()),
                conflicts: false,
                worktree: None,
                pending: None,
                replaced: Some(Replaced {
                    local: local.clone(),
                    origin: origin.clone(),
                    worktree: None,
                }),
            }],
            ..Selection::default()
        };
        take_selected(&ctx, &mut sel);
        let held = sel.results[0].held.as_ref().unwrap();
        assert_eq!(held.worktree, listed);
        assert!(
            matches!(&held.why, HeldWhy::MoveFailed(e) if e.contains("is checked out in")),
            "{held:?}"
        );
        assert_eq!(tips(&r).0, local);
    }

    /// With rebasing off, an older copy a worktree holds gets `held` and no
    /// note; one nothing looks at (pinned) keeps the plain note.
    #[test]
    fn take_planned_holds_a_checked_out_older_copy_without_a_note() {
        use crate::core::patchlist::{Upstream, create};
        use crate::core::runstate::{Held, HeldWhy, Phase, PlannedPatch, Start, UpstreamTip};
        use crate::timings::Command;
        let r = rebased_elsewhere();
        let (local, origin) = tips(&r);
        let (_, listed) = in_worktree(&r);
        let mut ctx = context(&r);
        ctx.list = Some(create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
        }));
        let planned = |pin: Option<String>| PlannedPatch {
            source: Source::Branch { name: "local".into() },
            display: "local".into(),
            description: String::new(),
            commit: Some(origin.clone()),
            r#ref: "refs/remotes/origin/local".into(),
            pr_link: None,
            pr_body: None,
            pr_state: None,
            pin,
            acceptance: None,
            skip: None,
            merge: None,
            older: Some(local.clone()),
            replaced: None,
            held: None,
            divergence: None,
        };
        let mut run = RunState::new(
            Command::Build,
            "t".into(),
            Start::default(),
            UpstreamTip::default(),
            Phase::Merge { cursor: 0 },
        );
        run.plan = vec![planned(None)];
        take_planned(&ctx, &mut run).unwrap();
        assert_eq!(
            run.plan[0].held,
            Some(Held {
                worktree: listed,
                origin: origin.clone(),
                why: HeldWhy::CheckedOut,
            })
        );
        assert_eq!(run.plan[0].replaced, None);
        assert!(run.events.is_empty(), "{:?}", run.events);
        assert_eq!(tips(&r).0, local);
        // A pinned patch: nothing looks at it, the plain note without a command.
        run.plan = vec![planned(Some(origin.clone()))];
        take_planned(&ctx, &mut run).unwrap();
        assert_eq!(run.plan[0].held, None);
        assert_eq!(
            run.events
                .iter()
                .map(|e| e.detail.clone().unwrap_or_default())
                .collect::<Vec<_>>(),
            [unmoved_note("local")]
        );
    }

    // --- spec 011, T020: moving a branch together with its worktree --------

    /// `rebased_elsewhere` with `local` checked out in the worktree `wt`, and
    /// the move planned for it: `(worktree, plan)`.
    fn planned_in_worktree(r: &Repo) -> (std::path::PathBuf, Replaced) {
        let (local, origin) = tips(r);
        let (wt, shown) = in_worktree(r);
        (
            wt,
            Replaced {
                local,
                origin,
                worktree: Some(shown),
            },
        )
    }

    fn in_tree(wt: &std::path::Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(wt)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// FR-004: a clean worktree moves with its branch, as `reset --keep`
    /// does: its files at origin's commit, untracked files kept.
    #[test]
    fn take_moves_a_clean_worktree_with_its_branch_keeping_untracked_files() {
        let r = rebased_elsewhere();
        let (wt, plan) = planned_in_worktree(&r);
        std::fs::write(wt.join("notes.txt"), "mine\n").unwrap();
        let ctx = context(&r);
        assert_eq!(take(&ctx, "local", &plan), Ok(()));
        assert_eq!(tips(&r).0, plan.origin);
        assert_eq!(in_tree(&wt, &["rev-parse", "HEAD"]), plan.origin);
        assert_eq!(in_tree(&wt, &["symbolic-ref", "--short", "HEAD"]), "local");
        // Origin's copy holds upstream's file; the untracked file is still there.
        assert!(wt.join("u.txt").exists());
        assert_eq!(std::fs::read_to_string(wt.join("notes.txt")).unwrap(), "mine\n");
        assert_eq!(in_tree(&wt, &["status", "--porcelain", "--untracked-files=no"]), "");
    }

    /// FR-005, FR-006: what changed in the worktree since the plan refuses the
    /// move, with an error of one line, and changes nothing.
    #[test]
    fn take_refuses_a_worktree_that_changed_since_the_plan() {
        type Change = fn(&std::path::Path);
        let cases: [(&str, Change, &str); 5] = [
            (
                "tracked",
                |wt| std::fs::write(wt.join("x.txt"), "changed\n").unwrap(),
                "uncommitted changes",
            ),
            (
                "head",
                |wt| {
                    std::fs::write(wt.join("z.txt"), "z\n").unwrap();
                    in_tree(wt, &["add", "z.txt"]);
                    in_tree(wt, &["commit", "-q", "-m", "Z"]);
                },
                "no longer at",
            ),
            (
                "switched",
                |wt| {
                    in_tree(wt, &["checkout", "-q", "-b", "other"]);
                },
                "no longer checked out",
            ),
            (
                "bisect",
                |wt| {
                    in_tree(wt, &["bisect", "start", "--no-checkout", "HEAD", "HEAD~2"]);
                },
                "bisect",
            ),
            (
                "untracked",
                |wt| std::fs::write(wt.join("u.txt"), "mine\n").unwrap(),
                "u.txt",
            ),
        ];
        for (name, change, why) in cases {
            let r = rebased_elsewhere();
            let (wt, plan) = planned_in_worktree(&r);
            change(&wt);
            let before = (tips(&r).0, in_tree(&wt, &["rev-parse", "HEAD"]));
            let ctx = context(&r);
            let err = take(&ctx, "local", &plan).unwrap_err();
            assert!(err.contains(why) && !err.contains('\n'), "{name}: {err}");
            assert_eq!((tips(&r).0, in_tree(&wt, &["rev-parse", "HEAD"])), before, "{name}");
        }
    }

    /// SC-004: a commit made in the worktree after the last check, which
    /// `reset --keep` moved away from, goes back on the branch; a commit made
    /// on origin's copy since the move is never reset over.
    #[test]
    fn a_commit_made_during_a_worktree_move_is_put_back_and_one_made_after_it_stays() {
        let commit_there = |wt: &std::path::Path, file: &str| {
            std::fs::write(wt.join(file), "new\n").unwrap();
            in_tree(wt, &["add", file]);
            in_tree(wt, &["commit", "-q", "-m", file]);
            in_tree(wt, &["rev-parse", "HEAD"])
        };
        // As planned: moved from the commit compared, nothing to put back.
        let r = rebased_elsewhere();
        let (wt, plan) = planned_in_worktree(&r);
        let shown = plan.worktree.clone().unwrap();
        in_tree(&wt, &["reset", "-q", "--keep", &plan.origin]);
        assert_eq!(put_back_if_moved_on(&wt, "local", &plan, &shown), Ok(()));
        assert_eq!(in_tree(&wt, &["rev-parse", "HEAD"]), plan.origin);
        // A commit made right before the reset: put back, with an error.
        let r = rebased_elsewhere();
        let (wt, plan) = planned_in_worktree(&r);
        let made = commit_there(&wt, "z.txt");
        in_tree(&wt, &["reset", "-q", "--keep", &plan.origin]);
        let err = put_back_if_moved_on(&wt, "local", &plan, &shown).unwrap_err();
        assert!(err.contains("moved on") && err.contains(&made[..7]), "{err}");
        assert_eq!(tips(&r).0, made);
        assert_eq!(in_tree(&wt, &["rev-parse", "HEAD"]), made);
        assert_eq!(in_tree(&wt, &["status", "--porcelain", "--untracked-files=no"]), "");
        // And one made on origin's copy after the reset too: nothing is reset over it.
        let r = rebased_elsewhere();
        let (wt, plan) = planned_in_worktree(&r);
        commit_there(&wt, "z.txt");
        in_tree(&wt, &["reset", "-q", "--keep", &plan.origin]);
        let after = commit_there(&wt, "y2.txt");
        assert_eq!(put_back_if_moved_on(&wt, "local", &plan, &shown), Ok(()));
        assert_eq!(in_tree(&wt, &["rev-parse", "HEAD"]), after);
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
