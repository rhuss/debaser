/** Whether `move --propose` without `--fetch` skips a patch as merged
 * upstream, and the note when PR states fell back (spec 004, FR-002 to FR-006). */
import type { PrLookup } from "../github/gh";

/** One live patch as the plain proposal sees it. `lookup` is null when the
 * patch is not looked up by design, "skipped" when gh became unavailable first. */
export type PatchInput = {
  display: string;
  /** An unpinned PR on `upstream.repo`: the patches that are looked up. */
  upstreamPr: boolean;
  pinned: boolean;
  /** Its commit (the pin for a pinned patch) is in the last fetched upstream. */
  contained: boolean;
  /** The newest build report marked it `skipped-merged`. */
  reportMerged: boolean;
  lookup: PrLookup | "skipped" | null;
  /** Answered MERGED with a merge commit in the last fetched upstream. */
  mergeCommitContained: boolean;
};

const answered = (p: PatchInput) => p.lookup !== null && p.lookup !== "skipped" && p.lookup.kind === "answered";

/** Containment always skips; an answered PR is skipped by `build`'s merged
 * rule alone; every other patch keeps the last build report's mark, unless pinned. */
export function decideSkip(p: PatchInput): boolean {
  if (p.contained) return true;
  if (answered(p)) return p.mergeCommitContained;
  return !p.pinned && p.reportMerged;
}

/** The one note line when an upstream PR fell back to the last build report;
 * gh being unavailable wins over single PRs that could not be read. */
export function noteFor(inputs: PatchInput[], unavailableReason: string | null): string | null {
  const fell = inputs.filter(p => p.upstreamPr && !answered(p));
  if (!fell.length) return null;
  if (unavailableReason !== null)
    return `note: PR states unavailable (${unavailableReason}); a PR squash-merged since the last build may be test-merged`;
  const missing = fell.filter(p => p.lookup !== null && p.lookup !== "skipped" && p.lookup.kind === "missing");
  return missing.length ? `note: PR state unavailable for ${missing.map(p => p.display).join(", ")}; using the last build report` : null;
}
