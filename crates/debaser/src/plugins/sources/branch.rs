//! An own branch of this repository (port of `src/plugins/sources/branch.ts`).
//! The copy merged is the local branch, or origin's when the local one is
//! behind it (FR-031a).

use std::path::Path;

use super::{FetchContext, FetchSpec, FetchedPatch, Source};
use crate::core::errors::{Error, Result};
use crate::core::runstate::Divergence;
use crate::core::text::js_trim;
use crate::git::git;
use crate::git::{refs, remotes};
use crate::rebase::origin_copy::{Comparison, compare};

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
    copy_in(name, ctx.snap)
}

/// The commit of own branch `name`'s pushed copy as last fetched (the ref
/// [`copy_of`] keeps it in), without a fetch (spec 014, research R9).
pub(crate) fn pushed_copy(snap: &crate::git::query::RepoSnapshot, name: &str) -> Option<String> {
    snap.commit(&copy_in(name, snap).r#ref)
}

/// [`copy_of`] from the repository's snapshot alone.
fn copy_in(name: &str, snap: &crate::git::query::RepoSnapshot) -> Copy {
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
            divergence: None,
        });
    };
    let mut divergence = None;
    if let Some(pushed) = pushed.as_deref().filter(|p| *p != local) {
        if git::is_ancestor(repo, &local, pushed) {
            notes.push(format!("local branch is behind origin/{name}; using origin/{name}"));
            return Ok(FetchedPatch {
                commit: pushed.to_string(),
                r#ref: copy,
                pr: None,
                notes,
                older: None,
                divergence: None,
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
                        divergence: None,
                    });
                }
                // One line: what to do is in the end block, built from the data (spec 011, FR-013a).
                Some(Comparison::Diverged(mut d)) => {
                    d.worktree = ctx.snap.checked_out_in(name).map(|w| w.path.display().to_string());
                    notes.push(format!(
                        "warning: diverged from origin/{name}; using the local copy{}",
                        local_only_count(&d)
                    ));
                    divergence = Some(d);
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
        divergence,
    })
}

/// ` (N local-only commits)` for a divergence's warning; empty when the
/// commits could not be listed.
fn local_only_count(d: &Divergence) -> String {
    if d.error.is_some() {
        return String::new();
    }
    match d.local_only.len() + d.more {
        1 => " (1 local-only commit)".into(),
        n => format!(" ({n} local-only commits)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::paths::Env;
    use crate::git::git::tests::Repo;
    use crate::git::query::RepoSnapshot;
    use crate::plugins::sources::FetchUpstream;

    fn commit(r: &Repo, file: &str, message: &str) -> String {
        r.write(file, &format!("{message}\n"));
        r.run(&["add", file]);
        r.run(&["commit", "-q", "-m", message]);
        r.run(&["rev-parse", "HEAD"])
    }

    /// `mine` with `n` commits of its own, origin's copy (`refs/remotes/origin/mine`)
    /// with one of its own: a real divergence. `(repo, origin's copy)`.
    fn diverged(name: &str, n: usize) -> (Repo, String) {
        let r = Repo::new("branch-source");
        r.write(".gitignore", "origin.git/\n");
        commit(&r, "base.txt", "base");
        let origin = r.dir.join("origin.git").display().to_string();
        r.run(&["init", "-q", "--bare", &origin]);
        r.run(&["remote", "add", "origin", &origin]);
        r.run(&["checkout", "-q", "-b", "theirs"]);
        let theirs = commit(&r, "theirs.txt", "theirs");
        r.run(&["update-ref", &format!("refs/remotes/origin/{name}"), &theirs]);
        r.run(&["checkout", "-q", "-b", "tmp", "main"]);
        for i in 0..n {
            commit(&r, &format!("m{i}.txt"), &format!("mine {i}"));
        }
        let tip = r.run(&["rev-parse", "HEAD"]);
        r.run(&["checkout", "-q", "main"]);
        // `update-ref` takes a name `git branch` refuses (one like an option).
        r.run(&["update-ref", &format!("refs/heads/{name}"), &tip]);
        r.run(&["branch", "-q", "-D", "tmp"]);
        (r, theirs)
    }

    fn fetched_in(r: &Repo, name: &str) -> FetchedPatch {
        let snap = RepoSnapshot::load(&r.dir).unwrap();
        let env = Env::new();
        let upstream = FetchUpstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            tip: String::new(),
        };
        let ctx = FetchContext {
            repo: &r.dir,
            env: &env,
            upstream: &upstream,
            snap: &snap,
            cancel: None,
        };
        fetched(name, &ctx, None).unwrap()
    }

    /// Spec 011, T008: the divergence as data, and a warning of one line
    /// that counts the local-only commits.
    #[test]
    fn a_diverged_branch_carries_its_divergence_and_one_warning_line() {
        let (r, theirs) = diverged("mine", 2);
        let got = fetched_in(&r, "mine");
        assert_eq!(got.commit, r.run(&["rev-parse", "refs/heads/mine"]));
        assert_eq!(
            got.notes,
            ["warning: diverged from origin/mine; using the local copy (2 local-only commits)"]
        );
        let d = got.divergence.expect("a divergence");
        assert_eq!(
            (d.local_only.len(), d.more, &d.origin, &d.worktree),
            (2, 0, &theirs, &None)
        );
        let (r, _) = diverged("mine", 1);
        assert_eq!(
            fetched_in(&r, "mine").notes,
            ["warning: diverged from origin/mine; using the local copy (1 local-only commit)"]
        );
    }

    /// A name git would read as an option: no comparison, no data, the
    /// warning as before.
    #[test]
    fn a_branch_named_like_an_option_keeps_the_plain_warning_without_data() {
        let (r, _) = diverged("-x", 1);
        let got = fetched_in(&r, "-x");
        assert_eq!(
            got.notes,
            ["warning: local branch and origin/-x have diverged; using the local branch"]
        );
        assert_eq!(got.divergence, None);
    }
}
