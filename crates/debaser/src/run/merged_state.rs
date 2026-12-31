//! The skip and note decisions of the plain `move --propose` (spec 010, plan
//! "Design Notes"): pure, so the rules unit-test without git or `gh`. The
//! inputs are gathered in [`super::propose`]. The merged-by-state rule and
//! its note text are shared with `--fetch` (`super::fetch`), so both paths
//! skip and explain the same way on the same fetched state (FR-010); the
//! merged-after-the-pin predicate (spec 014, FR-008) is shared with
//! `--fetch` and `status` alike.

use std::path::Path;

use crate::git::git::is_ancestor;
use crate::github::gh::PrState;

/// `build`'s merged-by-state rule, first half (FR-002): `gh` says the PR is
/// MERGED on the upstream repository (compared case-insensitively, as
/// everywhere else). A PR merged on another repository is merged there, not
/// upstream.
pub fn merged_on_upstream(state: PrState, repo: &str, upstream_repo: &str) -> bool {
    repo.eq_ignore_ascii_case(upstream_repo) && state == PrState::Merged
}

/// `build`'s merged-by-state rule, second half (FR-002): the merge commit is
/// contained in the fetched upstream tip. False when there is no merge commit
/// or when it is missing from the local repository.
pub fn merge_commit_in(repo: &Path, merge_commit: Option<&str>, upstream_tip: &str) -> bool {
    merge_commit.is_some_and(|m| is_ancestor(repo, m, upstream_tip))
}

/// Whether a patch merged on upstream is merged *after the pin* (FR-008):
/// the commit upstream got for it (the PR's merge commit when `gh` reported
/// one, else the patch's own commit) is in the tracked branch tip
/// `tracked`, and the pin `pin` does not contain it. `status` and the
/// build's skip detail read the same rule, so both label it alike.
pub fn merged_after_pin(repo: &Path, merged_as: Option<&str>, pin: &str, tracked: &str) -> bool {
    merged_as.is_some_and(|c| is_ancestor(repo, c, tracked) && !is_ancestor(repo, c, pin))
}

/// The note `--fetch` prints for a PR merged on GitHub but not into the
/// fetched branch; the plain path prints the same line on stderr (spec 010,
/// Edge Cases), so both paths explain the test-merge alike.
pub fn merged_not_into(branch: &str) -> String {
    format!("the PR is merged, but not into the fetched {branch}; merging it")
}

/// What a plain `move --propose` knows about one patch's PR lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// `gh` answered this PR.
    Answered,
    /// This PR could not be read; `gh` stays usable.
    Missing,
    /// `gh` was (or became) unusable, with the reason for the note.
    Unavailable(String),
    /// Not asked: `gh` was already unavailable.
    Skipped,
    /// Not looked up by design (not an unpinned PR on the upstream repository).
    NotAsked,
}

/// One patch's inputs to the skip and note decisions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchInput {
    /// `display(&p.source)`, e.g. `acme/widget#12`; named in notes.
    pub display: String,
    /// An unpinned PR on the upstream repository: the patches that are looked up.
    pub upstream_pr: bool,
    /// The patch has a pin.
    pub pinned: bool,
    /// The patch's commit (its pin for a pinned patch) is contained in the last fetched upstream.
    pub contained: bool,
    /// The newest build report marked the patch `skipped-merged`.
    pub report_merged: bool,
    /// What the PR lookup told.
    pub lookup: Lookup,
    /// An answered PR is merged on GitHub and its merge commit is contained in
    /// the last fetched upstream (FR-002's rule).
    pub merge_commit_contained: bool,
}

/// Whether the plain `move --propose` skips a patch (FR-002 to FR-005):
/// containment always skips; an answered PR is decided by the merged rule
/// alone (the report mark is not used); everything else keeps today's plain
/// rule, the newest build report's mark for an unpinned patch.
pub fn decide_skip(p: &PatchInput) -> bool {
    if p.contained {
        return true;
    }
    match p.lookup {
        Lookup::Answered => p.merge_commit_contained,
        _ => !p.pinned && p.report_merged,
    }
}

