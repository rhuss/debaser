//! debaser's refs (port of `src/git/refs.ts`).
//!
//! The refs debaser fetches and its own bookkeeping live under `refs/debaser/`
//! (data-model.md "Refs"); the integration branch and its `-prev` backup are
//! ordinary branches under `refs/heads/`.

use std::path::Path;

use crate::git::git::{GitOpts, failure, first_line, git_with};

pub const ROOT: &str = "refs/debaser";

pub fn pull(repo: &str, n: u64) -> String {
    format!("{ROOT}/{repo}/pull/{n}")
}
pub fn fork_head(place: &str, branch: &str) -> String {
    format!("{ROOT}/{place}/heads/{branch}")
}
pub fn rebase_backup(b: &str) -> String {
    format!("{ROOT}/rebase-backup/{b}")
}
pub fn rebased(b: &str) -> String {
    format!("{ROOT}/rebased/{b}")
}
pub fn rebase_lease(b: &str) -> String {
    format!("{ROOT}/rebase-lease/{b}")
}
pub fn rebase_checking(b: &str) -> String {
    format!("{ROOT}/rebase-checking/{b}")
}
pub fn fork(b: &str) -> String {
    format!("{ROOT}/fork/{b}")
}
pub fn branch(b: &str) -> String {
    format!("refs/heads/{b}")
}
pub fn prev(b: &str) -> String {
    format!("refs/heads/{b}-prev")
}
/// The last build debaser finished, or the one `rollback` restored (spec 009).
/// Its name holds `_`, which no GitHub owner and no fork slug can, so it never
/// collides with the patch refs under `refs/debaser/<owner>/`.
pub fn built() -> String {
    format!("{ROOT}/last_build")
}
/// The published head debaser last saw where the publish remote pushes to
/// (spec 009, FR-019); `_` keeps it apart from the patch refs as in [`built`].
pub fn published_head() -> String {
    format!("{ROOT}/published_head")
}
/// The build branch tip whose push in `build --push` failed (spec 013,
/// research R6); `_` keeps it apart from the patch refs as in [`built`].
pub fn unpushed_build() -> String {
    format!("{ROOT}/unpushed_build")
}

/// The pinned upstream commit, kept from garbage collection (spec 014, R2);
/// `_` keeps it apart from the patch refs as in [`built`].
pub const UPSTREAM_PIN: &str = "refs/debaser/upstream_pin";
/// The upstream tag `tag` as the remote last had it, for moved-tag detection
/// (spec 014, R2); `_` keeps it apart from the patch refs as in [`built`].
pub fn upstream_tag(tag: &str) -> String {
    format!("{ROOT}/upstream_tags/{tag}")
}

/// Where the refs a changed `branch` setting took over are marked until a
/// build finished on them (issue #26); `_` keeps it apart from the patch refs
/// as in [`built`].
pub const TAKEN_OVER: &str = "refs/debaser/taken_over";
/// The mark of the branch `b`: one path component, so the marks of `a` and
/// `a/b` can exist together.
pub fn taken_over(b: &str) -> String {
    format!("{TAKEN_OVER}/{}", b.replace('%', "%25").replace('/', "%2F"))
}

/// What a ref must hold before an update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Old {
    /// Any value, or none.
    Any,
    /// The ref must not exist.
    Absent,
    /// The ref must point at this commit.
    Is(String),
}

/// One ref update of [`update_refs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefUpdate {
    pub name: String,
    /// The new value; [`ZERO`] deletes the ref.
    pub value: String,
    pub old: Old,
}

/// No object: as a [`RefUpdate`]'s value, the ref is deleted.
pub const ZERO: &str = "0000000000000000000000000000000000000000";

/// The `update-ref --stdin` script for `updates`.
fn script(updates: &[RefUpdate]) -> String {
    let mut lines = vec!["start".to_string()];
    for u in updates {
        let old = match &u.old {
            Old::Any => String::new(),
            Old::Absent => format!(" {ZERO}"),
            Old::Is(sha) => format!(" {sha}"),
        };
        lines.push(format!("update {} {}{old}", u.name, u.value));
    }
    lines.push("commit".into());
    lines.push(String::new());
    lines.join("\n")
}

/// Applies ref updates all or nothing.
pub fn update_refs(cwd: &Path, updates: &[RefUpdate]) -> bool {
    let o = GitOpts {
        stdin: Some(script(updates).into_bytes()),
        ..GitOpts::default()
    };
    git_with(cwd, &["update-ref", "--stdin"], &o).success()
}

