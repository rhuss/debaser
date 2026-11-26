/** Spec 004: `move --propose` without `--fetch` asks `gh` for PR states and
 * applies `build`'s merged rule against the last fetch, falling back to the
 * newest build report with one note when `gh` cannot answer. */
import { expect, test, setDefaultTimeout } from "bun:test";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  branch,
  conflictingLine,
  configure,
  dirOf,
  ghAbsent,
  ghNotLoggedIn,
  ghStalls,
  git,
  pullRequest,
  run,
  runWith,
  scriptedGh,
  stubGh,
  upstreamMoves,
  upstreamRepo,
  world,
  type Extra,
  type GhAnswer,
  type World,
} from "../support/world";

setDefaultTimeout(120_000);

const pr = (n: number) => `${upstreamRepo}#${n}`;
/** The patches in the proposal's skipped section. */
function skippedOf(out: string): string[] {
  const lines = out.split("\n"),
    at = lines.findIndex(line => line.trim() === "skipped (in upstream already; they keep their place):");
  if (at < 0) return [];
  const rest = lines.slice(at + 1),
    end = rest.findIndex(line => !line.trim());
  return rest.slice(0, end < 0 ? undefined : end).map(line => line.trim());
}
/** The proposal's order table rows, `<at> <current>  <at> <proposed>`. */
const orderOf = (out: string) => out.split("\n").filter(line => /^ +\d+ \S+ +\d+ \S+$/.test(line));
/** A newest build report that marks the PRs `merged` as `skipped-merged`. */
function report(w: World, merged: number[]) {
  const stamp = join(dirOf(w), "reports", "20261101-100000");
  mkdirSync(stamp, { recursive: true });
  writeFileSync(
    join(stamp, "result.json"),
    JSON.stringify({
      command: "build",
      outcome: "success",
      patches: merged.map(number => ({ source: { kind: "pr", repo: upstreamRepo, number }, display: pr(number), state: "skipped-merged" })),
    }),
  );
}
/** Upstream squash-merges `files` (the PR's change) as a new commit; its id. */
function squash(w: World, files: Record<string, string>): string {
  upstreamMoves(w, files);
  return git(w.seed, "rev-parse", "HEAD");
}
/** Upstream merges the PR's own head, so its commit is contained. */
function mergeHead(w: World, n: number) {
  git(w.seed, "fetch", "-q", w.upstream, `refs/pull/${n}/head`);
  git(w.seed, "merge", "-q", "--no-edit", "FETCH_HEAD");
  git(w.seed, "push", "-q", "origin", "main");
}
const merged = (mergeCommit: string): GhAnswer => ({ state: "MERGED", title: "merged", mergeCommit });
const open: GhAnswer = { state: "OPEN", title: "open" };

/** #12 squash-merged upstream, #13 open, an own branch clashing with #13: the
 * squash commit is fetched by a `--fetch` run first. */
async function squashed(extra: Extra = {}) {
  const w = world();
  pullRequest(w, upstreamRepo, 12, { "pr12.txt": "12\n" });
  pullRequest(w, upstreamRepo, 13, conflictingLine("PR"));
  branch(w, "mine", conflictingLine("MINE"));
  const sq = squash(w, { "pr12.txt": "12\n" });
  configure(w, ["mine", "#12", "#13"], extra);
  const gh = stubGh(w, { [pr(12)]: merged(sq), [pr(13)]: open }),
    fetched = await run(w, "move", "--propose", "--fetch");
  expect(fetched.code).toBe(0);
  return { w, gh, fetched, sq };
}

test("a PR squash-merged into the last fetch is skipped without --fetch, as with it", async () => {
  const { w, gh, fetched } = await squashed(),
    calls = gh.calls().length,
    plain = await run(w, "move", "--propose");
  expect(plain.code).toBe(0);
  // 1.1: skipped as merged upstream, with no note.
  expect(skippedOf(plain.out)).toEqual([pr(12)]);
  expect(plain.out).not.toContain("note:");
  expect(gh.calls().slice(calls)).toEqual([pr(12), pr(13)]);
  expect(plain.err).toContain("asking gh for the state of 2 PRs");
  // 1.2: both paths skip the same patches and propose the same order (SC-001, FR-010).
  expect(skippedOf(fetched.out)).toEqual(skippedOf(plain.out));
  expect(orderOf(plain.out).length).toBe(3);
  expect(orderOf(plain.out)).toEqual(orderOf(fetched.out));
});

