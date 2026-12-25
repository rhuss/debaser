//! The refs a `config set branch` took over (issue #26).
//!
//! `config` accepts a new branch name whose refs exist only when the
//! remote-tracking ref of upstream contains them, and that ref can be stale:
//! upstream may have dropped the commits since. The accepted refs are marked
//! under `refs/debaser/taken_over/`, and a build compares them again with the
//! upstream it fetched, before it resets the branch or replaces its backup.
//! A finished build moves the mark along with the commits: the branch it took
//! over is the backup then, and the one before is gone.
//!
//! A mark holds the commit the ref had, and only what the ref still has of it
//! is compared: later commits are debaser's own builds, which upstream never has.

use std::path::Path;

use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::patchlist::PatchList;
use crate::core::runstate::RunState;
use crate::git::git::{fetch_remote, git, is_ancestor, rev_parse};
use crate::git::refs::{self, Old, RefUpdate, ZERO, try_update_refs, update_refs};
use crate::live::term::printable;

/// The integration branch and its backup.
fn names(branch: &str) -> [String; 2] {
    [branch.to_string(), format!("{branch}-prev")]
}

/// The marks there are.
fn marks(repo: &Path) -> Vec<String> {
    let out = git(
        repo,
        &["for-each-ref", "--format=%(refname)", &format!("{}/", refs::TAKEN_OVER)],
    );
    out.stdout_text().lines().map(str::to_string).collect()
}

fn delete(name: String) -> RefUpdate {
    RefUpdate {
        name,
        value: ZERO.into(),
        old: Old::Any,
    }
}

/// Marks the refs of `branch` that exist, before the patch list names it. The
/// mark holds the commit, so it also survives a garbage collection.
pub fn mark(repo: &Path, branch: &str) -> Result<()> {
    let there = marks(repo);
    let updates: Vec<RefUpdate> = names(branch)
        .iter()
        .filter_map(|name| {
            let mark = refs::taken_over(name);
            match rev_parse(repo, &refs::branch(name)) {
                Some(value) => Some(RefUpdate {
                    name: mark,
                    value,
                    old: Old::Any,
                }),
                None => there.contains(&mark).then(|| delete(mark)),
            }
        })
        .collect();
    if updates.is_empty() {
        return Ok(());
    }
    try_update_refs(repo, &updates, "debaser config")
        .map_err(|e| Error::msg(format!("cannot mark the refs of {}: {e}", printable(branch))))
}

/// Drops the marks of `branch`, once the patch list names another one.
pub fn forget(repo: &Path, branch: &str) {
    let there = marks(repo);
    let updates: Vec<RefUpdate> = names(branch)
        .map(|n| refs::taken_over(&n))
        .into_iter()
        .filter(|m| there.contains(m))
        .map(delete)
        .collect();
    if !updates.is_empty() {
        update_refs(repo, &updates);
    }
}

/// After a finished build replaced the backup of `branch`: the mark of the
/// branch becomes the backup's, as the commits did, and the backup's own goes.
pub fn settle(repo: &Path, branch: &str) {
    let there = marks(repo);
    let [own, prev] = names(branch).map(|n| refs::taken_over(&n));
    let mut updates = Vec::new();
    match rev_parse(repo, &own).filter(|_| there.contains(&own)) {
        Some(value) => {
            updates.push(RefUpdate {
                name: prev,
                value,
                old: Old::Any,
            });
            updates.push(delete(own));
        }
        None if there.contains(&prev) => updates.push(delete(prev)),
        None => return,
    }
    // Marks that stay make a later build compare once more, and a rollback
    // refuse until a build has settled them.
    update_refs(repo, &updates);
}

/// The refs of the integration branch that are marked and still there.
fn taken(ctx: &Context, list: &PatchList) -> Vec<String> {
    let there = marks(&ctx.home);
    names(&list.branch)
        .into_iter()
        .filter(|n| there.contains(&refs::taken_over(n)))
        .filter(|n| rev_parse(&ctx.home, &refs::branch(n)).is_some())
        .collect()
}

/// Refuses a rollback while `branch` itself is marked: no build has finished on
/// it, so its `-prev` is no backup of it but a ref that was there before, and
/// going back to that would drop the commits of the branch (issue #27). A mark
/// on `<branch>-prev` alone is what [`settle`] leaves after the first finished
/// build: that backup is the user's own branch, and a rollback brings it back.
pub fn refuse_rollback(repo: &Path, branch: &str) -> Result<()> {
    if !marks(repo).contains(&refs::taken_over(branch)) {
        return Ok(());
    }
    let branch = printable(branch);
    Err(Error::explained(
        format!("nothing to roll back to: no build has finished on {branch} yet"),
        vec!["  a build has to finish first; nothing was changed".into()],
    ))
}

