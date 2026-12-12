//! An own branch of this repository (port of `src/plugins/sources/branch.ts`).
//! The copy merged is the local branch, or origin's when the local one is
//! behind it (FR-031a).

use std::path::Path;

use super::{FetchContext, FetchSpec, FetchedPatch, Source};
use crate::core::errors::{Error, Result};
use crate::core::text::js_trim;
use crate::git::git;
use crate::git::{refs, remotes};
use crate::rebase::origin_copy::{Comparison, compare, divergence_block};

/// The source kind's name.
pub const KIND: &str = "branch";

/// Any non-empty text is a branch name.
pub fn parse(text: &str) -> Option<Source> {
    let name = js_trim(text);
    (!name.is_empty()).then(|| Source::Branch { name: name.into() })
}

/// Rebased by an earlier run whose push is still due: the branch still holds
/// that rebase, and the fork is where it was then. The rebase phase and the
/// branch source both use it, so a pending push is never called a divergence
/// (port of `src/rebase/pending.ts`).
///
/// `commit` names the commit a ref points at (git, or a snapshot of the refs).
pub fn push_pending(
    repo: &Path,
    commit: impl Fn(&str) -> Option<String>,
    branch: &str,
    local: Option<&str>,
    pushed: Option<&str>,
) -> bool {
    let Some(rebased) = commit(&refs::rebased(branch)) else {
        return false;
    };
    let Some(local) = local else {
        return false;
    };
    Some(local) != pushed
        && git::is_ancestor(repo, &rebased, local)
        && commit(&refs::rebase_lease(branch)).unwrap_or_default() == pushed.unwrap_or("")
}

/// Where an own branch's pushed copy is fetched from and to.
struct Copy {
    /// The ref it is kept in.
    r#ref: String,
    /// Where it is fetched from; `None` without an origin remote.
    from: Option<String>,
}

/// The pushed copy lives where origin pushes to: when origin fetches from
/// elsewhere (upstream), it is read from the push URL into debaser's fork ref.
fn copy_of(name: &str, ctx: &FetchContext) -> Copy {
    let snap = ctx.snap;
    let origin = snap.has_remote("origin");
    let push = if origin {
        remotes::push_url(snap, "origin")
    } else {
        None
    };
    let tracked = remotes::origin_tracks_fork(snap);
    Copy {
        r#ref: if tracked {
            format!("refs/remotes/origin/{name}")
        } else {
            refs::fork(name)
        },
        from: origin.then(|| {
            if tracked {
                "origin".into()
            } else {
                push.unwrap_or_default()
            }
        }),
    }
}

/// The fetch of origin's copy of the branch, `None` without an origin remote.
pub fn fetch_spec(name: &str, ctx: &FetchContext) -> Option<FetchSpec> {
    let copy = copy_of(name, ctx);
    copy.from.map(|from| FetchSpec {
        from,
        refspec: format!("+refs/heads/{name}:{}", copy.r#ref),
    })
}

/// Picks the local branch or origin's copy of it once origin's copy was
/// fetched (`failed`: the fetch's error text), with notes saying why.
pub fn fetched(name: &str, ctx: &FetchContext, failed: Option<String>) -> Result<FetchedPatch> {
    let repo = ctx.repo;
    let mut notes = Vec::new();
    let local = git::rev_parse(repo, &format!("refs/heads/{name}"));
    let copy = copy_of(name, ctx).r#ref;
    let stale = git::rev_parse(repo, &copy);
    // An unfetched origin copy may be old or deleted, so only a fresh fetch counts.
    let pushed = if failed.is_some() { None } else { stale.clone() };
    if let (Some(failed), None) = (&failed, &local) {
        if stale.is_some() {
            return Err(Error::msg(format!(
                "cannot fetch origin/{name} for {name}, and there is no local branch: only a stale copy of origin/{name} is known; fetch it or create the local branch"
            )));
        }
        return Err(Error::msg(format!("cannot fetch origin/{name} for {name}: {failed}")));
    }
    if failed.is_some() && stale.is_some() {
        notes.push(format!("could not fetch origin/{name}; using the local branch"));
    }
    let Some(local) = local else {
        let Some(pushed) = pushed else {
            return Err(Error::msg(format!(
                "cannot find {name}: no such local branch or origin/{name}"
            )));
        };
        notes.push(format!("no local branch; using origin/{name}"));
        return Ok(FetchedPatch {
            commit: pushed,
            r#ref: copy,
            pr: None,
            notes,
            older: None,
        });
    };
    if let Some(pushed) = pushed.as_deref().filter(|p| *p != local) {
        if git::is_ancestor(repo, &local, pushed) {
            notes.push(format!("local branch is behind origin/{name}; using origin/{name}"));
            return Ok(FetchedPatch {
                commit: pushed.to_string(),
                r#ref: copy,
                pr: None,
                notes,
                older: None,
            });
        }
        // debaser's own rebase, not pushed yet, is not a divergence (the rebase phase pushes it).
        if push_pending(repo, |r| git::rev_parse(repo, r), name, Some(&local), Some(pushed)) {
            notes.push("rebased earlier, push pending; using the local branch".into());
        } else if !git::is_ancestor(repo, pushed, &local) {
            // A name git would read as an option gets neither a move nor commands to copy.
            match git::valid_branch_name(repo, name).then(|| compare(repo, pushed, &local)) {
                // An older copy of what was fetched: merged at origin's commit, as
                // a branch behind it is. The fetch never moves the branch (FR-006);
                // whatever moves it, or keeps it, reports it.
                Some(Comparison::Older) => {
                    return Ok(FetchedPatch {
                        commit: pushed.to_string(),
                        r#ref: copy,
                        pr: None,
                        notes,
                        older: Some(local),
                    });
                }
                // The warning's first line as before, then what to do, one line each (FR-008).
                Some(Comparison::Diverged(mut d)) => {
                    d.worktree = ctx.snap.checked_out_in(name).map(|w| w.path.display().to_string());
                    let mut lines = vec![format!(
                        "warning: local branch and origin/{name} have diverged; using the local branch"
                    )];
                    lines.extend(divergence_block(name, pushed, &d));
                    notes.push(lines.join("\n"));
                }
                None => notes.push(format!(
                    "warning: local branch and origin/{name} have diverged; using the local branch"
                )),
            }
        }
    }
    Ok(FetchedPatch {
        commit: local,
        r#ref: format!("refs/heads/{name}"),
        pr: None,
        notes,
        older: None,
    })
}