test("a PR merged after the last fetch takes part, with the same notice as --fetch", async () => {
  const w = world();
  pullRequest(w, upstreamRepo, 12, { "pr12.txt": "12\n" });
  pullRequest(w, upstreamRepo, 13, { "pr13.txt": "13\n" });
  configure(w, ["#12", "#13"]);
  stubGh(w, { [pr(12)]: open, [pr(13)]: open });
  expect((await run(w, "move", "--propose", "--fetch")).code).toBe(0);
  // 1.3: merged on GitHub after the fetch; the clone has no such commit yet.
  const sq = squash(w, { "pr12.txt": "12\n" });
  stubGh(w, { [pr(12)]: merged(sq), [pr(13)]: open });
  report(w, [12]);
  const r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  expect(skippedOf(r.out)).toEqual([]);
  expect(r.err).toContain(`debaser: note: ${pr(12)}: the PR is merged, but not into the fetched main; merging it`);
  expect(r.out).not.toContain("note:");
});

test("a PR reported merged without a merge commit is not merged by state, and the report's mark is not used", async () => {
  const w = world();
  pullRequest(w, upstreamRepo, 12, { "pr12.txt": "12\n" });
  pullRequest(w, upstreamRepo, 13, { "pr13.txt": "13\n" });
  configure(w, ["#12", "#13"]);
  stubGh(w, { [pr(12)]: open, [pr(13)]: open });
  expect((await run(w, "move", "--propose", "--fetch")).code).toBe(0);
  stubGh(w, { [pr(12)]: { state: "MERGED", title: "merged" }, [pr(13)]: open });
  report(w, [12]);
  const r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  expect(skippedOf(r.out)).toEqual([]);
  expect(r.err).toContain(`debaser: note: ${pr(12)}: the PR is merged, but not into the fetched main; merging it`);
  expect(r.out).not.toContain("note:");
});

test("a PR on another repository is not looked up and not merged upstream by state", async () => {
  const w = world();
  pullRequest(w, "other/widget", 31, { "pr31.txt": "31\n" });
  branch(w, "mine", { "mine.txt": "mine\n" });
  const sq = squash(w, { "pr31.txt": "31\n" });
  configure(w, ["other/widget#31", "mine"]);
  const gh = stubGh(w, { "other/widget#31": merged(sq) }),
    fetched = await run(w, "move", "--propose", "--fetch");
  expect(fetched.code).toBe(0);
  const calls = gh.calls().length,
    r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  // Merged into the fork, with a merge commit upstream holds: still not merged upstream (FR-008).
  expect(gh.calls().slice(calls)).toEqual([]);
  expect(skippedOf(r.out)).toEqual([]);
  expect(skippedOf(fetched.out)).toEqual([]);
  expect(r.out).not.toContain("note:");
  expect(r.err).not.toContain("asking gh");
});

test("the upstream repository is matched case-insensitively", async () => {
  const { w, gh, fetched } = await squashed({ upstream: { repo: "Acme/Widget", remote: "upstream", branch: "main" } }),
    calls = gh.calls().length,
    plain = await run(w, "move", "--propose");
  expect(plain.code).toBe(0);
  expect(gh.calls().slice(calls)).toEqual([pr(12), pr(13)]);
  expect(skippedOf(plain.out)).toEqual([pr(12)]);
  expect(skippedOf(fetched.out)).toEqual(skippedOf(plain.out));
});

test("an open or closed PR is skipped only when upstream contains its commit, whatever the report says", async () => {
  const w = world();
  pullRequest(w, upstreamRepo, 12, { "pr12.txt": "12\n" });
  pullRequest(w, upstreamRepo, 13, { "pr13.txt": "13\n" });
  pullRequest(w, upstreamRepo, 14, { "pr14.txt": "14\n" });
  mergeHead(w, 14);
  configure(w, ["#12", "#13", "#14"]);
  stubGh(w, { [pr(12)]: open, [pr(13)]: { state: "CLOSED", title: "closed" }, [pr(14)]: { state: "CLOSED", title: "closed" } });
  const fetched = await run(w, "move", "--propose", "--fetch");
  expect(fetched.code).toBe(0);
  // 1.4: the report's marks don't count for an answered PR; containment does.
  report(w, [12, 13]);
  const r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  expect(skippedOf(r.out)).toEqual([pr(14)]);
  expect(skippedOf(fetched.out)).toEqual(skippedOf(r.out));
  expect(r.out).not.toContain("note:");
});