fn hints(name: &str, list: &PatchList) -> Vec<String> {
    let branch = printable(&list.branch);
    vec![
        format!("  a build resets {branch} and replaces {branch}-prev; both are as they were"),
        format!("  rename {name}, or set another branch: debaser config set branch <name>"),
    ]
}

/// Stops a build whose taken-over refs hold commits upstream does not have:
/// the build would reset the branch and, now or with the next build, drop the
/// backup. Called before the build directory is prepared, so the refs can
/// still be renamed; it fetches upstream only when there is a marked ref.
pub fn check(ctx: &Context, remote: &str, list: &PatchList) -> Result<()> {
    let taken = taken(ctx, list);
    let Some(first) = taken.first() else {
        return Ok(());
    };
    // A pinned build goes ahead without upstream, but only a fetch that
    // worked can vouch for the refs.
    let tip = fetch_remote(&ctx.home, remote, &list.upstream.branch).map_err(|e| {
        let name = printable(first);
        let mut lines = vec![format!("  {e}")];
        lines.extend(hints(&name, list));
        Error::explained(format!("cannot compare {name} with the upstream"), lines)
    })?;
    compare(ctx, list, &taken, &tip)
}

/// [`check`] once more with the upstream the run itself fetched, which may
/// have moved since.
pub fn recheck(ctx: &Context, run: &RunState, list: &PatchList) -> Result<()> {
    let tip = match &run.upstream.pin {
        None => Some(&run.upstream.tip),
        Some(_) => run.upstream.tracked.as_ref(),
    };
    match tip {
        Some(tip) => compare(ctx, list, &taken(ctx, list), tip),
        None => Ok(()),
    }
}

fn compare(ctx: &Context, list: &PatchList, taken: &[String], tip: &str) -> Result<()> {
    for name in taken {
        let shared = git(&ctx.home, &["merge-base", &refs::taken_over(name), &refs::branch(name)]);
        let shared = shared.stdout_text().trim().to_string();
        if !shared.is_empty() && !is_ancestor(&ctx.home, &shared, tip) {
            let name = printable(name);
            return Err(Error::explained(
                format!("{name} holds commits the fetched upstream does not have"),
                hints(&name, list),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;
    use crate::run::mergeloop::tests::world;

    #[test]
    fn the_fetched_tip_of_the_run_decides_until_a_finished_build_settles_the_marks() {
        let w = world("taken-over", None);
        let mut list = w.ctx.list_of().unwrap().clone();
        list.branch = "release".into();
        // A commit the run's upstream tip does not have.
        w.repo.run(&["branch", "release-prev", "adds-b"]);
        let recheck = || recheck(&w.ctx, &w.run, &list);
        // Not taken over by a changed setting: debaser's own backup.
        recheck().unwrap();
        mark(&w.ctx.home, "release").unwrap();
        let e = recheck().unwrap_err();
        assert_eq!(
            e.to_string(),
            "release-prev holds commits the fetched upstream does not have"
        );
        assert_eq!(
            e.lines(),
            [
                "  a build resets release and replaces release-prev; both are as they were",
                "  rename release-prev, or set another branch: debaser config set branch <name>",
            ]
        );
        settle(&w.ctx.home, "release");
        recheck().unwrap();
    }

    #[test]
    fn marks_follow_the_refs_of_a_name_until_it_is_forgotten() {
        let r = Repo::new("taken-over-marks");
        r.write("a.txt", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "a"]);
        r.run(&["branch", "a/b"]);
        r.run(&["branch", "one-prev"]);
        mark(&r.dir, "a/b").unwrap();
        mark(&r.dir, "one").unwrap();
        assert_eq!(marks(&r.dir), [refs::taken_over("a/b"), refs::taken_over("one-prev")]);
        forget(&r.dir, "a/b");
        assert_eq!(marks(&r.dir), [refs::taken_over("one-prev")]);
        r.run(&["branch", "-D", "one-prev"]);
        mark(&r.dir, "one").unwrap();
        assert_eq!(marks(&r.dir), Vec::<String>::new());
    }
}
