//! The upstream base a run builds on (spec 014, research R2): the fetched tip
//! of `upstream.remote`/`upstream.branch`, or the pinned commit.
//!
//! Without a pin, [`fetch_base`] fetches the tracked branch exactly as every
//! run did before (no extra git process). With a pin it also fetches the
//! pinned commit into [`refs::UPSTREAM_PIN`] and the pin's tag into
//! [`refs::upstream_tag`], warns when the tag moved, goes ahead with a local
//! copy when upstream cannot be reached, and stops, explained, when the
//! commit is nowhere. [`known_base`] reads the same without fetching.

use std::path::Path;

use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::patchlist::{PatchList, UpstreamPin};
use crate::git::git::{delete_ref, fetch, fetch_remote, git, is_ancestor, rev_parse};
use crate::git::refs::{self, UPSTREAM_PIN};

/// The base of a run, after a fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Base {
    /// What builds: the pinned commit when pinned, else the branch tip.
    pub tip: String,
    /// The tracked branch tip, only when pinned: the fetched tip, or the
    /// remote-tracking ref's commit while upstream is unreachable. `None`
    /// when neither is known: then nothing counts commits newer than the pin
    /// and a rebase goes onto the pin alone. Every phase of a run reads this
    /// one value (through `run.upstream.tracked`), never the pin in its place.
    pub tracked: Option<String>,
    pub pin: Option<UpstreamPin>,
    /// Warnings for the run: a moved tag, an unreachable upstream.
    pub warnings: Vec<String>,
}

impl Base {
    /// Shows the base's warnings (a moved tag, an unreachable upstream) as a
    /// build warns about them.
    pub fn warn(&self, ctx: &Context) {
        for w in &self.warnings {
            ctx.progress(&format!("warning: {w}"));
        }
    }

    /// The ref the run records as its upstream ref.
    pub fn r#ref(&self, remote: &str, branch: &str) -> String {
        match self.pin {
            Some(_) => UPSTREAM_PIN.to_string(),
            None => format!("refs/remotes/{remote}/{branch}"),
        }
    }
}

/// The base as the repository knows it, without a fetch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnownBase {
    /// The pinned commit when it is present locally, else (unpinned) the
    /// remote-tracking ref's commit; `None` when not known yet.
    pub tip: Option<String>,
    /// The remote-tracking branch tip, only when pinned.
    pub tracked: Option<String>,
    pub pin: Option<UpstreamPin>,
}

/// Whether `commit` is a commit object in `repo`.
pub fn has_commit(repo: &Path, commit: &str) -> bool {
    git(repo, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).success()
}

/// Whether `id` names a commit object itself (an annotated tag pointing at
/// one does not): what a pin records.
pub fn is_commit_object(repo: &Path, id: &str) -> bool {
    let out = git(repo, &["cat-file", "-t", id]);
    out.success() && out.stdout_text().trim() == "commit"
}

/// Points `name` at `commit`.
fn set_ref(repo: &Path, name: &str, commit: &str) {
    git(repo, &["update-ref", name, commit]);
}