test("a pinned PR is not looked up and is skipped only when upstream contains the pin", async () => {
  const w = world(),
    pin = pullRequest(w, upstreamRepo, 15, { "pr15.txt": "15\n" }),
    containedPin = pullRequest(w, upstreamRepo, 16, { "pr16.txt": "16\n" });
  mergeHead(w, 16);
  const sq = squash(w, { "pr15.txt": "15\n" });
  configure(w, ["#15", "#16"], { patchExtra: { "#15": { pin }, "#16": { pin: containedPin } } });
  const gh = stubGh(w, { [pr(15)]: merged(sq), [pr(16)]: merged(sq) }),
    fetched = await run(w, "move", "--propose", "--fetch");
  expect(fetched.code).toBe(0);
  report(w, [15]);
  const calls = gh.calls().length,
    r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  // 1.5: merged on GitHub and marked by the report, but the pin is not in upstream.
  expect(skippedOf(r.out)).toEqual([pr(16)]);
  expect(skippedOf(fetched.out)).toEqual(skippedOf(r.out));
  expect(gh.calls().slice(calls)).toEqual([]);
  expect(r.out).not.toContain("note:");
});

const unavailableNote = (reason: string) =>
  `note: PR states unavailable (${reason}); a PR squash-merged since the last build may be test-merged`;
/** How often a fallback note occurs in `out`. */
const notes = (out: string) => out.match(/note: PR state/g)?.length ?? 0;
/** Upstream PRs #21, #22, #23 and an own branch, fetched while gh answered them open. */
async function fetchedPrs() {
  const w = world();
  for (const n of [21, 22, 23]) pullRequest(w, upstreamRepo, n, { [`pr${n}.txt`]: `${n}\n` });
  branch(w, "mine", { "mine.txt": "mine\n" });
  configure(w, ["#21", "mine", "#22", "#23"]);
  stubGh(w, { [pr(21)]: open, [pr(22)]: open, [pr(23)]: open });
  expect((await run(w, "move", "--propose", "--fetch")).code).toBe(0);
  return w;
}

test("without gh the proposal falls back to the last build report and says so first", async () => {
  const w = await fetchedPrs();
  report(w, [22]);
  ghAbsent(w);
  const r = await run(w, "move", "--propose");
  // 2.1: exit 0, the note leads stdout, and the report's mark still skips.
  expect(r.code).toBe(0);
  expect(r.out).toStartWith(`${unavailableNote("gh: not installed")}\n`);
  expect(notes(r.out)).toBe(1);
  expect(skippedOf(r.out)).toEqual([pr(22)]);
});

test("a gh that is not logged in or stalls is asked once, and a stall costs one timeout", async () => {
  const w = await fetchedPrs();
  // 2.2: gh fails for every PR: asked once, one note.
  const notLoggedIn = ghNotLoggedIn(w),
    r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  expect(r.out).toStartWith(`${unavailableNote("gh: not logged in")}\n`);
  expect(notes(r.out)).toBe(1);
  expect(notLoggedIn.calls()).toEqual([pr(21)]);
  // A stalled gh is stopped at the timeout once, not once per PR (SC-003).
  const v = await fetchedPrs();
  ghAbsent(v);
  let started = performance.now();
  expect((await run(v, "move", "--propose")).code).toBe(0);
  const without = performance.now() - started,
    x = await fetchedPrs(),
    stalls = ghStalls(x);
  // One 2 s timeout fits the slack below; a timeout per PR (6 s) does not.
  x.env.DEBASER_GH_TIMEOUT_MS = "2000";
  started = performance.now();
  const stalled = await run(x, "move", "--propose"),
    took = performance.now() - started;
  expect(stalled.code).toBe(0);
  expect(stalled.out).toStartWith(`${unavailableNote("gh: timed out")}\n`);
  expect(notes(stalled.out)).toBe(1);
  expect(stalls.calls()).toHaveLength(1);
  expect(took).toBeLessThan(without + 3_500);
});

