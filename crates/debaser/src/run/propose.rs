//! `move --propose`'s git work (port of `src/run/propose.ts`; spec 003,
//! research R2, R3, R5): the commits of the last fetch (or a fresh one), merge
//! tests in the object database only, the pure ordering of `core::order`, and
//! both orders verified from start to end.
//!
//! The plain path also asks `gh` about every unpinned upstream PR and applies
//! `build`'s merged rule to the last fetched upstream (spec 010), so both
//! paths skip the same patches on the same fetched state.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use crate::core::context::{Context, TaskState};
use crate::core::errors::{Error, Result};
use crate::core::order::{Counts, Fixed, PairResult, Participant, Proposal, Why, propose, settle};
use crate::core::patchlist::Source;
use crate::core::paths::Paths;
use crate::core::runstate::Event;
use crate::git::git::{is_ancestor, rev_parse};
use crate::git::merge::{merge_onto, merge_tree_check};
use crate::github::gh::{PrLookup, lookup_pr};
use crate::plugins::sources::parse::{display, source_key};
use crate::report::report::{last_build_result, result_keys};
use crate::run::base::{fetch_base, known_base};
use crate::run::fetch::fetch_patch;
use crate::run::known::known_commits;
use crate::run::merged_state::{
    Lookup, PatchInput, decide_skip, merge_commit_in, merged_not_into, merged_on_upstream, note_for,
};

/// One PR lookup inside the plain `move --propose` (FR-007 of spec 010): gh
/// normally answers in well under a second; other commands keep their own.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(15);

/// A step's progress line, which a checklist on a terminal shows as its task instead.
fn step(ctx: &Context, line: &str) {
    if ctx.on_task.is_none() {
        ctx.progress(line);
    }
}

/// `n` and the noun, plural unless `n` is 1.
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The patches the newest build report found merged upstream, by `source_key`.
/// Only a report whose recorded base the effective base `base` contains tells
/// what that base contains (FR-008): under a pin, a build on the pin or on a
/// base it contains; unpinned, on the tracked branch tip or on a base it
/// contains, so the marks of a build under an earlier pin stop counting once
/// `pin --clear` moves the base to a branch that does not contain it. A
/// report that records no base is read as before: trusted without a pin,
/// refused under one.
fn merged_upstream(ctx: &Context, base: Option<&str>, pinned: bool) -> BTreeSet<String> {
    let reports = Paths::new(&ctx.dir).reports();
    let result = last_build_result(&reports).filter(|r| match r.pointer("/upstream/tip") {
        Some(serde_json::Value::String(tip)) => {
            base.is_some_and(|b| tip.as_str() == b || is_ancestor(&ctx.repo, tip, b))
        }
        _ => !pinned,
    });
    result
        .map(|r| result_keys(&r, "skipped-merged").into_iter().collect())
        .unwrap_or_default()
}

/// Each live patch's commit, whether it is skipped, and the plain path's
/// note lines (always empty with `--fetch`).
struct Commits {
    upstream: String,
    commit: Vec<String>,
    skip: Vec<bool>,
    notes: Vec<String>,
}

/// The unpinned upstream-repository PR of `patch`, if it has one: the patches
/// the plain path looks up (FR-001, FR-004).
fn upstream_pr<'a>(patch: &'a crate::core::patchlist::Patch, upstream_repo: &str) -> Option<(&'a str, u64)> {
    match (&patch.source, &patch.pin) {
        (Source::Pr { repo, number }, None) if repo.eq_ignore_ascii_case(upstream_repo) => Some((repo, *number)),
        _ => None,
    }
}

/// One upstream PR the plain path asked `gh` about, and what it learned.
struct Asked {
    lookup: Lookup,
    /// `gh` reported the PR merged on the upstream repository (the shared rule).
    merged: bool,
    merge_commit_contained: bool,
}

impl Asked {
    /// What an answered lookup says.
    fn answered(merged: bool, merge_commit_contained: bool) -> Asked {
        Asked {
            lookup: Lookup::Answered,
            merged,
            merge_commit_contained,
        }
    }

    /// Every way a lookup did not answer carries no state of its own.
    fn not_answered(lookup: Lookup) -> Asked {
        Asked {
            lookup,
            merged: false,
            merge_commit_contained: false,
        }
    }
}

/// One PR's identity as the lookup results key it: case-variant spellings of
/// one repository are one PR, as everywhere else (`source_key`, `pr_info`).
fn key_of(repo: &str, number: u64) -> (String, u64) {
    (repo.to_ascii_lowercase(), number)
}

