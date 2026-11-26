import { expect, test } from "bun:test";
import type { PrInfo, PrLookup } from "../github/gh";
import { decideSkip, noteFor, type PatchInput } from "./merged-state";

const answered = (state: PrInfo["state"]): PrLookup => ({
  kind: "answered",
  info: { state, title: "t", body: "", url: "u", mergeCommit: state === "MERGED" ? "abc" : null, head: null },
});
/** An unpinned upstream PR, not contained, not marked, not looked up yet. */
const pr = (over: Partial<PatchInput> = {}): PatchInput => ({
  display: "acme/widget#12",
  upstreamPr: true,
  pinned: false,
  contained: false,
  reportMerged: false,
  lookup: null,
  mergeCommitContained: false,
  ...over,
});
const branch = (over: Partial<PatchInput> = {}): PatchInput =>
  pr({ display: "mine", upstreamPr: false, lookup: null, ...over });

test("a contained patch is skipped whatever the lookup says", () => {
  for (const lookup of [null, "skipped", { kind: "missing" }, answered("OPEN"), answered("MERGED")] as PatchInput["lookup"][])
    expect(decideSkip(pr({ contained: true, lookup }))).toBe(true);
  expect(decideSkip(branch({ contained: true }))).toBe(true);
});

test("an answered PR is skipped exactly when it is merged into the last fetch; the report mark is not used", () => {
  expect(decideSkip(pr({ lookup: answered("MERGED"), mergeCommitContained: true, reportMerged: false }))).toBe(true);
  expect(decideSkip(pr({ lookup: answered("MERGED"), mergeCommitContained: false, reportMerged: true }))).toBe(false);
  for (const state of ["OPEN", "CLOSED"] as const) {
    expect(decideSkip(pr({ lookup: answered(state) }))).toBe(false);
    expect(decideSkip(pr({ lookup: answered(state), reportMerged: true }))).toBe(false);
  }
});

test("a PR whose lookup failed or was not asked falls back to the last build report", () => {
  for (const lookup of [{ kind: "missing" }, { kind: "unavailable", reason: "gh failed" }, "skipped"] as PatchInput["lookup"][]) {
    expect(decideSkip(pr({ lookup, reportMerged: true }))).toBe(true);
    expect(decideSkip(pr({ lookup, reportMerged: false }))).toBe(false);
  }
});

test("a pinned PR and a branch are decided by containment only", () => {
  expect(decideSkip(pr({ upstreamPr: false, pinned: true, lookup: null, reportMerged: true }))).toBe(false);
  expect(decideSkip(pr({ upstreamPr: false, pinned: true, lookup: null, contained: true }))).toBe(true);
  expect(decideSkip(branch())).toBe(false);
  expect(decideSkip(branch({ contained: true }))).toBe(true);
});

test("the note says why PR states fell back, in exactly one line", () => {
  const unavailable: PrLookup = { kind: "unavailable", reason: "gh: not logged in" };
  expect(noteFor([pr({ lookup: unavailable }), pr({ display: "acme/widget#15", lookup: "skipped" })], "gh: not logged in")).toBe(
    "note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged",
  );
  expect(noteFor([pr({ lookup: { kind: "missing" } }), branch(), pr({ display: "acme/widget#15", lookup: { kind: "missing" } })], null)).toBe(
    "note: PR state unavailable for acme/widget#12, acme/widget#15; using the last build report",
  );
  // A single-PR failure first, then gh unavailable: only the unavailable note.
  expect(noteFor([pr({ lookup: { kind: "missing" } }), pr({ display: "acme/widget#15", lookup: unavailable })], "gh: not logged in")).toBe(
    "note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged",
  );
  expect(noteFor([pr({ lookup: answered("OPEN") }), pr({ display: "acme/widget#15", lookup: answered("MERGED") }), branch()], null)).toBeNull();
  expect(noteFor([branch(), pr({ upstreamPr: false, pinned: true })], null)).toBeNull();
  expect(noteFor([], null)).toBeNull();
});
