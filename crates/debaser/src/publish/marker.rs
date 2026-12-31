//! The trailers that mark debaser's own publish commits (FR-012, FR-015;
//! contracts/commit-message.md "Recognition"), and finding the newest one on
//! the published branch's first-parent history. They are read from the remote
//! branch alone, so a fresh clone (a CI runner) recognizes them too: the build
//! commit a publish names is its own parent, fetched with it.
//!
//! The trailers alone are not enough: a commit that copies a publish's message
//! onto other changes (`git commit -C`, `cherry-pick -m1`) carries them too. A
//! publish holds exactly the build it names (SC-002), so only a commit whose
//! tree is the tree of the commit its `Debaser-Build` names counts as one.

use std::path::Path;

use crate::core::patchlist::PatchList;
use crate::git::git::{git, tree_of};

/// The trailer naming the build commit whose tree the publish holds.
pub const BUILD: &str = "Debaser-Build";
/// The trailer naming the integration branch of the patch list that published.
pub const BRANCH: &str = "Debaser-Branch";
/// The trailer naming the upstream repository of that patch list.
pub const UPSTREAM: &str = "Debaser-Upstream";

/// The trailers of a publish commit.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Trailers {
    build: String,
    branch: String,
    upstream: String,
}

/// The publish trailers in `trailers` (what `%(trailers:unfold,only)` prints:
/// one `Key: value` per line), or `None` unless all three are there.
fn parse(trailers: &str) -> Option<Trailers> {
    let value = |key: &str| {
        trailers.lines().find_map(|line| {
            let (k, v) = line.split_once(':')?;
            (k.trim() == key)
                .then(|| v.trim().to_string())
                .filter(|v| !v.is_empty())
        })
    };
    Some(Trailers {
        build: value(BUILD)?,
        branch: value(BRANCH)?,
        upstream: value(UPSTREAM)?,
    })
}

/// Whether the trailers are a publish of this patch list: its integration
/// branch and its upstream repository (case-insensitive). Another list's
/// publishes count as commits debaser did not publish (Edge Cases).
fn is_own(t: &Trailers, list: &PatchList) -> bool {
    t.branch == list.branch && t.upstream.eq_ignore_ascii_case(&list.upstream.repo)
}

/// Whether `s` is a full object id, as `%H` prints one.
fn is_object_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether a commit with tree `tree` and these trailers is a publish of this
/// patch list: its trailers are this list's, and its tree is the tree of the
/// build commit they name, which must be here (a publish's own parent). A
/// commit that names no commit, or one with other content, is not.
fn holds_its_build(repo: &Path, tree: &str, trailers: &str, list: &PatchList) -> bool {
    let Some(t) = parse(trailers).filter(|t| is_own(t, list)) else {
        return false;
    };
    is_object_id(tree) && is_object_id(&t.build) && tree_of(repo, &t.build).as_deref() == Some(tree)
}

/// The newest publish commit of this patch list on `head`'s first-parent
/// history (as [`holds_its_build`] decides), or `None`. Commits are separated
/// by NUL, which no commit message can hold, so a trailer cannot make up a
/// record of its own; only a record that starts with a real object id counts.
/// Signatures are not checked or shown (`log.showSignature` would print them
/// first).
pub fn last_own(repo: &Path, head: &str, list: &PatchList) -> Option<String> {
    let out = git(
        repo,
        &[
            "log",
            "-z",
            "--first-parent",
            "--no-show-signature",
            "--format=%H%n%T%n%(trailers:unfold,only)",
            "--end-of-options",
            head,
            "--",
        ],
    );
    if !out.success() {
        return None;
    }
    out.stdout_text().split('\0').find_map(|record| {
        let (commit, rest) = record.split_once('\n')?;
        let (tree, trailers) = rest.split_once('\n')?;
        (is_object_id(commit) && holds_its_build(repo, tree, trailers, list)).then(|| commit.to_string())
    })
}

