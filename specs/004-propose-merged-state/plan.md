# Implementation Plan: Merged-upstream detection in `move --propose` without `--fetch`

**Branch**: `004-propose-merged-state` | **Date**: 2026-11-26 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/004-propose-merged-state/spec.md`

## Summary

The plain (`--fetch`-less) path of `move --propose` looks up each unpinned upstream PR with `gh` and applies `build`'s merged rule against the last fetched upstream; failed lookups fall back to the newest build report plus containment, and one note line says so. A new classified lookup in `src/github/gh.ts` tells "this PR cannot be read" apart from "gh cannot be used", with a caller-chosen timeout; `prInfo` keeps its behavior for every other command. Only `src/run/propose.ts` (plain path) and the proposal's output in `src/cli/commands/move.ts` change behavior.

## Technical Context

**Language/Version**: TypeScript 5.9 on Bun 1.4 (single compiled binary)

**Primary Dependencies**: none at run time beyond `git` and the `gh` CLI debaser already uses; no new dependency

**Storage**: none new; reads `reports/*/result.json` (fallback) and `refs/remotes/<remote>/<branch>` (last fetch)

**Testing**: `bun test`; unit tests next to sources, integration tests in `tests/integration/` with `tests/support/world.ts` (`stubGh`, `noGh`)

**Target Platform**: macOS and Linux terminals and CI

**Project Type**: CLI

**Performance Goals**: at most 15 s extra when GitHub is unreachable (one timed-out lookup, SC-003); under 15 s of lookups for 15 answering PRs (SC-004)

**Constraints**: `build`, `status`, `move --propose --fetch` and `prInfo` callers unchanged (FR-009); never fail because of `gh` (FR-005)

**Scale/Scope**: patch lists of a few to a few dozen patches

## Global Constraints

Copied from the spec; every task inherits them.

- A lookup inside `move --propose` MUST be limited to 15 seconds (FR-007). Other commands keep their own limit (60 s in `prInfo`).
- Only `move --propose` without `--fetch` changes; `move --propose --fetch`, `build`, `status`, and every other command MUST behave as before (FR-009).
- `gh` is the only tool used for PR states; no new dependency (Assumptions).
- "Upstream repository" is `upstream.repo` in the patch list, compared case-insensitively as `build` does (Assumptions).
- The note is one line on stdout, printed once per run, before the proposal, on every outcome (Edge Cases, FR-006).
- `move --propose` MUST NOT fail because of `gh` (FR-005).

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

`.specify/memory/constitution.md` is the unfilled template; no project gates. Codebase conventions followed: no new runtime dependency, pure decision logic unit-tested, behavior covered by integration tests on real repositories, user-visible output documented in `contracts/cli.md`. Post-design re-check: no violations.

## Project Structure

### Documentation (this feature)

```text
specs/004-propose-merged-state/
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   └── cli.md
└── tasks.md             # /speckit-tasks
```

### Source Code (repository root)

```text
src/
├── github/
│   ├── gh.ts                # + PrLookup, lookupPr(repo, n, env, { timeoutMs }); prInfo reimplemented on it, contract unchanged
│   └── gh.test.ts           # NEW: classification of gh failures (no such file today)
├── run/
│   ├── propose.ts           # plain path: lookups, merged rule, fallback, notes; computeProposal also returns notes
│   ├── merged-state.ts      # NEW, pure: PatchInput, decideSkip(...) per patch, noteFor(...) from lookup results
│   └── merged-state.test.ts # NEW unit tests
└── cli/commands/
    ├── move.ts              # proposed(): notes on stdout before the rendered proposal, in every outcome
    └── move.test.ts         # fake compute returns notes: []; new test for note placement
tests/
├── support/world.ts         # stubGh: unknown PR fails like gh, records calls; ghAbsent, ghNotLoggedIn, ghStalls helpers
└── integration/
    ├── propose-merged.test.ts   # NEW: scenarios of stories 1 and 2
    └── order-perf.test.ts       # opt-in SC-004 run answers the 15 PRs through stubGh instead of noGh
README.md                    # ordering subsection: plain move --propose asks gh, falls back with a note
```

**Structure Decision**: Single project. Classification lives with the other `gh` code; the skip and note decisions are a small pure module so the rules are unit-tested without git or `gh`; `propose.ts` only gathers inputs.

## Interfaces

Names and types shared across tasks. A task that uses one of these uses exactly this name and shape.

```ts
// src/github/gh.ts
export type PrLookup =
  | { kind: "answered"; info: PrInfo }
  | { kind: "missing" }
  | { kind: "unavailable"; reason: string };
export function lookupPr(repo: string, number: number, env: Record<string, string | undefined>, o: { timeoutMs: number }): PrLookup;
// prInfo(repo, number, env?) keeps its signature, cache and null-on-failure contract.

// src/run/merged-state.ts
export type PatchInput = {
  display: string;            // display(p.source), e.g. "acme/widget#12"
  upstreamPr: boolean;        // unpinned PR on upstream.repo: the patches that are looked up
  pinned: boolean;
  contained: boolean;         // commit (pin for pinned) is an ancestor of the last fetched upstream
  reportMerged: boolean;      // newest build report marked it "skipped-merged"
  lookup: PrLookup | "skipped" | null; // null when not looked up by design; "skipped" when gh became unavailable first
  mergeCommitContained: boolean;       // answered, MERGED, mergeCommit set and an ancestor of the last fetched upstream
};
export function decideSkip(p: PatchInput): boolean;
export function noteFor(inputs: PatchInput[], unavailableReason: string | null): string | null;

// src/run/propose.ts
export function computeProposal(ctx: Context, o: { fetch: boolean }): { proposal: Proposal; names: string[]; notes: string[] };

// tests/support/world.ts
export function stubGh(w: World, answers: Record<string, GhAnswer>): { calls(): string[] }; // each entry "<repo>#<n>"
export function ghAbsent(w: World): void;                     // w.env.PATH holds no gh at all
export function ghNotLoggedIn(w: World): { calls(): string[] };
export function ghStalls(w: World): { calls(): string[] };
```

## Design Notes

- **Lookup (FR-001, FR-007)**: `lookupPr` runs the same `gh pr view <n> --repo <repo> --json ...` command and JSON parsing as today's `askGh`, with `timeout: o.timeoutMs` and `killSignal: "SIGKILL"`, and returns:
  - `answered` for exit 0 with a state of OPEN, CLOSED or MERGED;
  - `missing` when the exit is non-zero and stderr matches `Could not resolve to a PullRequest`, `not found`, `HTTP 404`, `HTTP 403` or `Resource not accessible`, unless stderr also mentions `rate limit` (a rate limit names no PR, so it is `unavailable`); also `missing` for exit 0 with JSON that does not parse or has another state;
  - `unavailable` otherwise, with `reason`: `Bun.which("gh", { PATH: env.PATH })` null → `gh: not installed`; stderr mentions `gh auth login` or `not logged` → `gh: not logged in`; `p.exitedDueToTimeout` (the flag `stopIfInterrupted` already honors) → `gh: timed out`; else `gh: <first non-empty stderr line>`, or `gh failed` when stderr is empty. A throwing `Bun.spawnSync` counts as `gh failed`.
  - `prInfo` keeps its signature, its per-command cache and its null-on-failure contract, and maps `lookupPr(..., { timeoutMs: 60_000 })` to `info` or null.
- **Where lookups happen**: in `commits()` of `src/run/propose.ts`, plain path only, after the existing "no fetched commit" check (an unfetched run is refused without calling `gh`). Patches in list order; only `upstreamPr` patches are asked. Once one returns `unavailable`, the rest get `lookup: "skipped"` (FR-007); PRs answered earlier keep their answers. The timeout is 15 000 ms, or `Number(ctx.env.DEBASER_GH_TIMEOUT_MS)` when that is set (tests only, research R5).
- **Skip decision (FR-002 to FR-005)**, per live patch, `decideSkip` in `merged-state.ts`:
  - `contained` → skip (FR-003);
  - `lookup.kind === "answered"` → skip iff `mergeCommitContained`; the report mark is ignored (FR-002). `mergeCommitContained` is computed with `git.isAncestor(repo, mergeCommit, upstream)`, which is false when the object is missing locally (`merge-base --is-ancestor` exits 128);
  - otherwise → `!pinned && reportMerged`, which is exactly today's plain rule (`(!p.pin && merged.has(sourceKey)) || isAncestor`). This covers failed lookups (FR-005) and every patch that is not looked up. Build reports mark only PRs `skipped-merged` (`mergeloop.ts`), so own and fork branches stay containment-only as the spec's edge cases say, and pinned PRs are decided by containment of the pin (FR-004).
- **Notes (FR-006)**, `noteFor`: a PR fell back when `upstreamPr` and its lookup is not `answered`.
  - `unavailableReason` set and at least one PR fell back: `note: PR states unavailable (<reason>); a PR squash-merged since the last build may be test-merged`. This wins over the per-PR note when both kinds of failure happened in one run (exactly one note line).
  - otherwise, when some lookups are `missing`: `note: PR state unavailable for <display>, <display>; using the last build report` (displays in list order).
  - otherwise null.
- **Stderr notice (edge case)**: for an answered PR that is MERGED on GitHub, whose merge commit is not in the last fetch and whose own commit is not contained (the same condition as `fetchPatch`), `commits()` calls `ctx.progress("note: <display>: the PR is merged, but not into the fetched <branch>; merging it")`, which prints as `debaser: note: ...` on stderr, the same line `--fetch` prints. Pinned PRs are not looked up (FR-004), so `--fetch`'s pinned variant of this notice and its "closed without merging" warning have no plain counterpart; the skip decisions still agree.
- **Printing**: `computeProposal` returns `notes` (zero or one line from `noteFor`; always `[]` on the `--fetch` path). `proposed()` in `move.ts` builds `shown = [...notes, ...render(...)]`, so the note leads stdout in every outcome: kept, already best, "run ... --yes" off a terminal, the interactive prompt (printed with the proposal before `Apply this order?`), declined, and applied.
- **`--fetch` path**: untouched (`fetchPatch` already applies the rule).
- **Existing tests**: `noGh` is a `gh` that exits 1 with empty stderr, so plain `move --propose` tests in `tests/integration/order.test.ts` that use it now print `note: PR states unavailable (gh failed); ...` first. Their assertions use `toContain`, `toMatch` and `toEndWith`, so they stay green unchanged; the report-mark test there ("propose skips a patch the last build found merged upstream") becomes the fallback regression test.
- **SC-004 measurement**: lookups are sequential `spawnSync` calls; the opt-in `tests/integration/order-perf.test.ts` (DEBASER_PERF=1) answers its 15 PRs through `stubGh` so the 30-second budget includes the lookup path, and `quickstart.md` step 5 times 15 real lookups against GitHub, where the threshold is under 15 s of lookup time.

## Complexity Tracking

No constitution violations.
