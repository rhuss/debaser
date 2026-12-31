# Research

## R1: Earlier steps in attribution runs

- **Decision**: a new `run_selected` runs the dependency step and every earlier step, ignores their results, and judges only the failing step. `run_isolated` stays as it is for the plain-upstream rerun.
- **Rationale**: in all four recorded runs the typecheck fails from `#74` on. Stopping there, as `run_isolated` does, would report every later merge as failing.
- **Alternatives**: skipping earlier steps breaks tests that need a native build. Declaring which steps matter needs a recipe change.

## R2: Narrowing for attribution

- **Decision**: narrow when the step has a whole `{tests}` argument (as the verify loop requires) and at least one entry in `failures` has a file. The narrowed arguments are the files in `failures`. `tsc` and `cargo-test` also fill `failed_files`, with source files, so that field alone is not enough. `narrowed_args` stays strict and is not used.
- **Rationale**: the failing files are already known when bun reports an unhandled error. The reproduction checks that the narrowed run is enough, so the strictness is not needed.

## R3: Identity of a test

- **Decision**: `ParsedFailure` gets `failures: Vec<FailedTest>` with an optional file and the name. Two tests are the same when file and name are equal.
- **Rationale**: the same test name occurs in several files. `bun_test::test_failures` already has both.
- `cargo-test` names no file to narrow to, and `tsc` has no tests, so both use the full step.

## R4: Bisection

- **Decision**: points are the merges `m1..mn` in order. Upstream is known to pass, the reproduced tree is known to fail. Search the first failing point in `m1..mn` plus the reproduced tree as the end point: n + 1 possible answers, at most ceil(log2(n + 1)) runs.
- If the answer is the end point, no merge shows the failure (FR-018).
- **Rationale**: the reproduced tree can hold earlier fixes, so `mn` is not known to fail.

## R5: The first merged patch

- Its merge commit is upstream plus that patch. If its lone merge conflicts, the walk has already shown it failing by itself, so it is drift. If it passes alone, the failure is not reproducible.

## R6: Failures that name no file

- Today nothing runs and nothing is attributed. The search needs no names, so such a failure is now attributed too. Names matter only for the other side of a clash and for FR-018.
- This changes the contract scenario "an agent fix that no patch is named for runs nothing".

## R7: Estimate

- **Decision**: the attribution keeps the duration of its latest run and whether it was narrowed. Before the first full run, use the latest `step:<name>:upstream:` duration. Before the first narrowed run, add nothing.
- `attribute_rerun_latest` (history) goes, because old runs do not say whether they were narrowed. The `attribute-rerun:` timing items stay.

## R8: Parity

- The recordings in `expected/` come from debaser 0.1.2 and are not edited.
- `Scenario::strictness()` returns one value, and 14 of the 16 affected scenarios already get `StopLayout` from it. A new strictness would never apply to them.
- **Decision**: an independent flag, `Scenario::attribution()`, next to `ending()`, for a tag `attribution`. When a run is compared with 0.1.2, standard error is cut from `debaser: working out which patches` to the stop block, or to the end when there is none, on both sides, together with the existing cuts. The step output echoed by reruns has no prefix, so cutting single lines is not enough.
- `report.md`, the file listing and the terminal frames are left out of the 0.1.2 comparison only for runs that attribute. Exit codes and standard output are always compared (after the `stop-layout` cut where that tag applies).
- **Found while implementing**: a `continue` or `rollback` after such a run writes the stored attribution into its own report again, and lists the handoff of a failure that 0.1.2 could not attribute. So `report.md` and the file listing are left out from the first run that attributes on, and in the runs after it the `  handoff: <path>` lines are cut from standard output on both sides. Their terminal frames are still compared.
- `compare = "none"` is not used.
- The tag goes into `TAGS`, `pins_v2()` and the "must have a recording" check of `expected_v2()`, and into the docs and usage text of `xtask/src/parity.rs`. `expected-v2/` pins the whole new output.
- Affected: build-after-install, build-json-stopped, harness-check-fixed, harness-fails-to-start, harness-handoff-clash, live-continue-step, live-long-run, live-narrow, live-plain-terminal, live-rollback, live-unicode-names, stop-harness-exhausted-continue, stop-harness-exhausted-rollback, stop-step-clash-continue, stop-step-continue, stop-step-rollback.