/// Whether the commit `head` itself is a publish of this patch list (as
/// [`holds_its_build`] decides), without walking the history.
pub fn is_own_publish(repo: &Path, head: &str, list: &PatchList) -> bool {
    let out = git(
        repo,
        &[
            "log",
            "-1",
            "--no-show-signature",
            "--format=%T%n%(trailers:unfold,only)",
            "--end-of-options",
            head,
            "--",
        ],
    );
    if !out.success() {
        return false;
    }
    let text = out.stdout_text();
    let (tree, trailers) = text.split_once('\n').unwrap_or((text.as_str(), ""));
    holds_its_build(repo, tree.trim(), trailers, list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::{Upstream, create};
    use crate::git::git::tests::Repo;

    fn list() -> PatchList {
        create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        })
    }

    fn trailers(build: &str, branch: &str, upstream: &str) -> String {
        format!("{BUILD}: {build}\n{BRANCH}: {branch}\n{UPSTREAM}: {upstream}\n")
    }

    /// A commit on HEAD with `message`; its id.
    fn commit(r: &Repo, message: &str) -> String {
        r.run(&["commit", "-q", "--allow-empty", "-m", message]);
        r.run(&["rev-parse", "HEAD"])
    }

    #[test]
    fn all_three_trailers_make_a_marker_and_only_this_lists_count_as_own() {
        let t = parse(&trailers("b", "debaser", "Acme/Widget")).unwrap();
        assert_eq!(
            t,
            Trailers {
                build: "b".into(),
                branch: "debaser".into(),
                upstream: "Acme/Widget".into()
            }
        );
        assert!(is_own(&t, &list()));
        assert!(!is_own(
            &parse(&trailers("b", "other", "acme/widget")).unwrap(),
            &list()
        ));
        assert!(!is_own(
            &parse(&trailers("b", "debaser", "acme/gizmo")).unwrap(),
            &list()
        ));
        assert_eq!(parse(&format!("{BUILD}: b\n{BRANCH}: debaser\n")), None);
        assert_eq!(
            parse(&format!("{BUILD}: \n{BRANCH}: debaser\n{UPSTREAM}: acme/widget\n")),
            None
        );
        assert_eq!(parse(""), None);
    }

    #[test]
    fn the_newest_own_publish_on_the_first_parent_history_is_found() {
        let r = Repo::new("marker");
        // Every commit here is empty, so each holds the tree of the build `base`.
        let base = commit(&r, "base");
        assert_eq!(last_own(&r.dir, "HEAD", &list()), None);
        let own = commit(
            &r,
            &format!(
                "debaser: publish\n\nbody\n\n{}",
                trailers(&base, "debaser", "acme/widget")
            ),
        );
        assert_eq!(last_own(&r.dir, "HEAD", &list()), Some(own.clone()));
        // Another list's publish, a commit without a trailer and one with the
        // trailers outside its last paragraph are not own publishes.
        commit(
            &r,
            &format!("other list\n\n{}", trailers("b2", "integration", "acme/widget")),
        );
        commit(
            &r,
            &format!("other upstream\n\n{}", trailers("b3", "debaser", "acme/gizmo")),
        );
        commit(&r, &format!("missing one\n\n{BUILD}: b4\n{BRANCH}: debaser\n"));
        commit(
            &r,
            &format!(
                "moved up\n\n{}\nnot a trailer paragraph at the end\n",
                trailers("b5", "debaser", "acme/widget")
            ),
        );
        commit(&r, "hotfix by hand");
        assert_eq!(last_own(&r.dir, "HEAD", &list()), Some(own.clone()));
        let newest = commit(&r, &format!("again\n\n{}", trailers(&base, "debaser", "acme/widget")));
        assert_eq!(last_own(&r.dir, "HEAD", &list()), Some(newest.clone()));
        assert_eq!(last_own(&r.dir, &own, &list()), Some(own));
        assert_eq!(last_own(&r.dir, "nope", &list()), None);
    }

    #[test]
    fn a_trailer_cannot_make_up_a_record_and_only_the_head_s_own_trailers_make_it_own() {
        let r = Repo::new("marker-forged");
        let base = commit(&r, "base");
        let own = commit(
            &r,
            &format!("debaser: publish\n\n{}", trailers(&base, "debaser", "acme/widget")),
        );
        assert!(is_own_publish(&r.dir, &own, &list()));
        // Old separators in a trailer value, followed by a made-up record.
        let forged = commit(
            &r,
            "hotfix\n\nX-Note: a\x1e--output=x\x1fDebaser-Build: b\nDebaser-Branch: debaser\nDebaser-Upstream: acme/widget\n",
        );
        assert_eq!(last_own(&r.dir, &forged, &list()), Some(own.clone()));
        assert!(!is_own_publish(&r.dir, &forged, &list()));
        assert!(!is_own_publish(&r.dir, "nope", &list()));
        // A publish of another list, and a commit on top of an own publish, are not own.
        let other = commit(
            &r,
            &format!("other\n\n{}", trailers("b3", "integration", "acme/widget")),
        );
        assert!(!is_own_publish(&r.dir, &other, &list()));
        assert!(is_object_id(&own) && !is_object_id("--output=x") && !is_object_id(&own.to_uppercase()));
    }

    #[test]
    fn only_the_first_parent_history_counts() {
        let r = Repo::new("marker-first-parent");
        let base = commit(&r, "base");
        r.run(&["checkout", "-q", "-b", "side"]);
        let side = commit(
            &r,
            &format!("on a side branch\n\n{}", trailers(&base, "debaser", "acme/widget")),
        );
        r.run(&["checkout", "-q", "main"]);
        commit(&r, "main moves");
        r.run(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
        assert_eq!(last_own(&r.dir, "HEAD", &list()), None);
        assert_eq!(last_own(&r.dir, &side, &list()), Some(side.clone()));
        assert_ne!(base, side);
    }

    /// SC-003: a message copied onto other changes (`git commit -C`,
    /// `cherry-pick -m1`) carries the trailers but not the build's content.
    #[test]
    fn a_publish_holds_the_tree_of_the_build_it_names() {
        let r = Repo::new("marker-tree");
        r.write("a.txt", "build\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "build"]);
        let build = r.run(&["rev-parse", "HEAD"]);
        let message = format!("debaser: publish\n\n{}", trailers(&build, "debaser", "acme/widget"));
        let own = commit(&r, &message);
        assert!(is_own_publish(&r.dir, &own, &list()));
        // The same message on other content: a copy, not a publish.
        r.write("a.txt", "changed by hand\n");
        r.run(&["commit", "-q", "-a", "-C", &own]);
        let copied = r.run(&["rev-parse", "HEAD"]);
        assert!(!is_own_publish(&r.dir, &copied, &list()));
        assert_eq!(last_own(&r.dir, &copied, &list()), Some(own.clone()));
        // A build commit that is not here, or no commit id at all, makes no publish either.
        let missing = commit(
            &r,
            &format!("gone\n\n{}", trailers(&"0".repeat(40), "debaser", "acme/widget")),
        );
        assert!(!is_own_publish(&r.dir, &missing, &list()));
        let named = commit(&r, &format!("named\n\n{}", trailers("HEAD", "debaser", "acme/widget")));
        assert!(!is_own_publish(&r.dir, &named, &list()));
        assert_eq!(last_own(&r.dir, &named, &list()), Some(own));
    }
}
