import { expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PROPOSE_LOOKUP_TIMEOUT_MS, type PrInfo, type PrLookup } from "../github/gh";
import { decideSkip, mergedState, noteFor, type PatchInput } from "./merged-state";
import { proposeLookupTimeout } from "./propose";

const answered = (state: PrInfo["state"], mergeCommit: string | null = state === "MERGED" ? "abc" : null): PrLookup => ({
  kind: "answered",
  info: { state, title: "t", body: "", url: "u", mergeCommit, head: null },
});
const unavailable: PrLookup = { kind: "unavailable", reason: "gh: not logged in" };
/** An unpinned upstream PR, not contained, not marked, that gh could not read. */
const pr = (over: Partial<PatchInput> = {}): PatchInput => ({
  display: "acme/widget#12",
  pinned: false,
  contained: false,
  reportMerged: false,
  lookup: { kind: "missing" },
  mergeCommitContained: false,
  ...over,
});
/** A patch that is not looked up: an own branch, or a pinned or other-repository PR. */
const notAsked = (over: Partial<PatchInput> = {}): PatchInput => pr({ display: "mine", lookup: null, ...over });

test("a contained patch is skipped whatever the lookup says", () => {
  for (const lookup of [null, unavailable, { kind: "missing" }, answered("OPEN"), answered("MERGED")] as PatchInput["lookup"][])
    expect(decideSkip(pr({ contained: true, lookup }))).toBe(true);
  expect(decideSkip(notAsked({ contained: true }))).toBe(true);
});

test("an answered PR is skipped exactly when it is merged into the last fetch; the report mark is not used", () => {
  expect(decideSkip(pr({ lookup: answered("MERGED"), mergeCommitContained: true, reportMerged: false }))).toBe(true);
  expect(decideSkip(pr({ lookup: answered("MERGED"), mergeCommitContained: false, reportMerged: true }))).toBe(false);
  // MERGED without a merge commit: not merged by state, and the report's mark is not used.
  expect(decideSkip(pr({ lookup: answered("MERGED", null), reportMerged: true }))).toBe(false);
  for (const state of ["OPEN", "CLOSED"] as const) {
    expect(decideSkip(pr({ lookup: answered(state) }))).toBe(false);
    expect(decideSkip(pr({ lookup: answered(state), reportMerged: true }))).toBe(false);
  }
});

test("a PR whose lookup failed falls back to the last build report", () => {
  for (const lookup of [{ kind: "missing" }, unavailable] as PatchInput["lookup"][]) {
    expect(decideSkip(pr({ lookup, reportMerged: true }))).toBe(true);
    expect(decideSkip(pr({ lookup, reportMerged: false }))).toBe(false);
  }
});

test("a pinned PR and a branch are decided by containment only", () => {
  expect(decideSkip(notAsked({ pinned: true, reportMerged: true }))).toBe(false);
  expect(decideSkip(notAsked({ pinned: true, contained: true }))).toBe(true);
  expect(decideSkip(notAsked())).toBe(false);
  expect(decideSkip(notAsked({ contained: true }))).toBe(true);
});

test("the note says why PR states fell back, in exactly one line", () => {
  expect(noteFor([pr({ lookup: unavailable }), pr({ display: "acme/widget#15", lookup: unavailable })])).toBe(
    "note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged",
  );
  expect(noteFor([pr(), notAsked(), pr({ display: "acme/widget#15" })])).toBe(
    "note: PR state unavailable for acme/widget#12, acme/widget#15; using the last build report",
  );
  // A PR listed twice is named once.
  expect(noteFor([pr(), pr()])).toBe("note: PR state unavailable for acme/widget#12; using the last build report");
  // A single-PR failure first, then gh unavailable: only the unavailable note.
  expect(noteFor([pr(), pr({ display: "acme/widget#15", lookup: unavailable })])).toBe(
    "note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged",
  );
  expect(noteFor([pr({ lookup: answered("OPEN") }), pr({ display: "acme/widget#15", lookup: answered("MERGED") }), notAsked()])).toBeNull();
  expect(noteFor([notAsked(), notAsked({ pinned: true })])).toBeNull();
  expect(noteFor([])).toBeNull();
});

test("build's merged rule: merged on the upstream repository and its merge commit in the tip", () => {
  const repo = mkdtempSync(join(tmpdir(), "debaser-merged-")),
    run = (...args: string[]) => Bun.spawnSync(["git", ...args], { cwd: repo, stdout: "pipe", stderr: "pipe" }).stdout.toString().trim();
  run("init", "-q", "-b", "main");
  run("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "one");
  const one = run("rev-parse", "HEAD");
  run("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "two");
  const two = run("rev-parse", "HEAD");
  expect(mergedState(repo, true, { state: "MERGED", mergeCommit: one }, two)).toEqual({ merged: true, intoTip: true });
  expect(mergedState(repo, true, { state: "MERGED", mergeCommit: two }, one)).toEqual({ merged: true, intoTip: false });
  expect(mergedState(repo, true, { state: "MERGED", mergeCommit: "0".repeat(40) }, two)).toEqual({ merged: true, intoTip: false });
  expect(mergedState(repo, true, { state: "MERGED", mergeCommit: null }, two)).toEqual({ merged: true, intoTip: false });
  expect(mergedState(repo, false, { state: "MERGED", mergeCommit: one }, two)).toEqual({ merged: false, intoTip: false });
  expect(mergedState(repo, true, { state: "OPEN", mergeCommit: one }, two)).toEqual({ merged: false, intoTip: false });
});

test("a lookup inside move --propose may take 15 seconds; the test override can only shorten it", () => {
  expect(PROPOSE_LOOKUP_TIMEOUT_MS).toBe(15_000);
  expect(proposeLookupTimeout({})).toBe(15_000);
  expect(proposeLookupTimeout({ DEBASER_GH_TIMEOUT_MS: "500" })).toBe(500);
  // Longer, negative, fractional or no number: the 15 seconds stand.
  for (const value of ["60000", "-1", "0", "1500.5", "soon", ""]) expect(proposeLookupTimeout({ DEBASER_GH_TIMEOUT_MS: value })).toBe(15_000);
});
