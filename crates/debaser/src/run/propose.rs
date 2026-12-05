//! `move --propose`'s git work (port of `src/run/propose.ts`; spec 003,
//! research R2, R3, R5): the commits of the last fetch (or a fresh one), merge
//! tests in the object database only, the pure ordering of `core::order`, and
//! both orders verified from start to end.

use std::collections::{BTreeMap, BTreeSet};

use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::order::{Counts, Fixed, PairResult, Participant, Proposal, Why, propose, settle};
use crate::core::patchlist::Source;
use crate::core::paths::Paths;
use crate::core::runstate::Event;
use crate::git::git::{fetch_remote, is_ancestor, rev_parse};
use crate::git::merge::{merge_onto, merge_tree_check};
use crate::plugins::sources::parse::{display, source_key};
use crate::report::report::{last_build_result, result_keys};
use crate::run::fetch::fetch_patch;
use crate::run::known::known_commits;

/// The patches the newest build report found merged upstream, by `source_key`.
fn merged_upstream(ctx: &Context) -> BTreeSet<String> {
    last_build_result(&Paths::new(&ctx.dir).reports())
        .map(|r| result_keys(&r, "skipped-merged").into_iter().collect())
        .unwrap_or_default()
}

/// Each live patch's commit and whether it is skipped.
struct Commits {
    upstream: String,
    commit: Vec<String>,
    skip: Vec<bool>,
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
        // A pinned patch merges its own commit: only whether upstream contains it counts, as in `build`.
        let skip = list
            .patches
            .iter()
            .zip(&commit)
            .map(|(p, c)| {
                (p.pin.is_none() && merged.contains(&source_key(&p.source))) || is_ancestor(repo, c, &upstream)
            })
            .collect();
        return Ok(Commits { upstream, commit, skip });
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
    Ok(Commits { upstream, commit, skip })
}

/// The proposal for the live patches (FR-013 to FR-021) and the patches' names:
/// merge tests write only unreachable objects; no working tree, index, ref or
/// rerere change.
pub fn compute_proposal(ctx: &Context, fetch: bool) -> Result<(Proposal, Vec<String>)> {
    let repo = &ctx.repo;
    let list = ctx.list_of()?;
    let names: Vec<String> = list.patches.iter().map(|p| display(&p.source)).collect();
    let Commits { upstream, commit, skip } = commits(ctx, fetch)?;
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
            own: matches!(p.source, Source::Branch { .. }),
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
    Ok((settle(p, Counts { current, proposed }), names))
}

/// Sorts like JavaScript's default `sort()`: by UTF-16 code units.
fn sort_utf16(mut v: Vec<String>) -> Vec<String> {
    v.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    v
}
