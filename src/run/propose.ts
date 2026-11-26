/** `move --propose`'s git work (spec 003, research R2, R3, R5): the commits
 * of the last fetch (or a fresh one), merge tests in the object database only,
 * the pure ordering of `core/order`, and both orders verified from start to end. */
import type { Context } from "../core/context";
import { listOf, upstreamRemote } from "../core/context";
import { Explained } from "../core/errors";
import { type Fixed, type PairResult, type Participant, type Proposal, propose, settle } from "../core/order";
import { paths } from "../core/paths";
import type { Event } from "../core/runstate";
import * as git from "../git/git";
import { mergeOnto, mergeTreeCheck } from "../git/merge";
import { lookupPr } from "../github/gh";
import { display, sourceKey } from "../plugins/sources/parse";
import { lastBuildResult, resultKeys } from "../report/report";
import { fetchPatch } from "./fetch";
import { knownCommits } from "./known";
import { decideSkip, noteFor, type PatchInput } from "./merged-state";

/** The patches the newest build report found merged upstream, by `sourceKey`. */
function mergedUpstream(ctx: Context): Set<string> {
  const result = lastBuildResult(paths.reports(ctx.dir));
  return new Set(result ? resultKeys(result, "skipped-merged") : []);
}

/** Each unpinned upstream PR's state from `gh`, and whether each live patch is
 * skipped as merged upstream against the last fetch (spec 004, FR-001 to FR-007):
 * `build`'s merged rule where `gh` answered, the last build report elsewhere. */
function plainSkips(ctx: Context, resolved: string[], upstream: string): { skip: boolean[]; note: string | null } {
  const { repo } = ctx,
    list = listOf(ctx),
    merged = mergedUpstream(ctx),
    // Tests make a stalled gh time out sooner.
    timeoutMs = Number(ctx.env.DEBASER_GH_TIMEOUT_MS) || 15_000;
  let unavailable: string | null = null;
  const inputs = list.patches.map((p, i): PatchInput => {
    const s = p.source,
      shown = display(s),
      contained = git.isAncestor(repo, resolved[i], upstream);
    let lookup: PatchInput["lookup"] = null;
    if (s.kind === "pr" && !p.pin && s.repo.toLowerCase() === list.upstream.repo.toLowerCase()) {
      // Once gh can't be used, the rest are not asked (FR-007).
      lookup = unavailable === null ? lookupPr(s.repo, s.number, ctx.env, { timeoutMs }) : "skipped";
      if (lookup !== "skipped" && lookup.kind === "unavailable") unavailable = lookup.reason;
    }
    const info = lookup !== null && lookup !== "skipped" && lookup.kind === "answered" ? lookup.info : null,
      mergedOnGitHub = info?.state === "MERGED",
      mergeCommitContained = mergedOnGitHub && !!info.mergeCommit && git.isAncestor(repo, info.mergeCommit, upstream);
    // The notice `--fetch` gives for the same PR (fetchPatch).
    if (mergedOnGitHub && !mergeCommitContained && !contained)
      ctx.progress(`note: ${shown}: the PR is merged, but not into the fetched ${list.upstream.branch}; merging it`);
    return {
      display: shown,
      upstreamPr: lookup !== null,
      pinned: !!p.pin,
      contained,
      reportMerged: merged.has(sourceKey(s)),
      lookup,
      mergeCommitContained,
    };
  });
  return { skip: inputs.map(decideSkip), note: noteFor(inputs, unavailable) };
}

/** Each live patch's commit and whether it is skipped, from a fresh fetch
 * done the way `build` does it, or from the last one (FR-020, FR-021), and
 * the note when PR states fell back to the last build report. */
