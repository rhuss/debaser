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
use crate::core::runstate::{RebaseOutcome, RebaseResult, RebaseTarget};
use crate::git::git::{delete_ref, fetch, is_ancestor, must, valid_branch_name};
use crate::git::query::RepoSnapshot;
use crate::git::rebase::ssh_hostname;
use crate::git::refs::{self, Old, RefUpdate, update_refs};
use crate::git::remotes::{Direction, origin_tracks_fork, remote_target, remote_tip, repository_of, same_repository};
use crate::github::gh::pr_info;
use crate::plugins::sources::branch::push_pending;
use crate::plugins::sources::parse::display;
use crate::publish::target::published_own_branch;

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
    /// The remote upstream came from.
    pub upstream_remote: &'a str,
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
        let branch = match &p.source {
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
            fetch: o.fetch,
            in_worktree: o.in_worktree,
        };
        match assess(e, mode, &a) {
            Ok(Decision::Target(t)) => sel.targets.push(t),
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
    fetch: bool,
    in_worktree: bool,
}

enum Decision {
    Target(RebaseTarget),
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
        // Without a fetch, the freshest record of origin: git's `origin/<branch>`,
        // which every fetch and push updates (one made by hand too), else the tool's own.
        let tracking = e.snap.commit(&format!("refs/remotes/origin/{branch}"));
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
    let from = match (&local, &pushed) {
        (None, None) => {
            return Ok(result(
                "",
                &lease,
                &reason(format!("no branch {branch} here or on origin")),
            ));
        }
        (None, Some(pushed)) => pushed.clone(),
        (Some(local), None) => local.clone(),
        (Some(local), Some(pushed)) => {
            if pushed == local || is_ancestor(e.repo, pushed, local) || pending {
                local.clone()
            } else if is_ancestor(e.repo, local, pushed) {
                pushed.clone()
            } else {
                return Ok(result(local, &lease, &|r: &mut RebaseResult| {
                    r.reason = Some(format!("the local branch and origin/{branch} have diverged"));
                    r.diverged = Some(true);
                }));
            }
        }
    };
    let conflicts = !e.snap.merge_check(e.upstream, &from)?.clean;
    let current = |why: Option<&str>| {
        result(&from, &lease, &|r: &mut RebaseResult| {
            r.outcome = RebaseOutcome::Current;
            r.reason = why.map(String::from);
            if pending {
                r.to = Some(from.clone());
                r.pending = Some(true);
                r.reason = Some("rebased earlier; push pending".into());
            }
        })
    };
    // A branch on top of upstream, or one the mode leaves alone, stays as it is
    // wherever it is checked out: `--in-worktree` rewrites only what needs it.
    if is_ancestor(e.repo, e.upstream, &from) {
        return Ok(current(None));
    }
    if mode == RebaseMode::Conflicting && !conflicts {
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
    };
    if let Some(busy) = e.snap.checked_out_in(branch).map(|w| w.path.display().to_string()) {
        // The worktree holds the local tip, so an in-worktree rebase starts there:
        // only the tip the checkout is at counts. A push still due is rebased onto
        // the newer upstream like any other branch, not pushed at its old base.
        let rebasable_there = local.as_deref() == Some(from.as_str());
        if o.in_worktree && rebasable_there {
            return Ok(Decision::Target(target(Some(busy))));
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
    Ok(Decision::Target(target(None)))
}
