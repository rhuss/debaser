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
/// `merged`, in order: one that is drift, or the members of a clash. A failed
/// acceptance check names its own patch without an attribution.
fn groups(run: &RunState, merged: &[Merged]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let earlier = run.fixes.iter().filter(|fix| fix.acceptance.is_none());
    for found in earlier.filter_map(|fix| fix.attribution.as_ref()) {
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
    /// group, and the step passes at the merge before, which also rules out
    /// that one of its other patches is to blame without the last.
    ///
    /// As the bisection does, this takes a test that passes at a merge as
    /// passing at the ones before it. Whatever is less clear is left to the
    /// search: a merge before that fails in any way, a group that does not
    /// merge cleanly, or a clash with a patch that is no candidate this time.
    pub(super) fn from_earlier(&mut self, candidates: &[bool]) -> Result<Vec<Option<usize>>> {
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
            let failing = match others {
                [] => self.alone(&merged[last], &open)?,
                [other] => self.pair(&merged[last], &merged[*other], None, None, &open)?,
                // No pair of these failed before, so the merge itself is tried.
                _ => self.at_known_merge(&merged[last], &open)?,
            }
            .unwrap_or_default();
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
