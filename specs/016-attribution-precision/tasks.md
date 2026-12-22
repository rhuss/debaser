# Tasks: Precise and Cheaper Attribution

**Input**: Design documents from `specs/016-attribution-precision/`

**Prerequisites**: plan.md, spec.md, research.md (R1 to R8), data-model.md, contracts/progress.md, quickstart.md

**Tests**: Requested. Write the tests of a task first and see them fail.

**Organization**: by user story. Source paths are relative to `crates/debaser/src/`, tests to `crates/debaser/tests/`, other paths to the repository root.

## Global Constraints (every task inherits these)

- Rust 1.93, existing crates only.
- No em-dash or en-dash characters in new text.
- `run_isolated`, the flaky retries, the handoff kinds and `result.json` keep their behavior (FR-010, FR-012, FR-014).
- Never edit `tests/parity/expected/` (recorded from debaser 0.1.2).
- Commits without AI attribution lines. Never push.
- `killpg()` fails in the sandbox this runs in. Never change production code, and never loosen, skip or rewrite a test, to get past that. Tests on the baseline list count as "cannot be verified here"; every other test must pass. A new test that needs `killpg()` is written properly and listed.
- Run test suites under `timeout`, one full suite at a time.

## Phase 1: Setup

- [x] T001 Record the baseline of unchanged main, both test tiers, to tell known sandbox failures from new ones (done by the ship session, see `/sandbox/ship-reports/debaser.md`)

## Phase 2: Foundational

- [x] T002 [P] Add `FailedTest { file, name }` and `ParsedFailure.failures` in `plugins/parsers/mod.rs`, filled in `bun_test.rs` (all failures, timeouts included), empty in `tsc.rs`, `cargo_test.rs` and `generic.rs`, with unit tests (data-model.md `ParsedFailure.failures`)
- [x] T003 [P] Add `run_selected` in `steps/isolated.rs`: worktree of a base with refs merged, dependency step and all earlier steps run with their results ignored, then the failing step with an optional `{tests}` selection; returns passed, failed or conflict plus the log path. Share the worktree handling with `run_isolated`. Unit tests: a failing earlier step does not decide, the selection reaches the command, a conflict runs nothing, the worktree is gone afterwards, also when the run is interrupted (R1, FR-010, data-model.md "Interfaces")
- [x] T004 [P] Add the optional `unattributed` field to `Fix` and `StopFailure` in `core/runstate.rs`, following data-model.md `Fix.unattributed` and `StopFailure.unattributed`, with tests that old state files load and that an absent value is not written. Struct literals to extend: `run/harness_fix.rs`, `run/stop.rs`, `run/resume.rs`, and tests in `report/report.rs`, `run/resume.rs`, `core/runstate.rs`
- [x] T005 [P] Create `steps/attribute/search.rs` with two pure functions over a fallible run closure: `walk` (each counting test to the first point where it fails, later runs only for tests still open) and `bisect` (first failing point of n merges plus the known-failing end). Unit tests: order, early end, a test that never fails, a point where nothing loads, every answer position for n = 0 to 12 within ceil(log2(n + 1)) runs, errors passed on (R4, FR-004, FR-005, SC-004)

**Checkpoint**: building blocks compile and are tested; behavior is unchanged.

## Phase 3: User Story 1 - Only the patches that cause the failure (P1)

**Independent Test**: four patches touch the failing file, two clash, exactly those two get a handoff.

- [ ] T006 [US1] Write failing unit tests in `steps/attribute.rs` with a `bun-test` step backed by a `sh` stub that prints bun's format: the 2 of 4 clash (SC-001), drift, an unrelated failing test is not drift (SC-002), two tests from different merges, a patch in two pairs, no confirmed pair, no candidate, first merged patch passing alone and conflicting alone, no merge shows it (FR-018, all its branches), typecheck failing from the third merge on, a step no longer in the recipe (nothing runs), a missing log (full step), and every row of the reason table in data-model.md
- [ ] T007 [US1] Implement reproduce, search, alone and pair in `steps/attribute.rs`, returning the attributed patches and the reason when there are none (FR-001 to FR-009, FR-018). Follow the interfaces, run names and reasons in data-model.md. Print the plain lines of contracts/progress.md, since the unit tests assert them. Return early for a step that is not in the recipe
- [ ] T008 [US1] Pass the tree and store the reason in both callers: the fix commit's parent in `report/report.rs`, the current head in `run/stop.rs`; carry it through `run/resume.rs` (FR-001, FR-011)
- [ ] T009 [US1] Name every result in `cause` in `run/stop.rs`, count pairs as separate groups in `attribution_summary` in `report/report.rs`, both through `clash_groups`. In `combine` in `report/handoff.rs` show an identical problem once, with a test. Give the actual reason in `report.md` (fixes and stops), the stop block and the agent prompt, with tests (FR-017, FR-019, contracts/progress.md)

