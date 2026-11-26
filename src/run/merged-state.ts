/** `build`'s merged rule, and how `move --propose` without `--fetch` combines
 * it with containment and the last build report into a skip decision and a
 * fallback note (spec 004, FR-002 to FR-006). */
import * as git from "../git/git";
import type { PrLookup } from "../github/gh";

/** `build`'s merged rule: a PR on the upstream repository that GitHub reports
 * merged is merged upstream once `tip` contains its merge commit. Shared by
 * the build path (fetch.ts) and the plain proposal, so both decide alike (FR-010). */
export function mergedState(
  repo: string,
  onUpstream: boolean,
  pr: { state: string; mergeCommit?: string | null },
  tip: string,
): { merged: boolean; intoTip: boolean } {
  const merged = onUpstream && pr.state === "MERGED";
  return { merged, intoTip: merged && !!pr.mergeCommit && git.isAncestor(repo, pr.mergeCommit, tip) };
}
/** The notice for a PR merged on GitHub whose merge is not in the fetched branch. */
export const mergedNotInto = (branch: string) => `the PR is merged, but not into the fetched ${branch}; merging it`;

/** One live patch as the plain proposal sees it. */
export type PatchInput = {
  display: string;
  pinned: boolean;
  /** Its commit (the pin for a pinned patch) is in the last fetched upstream. */
  contained: boolean;
  /** The newest build report marked it `skipped-merged`. */
  reportMerged: boolean;
  /** Null when the patch is not looked up (not an unpinned PR on `upstream.repo`).
   * PRs after `gh` became unavailable carry that same `unavailable` lookup (FR-007). */
  lookup: PrLookup | null;
  /** Answered MERGED with a merge commit in the last fetched upstream. */
  mergeCommitContained: boolean;
};

/** Containment always skips; an answered PR is skipped by `build`'s merged
 * rule alone; every other patch keeps the last build report's mark, unless pinned. */
export function decideSkip(p: PatchInput): boolean {
  if (p.contained) return true;
  if (p.lookup?.kind === "answered") return p.mergeCommitContained;
  return !p.pinned && p.reportMerged;
}

/** The one note line when an upstream PR fell back to the last build report;
 * gh being unavailable wins over single PRs that could not be read. */
export function noteFor(inputs: PatchInput[]): string | null {
  const fell = inputs.flatMap(p => (p.lookup && p.lookup.kind !== "answered" ? [{ display: p.display, lookup: p.lookup }] : []));
  if (!fell.length) return null;
  const unavailable = fell.find(p => p.lookup.kind === "unavailable")?.lookup;
  if (unavailable?.kind === "unavailable")
    return `note: PR states unavailable (${unavailable.reason}); a PR squash-merged since the last build may be test-merged`;
  return `note: PR state unavailable for ${[...new Set(fell.map(p => p.display))].join(", ")}; using the last build report`;
}
