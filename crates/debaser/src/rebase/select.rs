//! Which own branches a rebase touches and why the others are left alone
//! (port of `select`, `assess` and `forkProblem` in `src/rebase/rebase.ts`;
//! FR-031, FR-032, FR-034): ownership by origin's push URL, fork copies and
//! leases, diverged, checked-out and already-current branches.
//!
//! `status` reads it without fetching; the rebase phase (T072) uses it to plan.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::core::errors::Result;
use crate::core::patchlist::{PatchList, RebaseMode, Source};
use crate::core::paths::Env;
use crate::core::runstate::{Held, HeldWhy, RebaseOutcome, RebaseResult, RebaseTarget, Replaced};
use crate::git::git::{delete_ref, fetch, first_line, is_ancestor, modified_files, must, valid_branch_name};
use crate::git::query::RepoSnapshot;
use crate::git::rebase::ssh_hostname;
use crate::git::refs::{self, Old, RefUpdate, update_refs};
use crate::git::remotes::{Direction, origin_tracks_fork, remote_target, remote_tip, repository_of, same_repository};
use crate::github::gh::pr_info;
use crate::plugins::sources::branch::push_pending;
use crate::plugins::sources::parse::display;
use crate::publish::target::published_own_branch;
use crate::rebase::origin_copy::{Comparison, Hold, compare, failed_reason, held_of, held_reason, hold};

pub const NO_FORK: &str = "rebasing is off: origin is upstream itself, so there is no fork to push to";
pub const NO_ORIGIN: &str = "rebasing is off: there is no origin remote to push rebased branches to";

/// What selecting needs from a run or command.
pub struct SelectEnv<'a> {
    pub repo: &'a Path,
    /// What the repository looks like as selecting starts: refs, remotes,
    /// worktrees and merge checks (R16). Selecting changes only refs it never
    /// reads back (the fork copies and origin's tracking refs, when fetching).
    pub snap: &'a RepoSnapshot,
    pub config: &'a PatchList,
    pub env: &'a Env,
    /// The upstream commit to rebase onto.
    pub upstream: &'a str,
    /// The tracked branch tip when the list is pinned (`upstream` is the
    /// pin; spec 014, research R3).
    pub tracked: Option<&'a str>,
    /// The remote upstream came from.
    pub upstream_remote: &'a str,
}

/// Whether the branch at `from` is up to date on `e.upstream`: on top of it,
/// or under a pin, its own commits start right at the pin (research R3).
/// Under a pin without the tracked tip nothing can tell the branch's own
/// commits from upstream commits newer than the pin, so only a rebase onto
/// the pin does (FR-004): such a branch is never current here.
fn current_on_base(e: &SelectEnv, from: &str) -> bool {
    match e.tracked {
        Some(tracked) => crate::rebase::cut::cut_point(e.repo, from, e.upstream, tracked) == e.upstream,
        None => e.config.upstream.pin.is_none() && is_ancestor(e.repo, e.upstream, from),
    }
}

/// What [`select`] decided: branches to rebase, branches left alone, and why
/// own branches aren't looked at, if so.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub targets: Vec<RebaseTarget>,
    pub results: Vec<RebaseResult>,
    pub note: Option<String>,
}

/// How [`select`] looks at the branches.
#[derive(Debug, Clone, Default)]
pub struct SelectOpts {
    /// Patches (by display name) to leave out.
    pub skip: BTreeSet<String>,
    /// Read the fork's copies; without it, the last fetched ones count.
    pub fetch: bool,
    /// Also rebase branches checked out in a worktree, right there.
    pub in_worktree: bool,
}

/// Why there is no fork to rebase for, or `None`: without one, a push to
/// origin would go to upstream, or nowhere.
pub fn fork_problem(snap: &RepoSnapshot, config: &PatchList, upstream_remote: &str) -> Option<&'static str> {
    if !snap.has_remote("origin") {
        return Some(NO_ORIGIN);
    }
    let fork = remote_target(snap, "origin", Direction::Push);
    if fork == remote_target(snap, upstream_remote, Direction::Fetch) || same_repository(&config.upstream.repo, &fork) {
        return Some(NO_FORK);
    }
    None
}

/// The URL origin pushes to, asked of git at push time: tips, leases and
/// pushes all use it.
pub(crate) fn origin_push_url(repo: &Path) -> Result<String> {
    let text = must(repo, &["remote", "get-url", "--push", "origin"])?;
    Ok(text.split('\n').next().unwrap_or("").trim().to_string())
}

