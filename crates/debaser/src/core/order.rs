//! The patch list's order (spec 003; port of `src/core/order.ts`): naming a
//! live patch by position or source, placing and moving patches, and the
//! conflict-reducing proposal. Pure.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::core::errors::{Error, Result};
use crate::core::json::js_number_string;
use crate::core::patchlist::Patch;
use crate::plugins::sources::parse::{display, parse, same_source, source_key};

/// Where a patch goes: next to the patch at this 0-based index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    After(usize),
    Before(usize),
}

impl At {
    fn target(self) -> usize {
        match self {
            At::After(i) | At::Before(i) => i,
        }
    }
}

/// The 0-based index of the live patch `arg` names (FR-001, FR-002): a bare
/// number is a 1-based position, anything else a source as `remove` reads it.
pub fn resolve_ref(patches: &[Patch], arg: &str, upstream_repo: &str) -> Result<usize> {
    if !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_digit()) {
        // JavaScript's `Number(arg)`: digits beyond f64's precision round.
        let n: f64 = arg.parse().unwrap_or(f64::INFINITY);
        if n < 1.0 || n > patches.len() as f64 {
            let shown = js_number_string(n);
            return Err(Error::msg(if patches.is_empty() {
                format!("position {shown} is out of range: the list is empty")
            } else {
                format!("position {shown} is out of range 1..{}", patches.len())
            }));
        }
        return Ok(n as usize - 1);
    }
    let source = parse(arg, upstream_repo).map_err(|e| Error::msg(e.to_string()))?;
    patches
        .iter()
        .position(|p| same_source(&p.source, &source))
        .ok_or_else(|| Error::msg(format!("{} is not in the list", display(&source))))
}

/// `patches` with the one at `from` moved next to the one `at` names; the
/// place is taken after removing it, so moving down and up both land beside it.
pub fn place(patches: &[Patch], from: usize, at: At) -> Result<Vec<Patch>> {
    let target = at.target();
    if target == from {
        return Err(Error::Usage("a patch can't be moved relative to itself".into()));
    }
    let mut rest: Vec<Patch> = patches.to_vec();
    let moved = rest.remove(from);
    let i = target - usize::from(target > from);
    rest.insert(if matches!(at, At::After(_)) { i + 1 } else { i }, moved);
    Ok(rest)
}

/// `patches` with the one at `from` moved to the 0-based final index `to`.
pub fn move_to(patches: &[Patch], from: usize, to: usize) -> Vec<Patch> {
    let mut rest = patches.to_vec();
    let moved = rest.remove(from);
    rest.insert(to, moved);
    rest
}

/// `patches` with `patch` inserted next to the one `at` names.
pub fn insert_at(patches: &[Patch], patch: Patch, at: At) -> Vec<Patch> {
    let mut out = patches.to_vec();
    let target = at.target();
    out.insert(if matches!(at, At::After(_)) { target + 1 } else { target }, patch);
    out
}

/// Whether both lists hold the same sources in the same order.
pub fn same_order(a: &[Patch], b: &[Patch]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| source_key(&x.source) == source_key(&y.source))
}

/// Two patches tested on upstream in both orders (indices `a < b`, current).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairResult {
    pub a: usize,
    pub b: usize,
    /// `a` then `b` merges cleanly.
    pub ab: bool,
    /// `b` then `a` merges cleanly.
    pub ba: bool,
    pub files: Vec<String>,
}

/// A patch that takes part in the pair rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Participant {
    pub index: usize,
    pub own: bool,
    pub commit: String,
}

/// Why a patch keeps its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Merged into upstream.
    Skipped,
    /// Conflicting with upstream alone.
    Upstream,
}

/// A patch that keeps its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixed {
    pub index: usize,
    pub why: Why,
    pub files: Option<Vec<String>>,
}

/// `then` goes after `first`, by rule 1 (builds on) or rule 2 (own branch clashes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Constraint {
    pub first: usize,
    pub then: usize,
    pub rule: u8,
    pub files: Vec<String>,
}

/// Two patches that conflict in every order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavoidable {
    pub a: usize,
    pub b: usize,
    pub files: Vec<String>,
}

/// A patch that conflicts with upstream alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamConflict {
    pub index: usize,
    pub files: Vec<String>,
}

/// The conflicts of merging in the current and in the proposed order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub current: usize,
    pub proposed: usize,
}

