import { stopIfInterrupted } from "../git/git";

export type PrState = "OPEN" | "CLOSED" | "MERGED";
/** `head`: the repository (`owner/name`) and branch the PR is opened from. */
export type PrInfo = {
  state: PrState;
  title: string;
  body: string;
  url: string;
  mergeCommit: string | null;
  head: { repo: string; branch: string } | null;
};

/** One PR lookup (spec 004, research R1): `missing` when this PR cannot be
 * read, `unavailable` when `gh` cannot be used at all, with the reason. */
export type PrLookup = { kind: "answered"; info: PrInfo } | { kind: "missing" } | { kind: "unavailable"; reason: string };

/** How long one PR lookup may take for `status` and `build` (through `prInfo`). */
export const PR_INFO_TIMEOUT_MS = 60_000;
/** How long one PR lookup may take in `move --propose` without `--fetch`
 * (spec 004, FR-007); `DEBASER_GH_TIMEOUT_MS` can only shorten it. */
export const PROPOSE_LOOKUP_TIMEOUT_MS = 15_000;

/** A PR's state, title, body, merge commit and head from the GitHub CLI; null
 * without `gh` or when it can't answer (not signed in, offline, no such PR). */
export function prInfo(repo: string, number: number, env: Record<string, string | undefined> = process.env): PrInfo | null {
  const gh = Bun.which("gh", { PATH: env.PATH ?? "" });
  if (!gh) return null;
  // Asked once per command: status and build ask about the same PR from several places.
  const key = `${gh}\0${repo.toLowerCase()}#${number}`;
  if (answers.has(key)) return answers.get(key)!;
  const found = lookupPr(repo, number, env, { timeoutMs: PR_INFO_TIMEOUT_MS }),
    info = found.kind === "answered" ? found.info : null;
  answers.set(key, info);
  return info;
}
const answers = new Map<string, PrInfo | null>();
/** Forgets the PR answers, at the start of each command. */
export function forgetPrInfo(): void {
  answers.clear();
}
/** Whether `gh`'s error names this PR as not found or not accessible (FR-007):
 * GraphQL's "Could not resolve to a PullRequest", a "not found" or "not
 * accessible" GraphQL error on the `repository.pullRequest` field, or a REST
 * 404 on the PR's own URL.
 * Repository, permission, SSO, rate limit and host errors that name no PR
 * fail every PR alike, so they make `gh` unavailable instead. */
function namesThePr(stderr: string, number: number): boolean {
  return (
    /Could not resolve to a PullRequest/i.test(stderr) ||
    /(not found|not accessible).*\(repository\.pullRequest\)/i.test(stderr) ||
    new RegExp(`HTTP 404\\b.*/pulls/${number}\\b`, "i").test(stderr)
  );
}
/** `gh`'s first error line as a note reason: no control characters or URL
 * credentials, and short, as it is printed on stdout. */
function reasonOf(stderr: string): string {
  const first = stderr
    .split("\n")
    .map(line =>
      line
        .replace(/\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)/g, "")
        // C0 and C1 controls, and the bidi controls that disguise text.
        .replace(/[\x00-\x1f\x7f-\x9f]|\p{Bidi_Control}/gu, "")
        .replace(/\/\/[^/@\s]+@/g, "//***@")
        .trim(),
    )
    .find(Boolean);
  if (!first) return "gh failed";
  const chars = [...first];
  return `gh: ${chars.length > 120 ? `${chars.slice(0, 117).join("")}...` : first}`;
}
/** Asks `gh` about one PR, bounded by `timeoutMs` and never prompting, and
 * says whether a failure is this PR's or `gh`'s own. Uncached. */
export function lookupPr(repo: string, number: number, env: Record<string, string | undefined>, o: { timeoutMs: number }): PrLookup {
  const gh = Bun.which("gh", { PATH: env.PATH ?? "" });
  if (!gh) return { kind: "unavailable", reason: "gh: not installed" };
  let p;
  try {
    p = Bun.spawnSync(
      [gh, "pr", "view", String(number), "--repo", repo, "--json", "state,title,body,mergeCommit,headRepositoryOwner,headRepository,headRefName,url"],
      // Bounded and never prompting: an offline or stalled gh doesn't hang the run.
      { env: { GH_PROMPT_DISABLED: "1", ...env }, stdout: "pipe", stderr: "pipe", stdin: "ignore", timeout: o.timeoutMs, killSignal: "SIGKILL" },
    );
  } catch {
    return { kind: "unavailable", reason: "gh failed" };
  }
  stopIfInterrupted(p);
  if (p.exitedDueToTimeout) return { kind: "unavailable", reason: "gh: timed out" };
  if (p.exitCode !== 0) {
    const stderr = p.stderr.toString();
    if (namesThePr(stderr, number)) return { kind: "missing" };
    if (/gh auth login|not logged/i.test(stderr)) return { kind: "unavailable", reason: "gh: not logged in" };
    return { kind: "unavailable", reason: reasonOf(stderr) };
  }
  const info = parsePr(p.stdout.toString(), repo, number);
  return info ? { kind: "answered", info } : { kind: "missing" };
}
/** `gh pr view --json`'s answer as a PrInfo; null when it is no PR state. */
function parsePr(stdout: string, repo: string, number: number): PrInfo | null {
  try {
    const raw = JSON.parse(stdout) as Record<string, unknown>,
      state = String(raw.state ?? "").toUpperCase(),
      merge = raw.mergeCommit as { oid?: unknown } | null | undefined,
      owner = (raw.headRepositoryOwner as { login?: unknown } | null | undefined)?.login,
      name = (raw.headRepository as { name?: unknown } | null | undefined)?.name,
      branch = raw.headRefName;
    if (state !== "OPEN" && state !== "CLOSED" && state !== "MERGED") return null;
    return {
      state,
      title: typeof raw.title === "string" ? raw.title : "",
      body: typeof raw.body === "string" ? raw.body : "",
      url: typeof raw.url === "string" ? raw.url : `https://github.com/${repo}/pull/${number}`,
      // Only an object id reaches git: anything else (say, `--help`) would be read as an option.
      mergeCommit: typeof merge?.oid === "string" && /^[0-9a-f]{40}([0-9a-f]{24})?$/i.test(merge.oid) ? merge.oid : null,
      head:
        typeof owner === "string" && typeof name === "string" && typeof branch === "string" && branch
          ? { repo: `${owner}/${name}`, branch }
          : null,
    };
  } catch {
    return null;
  }
}

/** A PR title as a description, without a leading `area: `. */
export function stripArea(title: string): string {
  return title.replace(/^[\w./-]+:\s+/, "").trim();
}
