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
  git,
  pullRequest,
  run,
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

test("an open or closed PR is skipped only when upstream contains its commit, whatever the report says", async () => {
  const w = world();
  pullRequest(w, upstreamRepo, 12, { "pr12.txt": "12\n" });
  pullRequest(w, upstreamRepo, 13, { "pr13.txt": "13\n" });
  pullRequest(w, upstreamRepo, 14, { "pr14.txt": "14\n" });
  mergeHead(w, 14);
  configure(w, ["#12", "#13", "#14"]);
  stubGh(w, { [pr(12)]: open, [pr(13)]: { state: "CLOSED", title: "closed" }, [pr(14)]: { state: "CLOSED", title: "closed" } });
  expect((await run(w, "move", "--propose", "--fetch")).code).toBe(0);
  // 1.4: the report's marks don't count for an answered PR; containment does.
  report(w, [12, 13]);
  const r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  expect(skippedOf(r.out)).toEqual([pr(14)]);
  expect(r.out).not.toContain("note:");
});

test("a pinned PR is not looked up and is skipped only when upstream contains the pin", async () => {
  const w = world(),
    pin = pullRequest(w, upstreamRepo, 15, { "pr15.txt": "15\n" }),
    containedPin = pullRequest(w, upstreamRepo, 16, { "pr16.txt": "16\n" });
  mergeHead(w, 16);
  const sq = squash(w, { "pr15.txt": "15\n" });
  configure(w, ["#15", "#16"], { patchExtra: { "#15": { pin }, "#16": { pin: containedPin } } });
  const gh = stubGh(w, { [pr(15)]: merged(sq), [pr(16)]: merged(sq) });
  expect((await run(w, "move", "--propose", "--fetch")).code).toBe(0);
  report(w, [15]);
  const calls = gh.calls().length,
    r = await run(w, "move", "--propose");
  expect(r.code).toBe(0);
  // 1.5: merged on GitHub and marked by the report, but the pin is not in upstream.
  expect(skippedOf(r.out)).toEqual([pr(16)]);
  expect(gh.calls().slice(calls)).toEqual([]);
  expect(r.out).not.toContain("note:");
});