/// Applies ref updates all or nothing, with `message` in the reflogs; git's
/// first error line when it refuses (a moved ref, a lock file in the way).
pub fn try_update_refs(cwd: &Path, updates: &[RefUpdate], message: &str) -> Result<(), String> {
    let o = GitOpts {
        stdin: Some(script(updates).into_bytes()),
        ..GitOpts::default()
    };
    let out = git_with(cwd, &["update-ref", "-m", message, "--stdin"], &o);
    if out.success() {
        return Ok(());
    }
    Err(first_line(&failure(&out, "git update-ref")).to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pin_refs_never_collide_with_patch_refs() {
        use super::*;
        assert_eq!(UPSTREAM_PIN, format!("{ROOT}/upstream_pin"));
        assert_eq!(upstream_tag("v1.2.3"), "refs/debaser/upstream_tags/v1.2.3");
        // A patch ref's first part below refs/debaser/ is a GitHub owner, which
        // cannot hold `_`.
        for owner_part in [UPSTREAM_PIN.to_string(), upstream_tag("v1"), taken_over("b")] {
            let first = owner_part
                .trim_start_matches("refs/debaser/")
                .split('/')
                .next()
                .unwrap()
                .to_string();
            assert!(first.contains('_'), "{first}");
            assert!(!pull("acme/widget", 1).contains(&first));
            assert!(!fork_head("other/widget", "main").contains(&first));
        }
    }

    use super::*;
    use crate::git::git::tests::Repo;

    #[test]
    fn ref_names_follow_the_layout() {
        assert_eq!(pull("acme/widget", 12), "refs/debaser/acme/widget/pull/12");
        assert_eq!(fork_head("me/widget", "fix"), "refs/debaser/me/widget/heads/fix");
        assert_eq!(rebase_backup("b"), "refs/debaser/rebase-backup/b");
        assert_eq!(rebased("b"), "refs/debaser/rebased/b");
        assert_eq!(rebase_lease("b"), "refs/debaser/rebase-lease/b");
        assert_eq!(rebase_checking("b"), "refs/debaser/rebase-checking/b");
        assert_eq!(fork("b"), "refs/debaser/fork/b");
        assert_eq!(branch("b"), "refs/heads/b");
        assert_eq!(prev("b"), "refs/heads/b-prev");
        assert_eq!(taken_over("a/b%2F"), "refs/debaser/taken_over/a%2Fb%252F");
        assert_eq!(built(), "refs/debaser/last_build");
        assert_eq!(published_head(), "refs/debaser/published_head");
        assert_eq!(unpushed_build(), "refs/debaser/unpushed_build");
    }

    #[test]
    fn a_ref_transaction_with_a_message_says_why_it_failed() {
        let r = Repo::new("refs-try");
        r.write("a", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        let one = r.run(&["rev-parse", "HEAD"]);
        r.write("a", "b\n");
        r.run(&["commit", "-q", "-am", "two"]);
        let two = r.run(&["rev-parse", "HEAD"]);
        r.run(&["branch", "b", &one]);
        let set = |name: &str, value: &str, old: Old| RefUpdate {
            name: name.into(),
            value: value.into(),
            old,
        };
        // The branch moves from the commit given, with the reflog message given.
        let moved = try_update_refs(
            &r.dir,
            &[set("refs/heads/b", &two, Old::Is(one.clone()))],
            "debaser: took origin's copy of b",
        );
        assert_eq!(moved, Ok(()));
        assert_eq!(r.run(&["rev-parse", "b"]), two);
        assert_eq!(
            r.run(&["reflog", "show", "-1", "--format=%gs", "refs/heads/b"]),
            "debaser: took origin's copy of b"
        );
        // The branch moved since: nothing changes, and git says why.
        let err = try_update_refs(&r.dir, &[set("refs/heads/b", &one, Old::Is(one.clone()))], "x").unwrap_err();
        assert!(!err.is_empty() && !err.contains('\n'), "{err}");
        assert_eq!(r.run(&["rev-parse", "b"]), two);
        // A lock file in the way: the error names it.
        let lock = r.dir.join(".git/refs/heads/b.lock");
        std::fs::write(&lock, "").unwrap();
        let err = try_update_refs(&r.dir, &[set("refs/heads/b", &one, Old::Any)], "x").unwrap_err();
        assert!(err.contains("b.lock"), "{err}");
        assert_eq!(r.run(&["rev-parse", "b"]), two);
    }

    #[test]
    fn ref_updates_apply_all_or_nothing() {
        let r = Repo::new("refs");
        r.write("a", "a\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "base"]);
        let tip = r.run(&["rev-parse", "HEAD"]);
        let up = |name: &str, old: Old| RefUpdate {
            name: name.into(),
            value: tip.clone(),
            old,
        };
        assert!(update_refs(
            &r.dir,
            &[up("refs/debaser/x", Old::Absent), up("refs/heads/y", Old::Any)]
        ));
        assert_eq!(r.run(&["rev-parse", "refs/debaser/x", "y"]), format!("{tip}\n{tip}"));
        // One failing precondition: neither ref changes.
        assert!(!update_refs(
            &r.dir,
            &[up("refs/debaser/z", Old::Absent), up("refs/debaser/x", Old::Absent)]
        ));
        assert!(crate::git::git::rev_parse(&r.dir, "refs/debaser/z").is_none());
        assert!(update_refs(&r.dir, &[up("refs/debaser/x", Old::Is(tip.clone()))]));
        // ZERO deletes, after the same checks; an absent ref stays absent.
        let delete = |name: &str, old: Old| RefUpdate {
            name: name.into(),
            value: ZERO.into(),
            old,
        };
        assert!(!update_refs(&r.dir, &[delete("refs/debaser/x", Old::Absent)]));
        assert!(update_refs(&r.dir, &[delete("refs/debaser/x", Old::Is(tip.clone()))]));
        assert!(crate::git::git::rev_parse(&r.dir, "refs/debaser/x").is_none());
        assert!(update_refs(&r.dir, &[delete("refs/debaser/x", Old::Absent)]));
    }
}