/// A proposed order. [`propose`] leaves `counts` zero and `kept` false; [`settle`] fills them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub current: Vec<usize>,
    pub proposed: Vec<usize>,
    pub reasons: Vec<String>,
    pub unavoidable: Vec<Unavoidable>,
    pub upstream: Vec<UpstreamConflict>,
    pub skipped: Vec<usize>,
    pub counts: Counts,
    pub kept: bool,
}

/// The conflict-reducing order (FR-015): (1) a patch that merges cleanly only
/// after another goes after it, (2) an own branch goes after a patch it clashes
/// with either way, (3) everything else keeps its relative order. A stable
/// topological sort by current position; fixed patches keep their slots.
/// `names[i]` shows the patch at current index i.
pub fn propose(names: &[String], participants: &[Participant], fixed: &[Fixed], pairs: &[PairResult]) -> Proposal {
    let n = names.len();
    let own: BTreeMap<usize, bool> = participants.iter().map(|p| (p.index, p.own)).collect();
    let is_own = |i: usize| own.get(&i).copied().unwrap_or(false);
    let by_mover = |x: &Constraint, y: &Constraint| x.then.cmp(&y.then).then(x.first.cmp(&y.first));
    let mut builds: Vec<Constraint> = Vec::new();
    let mut clashes: Vec<Constraint> = Vec::new();
    for p in pairs {
        let c = |first, then, rule| Constraint {
            first,
            then,
            rule,
            files: p.files.clone(),
        };
        if p.ab != p.ba {
            builds.push(if p.ab { c(p.a, p.b, 1) } else { c(p.b, p.a, 1) });
        } else if !p.ab && own.get(&p.a) != own.get(&p.b) {
            clashes.push(if is_own(p.a) { c(p.b, p.a, 2) } else { c(p.a, p.b, 2) });
        }
    }
    builds.sort_by(by_mover);
    clashes.sort_by(by_mover);
    // Constraints in priority order; one that closes a cycle is dropped.
    let mut after: BTreeMap<usize, Vec<usize>> = participants.iter().map(|p| (p.index, Vec::new())).collect();
    let reaches = |after: &BTreeMap<usize, Vec<usize>>, from: usize, to: usize| {
        let mut seen = HashSet::new();
        let mut todo = vec![from];
        while let Some(at) = todo.pop() {
            if at == to {
                return true;
            }
            if !seen.insert(at) {
                continue;
            }
            todo.extend(after.get(&at).into_iter().flatten());
        }
        false
    };
    let mut accepted: Vec<Constraint> = Vec::new();
    let mut dropped: Vec<Constraint> = Vec::new();
    for c in builds.into_iter().chain(clashes) {
        if reaches(&after, c.then, c.first) {
            dropped.push(c);
        } else {
            after.entry(c.first).or_default().push(c.then);
            accepted.push(c);
        }
    }
    // Kahn's sort, always taking the ready patch that is first now.
    let mut waiting: BTreeMap<usize, usize> = participants.iter().map(|p| (p.index, 0)).collect();
    for c in &accepted {
        *waiting.entry(c.then).or_default() += 1;
    }
    let mut sorted: Vec<usize> = Vec::new();
    while let Some(next) = waiting.iter().find(|(_, count)| **count == 0).map(|(i, _)| *i) {
        waiting.remove(&next);
        sorted.push(next);
        for then in after.get(&next).into_iter().flatten() {
            if let Some(count) = waiting.get_mut(then) {
                *count -= 1;
            }
        }
    }
    let taking: BTreeSet<usize> = participants.iter().map(|p| p.index).collect();
    let current: Vec<usize> = (0..n).collect();
    let mut queue = sorted.into_iter();
    let proposed: Vec<usize> = current
        .iter()
        .map(|&i| {
            if taking.contains(&i) {
                queue.next().unwrap_or(i)
            } else {
                i
            }
        })
        .collect();
    let shown = |i: usize| format!("#{} {}", i + 1, names[i]);
    let direct: Vec<&Constraint> = accepted.iter().filter(|c| c.then < c.first).collect();
    let at: BTreeMap<usize, usize> = proposed
        .iter()
        .enumerate()
        .map(|(slot, &index)| (index, slot))
        .collect();
    // A patch can also move behind a later one only through a chain: it waits
    // for a patch it goes after, which itself went behind that later one.
    let chained = participants.iter().filter_map(|&Participant { index: x, .. }| {
        if direct.iter().any(|c| c.then == x) {
            return None;
        }
        let passed: Vec<usize> = participants
            .iter()
            .map(|p| p.index)
            .filter(|&y| y > x && at[&y] < at[&x])
            .collect();
        let waits: Vec<&Constraint> = accepted.iter().filter(|c| c.then == x).collect();
        if passed.is_empty() || waits.is_empty() {
            return None;
        }
        let y = passed.into_iter().reduce(|a, b| if at[&a] > at[&b] { a } else { b })?;
        let via = waits
            .into_iter()
            .reduce(|a, b| if at[&a.first] > at[&b.first] { a } else { b })?;
        Some(format!(
            "{} after {}: {} {} {}{}, which goes after {}",
            shown(x),
            shown(y),
            names[x],
            if via.rule == 1 {
                "builds on"
            } else {
                "is your branch and clashes with"
            },
            shown(via.first),
            if via.files.is_empty() {
                String::new()
            } else {
                format!(" in {}", via.files.join(", "))
            },
            names[y]
        ))
    });
    let mut reasons: Vec<String> = direct
        .iter()
        .map(|c| {
            if c.rule == 1 {
                format!(
                    "{} after {}: {} builds on {}{}",
                    shown(c.then),
                    shown(c.first),
                    names[c.then],
                    names[c.first],
                    if c.files.is_empty() {
                        String::new()
                    } else {
                        format!(" (merged before it, it conflicts in {})", c.files.join(", "))
                    }
                )
            } else {
                format!(
                    "{} after {}: both change {}; {} is your branch",
                    shown(c.then),
                    shown(c.first),
                    c.files.join(", "),
                    names[c.then]
                )
            }
        })
        .collect();
    reasons.extend(chained);
    let mut unavoidable: Vec<Unavoidable> = pairs
        .iter()
        .filter(|p| !p.ab && !p.ba)
        .map(|p| Unavoidable {
            a: p.a,
            b: p.b,
            files: p.files.clone(),
        })
        .chain(dropped.iter().filter(|c| c.rule == 1).map(|c| Unavoidable {
            a: c.first.min(c.then),
            b: c.first.max(c.then),
            files: c.files.clone(),
        }))
        .collect();
    unavoidable.sort_by(|x, y| x.a.cmp(&y.a).then(x.b.cmp(&y.b)));
    Proposal {
        current,
        proposed,
        reasons,
        unavoidable,
        upstream: fixed
            .iter()
            .filter(|f| f.why == Why::Upstream)
            .map(|f| UpstreamConflict {
                index: f.index,
                files: f.files.clone().unwrap_or_default(),
            })
            .collect(),
        skipped: fixed
            .iter()
            .filter(|f| f.why == Why::Skipped)
            .map(|f| f.index)
            .collect(),
        counts: Counts::default(),
        kept: false,
    }
}

