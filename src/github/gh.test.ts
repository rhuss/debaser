import { expect, test } from "bun:test";
import { chmodSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { forgetPrInfo, lookupPr, prInfo } from "./gh";

const oid = "a".repeat(40);
const answer = JSON.stringify({
  state: "MERGED",
  title: "area: Fix it",
  body: "why",
  url: "https://github.com/acme/widget/pull/12",
  mergeCommit: { oid: oid },
  headRepositoryOwner: { login: "me" },
  headRepository: { name: "widget" },
  headRefName: "fix",
});
/** An env whose PATH starts with a `gh` running `body`; it records each call. */
function gh(body: string): { env: Record<string, string>; calls: () => number } {
  const bin = mkdtempSync(join(tmpdir(), "debaser-gh-"));
  writeFileSync(join(bin, "gh"), `#!/bin/sh\necho call >> "${bin}/calls"\n${body}\n`);
  chmodSync(join(bin, "gh"), 0o755);
  return {
    env: { PATH: `${bin}:/usr/bin:/bin` },
    calls: () => (existsSync(join(bin, "calls")) ? readFileSync(join(bin, "calls"), "utf8").split("\n").filter(Boolean).length : 0),
  };
}
const failing = (stderr: string, code = 1) => gh(`printf '%s\\n' '${stderr}' >&2\nexit ${code}`);
const look = (env: Record<string, string>, timeoutMs = 10_000) => lookupPr("acme/widget", 12, env, { timeoutMs });

test("an answer with a known state is answered, with the parsed info", () => {
  const r = look(gh(`cat <<'EOF'\n${answer}\nEOF`).env);
  expect(r).toEqual({
    kind: "answered",
    info: {
      state: "MERGED",
      title: "area: Fix it",
      body: "why",
      url: "https://github.com/acme/widget/pull/12",
      mergeCommit: oid,
      head: { repo: "me/widget", branch: "fix" },
    },
  });
});

test("a PR that cannot be read, or an answer that is no PR state, is missing", () => {
  for (const stderr of [
    "GraphQL: Could not resolve to a PullRequest with the number of 12. (repository.pullRequest)",
    "HTTP 404: Not Found (https://api.github.com/repos/acme/widget/pulls/12)",
    "GraphQL: Resource not accessible by integration (repository.pullRequest)",
  ])
    expect(look(failing(stderr).env)).toEqual({ kind: "missing" });
  expect(look(gh(`echo '{"state":"DRAFT","title":"x"}'`).env)).toEqual({ kind: "missing" });
  expect(look(gh("echo 'not json'").env)).toEqual({ kind: "missing" });
});

test("a failure that names no PR makes gh unavailable, with the reason", () => {
  expect(look(failing("HTTP 403: API rate limit exceeded for user ID 1.").env)).toEqual({
    kind: "unavailable",
    reason: "gh: HTTP 403: API rate limit exceeded for user ID 1.",
  });
  expect(look({ PATH: mkdtempSync(join(tmpdir(), "debaser-empty-")) })).toEqual({ kind: "unavailable", reason: "gh: not installed" });
  expect(look(failing("To get started with GitHub CLI, please run:  gh auth login", 4).env)).toEqual({
    kind: "unavailable",
    reason: "gh: not logged in",
  });
  expect(look(gh("printf '\\nerror connecting to api.github.com\\ncheck your internet connection\\n' >&2\nexit 1").env)).toEqual({
    kind: "unavailable",
    reason: "gh: error connecting to api.github.com",
  });
  expect(look(gh("exit 1").env)).toEqual({ kind: "unavailable", reason: "gh failed" });
});

test("errors that fail every PR alike make gh unavailable, not the PR missing", () => {
  for (const stderr of [
    "HTTP 403: Resource protected by organization SAML enforcement. You must grant your Personal Access token access to this organization.",
    "HTTP 403: Must have admin rights to Repository.",
    "GraphQL: Resource not accessible by integration (repository)",
    "HTTP 404: Not Found (https://ghe.example.com/api/graphql)",
    "GraphQL: Could not resolve to a Repository with the name 'acme/widget'. (repository)",
  ])
    expect(look(failing(stderr).env).kind).toBe("unavailable");
  // A 404 on another PR's URL does not name this one.
  expect(look(failing("HTTP 404: Not Found (https://api.github.com/repos/acme/widget/pulls/120)").env).kind).toBe("unavailable");
});

test("the reason keeps no control characters or URL credentials, and stays short", () => {
  const r = look(gh("printf 'proxyconnect tcp: dial https://me:secret@proxy:8080 \\033]0;title\\007\\033[31mred\\033[0m\\n' >&2\nexit 1").env);
  expect(r).toEqual({ kind: "unavailable", reason: "gh: proxyconnect tcp: dial https://***@proxy:8080 red" });
  const long = look(failing("x".repeat(300)).env);
  expect(long.kind === "unavailable" && long.reason.length).toBe(124);
  // C1 CSI and a bidi override are dropped too.
  expect(look(failing("bad\u009b31m \u202Egate\u061Cway").env)).toEqual({ kind: "unavailable", reason: "gh: bad31m gateway" });
});

test("a merge commit that is no object id is dropped", () => {
  for (const bad of ["--help", "abc123", "main"]) {
    const r = look(gh(`cat <<'EOF'\n${answer.replace(oid, bad)}\nEOF`).env);
    expect(r.kind === "answered" && r.info.mergeCommit).toBeNull();
  }
});

test("a stalled gh is stopped at the timeout and makes gh unavailable", () => {
  const started = performance.now(),
    r = look(gh("exec sleep 5").env, 300);
  expect(r).toEqual({ kind: "unavailable", reason: "gh: timed out" });
  expect(performance.now() - started).toBeLessThan(2_000);
});

test("prInfo keeps its contract: null when gh fails, and one gh call per PR and command", () => {
  forgetPrInfo();
  expect(prInfo("acme/widget", 12, failing("HTTP 404: Not Found").env)).toBeNull();
  expect(prInfo("acme/widget", 12, gh("exit 1").env)).toBeNull();
  const ok = gh(`cat <<'EOF'\n${answer}\nEOF`);
  expect(prInfo("acme/widget", 12, ok.env)?.mergeCommit).toBe(oid);
  expect(prInfo("Acme/Widget", 12, ok.env)?.state).toBe("MERGED");
  expect(ok.calls()).toBe(1);
  forgetPrInfo();
});
