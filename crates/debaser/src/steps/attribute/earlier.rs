//! Trying what an earlier attribution of the same run found before the search
//! (issue #29): two steps that fail in one build often have the same cause.
//!
//! Only the merge a test came in with is taken from it, and only when runs of
//! this failure show it. What follows from that merge is worked out as after a
//! search, so the result is the one the search leads to.

use super::{Counting, Merged, Search, clash_groups};
use crate::core::errors::Result;
use crate::core::runstate::{AttributionKind, RunState};
use crate::live::events::AttributePhase;
use crate::steps::isolated::Isolated;

/// The patches each earlier result of `run` names together, by their places in
/// `merged`, in order: one that is drift, or the members of a clash. The
/// results are those of its fixes and of the failure it stopped at. A failed
/// acceptance check names its own patch without an attribution.
fn groups(run: &RunState, merged: &[Merged]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let fixes = run.fixes.iter().filter(|fix| fix.acceptance.is_none());
    let stopped = run.stop_failure.iter().filter(|stop| stop.acceptance.is_none());
    let earlier = fixes
        .filter_map(|fix| fix.attribution.as_ref())
        .chain(stopped.map(|stop| &stop.attribution));
    for found in earlier {
        let drift = found.iter().filter(|a| a.kind == AttributionKind::BuildDrift);
        let named = drift
            .map(|a| vec![a.patch.clone()])
            .chain(clash_groups(found).into_iter().map(|clash| clash.members));
        for names in named {
            let places: Vec<usize> = (0..merged.len())
                .filter(|i| names.contains(&merged[*i].display))
                .collect();
            if places.len() == names.len() && !groups.contains(&places) {
                groups.push(places);
            }
        }
    }
    groups
}

impl Search<'_> {
    /// For each counting test the merge it came in with, when that is the last
    /// one of a group an earlier attribution found: the test fails with the
    /// group on upstream and at that merge, and the step passes at the merge
    /// before. The group alone decides nothing: a patch merged before can keep
    /// it from failing by now, and one of its other patches can be to blame
    /// without the last.
    ///
    /// Only a test that failed at an earlier merge and passed again at the one
    /// before is found elsewhere by the walk, which takes the first failure.
    /// Whatever is less clear is left to the search: a merge before that fails
    /// in any way, a group that does not merge cleanly, or a clash with a patch
    /// that is no candidate this time.
    pub(super) fn try_earlier(&mut self, candidates: &[bool]) -> Result<Vec<Option<usize>>> {
        let tests = match &self.counting {
            Counting::Tests { tests, .. } => tests.len(),
            Counting::Step => 1,
        };
        let mut at = vec![None; tests];
        let merged = self.merged;
        for group in groups(self.run, merged) {
            let open: Vec<usize> = (0..tests).filter(|test| at[*test].is_none()).collect();
            let Some((&last, others)) = group.split_last() else {
                continue;
            };
            if open.is_empty() || !others.iter().all(|other| candidates[*other]) {
                continue;
            }
            let with_group = match others {
                [] => self.alone(&merged[last], &open)?,
                [other] => self.pair(&merged[last], &merged[*other], None, None, &open)?,
                // No pair of these failed before: only the merge can tell.
                _ => Some(open),
            }
            .unwrap_or_default();
            if with_group.is_empty() {
                continue;
            }
            let failing = self.at_known_merge(&merged[last], &with_group)?.unwrap_or_default();
            if failing.is_empty() || !self.passes_before(last)? {
                continue;
            }
            for test in failing {
                at[test] = Some(last);
            }
        }
        Ok(at)
    }

    /// Whether the step passes at the merge before the one at `last`; upstream does.
    fn passes_before(&mut self, last: usize) -> Result<bool> {
        let merged = self.merged;
        let Some(before) = last.checked_sub(1).map(|i| &merged[i]) else {
            return Ok(true);
        };
        self.at_known_merge(before, &[])?;
        let ran = self.known(&before.merge, &[]);
        Ok(ran.is_some_and(|ran| ran.outcome == Isolated::Passed))
    }

    fn at_known_merge(&mut self, m: &Merged, open: &[usize]) -> Result<Option<Vec<usize>>> {
        self.say_unless_known(
            &m.merge,
            &[],
            &format!("running {} at the merge of {}", self.step.name, m.display),
            self.trying(AttributePhase::Search, m, None),
        );
        self.at_merge(m, open)
    }
}