/// Asks `gh` about every unpinned upstream-repository PR of `list`, once each,
/// in list order (FR-001); the first `unavailable` ends the asking, so the
/// rest fall back without a call (FR-007). Its one ask is keyed by [`key_of`],
/// and the answer applies the shared merged rule to the last fetched upstream.
fn ask_upstream_prs(
    ctx: &Context,
    list: &crate::core::patchlist::PatchList,
    upstream_tip: &str,
) -> HashMap<(String, u64), Asked> {
    let mut asked: HashMap<(String, u64), Asked> = HashMap::new();
    let mut unavailable = false;
    let total = list
        .patches
        .iter()
        .filter_map(|p| upstream_pr(p, &list.upstream.repo))
        .map(|(repo, number)| key_of(repo, number))
        .collect::<BTreeSet<_>>()
        .len();
    if total == 0 {
        ctx.task("github", TaskState::Skipped, Some("no unpinned upstream PR"));
        return asked;
    }
    ctx.task("github", TaskState::Running, Some("PR states"));
    ctx.meter("github", 0, total);
    for p in &list.patches {
        let Some((repo, number)) = upstream_pr(p, &list.upstream.repo) else {
            continue;
        };
        if unavailable || asked.contains_key(&key_of(repo, number)) {
            continue;
        }
        match lookup_pr(repo, number, &ctx.env, LOOKUP_TIMEOUT, None) {
            PrLookup::Answered(info) => {
                let merged = merged_on_upstream(info.state, repo, &list.upstream.repo);
                asked.insert(
                    key_of(repo, number),
                    Asked::answered(
                        merged,
                        merged && merge_commit_in(&ctx.repo, info.merge_commit.as_deref(), upstream_tip),
                    ),
                );
            }
            PrLookup::Unavailable(reason) => {
                // This PR carries the reason into the note (FR-006); the next
                // lookups are not even asked (FR-007).
                asked.insert(key_of(repo, number), Asked::not_answered(Lookup::Unavailable(reason)));
                unavailable = true;
            }
            PrLookup::Missing => {
                asked.insert(key_of(repo, number), Asked::not_answered(Lookup::Missing));
            }
        }
        ctx.meter("github", asked.len(), total);
    }
    if unavailable {
        ctx.task("github", TaskState::Skipped, Some("gh unavailable; see the note"));
    } else {
        let merged = asked.values().filter(|a| a.merged).count();
        ctx.task(
            "github",
            TaskState::Done,
            Some(&format!("{}, {merged} merged", count(total, "PR", "PRs"))),
        );
    }
    asked
}

