//! What the upstream remote provides (spec 014): its branches and tags,
//! mirrored under `refs/debaser/` for as long as one question about them
//! runs, so a commit the clone already holds can be told from one upstream
//! still vouches for. `pin` asks before it records a full commit (FR-002),
//! and the build's fetch of the base asks before it warns that upstream
//! cannot provide the pinned commit (FR-005). Every mirror fetch is
//! unmapped ([`fetch_unmapped`]), so a mirror never writes the user's
//! remote-tracking refs or tags, and [`on_upstream`] drops every mirror it
//! made before it returns: no caller cleans up after it.

use std::path::Path;

use crate::git::git::{GitOpts, fetch_unmapped, git, git_with, lines};
use crate::git::refs;

/// Where a full commit is fetched before it is recorded: never
/// [`refs::UPSTREAM_PIN`], which holds the pin in force.
pub const CANDIDATE: &str = "refs/debaser/upstream_pin_candidate";

/// What [`on_upstream`] concluded about a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provides {
    /// A branch or a tag upstream serves vouches for the commit.
    Yes,
    /// Upstream answered: nothing it serves vouches for the commit.
    No,
    /// The probe's mirror fetch failed, so upstream could not be asked at
    /// all; git's error text, never the content conclusion an unanswered
    /// question must not fake.
    Unreachable(String),
}

/// Whether `commit` is on `branches` (a ref or a ref prefix) or a fetched
/// upstream tag.
pub fn contained(repo: &Path, commit: &str, branches: &str) -> bool {
    let tags = refs::upstream_tag("");
    let containing = git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)",
            &format!("--contains={commit}"),
            branches,
            tags.trim_end_matches('/'),
        ],
    );
    containing.success() && !containing.stdout_text().trim().is_empty()
}

/// Mirrors upstream's tags as they are now: a tag deleted upstream no longer
/// vouches for a commit. Unmapped, so the mirror never touches the user's
/// own `refs/tags/*`.
pub fn fetch_tags(repo: &Path, remote: &str) -> Option<String> {
    drop_tags(repo, None);
    fetch_unmapped(repo, remote, &format!("+refs/tags/*:{}", refs::upstream_tag("*")))
}

/// Deletes the mirrored upstream tags but `keep`, so they never pile up:
/// `pin` keeps the tag of the pin in force, whatever else it fetched.
pub fn drop_tags(repo: &Path, keep: Option<&str>) {
    drop_refs(repo, &refs::upstream_tag(""), keep.map(refs::upstream_tag));
}

/// Deletes the refs under `prefix` but `keep`.
fn drop_refs(repo: &Path, prefix: &str, keep: Option<String>) {
    let listed = git(repo, &["for-each-ref", "--format=%(refname)", prefix]);
    let deletes: String = lines(&listed.stdout_text())
        .into_iter()
        .filter(|r| Some(r) != keep.as_ref())
        .map(|r| format!("delete {r}\n"))
        .collect();
    if !deletes.is_empty() {
        git_with(
            repo,
            &["update-ref", "--stdin"],
            &GitOpts {
                stdin: Some(deletes.into_bytes()),
                ..GitOpts::default()
            },
        );
    }
}

/// Where upstream's branches are mirrored while a full commit is checked
/// against what upstream provides, then deleted: the user's remote-tracking
/// refs are never touched. A fixed prefix, dropped again at the start of
/// [`on_upstream`], so an interrupted command leaks nothing: the next one
/// cleans the prefix up.
fn heads() -> String {
    "refs/debaser/upstream_heads/".into()
}

