# Tasks: Merged-upstream detection in `move --propose` without `--fetch`

**Input**: Design documents from `specs/004-propose-merged-state/`
**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/cli.md, quickstart.md

**Tests**: Included (each story has an Independent Test; the project tests behavior on real repositories).

**Interfaces and Global Constraints**: every task uses the names and shapes in plan.md "Interfaces" and inherits plan.md "Global Constraints".

## Phase 1: Setup

- [X] T001 In `tests/support/world.ts`: make `stubGh` append `<repo>#<n>` to a calls file on every invocation and return `{ calls(): string[] }`; make a PR without an answer exit 1 with `GraphQL: Could not resolve to a PullRequest with the number of N. (repository.pullRequest)` on stderr; add `ghAbsent(w)` (sets `w.env.PATH` to a fresh empty directory, so `Bun.which("gh", { PATH })` finds nothing; git keeps working because `src/git/git.ts` spawns with `process.env`), `ghNotLoggedIn(w)` (records the call, exits 4 with stderr `To get started with GitHub CLI, please run:  gh auth login`) and `ghStalls(w)` (records the call, then `exec sleep 5` so the timeout's SIGKILL reaches the process holding the pipes). Add a case to `tests/support/world.test.ts` that `stubGh`'s `calls()` lists one entry per `gh pr view`. Existing tests stay green (`bun test tests/integration/order.test.ts tests/integration/status.test.ts tests/support/world.test.ts`)

## Phase 2: Foundational

- [X] T002 Write unit tests in the new `src/github/gh.test.ts` for `lookupPr` using small stub `gh` scripts on a temporary PATH passed through `env`: valid JSON → `answered` with the parsed `info`; stderr "Could not resolve to a PullRequest", "HTTP 404", "HTTP 403", "Resource not accessible" → `missing`; "HTTP 403: API rate limit exceeded" → `unavailable` with reason `gh: HTTP 403: API rate limit exceeded`; JSON with state `DRAFT` or unparseable stdout → `missing`; empty PATH → `unavailable` `gh: not installed`; `gh auth login` in stderr → `unavailable` `gh: not logged in`; `exec sleep 5` with `timeoutMs: 300` → `unavailable` `gh: timed out` and returns in under 2 s; other failures → `unavailable` with `gh: <first stderr line>`, or `gh failed` when stderr is empty; `prInfo` still returns null for a failing `gh` and the cached answer on a second call
- [X] T003 Implement `PrLookup` and `lookupPr(repo, number, env, { timeoutMs })` in `src/github/gh.ts` (plan.md Design Notes "Lookup"), sharing the command and JSON parsing with today's `askGh`; reimplement `prInfo` on top of it with the existing 60 000 ms timeout, cache and null-on-failure contract (FR-009); make T002 pass and keep `tests/integration/status.test.ts` and `tests/integration/build.test.ts` green
- [X] T004 Write unit tests in `src/run/merged-state.test.ts` for `decideSkip` and `noteFor`: `contained` skips whatever the lookup; answered MERGED with `mergeCommitContained` skips and ignores `reportMerged: false`; answered MERGED without `mergeCommitContained` does not skip even with `reportMerged: true`; answered OPEN/CLOSED does not skip; `missing`, `unavailable` and `"skipped"` lookups skip iff `reportMerged`; a pinned PR (`lookup: null`, `pinned: true`) with `reportMerged: true` does not skip; a branch (`lookup: null`) skips only by `contained`. `noteFor`: `unavailableReason "gh: not logged in"` with a fallen-back PR returns exactly `note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged`; two `missing` lookups return `note: PR state unavailable for acme/widget#12, acme/widget#15; using the last build report`; a `missing` lookup followed by an `unavailable` one returns only the unavailable note; all answered, or no `upstreamPr` input, returns null
- [X] T005 Implement `src/run/merged-state.ts` (`PatchInput`, `decideSkip`, `noteFor`, plan.md Design Notes "Skip decision" and "Notes") to make T004 pass

## Phase 3: User Story 1 - Plain proposal agrees with the fetching one (P1)

**Goal**: plain `move --propose` skips squash-merged PRs like `--fetch`.
**Independent Test**: fixture with a squash-merged upstream PR and `stubGh` answering MERGED with the merge commit; `--fetch` then plain give the same skipped list and order.

- [X] T006 [US1] Add integration tests in `tests/integration/propose-merged.test.ts` for scenarios 1.1 to 1.5. Squash-merge fixture: `pullRequest(w, upstreamRepo, n, files)` for the PR, then `upstreamMoves(w, sameFiles)` and `git(w.seed, "rev-parse", "HEAD")` for the squash commit, passed as `mergeCommit` to `stubGh` with state MERGED; no build report. Assertions: 1.1 plain run after a `--fetch` lists the PR under `skipped (in upstream already; they keep their place):`, exit 0, no note on stdout; 1.2 `--fetch` then plain print the same skipped section and the same proposed order lines (SC-001, FR-010); 1.3 merge commit created after the last fetch (or a sha absent locally) → the PR takes part and stderr contains `debaser: note: acme/widget#<n>: the PR is merged, but not into the fetched main; merging it`; 1.4 OPEN and CLOSED answers → not skipped unless contained; 1.5 a pinned PR is absent from `calls()` and is skipped only when upstream contains the pin
- [X] T007 [US1] In the plain path of `commits()` in `src/run/propose.ts`, after the "no fetched commit" check: look up `upstreamPr` patches in list order with `lookupPr(repo, n, ctx.env, { timeoutMs })` (15 000, or `DEBASER_GH_TIMEOUT_MS` from `ctx.env`), stop asking after the first `unavailable` (`lookup: "skipped"` for the rest), build `PatchInput`s and set `skip` from `decideSkip`; emit the "merged but not into the fetched <branch>" notice through `ctx.progress` under the `fetchPatch` condition; keep the `unavailable` reason for T009; leave the `--fetch` path untouched (FR-009); T006 passes and `tests/integration/order.test.ts` stays green

## Phase 4: User Story 2 - Fallback when GitHub cannot be asked (P1)

**Goal**: never fail or hang because of `gh`; one note says what happened.
**Independent Test**: `ghAbsent`, `ghNotLoggedIn`, `ghStalls` and a partly answering `stubGh` each give exit 0, the proposal, and one note.

- [ ] T008 [US2] Add integration tests in `tests/integration/propose-merged.test.ts` for scenarios 2.1 to 2.4, each after a `--fetch` run that fetched the patches: 2.1 `ghAbsent` → exit 0, stdout starts with `note: PR states unavailable (gh: not installed); a PR squash-merged since the last build may be test-merged\n`, and a PR the build report marks `skipped-merged` is skipped; 2.2 `ghNotLoggedIn` with three upstream PRs → note with `gh: not logged in`, `calls()` has length 1; `ghStalls` with `DEBASER_GH_TIMEOUT_MS=500` and three upstream PRs → note with `gh: timed out`, `calls()` has length 1, and the run takes less than the same run with `ghAbsent` plus 2 s; 2.3 `stubGh` answering two of three PRs → note `note: PR state unavailable for acme/widget#<n>; using the last build report` naming only the unanswered PR; 2.4 only branches → `calls()` empty and no `note:` line on stdout. In every case the note line occurs exactly once (count occurrences of `note: PR state`), also with `--yes`, when the current order is kept as already best, and on a declined terminal prompt
- [ ] T009 [US2] Return `notes` from `computeProposal` in `src/run/propose.ts` (`noteFor` on the plain path, `[]` with `--fetch`); in `proposed()` of `src/cli/commands/move.ts` prepend them to the rendered lines so they lead stdout in every outcome (plan.md Design Notes "Printing", contracts/cli.md); in `src/cli/commands/move.test.ts` make the fake `compute` return `notes: []` and add a test with `notes: ["note: x"]` that checks the note is the first line for kept, already best, off-terminal, declined and `--yes` outcomes; T008 passes

## Phase 5: Polish

- [ ] T010 [P] Mention in `README.md` (ordering subsection near "`move --propose` test-merges the patches in memory") that without `--fetch`, `move --propose` asks `gh` for PR states and falls back to the last build report with a one-line note
- [ ] T011 [P] In `tests/integration/order-perf.test.ts`, replace `noGh(w)` with `stubGh` answering the 15 PRs as OPEN so the opt-in SC-004 run includes the lookups; run it once with `DEBASER_PERF=1` and keep it under 30 s
- [ ] T012 Run `bun run typecheck` and `bun test`, fix failures

## Dependencies

T001 → T006, T008, T011. T002 → T003. T004 → T005. T003 + T005 → T007 → T009. US1 before US2 (T009 builds on T007). T012 last.

## Implementation Strategy

Foundational helpers first (both pure or isolated), then the propose wiring (US1), then notes (US2), then docs, the perf check and the full suite.

## Coverage

| Requirement | Tasks |
|---|---|
| FR-001 lookup every unpinned upstream PR once | T002, T003, T006, T007 |
| FR-002 merged rule, report mark ignored for answered PRs | T004, T005, T006, T007 |
| FR-003 containment | T004, T005, T006 |
| FR-004 pinned PRs not looked up | T004, T006 (1.5), T007 |
| FR-005 fallback, never fail | T004, T005, T008 |
| FR-006 one note, two wordings | T004, T005, T008, T009 |
| FR-007 15 s limit, unavailable stops lookups | T002, T003, T007, T008 |
| FR-008 no PR, no gh call, no note | T004, T008 (2.4) |
| FR-009 other commands unchanged | T003, T007, T012 |
| FR-010 both paths agree | T006 (1.2) |
| SC-001 | T006 |
| SC-002 | T008 |
| SC-003 | T002, T008 |
| SC-004 | T011, quickstart.md step 5 |