**Checkpoint**: verdicts are right for both callers.

## Phase 4: User Story 2 - Only the failing tests run (P1)

**Independent Test**: the commands recorded by a stub step after the reproduction hold only the failing files.

- [ ] T010 [US2] Test the narrowing in `steps/attribute.rs` and fix what the tests show: a stub that logs its arguments shows only failing files after a narrowed reproduction (SC-003); fall back to the full step when the narrowed run does not reproduce; not reproduced at all; an unhandled error in the log next to failing tests; a step without `{tests}` and 11 merges stays within 4 search runs (SC-004)
- [ ] T011 [US2] Update `integration/handoffs.rs` for the new behavior (a failure that names no file is now attributed, R6; the single-patch clash hands off both `a` and `b`; `stale` becomes `rebase, build-drift`; the "runs nothing" and "how many are left" tests get new assertions and names), and add an end-to-end build and a stop with a narrowed clash

**Checkpoint**: cost is bounded as specified.

## Phase 5: User Story 3 - See what attribution does (P2)

**Independent Test**: plain output and live events of one walk with a pair check match contracts/progress.md.

- [ ] T012 [US3] Test in `integration/handoffs.rs` that the plain lines of a whole attribution match contracts/progress.md and are the same after a fix and at a stop, apart from the reproduction line
- [ ] T013 [US3] Add the phase and the other patch to `AttributeProgress` in `live/events.rs`, and follow it in `live/event_log.rs`, `live/state.rs` and `live/render.rs`, with tests; no row at a stop (FR-013, FR-014)
- [ ] T014 [US3] Estimate from the runs still possible and the latest run of the same kind in `run/live.rs`; remove `attribute_rerun_latest` from `timings/mod.rs` (R7)

## Phase 6: Polish

- [ ] T015 Add the independent parity tag `attribution` as R8 describes, in `tests/support/scenario.rs`, `tests/parity.rs` and `xtask/src/parity.rs`, tag the 16 scenarios R8 lists, record them with `cargo xtask parity record --v2`, and review every changed recording by eye (R8)
- [ ] T016 [P] Update `docs/behavior-contract.md`, `docs/test-inventory.md` and the guide pages `recipe-author/steps.adoc`, `recipe-author/harness-verification.adoc`, `reference/files-and-codes.adoc`, `user/stops.adoc` (the lines about blame) and `overview/concepts.adoc` (entry `live-view`) (FR-016), one sentence per line in AsciiDoc. In the inventory tables keep the reference column and the row counts, which `cargo xtask inventory check` freezes
- [ ] T017 [P] Mark FR-058 in `specs/001-standalone-patch-build-tool/spec.md`, and FR-003, FR-005, FR-009, US3, SC-005 and the first edge case in `specs/012-attribute-stage/spec.md` as superseded by spec 016, to the extent FR-015 names
- [ ] T018 Time a complete narrowed and a complete bisected attribution end to end on a fixture with 11 merged patches, and record both under "Measured" in `quickstart.md` (SC-005)
- [ ] T019 Run `cargo fmt --check`, clippy as CI does, `cargo xtask lint`, `cargo xtask inventory check`, `cargo xtask schema --check`, `cargo xtask schema check-guide` and `cargo test-all`; compare failures with the baseline, and list every test that cannot be verified here

## Dependencies

- T002 to T005 are independent of each other and block T006.
- T006, T007, T008, T009 in order. T010 after T007, T011 after T009.
- T012 after T007, T013 after T012, T014 after T013.
- T015 after T014. T016 and T017 after T014. T018 after T010. T019 last.

## Parallel Example

T002, T003, T004 and T005 touch different files and can be written together.

## Strategy

US1 is the smallest useful change: right verdicts, already with narrowed runs. US2 proves the cost, US3 adds what the user sees. All three ship together, because parity recordings pin the output.
