# Research

## R1: Earlier steps in attribution runs

- **Decision**: a new `run_selected` runs the dependency step and every earlier step, ignores their results, and judges only the failing step. `run_isolated` stays as it is for the plain-upstream rerun.
- **Rationale**: in all four recorded runs the typecheck fails from `#74` on. Stopping there, as `run_isolated` does, would report every later merge as failing.
- **Alternatives**: skipping earlier steps breaks tests that need a native build. Declaring which steps matter needs a recipe change.

## R2: Narrowing for attribution

- **Decision**: use the parser's `failed_files` when the step has `{tests}` in its command. `narrowed_args` stays strict and is not used.
- **Rationale**: `failed_files` is already filled when bun reports an unhandled error. The reproduction checks that the narrowed run is enough, so the strictness is not needed.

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
- **Decision**: a scenario whose attribution output changes gets a tag `attribution`, handled like `stop-layout`: the attribution lines are cut before the comparison with 0.1.2, and `expected-v2/` pins the whole new output.
- Verdict changes (more precise handoffs) show in files as well. Such a scenario is compared only with its v2 recording, and the behavior contract says why.