/// The proposal with its verified conflict counts (FR-016): one that merges
/// with more conflicts than the current order is not proposed.
pub fn settle(p: Proposal, counts: Counts) -> Proposal {
    let kept = counts.proposed > counts.current;
    Proposal {
        proposed: if kept { p.current.clone() } else { p.proposed },
        reasons: if kept { Vec::new() } else { p.reasons },
        counts,
        kept,
        ..p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::patchlist::Source;

    const REPO: &str = "acme/widget";

    fn patch(source: Source) -> Patch {
        Patch {
            source,
            description: "d".into(),
            added: "2026-11-26".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        }
    }
    fn pr_in(number: u64, repo: &str) -> Patch {
        patch(Source::Pr {
            repo: repo.into(),
            number,
        })
    }
    fn pr(number: u64) -> Patch {
        pr_in(number, REPO)
    }
    fn own(name: &str) -> Patch {
        patch(Source::Branch { name: name.into() })
    }
    fn names(patches: &[Patch]) -> Vec<String> {
        patches.iter().map(|p| display(&p.source)).collect()
    }
    /// #12, my-branch, other/widget#7, other/widget:topic
    fn list() -> Vec<Patch> {
        vec![
            pr(12),
            own("my-branch"),
            pr_in(7, "other/widget"),
            patch(Source::ForkBranch {
                repo: Some("other/widget".into()),
                url: None,
                branch: "topic".into(),
            }),
        ]
    }
    fn refusal(r: Result<usize>) -> Error {
        r.expect_err("expected a refusal")
    }

    #[test]
    fn a_bare_number_is_a_1_based_position_in_the_live_list_outside_it_is_refused_with_the_range() {
        let list = list();
        assert_eq!(resolve_ref(&list, "1", REPO).unwrap(), 0);
        assert_eq!(resolve_ref(&list, "4", REPO).unwrap(), 3);
        for (arg, n) in [("0", 0), ("5", 5), ("12", 12), ("007", 7)] {
            let error = refusal(resolve_ref(&list, arg, REPO));
            assert!(matches!(error, Error::Explained { .. }));
            assert_eq!(error.to_string(), format!("position {n} is out of range 1..4"));
        }
        assert_eq!(
            refusal(resolve_ref(&list, "123456789012345678901234", REPO)).to_string(),
            "position 1.2345678901234569e+23 is out of range 1..4"
        );
        // An empty list has no position at all.
        let empty = refusal(resolve_ref(&[], "1", REPO));
        assert!(matches!(empty, Error::Explained { .. }));
        assert!(empty.to_string().contains("position 1 is out of range"));
    }

    #[test]
    fn anything_else_is_a_source_read_as_remove_reads_it() {
        let list = list();
        // `#12` is PR 12, never position 12.
        for (arg, index) in [
            ("#12", 0),
            ("acme/widget#12", 0),
            ("ACME/Widget#12", 0),
            ("https://github.com/acme/widget/pull/12", 0),
            ("my-branch", 1),
            ("other/widget#7", 2),
            ("https://github.com/other/widget/tree/topic", 3),
        ] {
            assert_eq!(resolve_ref(&list, arg, REPO).unwrap(), index, "{arg}");
        }
        for (arg, shown) in [("#13", "acme/widget#13"), ("nope", "nope"), ("-1", "-1")] {
            let error = refusal(resolve_ref(&list, arg, REPO));
            assert!(matches!(error, Error::Explained { .. }));
            assert_eq!(error.to_string(), format!("{shown} is not in the list"));
        }
    }

    #[test]
    fn a_source_that_is_only_retired_is_not_in_the_list() {
        // Retired patches are not in `patches`, so a reference to one finds nothing.
        assert_eq!(
            refusal(resolve_ref(&[pr(12)], "old-branch", REPO)).to_string(),
            "old-branch is not in the list"
        );
    }

    #[test]
    fn after_and_before_place_a_patch_next_to_the_reference_moving_down_and_up() {
        let list = list();
        let [a, b, c, d] = [&list[0], &list[1], &list[2], &list[3]].map(|p| p.clone());
        let order = |v: &[&Patch]| v.iter().map(|p| display(&p.source)).collect::<Vec<_>>();
        // Down: a after c.
        assert_eq!(names(&place(&list, 0, At::After(2)).unwrap()), order(&[&b, &c, &a, &d]));
        assert_eq!(
            names(&place(&list, 0, At::Before(2)).unwrap()),
            order(&[&b, &a, &c, &d])
        );
        // Up: d after a, d before a.
        assert_eq!(names(&place(&list, 3, At::After(0)).unwrap()), order(&[&a, &d, &b, &c]));
        assert_eq!(
            names(&place(&list, 3, At::Before(0)).unwrap()),
            order(&[&d, &a, &b, &c])
        );
        // To the ends.
        assert_eq!(names(&place(&list, 1, At::After(3)).unwrap()), order(&[&a, &c, &d, &b]));
        // The input stays as it was.
        assert_eq!(names(&list), order(&[&a, &b, &c, &d]));
    }

    #[test]
    fn a_patch_moved_relative_to_itself_is_a_usage_error() {
        for at in [At::After(1), At::Before(1)] {
            assert!(
                matches!(place(&list(), 1, at), Err(Error::Usage(m)) if m == "a patch can't be moved relative to itself")
            );
        }
    }

    #[test]
    fn a_move_that_keeps_the_order_is_detected() {
        let list = list();
        assert!(same_order(&place(&list, 1, At::After(0)).unwrap(), &list));
        assert!(same_order(&place(&list, 0, At::Before(1)).unwrap(), &list));
        assert!(!same_order(&place(&list, 0, At::After(1)).unwrap(), &list));
        assert!(!same_order(&list[..3], &list));
        // Same sources, however spelled.
        assert!(same_order(&[pr_in(12, "Acme/Widget")], &[pr(12)]));
    }

    #[test]
    fn a_new_patch_is_inserted_after_or_before_the_reference() {
        let list = list();
        let n = own("new");
        let shown = |order: [usize; 5]| {
            let all = [&list[0], &list[1], &list[2], &list[3], &n];
            order.iter().map(|&i| display(&all[i].source)).collect::<Vec<_>>()
        };
        assert_eq!(
            names(&insert_at(&list, n.clone(), At::After(0))),
            shown([0, 4, 1, 2, 3])
        );
        assert_eq!(
            names(&insert_at(&list, n.clone(), At::Before(0))),
            shown([4, 0, 1, 2, 3])
        );
        assert_eq!(
            names(&insert_at(&list, n.clone(), At::After(3))),
            shown([0, 1, 2, 3, 4])
        );
        assert_eq!(
            names(&insert_at(&list, n.clone(), At::Before(3))),
            shown([0, 1, 2, 4, 3])
        );
        assert_eq!(list.len(), 4);
    }

    #[test]
    fn move_to_puts_the_patch_at_the_given_final_index() {
        let list = list();
        let shown = |order: [usize; 4]| order.iter().map(|&i| display(&list[i].source)).collect::<Vec<_>>();
        assert_eq!(names(&move_to(&list, 3, 0)), shown([3, 0, 1, 2]));
        assert_eq!(names(&move_to(&list, 0, 3)), shown([1, 2, 3, 0]));
        assert_eq!(names(&move_to(&list, 1, 2)), shown([0, 2, 1, 3]));
        assert!(same_order(&move_to(&list, 2, 2), &list));
    }

    /// Participants 0..n-1 (all PRs unless named in `own`), commits unused by the pure sort.
    fn joined(n: usize, own: &[usize]) -> Vec<Participant> {
        (0..n)
            .map(|index| Participant {
                index,
                own: own.contains(&index),
                commit: format!("c{index}"),
            })
            .collect()
    }
    fn pair(a: usize, b: usize, ab: bool, ba: bool, files: &[&str]) -> PairResult {
        PairResult {
            a,
            b,
            ab,
            ba,
            files: if ab && ba {
                Vec::new()
            } else {
                files.iter().map(|f| f.to_string()).collect()
            },
        }
    }
    fn shown(n: usize) -> Vec<String> {
        ["p1", "p2", "p3", "p4", "p5"][..n]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }
    fn unavoidable(a: usize, b: usize, files: &[&str]) -> Unavoidable {
        Unavoidable {
            a,
            b,
            files: files.iter().map(|f| f.to_string()).collect(),
        }
    }

    #[test]
    fn rule_1_a_patch_that_merges_cleanly_only_after_another_goes_after_it_with_a_reason() {
        // p1 builds on p3: clean as p3, p1 only.
        let p = propose(&shown(3), &joined(3, &[]), &[], &[pair(0, 2, false, true, &["a.ts"])]);
        assert_eq!(p.current, [0, 1, 2]);
        assert_eq!(p.proposed, [1, 2, 0]);
        assert_eq!(
            p.reasons,
            ["#1 p1 after #3 p3: p1 builds on p3 (merged before it, it conflicts in a.ts)"]
        );
        assert_eq!(p.unavoidable, []);
        // Already in a working order: nothing moves.
        assert_eq!(
            propose(&shown(3), &joined(3, &[]), &[], &[pair(0, 2, true, false, &["x.ts"])]).proposed,
            [0, 1, 2]
        );
    }

    #[test]
    fn rule_2_an_own_branch_goes_after_the_patch_it_conflicts_with_either_way_the_conflict_stays_unavoidable() {
        let p = propose(
            &shown(3),
            &joined(3, &[1]),
            &[],
            &[pair(1, 2, false, false, &["src/x.ts"])],
        );
        assert_eq!(p.proposed, [0, 2, 1]);
        assert_eq!(
            p.reasons,
            ["#2 p2 after #3 p3: both change src/x.ts; p2 is your branch"]
        );
        assert_eq!(p.unavoidable, [unavoidable(1, 2, &["src/x.ts"])]);
    }

    #[test]
    fn both_own_or_neither_own_the_order_is_kept_and_the_conflict_is_unavoidable() {
        for own in [&[][..], &[0, 1]] {
            let p = propose(&shown(2), &joined(2, own), &[], &[pair(0, 1, false, false, &["x.ts"])]);
            assert_eq!(p.proposed, [0, 1]);
            assert!(p.reasons.is_empty());
            assert_eq!(p.unavoidable, [unavoidable(0, 1, &["x.ts"])]);
        }
    }

    #[test]
    fn a_rule_1_cycle_drops_the_constraint_that_would_close_it_and_reports_it_unavoidable() {
        // p1 before p2, p2 before p3, but p3 before p1.
        let p = propose(
            &shown(3),
            &joined(3, &[]),
            &[],
            &[
                pair(0, 1, true, false, &["a"]),
                pair(1, 2, true, false, &["b"]),
                pair(0, 2, false, true, &["c"]),
            ],
        );
        // Taken by the patch that goes after: p3 → p1, p1 → p2; p2 → p3 would close the cycle.
        assert_eq!(p.proposed, [2, 0, 1]);
        assert_eq!(
            p.reasons,
            [
                "#1 p1 after #3 p3: p1 builds on p3 (merged before it, it conflicts in c)",
                "#2 p2 after #3 p3: p2 builds on #1 p1 in a, which goes after p3",
            ]
        );
        assert_eq!(p.unavoidable, [unavoidable(1, 2, &["b"])]);
    }

    #[test]
    fn rule_1_wins_over_rule_2_and_patches_without_conflicts_keep_their_relative_order() {
        // p4 builds on p2; own p1 clashes both ways with p3.
        let p = propose(
            &shown(5),
            &joined(5, &[0]),
            &[],
            &[pair(1, 3, true, false, &["x.ts"]), pair(0, 2, false, false, &["y"])],
        );
        assert_eq!(p.proposed, [1, 2, 0, 3, 4]);
        assert_eq!(p.reasons, ["#1 p1 after #3 p3: both change y; p1 is your branch"]);
    }

    #[test]
    fn fixed_patches_keep_their_place_the_participants_fill_the_other_slots() {
        let participants: Vec<Participant> = joined(5, &[])
            .into_iter()
            .filter(|x| x.index != 1 && x.index != 3)
            .collect();
        let p = propose(
            &shown(5),
            &participants,
            &[
                Fixed {
                    index: 1,
                    why: Why::Skipped,
                    files: None,
                },
                Fixed {
                    index: 3,
                    why: Why::Upstream,
                    files: Some(vec!["u.ts".into()]),
                },
            ],
            &[pair(0, 4, false, true, &["x.ts"])],
        );
        assert_eq!(p.proposed, [2, 1, 4, 3, 0]);
        assert_eq!(p.skipped, [1]);
        assert_eq!(
            p.upstream,
            [UpstreamConflict {
                index: 3,
                files: vec!["u.ts".into()]
            }]
        );
    }

    #[test]
    fn settle_keeps_the_current_order_only_when_the_proposal_verifies_with_more_conflicts() {
        let p = propose(&shown(3), &joined(3, &[]), &[], &[pair(0, 2, false, true, &["x.ts"])]);
        let worse = settle(
            p.clone(),
            Counts {
                current: 0,
                proposed: 1,
            },
        );
        assert!(worse.kept);
        assert_eq!(worse.proposed, worse.current);
        assert!(worse.reasons.is_empty());
        for counts in [
            Counts {
                current: 1,
                proposed: 1,
            },
            Counts {
                current: 1,
                proposed: 0,
            },
        ] {
            let kept = settle(p.clone(), counts);
            assert!(!kept.kept);
            assert_eq!(kept.proposed, [1, 2, 0]);
            assert_eq!(kept.counts, counts);
        }
    }

    #[test]
    fn a_rule_2_constraint_that_contradicts_rule_1_constraints_is_dropped() {
        // p2 builds on own p1, p3 on p2; own p1 clashes with p3 either way: p1 can't go after p3.
        let p = propose(
            &shown(3),
            &joined(3, &[0]),
            &[],
            &[
                pair(0, 1, true, false, &["x.ts"]),
                pair(1, 2, true, false, &["x.ts"]),
                pair(0, 2, false, false, &["y"]),
            ],
        );
        assert_eq!(p.proposed, [0, 1, 2]);
        assert!(p.reasons.is_empty());
        assert_eq!(p.unavoidable, [unavoidable(0, 2, &["y"])]);
    }

    #[test]
    fn a_patch_moved_behind_a_later_one_only_through_a_chain_gets_a_reason_naming_the_chain() {
        // p3 builds on p2, and p2 on p4: p2 moves after p4, and p3 follows p2 there.
        let p = propose(
            &shown(4),
            &joined(4, &[]),
            &[],
            &[pair(1, 2, true, false, &["c.ts"]), pair(1, 3, false, true, &["b.ts"])],
        );
        assert_eq!(p.proposed, [0, 3, 1, 2]);
        assert_eq!(
            p.reasons,
            [
                "#2 p2 after #4 p4: p2 builds on p4 (merged before it, it conflicts in b.ts)",
                "#3 p3 after #4 p4: p3 builds on #2 p2 in c.ts, which goes after p4",
            ]
        );
    }
}
