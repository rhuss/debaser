//! What debaser last saw of the published branch (FR-019), for `status`:
//! `<data dir>/published.json` names the target and the head it found there
//! (`null` when the branch did not exist), and the ref
//! `refs/debaser/published_head` keeps that head's commit in the repository.
//!
//! The head is read where the publish remote pushes to, which a plain `git
//! fetch` of `refs/remotes/<remote>/<branch>` does not do when the remote
//! fetches from elsewhere, and a remote-tracking ref cannot tell a branch
//! that does not exist from one never fetched. Both are written only with a
//! publish target: by a fetch of the published branch and by a publish.
//!
//! `status --fetch` takes no lock, so it can fetch next to a publish. A fetch
//! records what it found only when the refs still hold what they held before
//! it began (one compare-and-swap transaction), and the file is written only
//! after the refs: a record written meanwhile, newer than the fetch, stays.
//! The ref is read first, so a file written late by an older fetch cannot
//! hide a newer ref either.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::core::json::write_json_atomic;
use crate::core::patchlist::PublishTarget;
use crate::core::paths::Paths;
use crate::git::git::rev_parse;
use crate::git::refs::{self, Old, RefUpdate, ZERO, update_refs};

/// The record in `published.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observed {
    pub remote: String,
    pub branch: String,
    /// The published head, or `None` when the branch did not exist.
    pub head: Option<String>,
}

/// What debaser last saw of `target`'s branch: `None` when it never looked
/// (or looked at another target), `Some(None)` when the branch did not
/// exist, `Some(Some(head))` when it was at `head`. The head is the ref's
/// when it exists (it is never older than the file), else the file's, whose
/// commit may then be gone from the repository.
pub fn read(dir: &Path, repo: &Path, target: &PublishTarget) -> Option<Option<String>> {
    let text = std::fs::read_to_string(Paths::new(dir).published()).ok()?;
    let seen: Observed = serde_json::from_str(&text).ok()?;
    if seen.remote != target.remote() || seen.branch != target.branch {
        return None;
    }
    Some(rev_parse(repo, &refs::published_head()).or(seen.head))
}

/// The refs a record moves: `refs/debaser/published_head`, and the
/// remote-tracking ref when it follows the same repository, each with the
/// value it must hold for the record to be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refs(Vec<(String, Old)>);

impl Refs {
    /// The refs as they are now, before a fetch: its record replaces only
    /// these values, never one written while it fetched.
    pub fn as_now(repo: &Path, tracking: Option<String>) -> Refs {
        Refs(
            Self::names(tracking)
                .map(|name| {
                    let old = rev_parse(repo, &name).map_or(Old::Absent, Old::Is);
                    (name, old)
                })
                .collect(),
        )
    }

    /// The refs whatever they hold: a publish just pushed what it records.
    pub fn any(tracking: Option<String>) -> Refs {
        Refs(Self::names(tracking).map(|name| (name, Old::Any)).collect())
    }

    fn names(tracking: Option<String>) -> impl Iterator<Item = String> {
        std::iter::once(refs::published_head()).chain(tracking)
    }
}

