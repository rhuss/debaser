//! Where an own branch's own commits start under a pin (spec 014, research
//! R3): the cut point `git rebase --onto <pin> <cut> <branch>` replays from,
//! so no upstream commit between the pin and the branch's old base comes
//! along.

use std::path::Path;

use crate::git::git::{git, is_ancestor};

/// `git merge-base --all a b`: every best common ancestor, git's own pick
/// (what `git merge-base a b` prints) first; empty without shared history.
fn merge_bases(repo: &Path, a: &str, b: &str) -> Vec<String> {
    let out = git(repo, &["merge-base", "--all", a, b]);
    if !out.success() {
        return Vec::new();
    }
    out.stdout_text()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// `git merge-base a b`, or `None`.
fn merge_base(repo: &Path, a: &str, b: &str) -> Option<String> {
    merge_bases(repo, a, b).into_iter().next()
}

/// The branch's own base: the later of where `branch` meets the tracked
/// branch tip `tracked` and where it meets `pin` (whichever descends from the
/// other); where it meets `tracked` when the two are not comparable, and
/// `tracked` itself when it shares no history with either. A branch whose cut
/// point is the pin is up to date under the pin.
pub fn cut_point(repo: &Path, branch: &str, pin: &str, tracked: &str) -> String {
    let on_tracked = merge_base(repo, branch, tracked);
    let on_pin = merge_base(repo, branch, pin);
    match (on_tracked, on_pin) {
        (Some(t), Some(p)) => {
            if t != p && is_ancestor(repo, &t, &p) {
                p
            } else {
                t
            }
        }
        (Some(t), None) => t,
        (None, Some(p)) => p,
        // No shared history: never up to date, every commit is the branch's own.
        (None, None) => tracked.to_string(),
    }
}

/// Whether `branch` has more than one merge base with the tracked branch tip
/// `tracked` or with `pin` (criss-cross history): [`cut_point`] then picks
/// one of them, and an upstream commit newer than the pin can come along.
pub fn several_bases(repo: &Path, branch: &str, pin: &str, tracked: &str) -> bool {
    merge_bases(repo, branch, tracked).len() > 1 || merge_bases(repo, branch, pin).len() > 1
}

/// The warning of a branch with [`several_bases`].
pub fn several_bases_warning(branch: &str) -> String {
    format!(
        "{branch} has several merge bases with upstream; check that no upstream commit newer than the pin came along"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::git::tests::Repo;

    fn commit(r: &Repo, file: &str) -> String {
        r.write(file, file);
        r.run(&["add", file]);
        r.run(&["-c", "commit.gpgsign=false", "commit", "-q", "-m", file]);
        r.run(&["rev-parse", "HEAD"])
    }

    /// main: base - newer; a release line off base: release; returns the commits.
    fn history() -> (Repo, String, String, String) {
        let r = Repo::new("cut");
        let base = commit(&r, "base.txt");
        let newer = commit(&r, "newer.txt");
        r.run(&["checkout", "-q", "-b", "release", &base]);
        let release = commit(&r, "release.txt");
        (r, base, newer, release)
    }

    #[test]
    fn a_branch_on_the_pin_is_cut_at_the_pin() {
        let (r, base, newer, _) = history();
        r.run(&["checkout", "-q", "-b", "mine", &base]);
        commit(&r, "mine.txt");
        assert_eq!(cut_point(&r.dir, "mine", &base, &newer), base);
    }

    #[test]
    fn a_branch_on_a_newer_tip_is_cut_where_it_meets_the_tracked_branch() {
        let (r, base, newer, _) = history();
        r.run(&["checkout", "-q", "-b", "mine", &newer]);
        commit(&r, "mine.txt");
        assert_eq!(cut_point(&r.dir, "mine", &base, &newer), newer);
    }

    #[test]
    fn under_a_pin_off_the_tracked_branch_a_rebased_branch_is_cut_at_the_pin() {
        let (r, _, newer, release) = history();
        // On the newer tip: cut there, so the release commit is not replayed twice.
        r.run(&["checkout", "-q", "-b", "mine", &newer]);
        commit(&r, "mine.txt");
        assert_eq!(cut_point(&r.dir, "mine", &release, &newer), newer);
        // Once on the release pin: cut at the pin, so it is up to date.
        r.run(&["checkout", "-q", "-b", "done", &release]);
        commit(&r, "done.txt");
        assert_eq!(cut_point(&r.dir, "done", &release, &newer), release);
    }

    #[test]
    fn a_branch_on_an_older_release_is_cut_at_its_own_base() {
        let (r, _, newer, release) = history();
        r.run(&["checkout", "-q", "-b", "mine", &release]);
        commit(&r, "mine.txt");
        r.run(&["checkout", "-q", "release"]);
        let later = commit(&r, "later.txt");
        assert_eq!(cut_point(&r.dir, "mine", &later, &newer), release);
    }

    #[test]
    fn incomparable_merge_bases_cut_where_the_branch_meets_the_tracked_branch() {
        let (r, base, newer, release) = history();
        // A branch that merged both the newer tip and the release line.
        r.run(&["checkout", "-q", "-b", "mine", &newer]);
        r.run(&["-c", "commit.gpgsign=false", "merge", "-q", "--no-edit", &release]);
        commit(&r, "mine.txt");
        r.run(&["checkout", "-q", "-b", "other", &base]);
        let pin = commit(&r, "pin.txt");
        // merge-base(mine, newer) = newer, merge-base(mine, pin) = base: base is older.
        assert_eq!(cut_point(&r.dir, "mine", &pin, &newer), newer);
    }

    /// Criss-cross history: main merged a side line, and `mine`, started on
    /// the side line, merged main's commit before it; returns (base, main).
    fn criss_cross() -> (Repo, String, String) {
        let r = Repo::new("criss-cross");
        let base = commit(&r, "base.txt");
        let up = commit(&r, "up.txt");
        r.run(&["checkout", "-q", "-b", "side", &base]);
        let side = commit(&r, "side.txt");
        r.run(&["checkout", "-q", "-b", "mine", &side]);
        r.run(&["-c", "commit.gpgsign=false", "merge", "-q", "--no-edit", &up]);
        commit(&r, "mine.txt");
        r.run(&["checkout", "-q", "-b", "tracked", &up]);
        r.run(&["-c", "commit.gpgsign=false", "merge", "-q", "--no-edit", &side]);
        let tracked = r.run(&["rev-parse", "HEAD"]);
        (r, base, tracked)
    }

    #[test]
    fn criss_cross_history_has_several_merge_bases_and_keeps_its_cut_point() {
        let (r, base, tracked) = criss_cross();
        assert!(several_bases(&r.dir, "mine", &base, &tracked));
        // The cut stays git's own pick of the merge bases.
        let first = r.run(&["merge-base", "mine", &tracked]);
        assert_eq!(cut_point(&r.dir, "mine", &base, &tracked), first);
        assert_eq!(
            several_bases_warning("mine"),
            "mine has several merge bases with upstream; check that no upstream commit newer than the pin came along"
        );
    }

    #[test]
    fn a_branch_with_one_merge_base_has_no_warning() {
        let (r, base, newer, release) = history();
        r.run(&["checkout", "-q", "-b", "mine", &base]);
        commit(&r, "mine.txt");
        assert!(!several_bases(&r.dir, "mine", &release, &newer));
        let (r, base, tracked) = criss_cross();
        r.run(&["checkout", "-q", "-b", "plain", &tracked]);
        commit(&r, "plain.txt");
        assert!(!several_bases(&r.dir, "plain", &base, &tracked));
    }
}