/// The one note line of a plain `move --propose` (FR-006), or `None`. A PR
/// fell back when it is an `upstream_pr` whose lookup did not answer. An
/// `Unavailable` wins over single-PR failures; unreadable PRs are named in
/// list order.
pub fn note_for(inputs: &[PatchInput]) -> Option<String> {
    let reason = inputs.iter().find_map(|p| match &p.lookup {
        Lookup::Unavailable(reason) => Some(reason.clone()),
        _ => None,
    });
    let fell_back = |p: &PatchInput| p.upstream_pr && !matches!(p.lookup, Lookup::Answered);
    if let Some(reason) = reason
        && inputs.iter().any(fell_back)
    {
        return Some(format!(
            "note: PR states unavailable ({reason}); a PR squash-merged since the last build may be test-merged"
        ));
    }
    let unreadable: Vec<&str> = inputs
        .iter()
        .filter(|p| p.upstream_pr && p.lookup == Lookup::Missing)
        .map(|p| p.display.as_str())
        .collect();
    if !unreadable.is_empty() {
        return Some(format!(
            "note: PR state unavailable for {}; using the last build report",
            unreadable.join(", ")
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(display: &str) -> PatchInput {
        PatchInput {
            display: display.into(),
            upstream_pr: true,
            pinned: false,
            contained: false,
            report_merged: false,
            lookup: Lookup::NotAsked,
            merge_commit_contained: false,
        }
    }

    #[test]
    fn containment_skips_whatever_the_lookup_says() {
        for lookup in [
            Lookup::Answered,
            Lookup::Missing,
            Lookup::Unavailable("gh: not logged in".into()),
            Lookup::Skipped,
            Lookup::NotAsked,
        ] {
            let mut p = input("acme/widget#12");
            p.contained = true;
            p.lookup = lookup.clone();
            assert!(decide_skip(&p), "{lookup:?}");
        }
    }

    #[test]
    fn an_answered_pr_is_decided_by_the_merged_rule_alone() {
        let mut p = input("acme/widget#12");
        p.lookup = Lookup::Answered;
        p.merge_commit_contained = true;
        p.report_merged = false;
        assert!(decide_skip(&p));
        // The rule, not the report mark, decides for an answered PR.
        p.merge_commit_contained = false;
        p.report_merged = true;
        assert!(!decide_skip(&p));
    }

    #[test]
    fn unanswered_prs_keep_todays_plain_rule() {
        for lookup in [
            Lookup::Missing,
            Lookup::Unavailable("gh failed".into()),
            Lookup::Skipped,
        ] {
            let mut p = input("acme/widget#12");
            p.lookup = lookup.clone();
            p.report_merged = true;
            assert!(decide_skip(&p), "{lookup:?}");
            p.report_merged = false;
            assert!(!decide_skip(&p), "{lookup:?}");
        }
        let mut p = input("acme/widget#12");
        p.report_merged = true;
        assert!(decide_skip(&p), "not looked up: the report marks it");
    }

    #[test]
    fn a_pinned_pr_or_a_branch_skips_only_by_containment_or_its_own_rule() {
        let mut pinned = input("acme/widget#12");
        pinned.upstream_pr = false;
        pinned.pinned = true;
        pinned.lookup = Lookup::NotAsked;
        pinned.report_merged = true;
        assert!(!decide_skip(&pinned), "a merged mark never skips a pinned patch");
        // A branch is decided by containment alone: build reports mark only
        // PRs `skipped-merged`, so its `report_merged` is always false.
        let mut branch = input("mine");
        branch.upstream_pr = false;
        assert!(!decide_skip(&branch));
        branch.contained = true;
        assert!(decide_skip(&branch));
    }

    #[test]
    fn the_note_names_the_reason_or_the_unreadable_prs() {
        let mut asked = input("acme/widget#12");
        asked.lookup = Lookup::Missing;
        let mut later = input("acme/widget#15");
        later.lookup = Lookup::Missing;
        assert_eq!(
            note_for(&[asked.clone(), later.clone()]),
            Some("note: PR state unavailable for acme/widget#12, acme/widget#15; using the last build report".into())
        );
        let mut offline = input("acme/widget#18");
        offline.lookup = Lookup::Unavailable("gh: not logged in".into());
        // An unavailable gh wins over the earlier single-PR failures: one line.
        assert_eq!(
            note_for(&[asked, later, offline]),
            Some("note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged".into())
        );
        // Answered PRs, branches and skipped-tail PRs alone give no note.
        let mut answered = input("acme/widget#12");
        answered.lookup = Lookup::Answered;
        let mut skipped_tail = input("acme/widget#20");
        skipped_tail.lookup = Lookup::Skipped;
        assert_eq!(note_for(&[answered, skipped_tail, input("mine")]), None);
        // No unavailable reason set (only single-PR failures, gh stayed usable).
        let mut unreadable = input("acme/widget#12");
        unreadable.lookup = Lookup::Missing;
        assert_eq!(
            note_for(&[unreadable]),
            Some("note: PR state unavailable for acme/widget#12; using the last build report".into())
        );
    }

    #[test]
    fn an_unavailable_gh_without_a_fallback_pr_gives_no_note() {
        let mut other_repo = input("other/tool#5");
        other_repo.upstream_pr = false;
        other_repo.lookup = Lookup::Unavailable("gh failed".into());
        assert_eq!(note_for(&[other_repo]), None, "nothing fell back");
    }
}