/// Records that `target`'s branch is at `head` (`None`: does not exist):
/// moves `refs` to it (deletes them) in one transaction, then writes
/// `published.json`. The ref keeps the commit, which the caller fetched or
/// pushed. When a ref no longer holds the value `refs` requires, nothing is
/// written and `status` shows the newer record. Best effort: what cannot be
/// written leaves `status` with the previous record. Whether it recorded.
pub fn record(dir: &Path, repo: &Path, target: &PublishTarget, head: Option<&str>, refs: &Refs) -> bool {
    let updates: Vec<RefUpdate> = refs
        .0
        .iter()
        .map(|(name, old)| RefUpdate {
            name: name.clone(),
            value: head.unwrap_or(ZERO).to_string(),
            old: old.clone(),
        })
        .collect();
    if !update_refs(repo, &updates) {
        return false;
    }
    let seen = Observed {
        remote: target.remote().to_string(),
        branch: target.branch.clone(),
        head: head.map(String::from),
    };
    let _ = std::fs::create_dir_all(dir);
    write_json_atomic(&Paths::new(dir).published(), &seen).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    fn target(remote: &str, branch: &str) -> PublishTarget {
        PublishTarget {
            remote: Some(remote.into()),
            branch: branch.into(),
        }
    }

    #[test]
    fn a_seen_head_or_absence_reads_back_for_its_own_target_only() {
        let r = Repo::new("observed");
        r.run(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let one = r.run(&["rev-parse", "HEAD"]);
        let dir = r.dir.join(".git/debaser");
        let t = target("downstream", "main");
        let none = || Refs::any(None);
        assert_eq!(read(&dir, &r.dir, &t), None);
        assert!(record(&dir, &r.dir, &t, None, &none()));
        assert_eq!(read(&dir, &r.dir, &t), Some(None));
        assert_eq!(rev_parse(&r.dir, &refs::published_head()), None);
        assert!(record(&dir, &r.dir, &t, Some(&one), &none()));
        assert_eq!(read(&dir, &r.dir, &t), Some(Some(one.clone())));
        assert_eq!(rev_parse(&r.dir, &refs::published_head()), Some(one.clone()));
        // Another target was never looked at.
        assert_eq!(read(&dir, &r.dir, &target("downstream", "release")), None);
        assert_eq!(read(&dir, &r.dir, &target("other", "main")), None);
        // A recorded head whose ref and commit are gone still reads as recorded.
        let gone = Observed {
            remote: "downstream".into(),
            branch: "main".into(),
            head: Some("0".repeat(40)),
        };
        write_json_atomic(&Paths::new(&dir).published(), &gone).unwrap();
        r.run(&["update-ref", "-d", &refs::published_head()]);
        assert_eq!(read(&dir, &r.dir, &t), Some(Some("0".repeat(40))));
    }

    /// A `status --fetch` (no lock) next to a publish: what it fetched before
    /// the publish's push is older than the publish's record and never replaces it.
    #[test]
    fn a_fetch_records_only_over_what_it_found_before_it_began() {
        let r = Repo::new("observed-cas");
        r.run(&["commit", "-q", "--allow-empty", "-m", "old"]);
        let old = r.run(&["rev-parse", "HEAD"]);
        r.run(&["commit", "-q", "--allow-empty", "-m", "published"]);
        let new = r.run(&["rev-parse", "HEAD"]);
        let dir = r.dir.join(".git/debaser");
        let t = target("downstream", "main");
        let tracking = || Some("refs/remotes/downstream/main".to_string());
        assert!(record(&dir, &r.dir, &t, Some(&old), &Refs::any(tracking())));
        // The fetch begins; a publish pushes and records meanwhile.
        let before = Refs::as_now(&r.dir, tracking());
        assert!(record(&dir, &r.dir, &t, Some(&new), &Refs::any(tracking())));
        // What the fetch found, the old head or no branch, is not recorded.
        assert!(!record(&dir, &r.dir, &t, Some(&old), &before));
        assert!(!record(&dir, &r.dir, &t, None, &before));
        assert_eq!(read(&dir, &r.dir, &t), Some(Some(new.clone())));
        assert_eq!(r.run(&["rev-parse", "refs/remotes/downstream/main"]), new);
        // A tracking ref moved meanwhile (a fetch by hand) stops the record as well.
        let before = Refs::as_now(&r.dir, tracking());
        r.run(&["update-ref", "refs/remotes/downstream/main", &old]);
        assert!(!record(&dir, &r.dir, &t, None, &before));
        assert_eq!(read(&dir, &r.dir, &t), Some(Some(new.clone())));
        // Nothing moved: the fetch records, absence included.
        let before = Refs::as_now(&r.dir, tracking());
        assert!(record(&dir, &r.dir, &t, None, &before));
        assert_eq!(read(&dir, &r.dir, &t), Some(None));
        assert_eq!(rev_parse(&r.dir, "refs/remotes/downstream/main"), None);
        let before = Refs::as_now(&r.dir, None);
        assert!(record(&dir, &r.dir, &t, Some(&old), &before));
        assert_eq!(read(&dir, &r.dir, &t), Some(Some(old.clone())));
        // A file an older fetch wrote late does not hide the newer ref.
        assert!(record(&dir, &r.dir, &t, Some(&new), &Refs::any(None)));
        let late = Observed {
            remote: "downstream".into(),
            branch: "main".into(),
            head: None,
        };
        write_json_atomic(&Paths::new(&dir).published(), &late).unwrap();
        assert_eq!(read(&dir, &r.dir, &t), Some(Some(new)));
    }
}
