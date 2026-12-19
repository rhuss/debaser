//! What a publish would drop or change (FR-012; contracts/cli.md "Output
//! lines"): the commits on the published branch debaser did not publish, and
//! what the build changes relative to the published head. `status` counts the
//! foreign commits too (FR-019).

use std::path::Path;

use crate::core::patchlist::{PatchList, PublishTarget};
use crate::core::text::visible;
use crate::git::git::{count, name_status, newest};
use crate::publish::marker::{is_own_publish, last_own};
use crate::run::common::short;

/// How many commits, and how many paths of each kind, are listed.
pub const SHOWN: usize = 20;

/// The commits on `head` debaser did not publish, as a range: those after
/// this list's newest publish on `head`'s first-parent history (that publish
/// too); without one, those `base` (the build, or the upstream tip before
/// building) does not contain.
fn foreign_range(repo: &Path, head: &str, base: &str, list: &PatchList) -> (Option<String>, String) {
    let last = last_own(repo, head, list);
    let range = match &last {
        Some(last) => format!("{last}..{head}"),
        None => format!("{base}..{head}"),
    };
    (last, range)
}

/// How many commits on the published head `head` debaser did not publish, as
/// [`ForeignSummary::of`] counts them but without listing them: 0 when `head`
/// is a publish of this list.
pub fn foreign_count(repo: &Path, head: &str, base: &str, list: &PatchList) -> usize {
    if is_own_publish(repo, head, list) {
        return 0;
    }
    count(repo, &foreign_range(repo, head, base, list).1)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The commits on the published branch that debaser did not publish (Key
/// Entities "Foreign commits").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignSummary {
    /// The published head.
    pub head: String,
    /// The newest publish of this patch list on the head's first-parent history.
    pub last: Option<String>,
    /// How many commits debaser did not publish.
    pub count: usize,
    /// The newest of them (up to [`SHOWN`]) as `(short commit, subject)`.
    pub newest: Vec<(String, String)>,
    /// What the commits are counted against when debaser never published
    /// there: `upstream` before a build, `the build` after one.
    pub against: String,
}

impl ForeignSummary {
    /// The commits after this list's newest publish on `head`'s first-parent
    /// history; without one, the commits of `head` that `base` (the build, or
    /// the upstream tip before building) does not contain.
    pub fn of(repo: &Path, head: &str, base: &str, list: &PatchList) -> ForeignSummary {
        let (last, range) = foreign_range(repo, head, base, list);
        ForeignSummary {
            head: head.to_string(),
            count: count(repo, &range),
            newest: newest(repo, &range, SHOWN),
            last,
            against: "upstream".into(),
        }
    }

    /// The same, counted against what `against` names.
    pub fn against(mut self, against: &str) -> ForeignSummary {
        self.against = against.to_string();
        self
    }

    /// The lines that show them: what they are, then the newest 20 and how many more.
    pub fn lines(&self, target: &PublishTarget) -> Vec<String> {
        let shown = target.display();
        let first = match (&self.last, self.count) {
            (Some(_), n) => format!(
                "{shown} has {} debaser did not publish:",
                plural(n, "commit", "commits")
            ),
            (None, 0) => {
                return vec![format!(
                    "debaser never published to {shown}; its head {} is not a debaser publish",
                    short(Some(&self.head))
                )];
            }
            (None, n) => format!(
                "debaser never published to {shown}; it has {} that {} does not contain:",
                plural(n, "commit", "commits"),
                self.against
            ),
        };
        let mut out = vec![first];
        // Subjects come from the remote: shown with their control characters made visible.
        out.extend(
            self.newest
                .iter()
                .map(|(sha, subject)| format!("  {sha} {}", visible(subject))),
        );
        if self.count > self.newest.len() {
            out.push(format!("  and {} more", self.count - self.newest.len()));
        }
        out
    }
}

/// What the build changes relative to the published head, by kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeSummary {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
}

impl ChangeSummary {
    /// `git diff --name-status --no-renames <head> <build>`: `A` added, `D`
    /// removed, anything else changed (a rename is a removal and an addition).
    pub fn of(repo: &Path, head: &str, build: &str) -> ChangeSummary {
        let mut s = ChangeSummary::default();
        for (status, path) in name_status(repo, head, build) {
            match status {
                'A' => s.added.push(path),
                'D' => s.removed.push(path),
                _ => s.changed.push(path),
            }
        }
        s
    }