/// From a fresh fetch done the way `build` does it, or from the last one (FR-020, FR-021).
fn commits(ctx: &Context, fetch: bool) -> Result<Commits> {
    let repo = &ctx.repo;
    let list = ctx.list_of()?;
    let remote = ctx.upstream_remote()?;
    if !fetch {
        let known = known_commits(ctx, &ctx.snapshot()?.fresh())?;
        let resolved: Vec<Option<String>> = known
            .iter()
            .map(|k| k.r#ref.as_deref().and_then(|r| rev_parse(repo, r)))
            .collect();
        // The base a build merges onto: the pin when pinned (spec 014, FR-008).
        let base = known_base(ctx, list)?;
        let upstream = base.tip.clone();
        // The newest report's merged marks are checked against that base
        // (FR-008), pin or tracked branch tip as the list has it.
        let merged = merged_upstream(ctx, base.tip.as_deref(), base.pin.is_some());
        let mut missing: Vec<String> = Vec::new();
        if upstream.is_none() {
            missing.push(format!("upstream ({remote}/{})", list.upstream.branch));
        }
        missing.extend(
            known
                .iter()
                .zip(&resolved)
                .filter(|(_, r)| r.is_none())
                .map(|(k, _)| k.display.clone()),
        );
        let (Some(upstream), false) = (upstream, !missing.is_empty()) else {
            return Err(Error::explained(
                format!("no fetched commit for {}", missing.join(", ")),
                vec!["  fetch first: debaser move --propose --fetch".into()],
            )
            .with_headline("patches are not fetched"));
        };
        let commit: Vec<String> = resolved.into_iter().map(Option::unwrap_or_default).collect();
        let asked = ask_upstream_prs(ctx, list, &upstream);
        // The skip decision is the pure rule of `merged_state` (FR-002 to FR-005);
        // the merged-by-state rule is `build`'s, on the last fetched upstream.
        let mut inputs: Vec<PatchInput> = Vec::with_capacity(list.patches.len());
        for (p, c) in list.patches.iter().zip(&commit) {
            let pr = upstream_pr(p, &list.upstream.repo);
            let answer = pr.and_then(|(repo, number)| asked.get(&key_of(repo, number)));
            let lookup = match (pr, answer) {
                (_, Some(a)) => a.lookup.clone(),
                (Some(_), None) => Lookup::Skipped, // gh was already unavailable (FR-007)
                (None, None) => Lookup::NotAsked,
            };
            let contained = is_ancestor(repo, c, &upstream)
                || (p.substitution.is_some()
                    && crate::plugins::sources::parse::private_ref(&p.source)
                        .and_then(|r| rev_parse(repo, &r))
                        .is_some_and(|head| is_ancestor(repo, &head, &upstream)));
            // A pinned patch merges its own commit: only whether upstream contains it counts, as in `build`.
            let input = PatchInput {
                display: display(&p.source),
                upstream_pr: pr.is_some(),
                pinned: p.pin.is_some(),
                contained,
                report_merged: merged.contains(&source_key(&p.source)),
                lookup,
                merge_commit_contained: answer.is_some_and(|a| a.merge_commit_contained),
            };
            // The same state `--fetch` prints for a merged PR the last fetch
            // does not contain, so both paths explain the test-merge alike.
            if input.upstream_pr && answer.is_some_and(|a| a.merged) && !input.merge_commit_contained && !contained {
                ctx.progress(&format!(
                    "note: {}: {}",
                    input.display,
                    merged_not_into(&list.upstream.branch)
                ));
            }
            inputs.push(input);
        }
        let skip = inputs.iter().map(decide_skip).collect();
        let notes = note_for(&inputs).into_iter().collect();
        return Ok(Commits {
            upstream,
            commit,
            skip,
            notes,
        });
    }
    step(ctx, &format!("fetching {remote} {}", list.upstream.branch));
    ctx.task(
        "fetch",
        TaskState::Running,
        Some(&format!("{remote} {}", list.upstream.branch)),
    );
    ctx.meter("fetch", 0, list.patches.len() + 1);
    let base = fetch_base(ctx, list, "propose")?;
    let upstream = base.tip.clone();
    let mut events: Vec<Event> = Vec::new();
    let (mut commit, mut skip) = (Vec::new(), Vec::new());
    for (at, p) in list.patches.iter().enumerate() {
        ctx.meter("fetch", at + 1, list.patches.len() + 1);
        // An own branch takes part at its local tip (FR-021); one only on origin, or pinned, is fetched as `build` does.
        let local = match (&p.source, &p.pin) {
            (Source::Branch { name }, None) => rev_parse(repo, &format!("refs/heads/{name}")),
            _ => None,
        };
        if let Some(local) = local {
            skip.push(is_ancestor(repo, &local, &upstream));
            commit.push(local);
            continue;
        }
        step(ctx, &format!("fetching {}", display(&p.source)));
        ctx.task("fetch", TaskState::Running, Some(&display(&p.source)));
        let planned = fetch_patch(ctx, p, &upstream, &mut events)?;
        commit.push(planned.commit.unwrap_or_default());
        skip.push(planned.skip.is_some());
    }
    ctx.task(
        "fetch",
        TaskState::Done,
        Some(&format!(
            "upstream and {}",
            count(list.patches.len(), "patch", "patches")
        )),
    );
    // A moved tag or an unreachable upstream, after the fetch task as the
    // patches' warnings below.
    base.warn(ctx);
    for e in &events {
        let label = if e.kind.ends_with("warning") { "warning" } else { "note" };
        let patch = e.patch.as_ref().map(|p| format!("{p}: ")).unwrap_or_default();
        ctx.progress(&format!("{label}: {patch}{}", e.detail.as_deref().unwrap_or(&e.kind)));
    }
    Ok(Commits {
        upstream,
        commit,
        skip,
        notes: Vec::new(),
    })
}

/// The proposal for the live patches (FR-013 to FR-021), the patches' names,
/// and the plain path's note lines (FR-006 of spec 010, empty with `--fetch`):
/// merge tests write only unreachable objects; no working tree, index, ref or
/// rerere change.
pub fn compute_proposal(ctx: &Context, fetch: bool) -> Result<(Proposal, Vec<String>, Vec<String>)> {
    let repo = &ctx.repo;
    let list = ctx.list_of()?;
    let names: Vec<String> = list.patches.iter().map(|p| display(&p.source)).collect();
    let Commits {
        upstream,
        commit,
        skip,
        notes,
    } = commits(ctx, fetch)?;
    let mut participants: Vec<Participant> = Vec::new();
    let mut fixed: Vec<Fixed> = Vec::new();
    // Each participant merged onto upstream alone, which its pair tests build on.
    let mut single: BTreeMap<usize, String> = BTreeMap::new();
    let live = skip.iter().filter(|s| !**s).count();
    step(ctx, &format!("testing {live} patches on upstream"));
    ctx.task("upstream", TaskState::Running, Some("each patch alone"));
    ctx.meter("upstream", 0, live);
    for (index, p) in list.patches.iter().enumerate() {
        if skip[index] {
            fixed.push(Fixed {
                index,
                why: Why::Skipped,
                files: None,
            });
            continue;
        }
        let alone = merge_onto(repo, &upstream, &commit[index])?;
        ctx.meter(
            "upstream",
            fixed.iter().filter(|f| f.why == Why::Upstream).count() + participants.len() + 1,
            live,
        );
        if !alone.clean {
            fixed.push(Fixed {
                index,
                why: Why::Upstream,
                files: Some(alone.files),
            });
            continue;
        }
        single.insert(index, alone.commit.unwrap_or_default());
        participants.push(Participant {
            index,
            own: matches!(p.effective_source().as_ref(), Source::Branch { .. }),
            commit: commit[index].clone(),
        });
    }
    let against = fixed.iter().filter(|f| f.why == Why::Upstream).count();
    let mut tested = count(participants.len(), "merges cleanly", "merge cleanly");
    if against > 0 {
        tested.push_str(&format!(
            ", {against} {} with upstream",
            if against == 1 { "conflicts" } else { "conflict" }
        ));
    }
    ctx.task("upstream", TaskState::Done, Some(&tested));
    let mut pairs: Vec<PairResult> = Vec::new();
    let n = participants.len();
    let total = n * n.saturating_sub(1) / 2;
    if n > 1 {
        step(ctx, &format!("testing {total} pairs in both orders"));
        ctx.task("pairs", TaskState::Running, Some("in both orders"));
        ctx.meter("pairs", 0, total);
    } else {
        ctx.task("pairs", TaskState::Skipped, Some("fewer than two patches to pair"));
    }
    for (i, a) in participants.iter().enumerate() {
        for b in &participants[i + 1..] {
            let ab = merge_tree_check(repo, &single[&a.index], &b.commit)?;
            let ba = merge_tree_check(repo, &single[&b.index], &a.commit)?;
            let files: BTreeSet<String> = ab.files.iter().chain(&ba.files).cloned().collect();
            pairs.push(PairResult {
                a: a.index,
                b: b.index,
                ab: ab.clean,
                ba: ba.clean,
                files: sort_utf16(files.into_iter().collect()),
            });
            ctx.meter("pairs", pairs.len(), total);
        }
    }
    if n > 1 {
        let clashing = pairs.iter().filter(|x| !x.ab || !x.ba).count();
        ctx.task(
            "pairs",
            TaskState::Done,
            Some(&format!(
                "{}, {clashing} conflict in some order",
                count(total, "pair", "pairs")
            )),
        );
    }
    let p = propose(&names, &participants, &fixed, &pairs);
    // A conflicting patch is counted and left out; the next merges onto the last clean result (FR-016).
    let both = p.proposed != p.current;
    let merges = live * if both { 2 } else { 1 };
    let done = std::cell::Cell::new(0);
    let conflicts = |order: &[usize]| -> Result<usize> {
        let mut base = upstream.clone();
        let mut count = 0;
        for &index in order {
            if skip[index] {
                continue;
            }
            let merged = merge_onto(repo, &base, &commit[index])?;
            done.set(done.get() + 1);
            ctx.meter("verify", done.get(), merges);
            match merged.commit {
                Some(c) if merged.clean => base = c,
                _ => count += 1,
            }
        }
        Ok(count)
    };
    step(ctx, "verifying the current and the proposed order");
    ctx.task("verify", TaskState::Running, Some("both orders"));
    ctx.meter("verify", 0, merges);
    let current = conflicts(&p.current)?;
    let proposed = if both { conflicts(&p.proposed)? } else { current };
    ctx.task(
        "verify",
        TaskState::Done,
        Some(&format!("conflicts: {current} current, {proposed} proposed")),
    );
    Ok((settle(p, Counts { current, proposed }), names, notes))
}

/// Sorts like JavaScript's default `sort()`: by UTF-16 code units.
fn sort_utf16(mut v: Vec<String>) -> Vec<String> {
    v.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    v
}