/// Fetches the upstream base of `list` from `remote` in `repo` (research R2).
/// `doing` names the command in the explained stop (`build`, `rebase`, ...).
pub fn fetch_base_in(repo: &Path, remote: &str, list: &PatchList, doing: &str) -> Result<Base> {
    let branch = &list.upstream.branch;
    let Some(pin) = &list.upstream.pin else {
        return Ok(Base {
            tip: fetch_remote(repo, remote, branch)?,
            tracked: None,
            pin: None,
            warnings: Vec::new(),
        });
    };
    // The tracked branch for the newer-commit counts; under a pin an
    // unreachable upstream is not fatal while the pinned commit is local.
    let (tracked, unreachable) = match fetch_remote(repo, remote, branch) {
        Ok(tip) => (Some(tip), false),
        Err(_) => (rev_parse(repo, &format!("refs/remotes/{remote}/{branch}")), true),
    };
    let mut warnings = Vec::new();
    // git does not ask the remote for a commit it already has, so an
    // unreachable upstream shows in the branch fetch above.
    let mut lacks = fetch(repo, remote, &format!("+{}:{UPSTREAM_PIN}", pin.commit)).is_some();
    // The pin's tag, fetched once: for a server that refuses a commit by its
    // id but serves the tag pointing at it, and for the moved-tag check.
    let tag_now = pin.tag.as_ref().and_then(|tag| {
        let r#ref = refs::upstream_tag(tag);
        fetch(repo, remote, &format!("+refs/tags/{tag}:{}", r#ref))
            .is_none()
            .then(|| rev_parse(repo, &r#ref))
            .flatten()
            .map(|now| (tag, now))
    });
    if lacks {
        if !has_commit(repo, &pin.commit) {
            return Err(cannot_provide(pin, doing));
        }
        // Brought by its tag, upstream does provide it.
        lacks = !tag_now
            .as_ref()
            .is_some_and(|(_, now)| is_ancestor(repo, &pin.commit, now));
        set_ref(repo, UPSTREAM_PIN, &pin.commit);
    }
    // A pin names a commit object itself, never a tag or another object (a
    // pin from a shared file names any object).
    if !is_commit_object(repo, &pin.commit) {
        delete_ref(repo, UPSTREAM_PIN);
        return Err(cannot_provide(pin, doing));
    }
    if unreachable {
        warnings.push(format!(
            "upstream unreachable; building the pinned commit {} found locally",
            pin.short()
        ));
    } else if lacks {
        warnings.push(format!(
            "upstream cannot provide the pinned commit {}; building the copy found locally",
            pin.short()
        ));
    }
    let mut on_tag = false;
    let mut moved = false;
    if let Some((tag, now)) = &tag_now {
        on_tag = is_ancestor(repo, &pin.commit, now);
        if *now != pin.commit {
            moved = true;
            warnings.push(format!(
                "the tag {tag} moved: pinned {}, now {}; building the pinned commit",
                pin.short(),
                &now[..7]
            ));
        }
    }
    // git does not ask a reachable upstream for a commit it already has: a
    // tag pin on neither its tag nor an upstream branch is no longer provided
    // (FR-005); a moved tag says so already.
    if !unreachable
        && !lacks
        && !moved
        && pin.tag.is_some()
        && !on_tag
        && !tracked.as_deref().is_some_and(|t| is_ancestor(repo, &pin.commit, t))
        && !on_remote_branch(repo, remote, &pin.commit)
    {
        warnings.push(format!(
            "upstream cannot provide the pinned commit {}; building the copy found locally",
            pin.short()
        ));
    }
    Ok(Base {
        tip: pin.commit.clone(),
        tracked,
        pin: Some(pin.clone()),
        warnings,
    })
}

/// Whether a remote-tracking branch of `remote` contains `commit`.
fn on_remote_branch(repo: &Path, remote: &str, commit: &str) -> bool {
    let out = git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)",
            &format!("--contains={commit}"),
            &format!("refs/remotes/{remote}/"),
        ],
    );
    out.success() && !out.stdout_text().trim().is_empty()
}

/// [`fetch_base_in`] in the context's checkout from its upstream remote.
pub fn fetch_base(ctx: &Context, list: &PatchList, doing: &str) -> Result<Base> {
    fetch_base_in(&ctx.repo, &ctx.upstream_remote()?, list, doing)
}

/// The explained stop of a pin upstream cannot provide and the repository lacks (FR-005).
fn cannot_provide(pin: &UpstreamPin, doing: &str) -> Error {
    let tag = pin.tag.as_ref().map(|t| format!(" ({t})")).unwrap_or_default();
    Error::explained(
        format!(
            "cannot {doing}: upstream cannot provide the pinned commit {}{tag}",
            pin.short()
        ),
        vec![
            "  nothing was changed; pin a commit upstream has: debaser pin <newer tag>".into(),
            "  or follow the upstream branch head again: debaser pin --clear".into(),
        ],
    )
}

/// The base of `list` as `repo` knows it, from `remote`, without fetching.
pub fn known_base_in(repo: &Path, remote: &str, list: &PatchList) -> KnownBase {
    let tracked = rev_parse(repo, &format!("refs/remotes/{remote}/{}", list.upstream.branch));
    match &list.upstream.pin {
        None => KnownBase {
            tip: tracked,
            tracked: None,
            pin: None,
        },
        Some(pin) => KnownBase {
            tip: has_commit(repo, &pin.commit).then(|| pin.commit.clone()),
            tracked,
            pin: Some(pin.clone()),
        },
    }
}

/// [`known_base_in`] in the context's checkout.
pub fn known_base(ctx: &Context, list: &PatchList) -> Result<KnownBase> {
    Ok(known_base_in(&ctx.repo, &ctx.upstream_remote()?, list))
}

/// How many upstream commits a patch at `commit` brings into a build on
/// `pin` that are newer than the pin (research R4): the commits between the
/// pin and where the patch meets the tracked branch.
pub fn newer_than_pin(repo: &Path, commit: &str, pin: &str, tracked: &str) -> usize {
    let out = git(repo, &["merge-base", commit, tracked]);
    if !out.success() {
        return 0;
    }
    let meet = out.stdout_text().trim().to_string();
    if meet.is_empty() || is_ancestor(repo, &meet, pin) {
        return 0;
    }
    crate::git::git::count(repo, &format!("{pin}..{meet}"))
}

/// The warning of a patch that brings `n` upstream commits newer than the pin.
pub fn newer_warning(patch: &str, n: usize) -> String {
    format!(
        "{patch} brings {n} upstream {} newer than the pin",
        if n == 1 { "commit" } else { "commits" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::{Upstream, create};
    use crate::git::git::tests::Repo;

    fn list(pin: Option<UpstreamPin>) -> PatchList {
        create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin,
        })
    }

    /// Commits `file` in `r`; the commit.
    fn commit(r: &Repo, file: &str, message: &str) -> String {
        r.write(file, message);
        r.run(&["add", file]);
        r.run(&["-c", "commit.gpgsign=false", "commit", "-q", "-m", message]);
        r.run(&["rev-parse", "HEAD"])
    }

    fn retag(r: &Repo, commit: &str) {
        r.run(&["-c", "tag.gpgsign=false", "tag", "-f", "-a", "-m", "v1", "v1", commit]);
    }

    /// An upstream with `tagged` (tagged `v1`) and `newer` on main, and a
    /// clone of it with remote `upstream`.
    fn setup() -> (Repo, Repo, String, String) {
        let up = Repo::new("base-up");
        let tagged = commit(&up, "a.txt", "tagged");
        retag(&up, &tagged);
        let newer = commit(&up, "b.txt", "newer");
        let clone = Repo::new("base-clone");
        clone.run(&["remote", "add", "upstream", &up.dir.display().to_string()]);
        (up, clone, tagged, newer)
    }

    #[test]
    fn an_unpinned_base_is_the_branch_tip() {
        let (_up, clone, _, newer) = setup();
        let base = fetch_base_in(&clone.dir, "upstream", &list(None), "build").unwrap();
        assert_eq!(
            base,
            Base {
                tip: newer.clone(),
                tracked: None,
                pin: None,
                warnings: vec![]
            }
        );
        assert_eq!(base.r#ref("upstream", "main"), "refs/remotes/upstream/main");
        assert_eq!(known_base_in(&clone.dir, "upstream", &list(None)).tip, Some(newer));
    }

    #[test]
    fn a_pinned_base_is_the_pin_and_warns_when_its_tag_moved() {
        let (up, clone, tagged, newer) = setup();
        let pin = UpstreamPin {
            commit: tagged.clone(),
            tag: Some("v1".into()),
        };
        let l = list(Some(pin.clone()));
        let known = known_base_in(&clone.dir, "upstream", &l);
        assert_eq!(known.tip, None);
        let base = fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        assert_eq!(base.tip, tagged);
        assert_eq!(base.tracked.as_deref(), Some(newer.as_str()));
        assert_eq!(base.warnings, Vec::<String>::new());
        assert_eq!(base.r#ref("upstream", "main"), UPSTREAM_PIN);
        assert_eq!(rev_parse(&clone.dir, UPSTREAM_PIN).as_deref(), Some(tagged.as_str()));
        let known = known_base_in(&clone.dir, "upstream", &l);
        assert_eq!(known.tip.as_deref(), Some(tagged.as_str()));
        assert_eq!(known.tracked.as_deref(), Some(newer.as_str()));
        retag(&up, &newer);
        let moved = fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        assert_eq!(moved.tip, tagged);
        assert_eq!(
            moved.warnings,
            vec![format!(
                "the tag v1 moved: pinned {}, now {}; building the pinned commit",
                &tagged[..7],
                &newer[..7]
            )]
        );
    }

    #[test]
    fn an_unreachable_pin_builds_from_a_local_copy_or_stops_explained() {
        let (_up, clone, tagged, _) = setup();
        let l = list(Some(UpstreamPin {
            commit: tagged.clone(),
            tag: None,
        }));
        fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        clone.run(&["remote", "set-url", "upstream", "/nonexistent/repo.git"]);
        let offline = fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        assert_eq!(offline.tip, tagged);
        assert_eq!(
            offline.warnings,
            vec![format!(
                "upstream unreachable; building the pinned commit {} found locally",
                &tagged[..7]
            )]
        );
        let missing = list(Some(UpstreamPin {
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            tag: Some("v0".into()),
        }));
        let e = fetch_base_in(&clone.dir, "upstream", &missing, "build").unwrap_err();
        assert_eq!(
            e.to_string(),
            "cannot build: upstream cannot provide the pinned commit 0123456 (v0)"
        );
        assert!(e.lines().iter().any(|l| l.contains("debaser pin --clear")));
    }

    #[test]
    fn newer_commits_count_what_a_patch_brings_past_the_pin() {
        let (_up, clone, tagged, newer) = setup();
        fetch_base_in(&clone.dir, "upstream", &list(None), "build").unwrap();
        clone.run(&["checkout", "-q", "-b", "patch", &newer]);
        let patch = commit(&clone, "p.txt", "patch");
        assert_eq!(newer_than_pin(&clone.dir, &patch, &tagged, &newer), 1);
        assert_eq!(newer_than_pin(&clone.dir, &patch, &newer, &newer), 0);
        clone.run(&["checkout", "-q", "-b", "old", &tagged]);
        let old = commit(&clone, "o.txt", "old");
        assert_eq!(newer_than_pin(&clone.dir, &old, &tagged, &newer), 0);
        assert_eq!(
            newer_warning("acme/widget#1", 1),
            "acme/widget#1 brings 1 upstream commit newer than the pin"
        );
        assert_eq!(
            newer_warning("mine", 2),
            "mine brings 2 upstream commits newer than the pin"
        );
    }
}
