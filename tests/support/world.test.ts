import { expect, test, setDefaultTimeout } from "bun:test";
import { branch, forkBranch, git, pullRequest, stubGh, world } from "./world";

setDefaultTimeout(120_000);

test("the test world publishes PR heads and fork branches", () => {
  const w = world();
  const pr = pullRequest(w, "acme/widget", 1, { "pr1.txt": "x\n" }),
    fork = forkBranch(w, "other/widget", "topic", { "topic.txt": "y\n" });
  expect(git(w.clone, "ls-remote", w.upstream, "refs/pull/1/head")).toStartWith(pr);
  expect(git(w.clone, "ls-remote", `file://${w.github}/other/widget.git`, "refs/heads/topic")).toStartWith(fork);
  expect(branch(w, "mine", { "mine.txt": "z\n" })).toMatch(/^[0-9a-f]{40}$/);
});

test("the stub gh records one call per gh pr view and fails like gh for a PR it has no answer for", () => {
  const w = world(),
    gh = stubGh(w, { "acme/widget#1": { state: "OPEN", title: "One" } }),
    view = (n: number) =>
      Bun.spawnSync(["gh", "pr", "view", String(n), "--repo", "acme/widget", "--json", "state"], { env: w.env, stdout: "pipe", stderr: "pipe" });
  expect(gh.calls()).toEqual([]);
  expect(JSON.parse(view(1).stdout.toString()).state).toBe("OPEN");
  const unknown = view(2);
  expect(unknown.exitCode).toBe(1);
  expect(unknown.stderr.toString()).toContain("Could not resolve to a PullRequest with the number of 2.");
  expect(gh.calls()).toEqual(["acme/widget#1", "acme/widget#2"]);
});