function commits(ctx: Context, fetch: boolean): { upstream: string; commit: (string | null)[]; skip: boolean[]; notes: string[] } {
  const { repo } = ctx,
    list = listOf(ctx),
    remote = upstreamRemote(ctx);
  if (!fetch) {
    const known = knownCommits(ctx),
      resolved = known.map(k => (k.ref ? git.revParse(repo, k.ref) : null)),
      upstream = git.revParse(repo, `refs/remotes/${remote}/${list.upstream.branch}`),
      missing = [...(upstream ? [] : [`upstream (${remote}/${list.upstream.branch})`]), ...known.filter((_, i) => !resolved[i]).map(k => k.display)];
    if (missing.length)
      throw new Explained(`no fetched commit for ${missing.join(", ")}`, ["  fetch first: debaser move --propose --fetch"], "patches are not fetched");
    const { skip, note } = plainSkips(ctx, resolved as string[], upstream!);
    return { upstream: upstream!, commit: resolved, skip, notes: note ? [note] : [] };
  }
  ctx.progress(`fetching ${remote} ${list.upstream.branch}`);
  const upstream = git.fetchRemote(repo, remote, list.upstream.branch),
    run = { upstream: { tip: upstream }, events: [] as Event[] },
    commit: (string | null)[] = [],
    skip: boolean[] = [];
  for (const p of list.patches) {
    // An own branch takes part at its local tip (FR-021); one only on origin, or pinned, is fetched as `build` does.
    const local = p.source.kind === "branch" && !p.pin ? git.revParse(repo, `refs/heads/${p.source.name}`) : null;
    if (local) {
      commit.push(local);
      skip.push(git.isAncestor(repo, local, upstream));
      continue;
    }
    ctx.progress(`fetching ${display(p.source)}`);
    const planned = fetchPatch(ctx, p, run);
    commit.push(planned.commit);
    skip.push(!!planned.skip);
  }
  for (const e of run.events) ctx.progress(`${e.kind.endsWith("warning") ? "warning" : "note"}: ${e.patch ? `${e.patch}: ` : ""}${e.detail ?? e.kind}`);
  return { upstream, commit, skip, notes: [] };
}

/** The proposal for the live patches (FR-013 to FR-021): merge tests write
 * only unreachable objects; no working tree, index, ref or rerere change.
 * `notes`: the line saying PR states fell back, without `--fetch` (spec 004). */
export function computeProposal(ctx: Context, o: { fetch: boolean }): { proposal: Proposal; names: string[]; notes: string[] } {
  const { repo } = ctx,
    list = listOf(ctx),
    names = list.patches.map(p => display(p.source)),
    { upstream, commit, skip, notes } = commits(ctx, o.fetch),
    participants: Participant[] = [],
    fixed: Fixed[] = [],
    // Each participant merged onto upstream alone, which its pair tests build on.
    single = new Map<number, string>();
  ctx.progress(`testing ${skip.filter(s => !s).length} patches on upstream`);
  list.patches.forEach((p, index) => {
    if (skip[index]) return void fixed.push({ index, why: "skipped" });
    const alone = mergeOnto(repo, upstream, commit[index]!);
    if (!alone.clean) return void fixed.push({ index, why: "upstream", files: alone.files });
    single.set(index, alone.commit!);
    participants.push({ index, own: p.source.kind === "branch", commit: commit[index]! });
  });
  const pairs: PairResult[] = [];
  if (participants.length > 1) ctx.progress(`testing ${(participants.length * (participants.length - 1)) / 2} pairs in both orders`);
  for (const [i, a] of participants.entries())
    for (const b of participants.slice(i + 1)) {
      const ab = mergeTreeCheck(repo, single.get(a.index)!, b.commit),
        ba = mergeTreeCheck(repo, single.get(b.index)!, a.commit);
      pairs.push({ a: a.index, b: b.index, ab: ab.clean, ba: ba.clean, files: [...new Set([...ab.files, ...ba.files])].sort() });
    }
  const p = propose(names, participants, fixed, pairs),
    // A conflicting patch is counted and left out; the next merges onto the last clean result (FR-016).
    conflicts = (order: number[]) => {
      let base = upstream,
        count = 0;
      for (const index of order) {
        if (skip[index]) continue;
        const merged = mergeOnto(repo, base, commit[index]!);
        if (merged.clean) base = merged.commit!;
        else count++;
      }
      return count;
    };
  ctx.progress("verifying the current and the proposed order");
  const current = conflicts(p.current),
    proposed = p.proposed.every((index, i) => index === p.current[i]) ? current : conflicts(p.proposed);
  return { proposal: settle(p, { current, proposed }), names, notes };
}