/// Whether a full commit the clone already has is on what upstream provides
/// now: any of its branches or tags (FR-002: off the tracked branch is
/// fine). Branches and tags deleted upstream vouch for nothing. The build's
/// fetch of the base asks the same question before warning that upstream
/// cannot provide the pinned commit (FR-005), so the warning fires only
/// when upstream answered and nothing it serves vouches for the pin; a
/// probe that could not ask upstream says so instead.
///
/// The mirrors it makes are gone when it returns, whatever it concluded.
/// `pin` and every command that fetches the base of a run hold the
/// checkout's run lock while they mirror, so two of them never share the
/// prefix at once; `status --fetch`, which takes no lock, can overlap a
/// `pin`, and at worst one of the two then misjudges what upstream provides
/// (a warning in `status`, a `pin` refused and retried). A wrong pin is
/// impossible: acceptance still needs the commit in the mirror.
pub fn on_upstream(repo: &Path, remote: &str, commit: &str) -> Provides {
    let heads = heads();
    drop_refs(repo, &heads, None);
    // Unmapped, so the mirror never writes the user's remote-tracking refs.
    let failed_heads = fetch_unmapped(repo, remote, &format!("+refs/heads/*:{heads}*"));
    let failed_tags = fetch_tags(repo, remote);
    let found = contained(repo, commit, &heads);
    drop_refs(repo, &heads, None);
    drop_tags(repo, None);
    // A mirror fetch that failed leaves the question unanswered: an empty or
    // partial mirror would call a commit upstream serves one it lacks.
    if let Some(failed) = failed_heads.or(failed_tags) {
        return Provides::Unreachable(failed);
    }
    if found { Provides::Yes } else { Provides::No }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    /// Commits `file` in `r`; the commit.
    fn commit(r: &Repo, file: &str, message: &str) -> String {
        r.write(file, message);
        r.run(&["add", file]);
        r.run(&["-c", "commit.gpgsign=false", "commit", "-q", "-m", message]);
        r.run(&["rev-parse", "HEAD"])
    }

    /// The probe answers, tells a served commit from one only the clone
    /// holds, and says so when upstream could not be asked; whatever it
    /// concludes, it leaves no mirror behind and never touches the user's
    /// remote-tracking refs or tags, which a probe-written tracking ref
    /// would vouch for a pin nothing upstream serves anymore.
    #[test]
    fn the_probe_vouches_lacks_and_names_a_fetch_that_failed() {
        let up = Repo::new("upstream-probe-up");
        let on_main = commit(&up, "a.txt", "on main");
        let clone = Repo::new("upstream-probe-clone");
        clone.run(&["remote", "add", "upstream", &up.dir.display().to_string()]);
        let mirrors = |clone: &Repo| clone.run(&["for-each-ref", "--format=%(refname)", "refs/debaser/"]);
        let user_refs = |clone: &Repo| {
            clone.run(&[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/remotes/",
                "refs/tags/",
            ])
        };
        // What the probe concludes, and that it leaves nothing behind.
        let probe = |clone: &Repo, commit: &str| -> Provides {
            let before = user_refs(clone);
            let got = on_upstream(&clone.dir, "upstream", commit);
            assert_eq!(user_refs(clone), before, "the probe touched the user's refs");
            assert!(mirrors(clone).trim().is_empty(), "{}", mirrors(clone));
            got
        };
        assert_eq!(probe(&clone, &on_main), Provides::Yes);
        // A commit only a tag upstream serves vouches for (FR-002): the
        // mirrored tags count as much as the mirrored branches.
        let root = up.run(&["rev-list", "--max-parents=0", "main"]);
        up.run(&["checkout", "-q", "-b", "rel", &root]);
        let release = commit(&up, "r.txt", "release");
        up.run(&["checkout", "-q", "main"]);
        up.run(&["-c", "tag.gpgsign=false", "tag", "-a", "-m", "v1", "v1", &release]);
        // The branch gone: only the tag serves the commit.
        up.run(&["branch", "-q", "-D", "rel"]);
        clone.run(&["fetch", "-q", "upstream", &format!("+{release}:refs/debaser/x")]);
        clone.run(&["update-ref", "-d", "refs/debaser/x"]);
        assert_eq!(probe(&clone, &release), Provides::Yes);
        // The tag deleted upstream too: nothing it serves vouches anymore.
        up.run(&["tag", "-d", "v1"]);
        assert_eq!(probe(&clone, &release), Provides::No);
        // A commit only the clone holds: upstream answered, nothing vouches.
        let own = commit(&clone, "own.txt", "own");
        assert_eq!(probe(&clone, &own), Provides::No);
        // Upstream cannot be asked: the fetch failure surfaces, never the
        // content verdict a dead probe would fake.
        clone.run(&["remote", "set-url", "upstream", "/nonexistent/repo.git"]);
        assert!(matches!(probe(&clone, &own), Provides::Unreachable(_)));
    }
}