pub(crate) fn skipped(patch: &str, branch: &str, from: &str, lease: &str, reason: String) -> RebaseResult {
    RebaseResult {
        patch: patch.into(),
        branch: branch.into(),
        from: from.into(),
        to: None,
        lease: lease.into(),
        outcome: RebaseOutcome::Skipped,
        how: None,
        reason: Some(reason),
        step: None,
        log: None,
        fixes: None,
        flaky: None,
        pending: None,
        worktree: None,
        rebasable_there: None,
        diverged: None,
        created: None,
        push: None,
        push_detail: None,
        replaced: None,
        stale: None,
        divergence: None,
        held: None,
        review: None,
    }
}

/// The own patches (own branches, and PRs opened from the fork `origin` pushes
/// to) and what to do with each under `mode`: rebase it, or why not.
pub fn select(e: &SelectEnv, mode: RebaseMode, o: &SelectOpts) -> Result<Selection> {
    let mut sel = Selection::default();
    if mode == RebaseMode::Off {
        return Ok(sel);
    }
    // A pinned patch is merged at its commit and never rebased (FR-053).
    let candidates: Vec<_> = e
        .config
        .patches
        .iter()
        .filter(|p| p.pin.is_none() && !o.skip.contains(&display(&p.source)))
        .collect();
    if candidates.is_empty() {
        return Ok(sel);
    }
    if let Some(problem) = fork_problem(e.snap, e.config, e.upstream_remote) {
        sel.note = Some(problem.into());
        return Ok(sel);
    }
    let fork = remote_target(e.snap, "origin", Direction::Push);
    let url = e.snap.remote_url("origin", true).unwrap_or("").trim().to_string();
    // `origin/<branch>` tracks the fork the tool pushes to only when origin fetches from there too.
    let tracked = origin_tracks_fork(e.snap);
    // A PR's head names a GitHub repository; a fork elsewhere can't be it. SSH aliases count by their host.
    let host = fork.split('/').next().unwrap_or("").to_string();
    let github_host = e
        .env
        .get("GH_HOST")
        .filter(|h| !h.is_empty())
        .map_or("github.com".to_string(), |h| h.to_lowercase());
    // Asked once, and only when there is a PR to match: it may call ssh.
    let is_github: OnceCell<bool> = OnceCell::new();
    let on_github = || {
        *is_github.get_or_init(|| fork.starts_with('/') || host == github_host || ssh_hostname(&host) == github_host)
    };
    let reserved = [
        e.config.branch.clone(),
        format!("{}-prev", e.config.branch),
        e.config.upstream.branch.clone(),
    ];
    // The published branch only ever moves by fast-forward: merged as it is, never rewritten (FR-016).
    let published = published_own_branch(e.repo, e.config);
    // A branch named by two patches (say, itself and a PR opened from it) is rebased once.
    let mut first: BTreeMap<String, String> = BTreeMap::new();
    let mut unknown: Vec<String> = Vec::new();
    for p in candidates {
        let patch = display(&p.source);
        if p.substitution
            .as_ref()
            .is_some_and(|copy| crate::git::remotes::without_credentials(&url) != copy.fork)
        {
            continue;
        }
        let branch = match p.effective_source().as_ref() {
            Source::Branch { name } => name.clone(),
            Source::Pr { repo, number } => {
                if !on_github() {
                    continue;
                }
                let info = pr_info(repo, *number, e.env);
                // Without gh's answer the PR's head is unknown: it can't be told own (edge case "gh missing").
                if info.is_none() {
                    unknown.push(patch.clone());
                }
                match info.and_then(|i| i.head) {
                    Some(head) if same_repository(&head.repo, &fork) => head.branch,
                    _ => continue,
                }
            }
            Source::ForkBranch { repo, url, branch } => {
                // Another repository's branch is own only when that repository is the fork (FR-032).
                let place = repo
                    .clone()
                    .or_else(|| url.as_deref().map(repository_of))
                    .unwrap_or_default();
                if place.is_empty() || !same_repository(&place, &fork) {
                    continue;
                }
                branch.clone()
            }
        };
        if !valid_branch_name(e.repo, &branch) || reserved.contains(&branch) {
            let quoted = serde_json::to_string(&branch).unwrap_or_default();
            sel.results.push(skipped(
                &patch,
                &branch,
                "",
                "",
                format!("the branch name {quoted} can't be rebased"),
            ));
            continue;
        }
        if published == Some(branch.as_str()) {
            let quoted = serde_json::to_string(&branch).unwrap_or_default();
            sel.results.push(skipped(
                &patch,
                &branch,
                "",
                "",
                format!("{quoted} is the published branch; it is merged as it is"),
            ));
            continue;
        }
        if let Some(earlier) = first.get(&branch) {
            sel.results.push(skipped(
                &patch,
                &branch,
                "",
                "",
                format!("the same branch as {earlier}, handled with it"),
            ));
            continue;
        }
        first.insert(branch.clone(), patch.clone());
        let a = Assess {
            patch: &patch,
            branch: &branch,
            url: &url,
            tracked,
            allow_tracking_fallback: p.substitution.is_none(),
            fetch: o.fetch,
            in_worktree: o.in_worktree,
        };
        match assess(e, mode, &a) {
            Ok(Decision::Target(t)) => sel.targets.push(*t),
            Ok(Decision::Result(r)) => sel.results.push(*r),
            Err(err) => sel.results.push(skipped(&patch, &branch, "", "", err.to_string())),
        }
    }
    if !unknown.is_empty() {
        let one = unknown.len() == 1;
        sel.note = Some(format!(
            "gh could not tell whose branch {} {} from (is gh installed and signed in?), so {} not rebased",
            unknown.join(", "),
            if one { "is" } else { "are" },
            if one { "it is" } else { "they are" }
        ));
    }
    Ok(sel)
}