test("when gh fails partway, the PRs answered before keep their answers", async () => {
  const w = world();
  for (const n of [21, 22, 23]) pullRequest(w, upstreamRepo, n, { [`pr${n}.txt`]: `${n}\n` });
  const sq = squash(w, { "pr21.txt": "21\n" });
  configure(w, ["#21", "#22", "#23"]);
  stubGh(w, { [pr(21)]: open, [pr(22)]: open, [pr(23)]: open });
  expect((await run(w, "move", "--propose", "--fetch")).code).toBe(0);
  // Only #23 is marked: #21 can be skipped only by keeping its answer.
  report(w, [23]);
  // #21 is answered merged into the last fetch, then gh stops being logged in.
  const answer = JSON.stringify({ state: "MERGED", title: "merged", mergeCommit: { oid: sq } }),
    gh = scriptedGh(
      w,
      `if [ "$3" = 21 ]; then echo '${answer}'; exit 0; fi\necho 'To get started with GitHub CLI, please run:  gh auth login' >&2\nexit 4`,
    ),
    r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  expect(gh.calls()).toEqual([pr(21), pr(22)]);
  expect(r.out).toStartWith(`${unavailableNote("gh: not logged in")}\n`);
  // #21 by state; #22 asked and fell back (not in the report); #23 not asked, skipped by the report.
  expect(skippedOf(r.out)).toEqual([pr(21), pr(23)]);
});

test("a PR gh cannot read falls back alone, and the note names it", async () => {
  const w = await fetchedPrs();
  // 2.3: #22 has no answer (gh says it cannot resolve it); the others are answered.
  report(w, [21, 22]);
  const gh = stubGh(w, { [pr(21)]: open, [pr(23)]: open }),
    r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  expect(r.out).toStartWith(`note: PR state unavailable for ${pr(22)}; using the last build report\n`);
  expect(notes(r.out)).toBe(1);
  expect(gh.calls()).toEqual([pr(21), pr(22), pr(23)]);
  // #21 is answered open, so the report's mark is not used; #22 falls back to it.
  expect(skippedOf(r.out)).toEqual([pr(22)]);
});

test("a list without upstream PRs asks gh nothing and prints no note", async () => {
  const w = world();
  branch(w, "a", { "a.txt": "a\n" });
  branch(w, "b", { "b.txt": "b\n" });
  configure(w, ["a", "b"]);
  // 2.4: no upstream PR, so no lookup.
  const gh = stubGh(w, {}),
    r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  expect(gh.calls()).toEqual([]);
  expect(r.out).not.toContain("note:");
  expect(r.err).not.toContain("asking gh");
});

test("the note is printed once, first, whatever the outcome", async () => {
  // A branch that clashes either way with #120: the proposal moves it after the PR.
  const w = world();
  branch(w, "mine", conflictingLine("MINE"));
  pullRequest(w, upstreamRepo, 120, conflictingLine("PR"));
  pullRequest(w, upstreamRepo, 121, { "other.txt": "other\n" });
  configure(w, ["#121", "mine", "#120"]);
  stubGh(w, {});
  const fetched = await run(w, "move", "--propose", "--fetch");
  expect(fetched.code).toBe(0);
  // --fetch is unchanged: no fallback note, even when gh answers no PR (FR-009).
  expect(fetched.out).not.toContain("note: PR state");
  ghNotLoggedIn(w);
  const note = `${unavailableNote("gh: not logged in")}\n`,
    shown = await run(w, "move", "--propose");
  expect(shown.out).toStartWith(note);
  expect(shown.out).toEndWith("run debaser move --propose --yes to apply it\n");
  expect(notes(shown.out)).toBe(1);
  const declined = await runWith(w, { ask: () => "n" }, "move", "--propose");
  expect(declined.out).toStartWith(note);
  expect(declined.out).toEndWith("the order is unchanged\n");
  expect(notes(declined.out)).toBe(1);
  const applied = await run(w, "move", "--propose", "--yes");
  expect(applied.out).toStartWith(note);
  expect(applied.out).toEndWith("next: debaser build\n");
  expect(notes(applied.out)).toBe(1);
  // Two PRs that clash either way: the current order is already the best.
  const v = world();
  pullRequest(v, upstreamRepo, 130, conflictingLine("ONE"));
  pullRequest(v, upstreamRepo, 131, conflictingLine("TWO"));
  configure(v, ["#130", "#131"]);
  stubGh(v, {});
  expect((await run(v, "move", "--propose", "--fetch")).code).toBe(0);
  ghNotLoggedIn(v);
  const best = await run(v, "move", "--propose");
  expect(best.out).toStartWith(note);
  expect(best.out).toEndWith("the current order is already the best order found\n");
  expect(notes(best.out)).toBe(1);
});
