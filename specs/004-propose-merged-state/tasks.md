# Tasks: Merged-upstream detection in `move --propose` without `--fetch`

**Input**: Design documents from `specs/004-propose-merged-state/`
**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/cli.md, quickstart.md

**Tests**: Included (each story has an Independent Test; the project tests behavior on real repositories).

## Phase 1: Setup

- [ ] T001 Extend `stubGh` in `tests/support/world.ts` so a PR without an answer exits 1 with `GraphQL: Could not resolve to a PullRequest with the number of N. (repository.pullRequest)` on stderr, and add helpers `ghNotLoggedIn(w)` (exit 4, stderr `To get started with GitHub CLI, please run:  gh auth login`) and `ghStalls(w)` (sleeps 5 s) for integration tests; existing tests stay green (`bun test tests/integration/order.test.ts tests/integration/status.test.ts`)

## Phase 2: Foundational

- [ ] T002 Write unit tests in `src/github/gh.test.ts` for `lookupPr` classification using small stub `gh` scripts on a temporary PATH: valid JSON → `answered`; "Could not resolve to a PullRequest", "HTTP 404", "HTTP 403", "Resource not accessible" → `missing`; invalid state in JSON → `missing`; no `gh` → `unavailable` "gh not installed"; `gh auth login` in stderr → `unavailable` "gh not logged in"; exceeding `timeoutMs` → `unavailable` "gh timed out"; other errors → `unavailable` with the first stderr line, or "gh failed" when empty
- [ ] T003 Implement `lookupPr(repo, number, env, { timeoutMs })` returning `PrLookup` (data-model.md) in `src/github/gh.ts`, sharing the command and JSON parsing with `askGh`; reimplement `prInfo` on top of it with the existing 60 000 ms timeout, cache and null-on-failure contract (FR-009); make T002 pass and keep `tests/integration/status.test.ts` green
- [ ] T004 Write unit tests in `src/run/merged-state.test.ts` for `decideSkip` and `noteFor` (data-model.md "Decision"): containment wins; answered MERGED with contained merge commit skips and ignores the report mark; answered MERGED with a merge commit not contained does not skip even if the report marks it; answered OPEN/CLOSED does not skip; missing/unavailable/skipped lookups use the report mark; non-upstream patches use containment only; `noteFor` returns the unavailable note with the reason when gh is unavailable and some PR fell back, the per-PR note naming `#a, #b` when only `missing` lookups happened, and null otherwise (contracts/cli.md wording)
- [ ] T005 Implement `src/run/merged-state.ts` (`PatchInput`, `decideSkip`, `noteFor`) to make T004 pass

## Phase 3: User Story 1 - Plain proposal agrees with the fetching one (P1)

**Goal**: plain `move --propose` skips squash-merged PRs like `--fetch`.
**Independent Test**: fixture with a squash-merged upstream PR and `stubGh` answering MERGED with the merge commit; `--fetch` then plain give the same skipped list and order.

- [ ] T006 [US1] Add integration tests in `tests/integration/propose-merged.test.ts` for scenarios 1.1 to 1.5: squash-merged PR skipped without a report mark; `--fetch` then plain agree (same skipped patches and order, SC-001); merged on GitHub but merge commit not in the last fetch takes part and the stderr notice appears; OPEN/CLOSED PRs unchanged; a pinned PR is not looked up (stub records calls) and is skipped only by containment
- [ ] T007 [US1] In the plain path of `commits()` in `src/run/propose.ts`, look up unpinned upstream PRs in list order with `lookupPr(..., { timeoutMs: 15000 })` (overridable by `DEBASER_GH_TIMEOUT_MS` for tests, research R5), stop asking after the first `unavailable`, build `PatchInput`s and decide skips with `decideSkip`; emit the "merged but not in the fetched <branch>" notice through `ctx.progress` as `fetchPatch` words it; leave the `--fetch` path untouched (FR-009)

## Phase 4: User Story 2 - Fallback when GitHub cannot be asked (P1)

**Goal**: never fail or hang because of `gh`; one note says what happened.
**Independent Test**: `noGh`, `ghNotLoggedIn`, `ghStalls` and a partly answering `stubGh` each give exit 0, the proposal, and one note.

- [ ] T008 [US2] Add integration tests in `tests/integration/propose-merged.test.ts` for scenarios 2.1 to 2.4: no `gh` (note with "gh not installed"), not logged in (note with "gh not logged in", `gh` called once), stalled `gh` with `DEBASER_GH_TIMEOUT_MS=500` (note with "gh timed out", total extra time under one timeout, called once), one unreadable PR among answered ones (note naming that PR only), no upstream PRs (no `gh` call, no note); notes on stdout before the proposal, once, also with `--yes` and when the current order is kept
- [ ] T009 [US2] Return `notes` from `computeProposal` in `src/run/propose.ts` (from `noteFor`) and print them in `proposed()` of `src/cli/commands/move.ts` on stdout before the rendered proposal in every outcome (contracts/cli.md)

## Phase 5: Polish

- [ ] T010 [P] Mention in `README.md` (ordering subsection) that `move --propose` asks `gh` for PR states without `--fetch` and falls back with a note
- [ ] T011 Run `bun run typecheck` and `bun test`, fix failures

## Dependencies

T001 → T006, T008. T002 → T003. T004 → T005. T003 + T005 → T007 → T009. US1 before US2 (T009 builds on T007).

## Implementation Strategy

Foundational helpers first (both pure or isolated), then the propose wiring (US1), then notes (US2), then docs and the full suite.