struct Assess<'a> {
    patch: &'a str,
    branch: &'a str,
    url: &'a str,
    tracked: bool,
    allow_tracking_fallback: bool,
    fetch: bool,
    in_worktree: bool,
}

enum Decision {
    Target(Box<RebaseTarget>),
    Result(Box<RebaseResult>),
}

/// What to do with one own branch: where its rebase starts, the lease for the
/// push, or why it is left alone.
fn assess(e: &SelectEnv, mode: RebaseMode, o: &Assess) -> Result<Decision> {
    let (patch, branch) = (o.patch, o.branch);
    let result = |from: &str, lease: &str, f: &dyn Fn(&mut RebaseResult)| {
        let mut r = skipped(patch, branch, from, lease, String::new());
        r.reason = None;
        f(&mut r);
        Decision::Result(Box::new(r))
    };
    let reason = |text: String| move |r: &mut RebaseResult| r.reason = Some(text.clone());
    let lease = if o.fetch {
        let lease = match remote_tip(e.repo, o.url, &format!("refs/heads/{branch}")) {
            Ok(tip) => tip,
            Err(error) => return Ok(result("", "", &reason(format!("cannot read origin: {error}")))),
        };
        if lease.is_empty() {
            delete_ref(e.repo, &refs::fork(branch));
        } else {
            if let Some(failed) = fetch(e.repo, o.url, &format!("+refs/heads/{branch}:{}", refs::fork(branch))) {
                return Ok(result(
                    "",
                    &lease,
                    &reason(format!("cannot fetch origin/{branch}: {failed}")),
                ));
            }
            // As `git fetch origin` would, so git and the tool agree on origin's tip.
            if o.tracked {
                update_refs(
                    e.repo,
                    &[RefUpdate {
                        name: format!("refs/remotes/origin/{branch}"),
                        value: lease.clone(),
                        old: Old::Any,
                    }],
                );
            }
        }
        lease
    } else {
        // A substitute uses the recorded push repository. With split URLs
        // origin's tracking ref can belong to a different branch entirely.
        let tracking = (o.tracked || o.allow_tracking_fallback)
            .then(|| e.snap.commit(&format!("refs/remotes/origin/{branch}")))
            .flatten();
        o.tracked
            .then(|| tracking.clone())
            .flatten()
            .or_else(|| e.snap.commit(&refs::fork(branch)))
            .or(tracking)
            .unwrap_or_default()
    };
    let local = e.snap.commit(&format!("refs/heads/{branch}"));
    let pushed = (!lease.is_empty()).then(|| lease.clone());
    let pending = push_pending(
        e.repo,
        |r| e.snap.commit(r),
        branch,
        local.as_deref(),
        pushed.as_deref(),
    );
    // An older local copy is planned to move to origin's commit (spec 008); the
    // branch is then decided as if it were there already.
    let (from, replaced) = match (&local, &pushed) {
        (None, None) => {
            return Ok(result(
                "",
                &lease,
                &reason(format!("no branch {branch} here or on origin")),
            ));
        }
        (None, Some(pushed)) => (pushed.clone(), None),
        (Some(local), None) => (local.clone(), None),
        (Some(local), Some(pushed)) => {
            if pushed == local || is_ancestor(e.repo, pushed, local) || pending {
                (local.clone(), None)
            } else if is_ancestor(e.repo, local, pushed) {
                (pushed.clone(), None)
            } else {
                match compare(e.repo, pushed, local) {
                    Comparison::Diverged(mut d) => {
                        // For the "take origin's copy" command; not `worktree`, which status reads as checked out.
                        d.worktree = e.snap.checked_out_in(branch).map(|w| w.path.display().to_string());
                        return Ok(result(local, &lease, &|r: &mut RebaseResult| {
                            r.reason = Some(format!("the local branch and origin/{branch} have diverged"));
                            r.diverged = Some(true);
                            r.divergence = Some(d.clone());
                        }));
                    }
                    Comparison::Older => match hold(e.snap, branch) {
                        Hold::Free => (
                            pushed.clone(),
                            Some(Replaced {
                                local: local.clone(),
                                origin: pushed.clone(),
                                worktree: None,
                            }),
                        ),
                        // With `--in-worktree`, a worktree whose tracked files are
                        // committed moves with the branch, the main checkout
                        // included (spec 011, FR-004); any other stays as it is,
                        // and the merge phase takes origin's commit (FR-005, FR-006).
                        // Asked without optional locks: an agent working in a
                        // worktree left alone never finds its index locked.
                        Hold::CheckedOut(w) if o.in_worktree => {
                            match modified_files(Path::new(&w)).map(|f| f.is_empty()) {
                                Ok(true) => (
                                    pushed.clone(),
                                    Some(Replaced {
                                        local: local.clone(),
                                        origin: pushed.clone(),
                                        worktree: Some(w),
                                    }),
                                ),
                                Ok(false) => {
                                    let held = Hold::CheckedOut(w.clone());
                                    return Ok(result(pushed, &lease, &|r: &mut RebaseResult| {
                                        r.reason = Some(held_reason(branch, pushed, &held));
                                        r.stale = Some(true);
                                        r.held = Some(Held {
                                            worktree: w.clone(),
                                            origin: pushed.clone(),
                                            why: HeldWhy::Dirty,
                                        });
                                    }));
                                }
                                Err(error) => {
                                    let error = first_line(&error.to_string()).to_string();
                                    return Ok(result(pushed, &lease, &|r: &mut RebaseResult| {
                                        r.reason = Some(failed_reason(branch, &error));
                                        r.stale = Some(true);
                                        r.held = Some(Held {
                                            worktree: w.clone(),
                                            origin: pushed.clone(),
                                            why: HeldWhy::MoveFailed(error.clone()),
                                        });
                                    }));
                                }
                            }
                        }
                        // Checked out, rebased or bisected in a worktree: never moved, left
                        // alone here, and the merge phase takes origin's commit (FR-003).
                        // `reason` stays self-contained for run.json; `held` is the end block's (spec 011).
                        held => {
                            return Ok(result(pushed, &lease, &|r: &mut RebaseResult| {
                                r.reason = Some(held_reason(branch, pushed, &held));
                                r.stale = Some(true);
                                r.held = held_of(&held, branch, pushed);
                            }));
                        }
                    },
                }
            }
        }
    };
    // Once moved, the local branch is at origin's commit.
    let local = if replaced.is_some() { Some(from.clone()) } else { local };
    let conflicts = !e.snap.merge_check(e.upstream, &from)?.clean;
    let current = |why: Option<&str>| {
        result(&from, &lease, &|r: &mut RebaseResult| {
            r.outcome = RebaseOutcome::Current;
            r.reason = why.map(String::from);
            r.replaced = replaced.clone();
            if pending {
                r.to = Some(from.clone());
                r.pending = Some(true);
                r.reason = Some("rebased earlier; push pending".into());
            }
        })
    };
    // A branch on top of upstream, or one the mode leaves alone, stays as it is
    // wherever it is checked out: `--in-worktree` rewrites only what needs it.
    if current_on_base(e, &from) {
        return Ok(current(None));
    }
    // Under a pin a branch not cut at the pin carries newer upstream commits: always rebased.
    if mode == RebaseMode::Conflicting && !conflicts && e.tracked.is_none() && e.config.upstream.pin.is_none() {
        return Ok(current(Some("behind upstream, but merges cleanly")));
    }
    let target = |worktree: Option<String>| RebaseTarget {
        patch: patch.into(),
        branch: branch.into(),
        from: from.clone(),
        lease: lease.clone(),
        local: local.clone(),
        conflicts,
        worktree,
        pending: pending.then_some(true),
        replaced: replaced.clone(),
    };
    if let Some(busy) = e.snap.checked_out_in(branch).map(|w| w.path.display().to_string()) {
        // The worktree holds the local tip, so an in-worktree rebase starts there:
        // only the tip the checkout is at counts. A push still due is rebased onto
        // the newer upstream like any other branch, not pushed at its old base.
        let rebasable_there = local.as_deref() == Some(from.as_str());
        if o.in_worktree && rebasable_there {
            return Ok(Decision::Target(Box::new(target(Some(busy)))));
        }
        // Without `--in-worktree`, a pending push stays offered while the branch is checked out.
        let hint = if !o.in_worktree && rebasable_there {
            "; `rebase --in-worktree` rebases it there"
        } else {
            ""
        };
        return Ok(result(&from, &lease, &|r: &mut RebaseResult| {
            r.reason = Some(format!("checked out in {busy}{hint}"));
            r.worktree = Some(busy.clone());
            r.rebasable_there = Some(rebasable_there);
            if pending {
                r.outcome = RebaseOutcome::Current;
                r.to = Some(from.clone());
                r.pending = Some(true);
            }
        }));
    }
    Ok(Decision::Target(Box::new(target(None))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::{Patch, Upstream, UpstreamPin, create};
    use crate::git::git::tests::Repo;

    fn commit(r: &Repo, file: &str, text: &str, message: &str) -> String {
        r.write(file, text);
        r.run(&["add", file]);
        r.run(&["commit", "-q", "-m", message]);
        r.run(&["rev-parse", "HEAD"])
    }

    /// A clone with a fork (`origin`, a bare repository inside it) and an
    /// own branch `mine` with two commits, whose copy on origin is `mine`
    /// rebased onto upstream's newer `main`: an older copy. `(repo, list,
    /// local tip, origin's copy, upstream tip)`.
    fn older_copy() -> (Repo, PatchList, String, String, String) {
        let r = Repo::new("select");
        r.write(".gitignore", "origin.git/\nwt/\n");
        commit(&r, "a.txt", "a\n", "base");
        let origin = r.dir.join("origin.git").display().to_string();
        r.run(&["init", "-q", "--bare", &origin]);
        r.run(&["remote", "add", "origin", &origin]);
        let me = r.dir.display().to_string();
        r.run(&["remote", "add", "upstream", &me]);
        r.run(&["checkout", "-q", "-b", "mine"]);
        commit(&r, "x.txt", "x\n", "A");
        let local = commit(&r, "y.txt", "y\n", "B");
        r.run(&["checkout", "-q", "main"]);
        let upstream = commit(&r, "u.txt", "u\n", "U");
        r.run(&["checkout", "-q", "-b", "elsewhere", "mine"]);
        r.run(&["rebase", "-q", "main"]);
        let pushed = r.run(&["rev-parse", "HEAD"]);
        r.run(&["checkout", "-q", "main"]);
        r.run(&["branch", "-q", "-D", "elsewhere"]);
        // As the last fetch of origin left it.
        r.run(&["update-ref", "refs/remotes/origin/mine", &pushed]);
        let mut list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        list.patches = vec![Patch {
            source: Source::Branch { name: "mine".into() },
            description: String::new(),
            added: "2026-12-12".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        }];
        (r, list, local, pushed, upstream)
    }

    fn select_in(r: &Repo, list: &PatchList, upstream: &str, o: &SelectOpts) -> Selection {
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let env = Env::new();
        let e = SelectEnv {
            repo: &r.dir,
            snap: &snap,
            config: list,
            env: &env,
            upstream,
            tracked: None,
            upstream_remote: "upstream",
        };
        select(&e, RebaseMode::All, o).unwrap()
    }

    /// Spec 014: under a pin, a branch on a newer upstream tip is not up to
    /// date (it carries commits newer than the pin), in every mode; one cut at
    /// the pin is. Without the tracked tip nothing can tell the two apart, so
    /// a pinned branch is never current then: always rebased (FR-004).
    #[test]
    fn under_a_pin_a_branch_is_current_exactly_when_it_is_cut_at_the_pin() {
        let (r, mut list, _, _, upstream) = older_copy();
        list.patches[0].source = Source::Branch { name: "newer".into() };
        let base = r.run(&["rev-parse", "main~1"]);
        r.run(&["checkout", "-q", "-b", "newer", &upstream]);
        let on_newer = commit(&r, "n.txt", "n\n", "N");
        r.run(&["checkout", "-q", "-b", "onpin", &base]);
        let on_pin = commit(&r, "p.txt", "p\n", "P");
        r.run(&["checkout", "-q", "main"]);
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let env = Env::new();
        let e = |tracked| SelectEnv {
            repo: &r.dir,
            snap: &snap,
            config: &list,
            env: &env,
            upstream: &base,
            tracked,
            upstream_remote: "upstream",
        };
        // Unpinned on `base`, a branch on the newer tip counts as on top of it.
        assert!(current_on_base(&e(None), &on_newer));
        assert!(!current_on_base(&e(Some(upstream.as_str())), &on_newer));
        assert!(current_on_base(&e(Some(upstream.as_str())), &on_pin));
        // Pinned without the tracked tip: never current, not even on the pin.
        let mut with_pin = list.clone();
        with_pin.upstream.pin = Some(UpstreamPin {
            commit: base.clone(),
            tag: None,
        });
        let pinned_env = SelectEnv {
            repo: &r.dir,
            snap: &snap,
            config: &with_pin,
            env: &env,
            upstream: &base,
            tracked: None,
            upstream_remote: "upstream",
        };
        assert!(!current_on_base(&pinned_env, &on_newer));
        assert!(!current_on_base(&pinned_env, &on_pin));
        // The conflicting mode's "merges cleanly" shortcut is off under a pin.
        // With the tracked tip known the branch is rebased behind it; without
        // a pin and without the tip a branch on top of upstream stays current.
        let behind_tracked = select(
            &e(Some(upstream.as_str())),
            RebaseMode::Conflicting,
            &SelectOpts::default(),
        )
        .unwrap();
        assert_eq!(behind_tracked.targets.len(), 1, "{behind_tracked:?}");
        let unpinned = select(&e(None), RebaseMode::Conflicting, &SelectOpts::default()).unwrap();
        assert!(unpinned.targets.is_empty(), "{unpinned:?}");
        // Pinned without the tracked tip, the shortcut never says current
        // (FR-004): the branch is rebased onto the pin even though it merges
        // cleanly, so no upstream commit newer than the pin rides along.
        let pinned = select(&pinned_env, RebaseMode::Conflicting, &SelectOpts::default()).unwrap();
        assert_eq!(pinned.targets.len(), 1, "{pinned:?}");
    }

    /// The worktree `wt` with `mine` checked out, as git lists it.
    fn checked_out(r: &Repo) -> (std::path::PathBuf, String) {
        let wt = r.dir.join("wt");
        r.run(&["worktree", "add", "-q", wt.to_str().unwrap(), "mine"]);
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let listed = snap.checked_out_in("mine").unwrap().path.display().to_string();
        (wt, listed)
    }

    /// Spec 011, T007: an older copy a worktree holds is left alone with
    /// where and why, and origin's commit, for the end block.
    #[test]
    fn a_held_older_copy_carries_its_worktree_why_and_origins_commit() {
        let (r, list, local, pushed, upstream) = older_copy();
        // Free: planned to move, nothing held.
        let sel = select_in(&r, &list, &upstream, &SelectOpts::default());
        assert_eq!(sel.results.len(), 1, "{sel:?}");
        assert_eq!(sel.results[0].replaced.as_ref().map(|x| &x.local), Some(&local));
        assert_eq!(sel.results[0].held, None);
        let (wt, listed) = checked_out(&r);
        let sel = select_in(&r, &list, &upstream, &SelectOpts::default());
        let got = &sel.results[0];
        assert_eq!((got.stale, &got.replaced), (Some(true), &None));
        assert_eq!(
            got.held,
            Some(Held {
                worktree: listed.clone(),
                origin: pushed.clone(),
                why: HeldWhy::CheckedOut,
            })
        );
        // The reason stays self-contained for run.json, with the command.
        assert!(
            got.reason
                .as_deref()
                .is_some_and(|x| x.contains(&format!("reset --keep {pushed}"))),
            "{got:?}"
        );
        let git = |args: &[&str]| {
            let mut all = vec!["-C", wt.to_str().unwrap()];
            all.extend_from_slice(args);
            r.run(&all)
        };
        git(&["bisect", "start", "HEAD", "HEAD~2"]);
        let sel = select_in(&r, &list, &upstream, &SelectOpts::default());
        assert_eq!(
            sel.results[0].held.as_ref().map(|h| (&h.worktree, &h.why)),
            Some((&listed, &HeldWhy::Bisecting))
        );
        git(&["bisect", "reset"]);
    }

    /// Spec 011, T022: with `--in-worktree`, an older copy checked out in a
    /// worktree whose tracked files are committed is planned to move with it
    /// (FR-004); a dirty, busy or unreadable worktree keeps it held (FR-005).
    #[test]
    fn with_in_worktree_an_older_copy_moves_with_its_clean_worktree_else_it_is_held() {
        use crate::core::runstate::Replaced;
        let (r, list, local, pushed, upstream) = older_copy();
        let (wt, listed) = checked_out(&r);
        let o = SelectOpts {
            in_worktree: true,
            ..SelectOpts::default()
        };
        let plan = Replaced {
            local: local.clone(),
            origin: pushed.clone(),
            worktree: Some(listed.clone()),
        };
        // Origin's copy is on upstream's tip: moved, nothing to rebase.
        let sel = select_in(&r, &list, &upstream, &o);
        assert!(sel.targets.is_empty(), "{sel:?}");
        assert_eq!(sel.results[0].outcome, RebaseOutcome::Current);
        assert_eq!(
            (&sel.results[0].replaced, &sel.results[0].held),
            (&Some(plan.clone()), &None)
        );
        // Upstream moved on: rebased in its worktree after the move.
        let newer = commit(&r, "v.txt", "v\n", "V");
        let sel = select_in(&r, &list, &newer, &o);
        assert_eq!(sel.targets.len(), 1, "{sel:?}");
        let t = &sel.targets[0];
        assert_eq!(
            (&t.worktree, &t.replaced, &t.from),
            (&Some(listed.clone()), &Some(plan), &pushed)
        );
        // Without --in-worktree, as `status` selects too: held, never planned.
        let sel = select_in(&r, &list, &newer, &SelectOpts::default());
        assert_eq!(sel.results[0].held.as_ref().map(|h| &h.why), Some(&HeldWhy::CheckedOut));
        assert!(sel.targets.is_empty() && sel.results[0].replaced.is_none());
        // A bisect there: held as before, also with --in-worktree.
        let in_tree = |args: &[&str]| {
            let mut all = vec!["-C", wt.to_str().unwrap()];
            all.extend_from_slice(args);
            r.run(&all)
        };
        in_tree(&["bisect", "start", "HEAD", "HEAD~2"]);
        let sel = select_in(&r, &list, &newer, &o);
        assert_eq!(sel.results[0].held.as_ref().map(|h| &h.why), Some(&HeldWhy::Bisecting));
        in_tree(&["bisect", "reset"]);
        // Uncommitted changes to tracked files: held, dirty.
        std::fs::write(wt.join("x.txt"), "changed\n").unwrap();
        let sel = select_in(&r, &list, &newer, &o);
        assert!(sel.targets.is_empty() && sel.results[0].replaced.is_none());
        assert_eq!(
            sel.results[0].held,
            Some(Held {
                worktree: listed.clone(),
                origin: pushed.clone(),
                why: HeldWhy::Dirty,
            })
        );
        // Gone, though git still lists it: its state cannot be read, so held, never planned.
        std::fs::remove_dir_all(&wt).unwrap();
        let sel = select_in(&r, &list, &newer, &o);
        assert!(sel.targets.is_empty() && sel.results[0].replaced.is_none());
        let why = sel.results[0].held.as_ref().map(|h| h.why.clone());
        assert!(
            matches!(&why, Some(HeldWhy::MoveFailed(e)) if !e.is_empty() && !e.contains('\n')),
            "{why:?}"
        );
    }
}
