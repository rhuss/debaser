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

use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::order::{Counts, Fixed, PairResult, Participant, Proposal, Why, propose, settle};
use crate::core::patchlist::Source;
use crate::core::paths::Paths;
use crate::core::runstate::Event;
use crate::git::git::{fetch_remote, is_ancestor, rev_parse};
use crate::git::merge::{merge_onto, merge_tree_check};
use crate::github::gh::{PrLookup, lookup_pr};
use crate::plugins::sources::parse::{display, source_key};
use crate::report::report::{last_build_result, result_keys};
use crate::run::fetch::fetch_patch;
use crate::run::known::known_commits;
use crate::run::merged_state::{
    Lookup, PatchInput, decide_skip, merge_commit_in, merged_not_into, merged_on_upstream, note_for,
};

/// One PR lookup inside the plain `move --propose` (FR-007 of spec 010): gh
/// normally answers in well under a second; other commands keep their own.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(15);

/// The patches the newest build report found merged upstream, by `source_key`.
fn merged_upstream(ctx: &Context) -> BTreeSet<String> {
    last_build_result(&Paths::new(&ctx.dir).reports())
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
        let upstream = rev_parse(repo, &format!("refs/remotes/{remote}/{}", list.upstream.branch));
        let merged = merged_upstream(ctx);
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
    ctx.progress(&format!("fetching {remote} {}", list.upstream.branch));
    let upstream = fetch_remote(repo, &remote, &list.upstream.branch)?;
    let mut events: Vec<Event> = Vec::new();
    let (mut commit, mut skip) = (Vec::new(), Vec::new());
    for p in &list.patches {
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
        ctx.progress(&format!("fetching {}", display(&p.source)));
        let planned = fetch_patch(ctx, p, &upstream, &mut events)?;
        commit.push(planned.commit.unwrap_or_default());
        skip.push(planned.skip.is_some());
    }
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
    ctx.progress(&format!(
        "testing {} patches on upstream",
        skip.iter().filter(|s| !**s).count()
    ));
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
    let mut pairs: Vec<PairResult> = Vec::new();
    let n = participants.len();
    if n > 1 {
        ctx.progress(&format!("testing {} pairs in both orders", n * (n - 1) / 2));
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
        }
    }
    let p = propose(&names, &participants, &fixed, &pairs);
    // A conflicting patch is counted and left out; the next merges onto the last clean result (FR-016).
    let conflicts = |order: &[usize]| -> Result<usize> {
        let mut base = upstream.clone();
        let mut count = 0;
        for &index in order {
            if skip[index] {
                continue;
            }
            let merged = merge_onto(repo, &base, &commit[index])?;
            match merged.commit {
                Some(c) if merged.clean => base = c,
                _ => count += 1,
            }
        }
        Ok(count)
    };
    ctx.progress("verifying the current and the proposed order");
    let current = conflicts(&p.current)?;
    let proposed = if p.proposed == p.current {
        current
    } else {
        conflicts(&p.proposed)?
    };
    Ok((settle(p, Counts { current, proposed }), names, notes))
}

/// Sorts like JavaScript's default `sort()`: by UTF-16 code units.
fn sort_utf16(mut v: Vec<String>) -> Vec<String> {
    v.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    v
}