    /// The counts, then up to 20 paths of each kind (removed first: what a
    /// takeover would drop) and how many more.
    pub fn lines(&self, target: &PublishTarget) -> Vec<String> {
        let mut out = vec![format!(
            "  the build changes {}: {} added, {} removed, {} changed",
            target.display(),
            plural(self.added.len(), "file", "files"),
            self.removed.len(),
            self.changed.len()
        )];
        for (kind, paths) in [
            ("removed", &self.removed),
            ("changed", &self.changed),
            ("added", &self.added),
        ] {
            out.extend(paths.iter().take(SHOWN).map(|p| format!("    {kind}: {}", visible(p))));
            if paths.len() > SHOWN {
                out.push(format!("    and {} more {kind}", paths.len() - SHOWN));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::{Upstream, create};
    use crate::git::git::tests::Repo;
    use crate::publish::marker::{BRANCH, BUILD, UPSTREAM};

    fn target() -> PublishTarget {
        PublishTarget {
            remote: Some("downstream".into()),
            branch: "main".into(),
        }
    }

    fn list() -> PatchList {
        create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        })
    }

    fn commit(r: &Repo, message: &str) -> String {
        r.run(&["commit", "-q", "--allow-empty", "-m", message]);
        r.run(&["rev-parse", "HEAD"])
    }

    #[test]
    fn foreign_commits_are_those_after_the_last_own_publish_listed_newest_first() {
        let r = Repo::new("summary-foreign");
        let base = commit(&r, "base");
        // An empty commit holds the tree of the build `base` it names.
        let own = commit(
            &r,
            &format!("debaser: publish\n\n{BUILD}: {base}\n{BRANCH}: debaser\n{UPSTREAM}: acme/widget\n"),
        );
        let mut made = Vec::new();
        for i in 1..=23 {
            made.push(commit(&r, &format!("hotfix {i}")));
        }
        let head = made.last().unwrap().clone();
        let s = ForeignSummary::of(&r.dir, &head, &base, &list());
        assert_eq!(s.count, 23);
        // Counted alone the same way, and none on an own publish.
        assert_eq!(foreign_count(&r.dir, &head, &base, &list()), 23);
        assert_eq!(foreign_count(&r.dir, &own, &base, &list()), 0);
        let lines = s.lines(&target());
        assert_eq!(lines[0], "downstream/main has 23 commits debaser did not publish:");
        assert_eq!(lines[1], format!("  {} hotfix 23", &head[..7]));
        assert_eq!(lines.len(), 1 + 20 + 1);
        assert_eq!(lines[21], "  and 3 more");
        // One commit, singular.
        let one = ForeignSummary::of(&r.dir, &made[0], &base, &list());
        assert_eq!(
            one.lines(&target())[0],
            "downstream/main has 1 commit debaser did not publish:"
        );
    }

    #[test]
    fn a_branch_debaser_never_published_to_counts_what_the_base_lacks() {
        let r = Repo::new("summary-never");
        let base = commit(&r, "upstream");
        let theirs = commit(&r, "their change");
        let s = ForeignSummary::of(&r.dir, &theirs, &base, &list());
        assert_eq!(s.last, None);
        assert_eq!(
            s.lines(&target()),
            [
                "debaser never published to downstream/main; it has 1 commit that upstream does not contain:"
                    .to_string(),
                format!("  {} their change", &theirs[..7]),
            ]
        );
        assert_eq!(
            s.clone().against("the build").lines(&target())[0],
            "debaser never published to downstream/main; it has 1 commit that the build does not contain:"
        );
        // Everything on it is contained: still not a debaser publish, so it needs consent.
        let none = ForeignSummary::of(&r.dir, &base, &theirs, &list());
        assert_eq!(none.count, 0);
        assert_eq!(foreign_count(&r.dir, &theirs, &base, &list()), 1);
        assert_eq!(
            none.lines(&target()),
            [format!(
                "debaser never published to downstream/main; its head {} is not a debaser publish",
                &base[..7]
            )]
        );
    }

    #[test]
    fn subjects_and_paths_from_the_remote_cannot_redraw_the_consent_list() {
        let foreign = ForeignSummary {
            head: "a".repeat(40),
            last: Some("b".repeat(40)),
            count: 1,
            newest: vec![("abc1234".into(), "fix\x1b[2K\rremoved nothing".into())],
            against: "upstream".into(),
        };
        assert_eq!(
            foreign.lines(&target())[1],
            "  abc1234 fix\\u001b[2K\\u000dremoved nothing"
        );
        let changes = ChangeSummary {
            removed: vec!["deploy\x1b]52;c;eA==\x07.yaml".into()],
            ..ChangeSummary::default()
        };
        assert_eq!(
            changes.lines(&target())[1],
            "    removed: deploy\\u001b]52;c;eA==\\u0007.yaml"
        );
    }

    #[test]
    fn the_change_summary_counts_each_kind_and_lists_up_to_20_paths_of_each() {
        let r = Repo::new("summary-changes");
        r.write("keep.txt", "k\n");
        r.write("gone.txt", "g\n");
        r.write("moved.txt", "a file long enough to be seen as a rename\n");
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "head"]);
        let head = r.run(&["rev-parse", "HEAD"]);
        r.write("keep.txt", "changed\n");
        r.run(&["rm", "-q", "gone.txt"]);
        r.run(&["mv", "moved.txt", "renamed.txt"]);
        for i in 0..22 {
            r.write(&format!("new{i:02}.txt"), "n\n");
        }
        r.run(&["add", "."]);
        r.run(&["commit", "-q", "-m", "build"]);
        let s = ChangeSummary::of(&r.dir, &head, "HEAD");
        assert_eq!((s.added.len(), s.removed.len(), s.changed.len()), (23, 2, 1));
        let lines = s.lines(&target());
        assert_eq!(
            lines[0],
            "  the build changes downstream/main: 23 files added, 2 removed, 1 changed"
        );
        assert_eq!(lines[1], "    removed: gone.txt");
        assert_eq!(lines[2], "    removed: moved.txt");
        assert_eq!(lines[3], "    changed: keep.txt");
        assert_eq!(lines.iter().filter(|l| l.starts_with("    added: ")).count(), 20);
        assert_eq!(lines.last().unwrap(), "    and 3 more added");
        let one = ChangeSummary {
            added: vec!["a".into()],
            ..ChangeSummary::default()
        };
        assert_eq!(
            one.lines(&target())[0],
            "  the build changes downstream/main: 1 file added, 0 removed, 0 changed"
        );
    }
}
