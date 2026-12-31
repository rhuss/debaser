//! The upstream base a run builds on (spec 014, research R2): the fetched tip
//! of `upstream.remote`/`upstream.branch`, or the pinned commit.
//!
//! Without a pin, [`fetch_base`] fetches the tracked branch exactly as every
//! run did before (no extra git process). With a pin it also fetches the
//! pinned commit into [`refs::UPSTREAM_PIN`] and the pin's tag into
//! [`refs::upstream_tag`], warns when the tag moved, goes ahead with a local
//! copy when upstream cannot be reached or has lost the tracked branch, and
//! stops, explained, when the commit is nowhere. [`known_base`] reads the
//! same without fetching.

use std::path::Path;

use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::patchlist::{PatchList, UpstreamPin};
use crate::git::git::{
    delete_ref, failure, fetch, fetch_remote, first_line, git, has_commit, is_ancestor, is_commit_object, rev_parse,
};
use crate::git::refs::{self, UPSTREAM_PIN};
use crate::git::upstream::{Provides, on_upstream};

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

/// Points `name` at `commit`; `Err` when the ref cannot be written (its
/// `.lock` exists, say), so the run stops instead of advertising a ref that
/// still names another commit or none at all.
fn set_ref(repo: &Path, name: &str, commit: &str) -> Result<()> {
    let out = git(repo, &["update-ref", name, commit]);
    if out.success() {
        return Ok(());
    }
    Err(Error::msg(format!(
        "cannot update {name}: {}",
        first_line(&failure(&out, "git update-ref"))
    )))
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
    // Whether the clone held the pinned commit before any fetch (research
    // R2): git does not ask a reachable upstream for a commit it already
    // has, so a commit only the clone has can be told from one just fetched.
    let local_before = has_commit(repo, &pin.commit);
    // The tracked branch for the newer-commit counts; under a pin an
    // unreachable upstream is not fatal while the pinned commit is local.
    let branch_fetch = fetch_remote(repo, remote, branch);
    let mut warnings = Vec::new();
    let lacks = fetch(repo, remote, &format!("+{}:{UPSTREAM_PIN}", pin.commit)).is_some();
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
    let mut moved = false;
    if let Some((_, now)) = &tag_now
        && *now != pin.commit
    {
        moved = true;
    }
    if lacks {
        if !has_commit(repo, &pin.commit) {
            return Err(cannot_provide(pin, doing));
        }
        set_ref(repo, UPSTREAM_PIN, &pin.commit)?;
    }
    // A pin names a commit object itself, never a tag or another object (a
    // pin from a shared file names any object).
    if !is_commit_object(repo, &pin.commit) {
        delete_ref(repo, UPSTREAM_PIN);
        return Err(cannot_provide(pin, doing));
    }
    // A failed branch fetch means an unreachable upstream only when the pin's
    // own fetch failed too, or the remote answers and serves no such branch:
    // a branch deleted while the remote stays reachable is gone, not
    // unreachable. git's own error text is localized, so ls-remote, whose
    // answer is ref data, classifies; its failure means the remote cannot be
    // asked at all.
    let (tracked, unreachable, gone) = match branch_fetch {
        Ok(tip) => (Some(tip), false, false),
        Err(_) => {
            let gone = !lacks && branch_gone(repo, remote, branch);
            (rev_parse(repo, &format!("refs/remotes/{remote}/{branch}")), !gone, gone)
        }
    };
    if unreachable {
        warnings.push(format!(
            "upstream unreachable; building the pinned commit {} found locally",
            pin.short()
        ));
    } else if gone {
        warnings.push(format!(
            "upstream has no {branch} branch anymore; building the pinned commit {} found locally",
            pin.short()
        ));
    }
    // Whether upstream provides the pinned commit (FR-005): fetched by its
    // id, brought or still held by its tag, or contained in the tracked
    // branch or a remote-tracking branch. git never asks a reachable upstream
    // for a commit the clone already has, so a commit that was local counts
    // only when something upstream serves vouches for it.
    let provided_remotely = (!local_before && !lacks)
        || tag_now
            .as_ref()
            .is_some_and(|(_, now)| is_ancestor(repo, &pin.commit, now))
        || tracked.as_deref().is_some_and(|t| is_ancestor(repo, &pin.commit, t))
        || on_remote_branch(repo, remote, &pin.commit);
    if !unreachable && !gone && !moved && !provided_remotely {
        // A tagless pin the clone already holds may be a commit upstream
        // still serves on a branch the clone does not track: locally that
        // reads exactly like a commit upstream never had. Ask upstream, as
        // `pin` did when it accepted the commit, so FR-005's warning fires
        // only when upstream answered and nothing it serves vouches for the
        // pin; a probe that could not ask says nothing here. A tagged pin
        // keeps the warning without a probe: its tag moved or is gone.
        let provided_upstream = if pin.tag.is_none() {
            on_upstream(repo, remote, &pin.commit)
        } else {
            Provides::No
        };
        if matches!(provided_upstream, Provides::No) {
            warnings.push(format!(
                "upstream cannot provide the pinned commit {}; building the copy found locally",
                pin.short()
            ));
        }
    }
    if let Some((tag, now)) = &tag_now
        && moved
    {
        warnings.push(format!(
            "the tag {} moved: pinned {}, now {}; building the pinned commit",
            crate::core::text::visible(tag),
            pin.short(),
            &now[..7]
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

/// Whether `remote` answers and serves no `branch` head: the
/// locale-independent way to tell a branch deleted upstream from a remote
/// that cannot be asked at all, whose fetch error text git translates.
fn branch_gone(repo: &Path, remote: &str, branch: &str) -> bool {
    let out = git(
        repo,
        &[
            "ls-remote",
            "--heads",
            "--end-of-options",
            remote,
            &format!("refs/heads/{branch}"),
        ],
    );
    out.success() && out.stdout_text().trim().is_empty()
}

/// [`fetch_base_in`] in the context's checkout from its upstream remote.
pub fn fetch_base(ctx: &Context, list: &PatchList, doing: &str) -> Result<Base> {
    fetch_base_in(&ctx.repo, &ctx.upstream_remote()?, list, doing)
}

/// The explained stop of a pin upstream cannot provide and the repository lacks (FR-005).
fn cannot_provide(pin: &UpstreamPin, doing: &str) -> Error {
    let tag = pin
        .tag
        .as_ref()
        .map(|t| format!(" ({})", crate::core::text::visible(t)))
        .unwrap_or_default();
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

    /// A pin ref that cannot be written stops the run instead of leaving the
    /// base advertised as the pin's ref while the ref names another commit
    /// or none at all.
    #[test]
    fn an_unwritable_pin_ref_stops_the_run() {
        let (_up, clone, tagged, newer) = setup();
        let at = |commit: String| list(Some(UpstreamPin { commit, tag: None }));
        // Both pinned commits are local; the ref sits at the first.
        fetch_base_in(&clone.dir, "upstream", &at(tagged.clone()), "build").unwrap();
        let lock = clone.dir.join(".git/refs/debaser/upstream_pin.lock");
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::write(&lock, b"").unwrap();
        // Moving the pin needs the ref moved, and its lock blocks that: the
        // run stops instead of advertising a ref that still names the old
        // pin.
        let e = fetch_base_in(&clone.dir, "upstream", &at(newer.clone()), "build").unwrap_err();
        assert!(
            e.to_string().starts_with("cannot update refs/debaser/upstream_pin: "),
            "{e}"
        );
        assert_eq!(rev_parse(&clone.dir, UPSTREAM_PIN).as_deref(), Some(tagged.as_str()));
    }

    /// A branch deleted upstream while the remote stays reachable is named
    /// gone, not unreachable (spec 014, FR-005's warning about the base).
    #[test]
    fn a_branch_deleted_upstream_is_named_gone_not_unreachable() {
        let (up, clone, tagged, newer) = setup();
        let l = list(Some(UpstreamPin {
            commit: tagged.clone(),
            tag: None,
        }));
        let base = fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        assert_eq!(base.warnings, Vec::<String>::new());
        up.run(&["branch", "-m", "main", "other"]);
        let gone = fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        assert_eq!(gone.tip, tagged);
        // The stale tracking ref still counts the newer commits.
        assert_eq!(gone.tracked.as_deref(), Some(newer.as_str()));
        assert_eq!(
            gone.warnings,
            vec![format!(
                "upstream has no main branch anymore; building the pinned commit {} found locally",
                &tagged[..7]
            )]
        );
    }

    /// The tagged-pin shortcut that answers without probing (base.rs: its tag
    /// moved or is gone) has a second half: the tag deleted upstream, its
    /// commit still local and off the tracked branch while the remote stays
    /// reachable, warns that upstream cannot provide it, never the
    /// unreachable wording and never silence.
    #[test]
    fn a_tag_deleted_upstream_warns_that_upstream_cannot_provide_the_pin() {
        let (up, clone, tagged, _) = setup();
        up.run(&["checkout", "-q", "-b", "rel", &tagged]);
        let release = commit(&up, "r.txt", "release");
        up.run(&["checkout", "-q", "main"]);
        up.run(&[
            "-c",
            "tag.gpgsign=false",
            "tag",
            "-a",
            "-m",
            "v1.0.1",
            "v1.0.1",
            &release,
        ]);
        let l = list(Some(UpstreamPin {
            commit: release.clone(),
            tag: Some("v1.0.1".into()),
        }));
        // The clone holds the commit, as `pin` left it, while the tag vouches.
        clone.run(&[
            "fetch",
            "-q",
            "upstream",
            &format!("+{release}:refs/debaser/upstream_pin_candidate"),
        ]);
        clone.run(&["update-ref", "-d", "refs/debaser/upstream_pin_candidate"]);
        let base = fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        assert_eq!(base.tip, release);
        assert_eq!(base.warnings, Vec::<String>::new());
        // Upstream deletes the tag and its branch; the commit stays local and
        // off the tracked branch.
        up.run(&["tag", "-d", "v1.0.1"]);
        up.run(&["branch", "-q", "-D", "rel"]);
        let warned = fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        assert_eq!(warned.tip, release);
        assert_eq!(
            warned.warnings,
            vec![format!(
                "upstream cannot provide the pinned commit {}; building the copy found locally",
                &release[..7]
            )]
        );
    }

    /// FR-005's warning, the reachable-upstream case: a pin of a commit
    /// upstream never had builds from the local copy and says so.
    #[test]
    fn a_pin_of_a_commit_upstream_never_had_warns_while_upstream_is_reachable() {
        let (_up, clone, tagged, _) = setup();
        fetch_base_in(&clone.dir, "upstream", &list(None), "build").unwrap();
        clone.run(&["checkout", "-q", "-b", "side", &tagged]);
        let side = commit(&clone, "s.txt", "side");
        let l = list(Some(UpstreamPin {
            commit: side.clone(),
            tag: None,
        }));
        let base = fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        assert_eq!(base.tip, side);
        assert_eq!(
            base.warnings,
            vec![format!(
                "upstream cannot provide the pinned commit {}; building the copy found locally",
                &side[..7]
            )]
        );
    }

    /// A tagless pin on an upstream branch the clone doesn't track is not
    /// lost: the probe against upstream's heads vouches for it, and the
    /// warning appears only once upstream really serves no branch holding it.
    #[test]
    fn a_tagless_pin_on_a_branch_upstream_still_serves_does_not_warn() {
        let (up, clone, tagged, _) = setup();
        up.run(&["checkout", "-q", "-b", "rel", &tagged]);
        let release = commit(&up, "r.txt", "release");
        up.run(&["checkout", "-q", "main"]);
        // The clone gains the commit the way `pin` fetched it, without a
        // tracking ref for the branch.
        clone.run(&[
            "fetch",
            "-q",
            "upstream",
            &format!("+{release}:refs/debaser/upstream_pin_candidate"),
        ]);
        clone.run(&["update-ref", "-d", "refs/debaser/upstream_pin_candidate"]);
        let l = list(Some(UpstreamPin {
            commit: release.clone(),
            tag: None,
        }));
        let base = fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        assert_eq!(base.tip, release);
        assert_eq!(base.warnings, Vec::<String>::new());
        // The probe ran, and its mirror left nothing behind.
        let listed = clone.run(&["for-each-ref", "--format=%(refname)", "refs/debaser/"]);
        assert!(
            !listed.contains("upstream_heads") && !listed.contains("upstream_tags"),
            "{listed}"
        );
        // Upstream drops the branch: nothing vouches for the pin anymore.
        up.run(&["branch", "-q", "-D", "rel"]);
        let lost = fetch_base_in(&clone.dir, "upstream", &l, "build").unwrap();
        assert_eq!(lost.tip, release);
        assert_eq!(
            lost.warnings,
            vec![format!(
                "upstream cannot provide the pinned commit {}; building the copy found locally",
                &release[..7]
            )]
        );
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
