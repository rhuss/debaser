# Deep Review Findings

**Date:** 2026-12-22
**Branch:** 016-attribution-precision
**Rounds:** 2 (round 1 full review, round 2 narrowed re-review of the fix diff)
**Gate Outcome:** PASS
**Invocation:** quality-gate (ship pipeline, ask: never)

## Summary

| Severity | Found (merged) | Fixed | Remaining |
|----------|----------------|-------|-----------|
| Critical | 0 | 0 | 0 |
| Important | 3 | 3 | 0 |
| Minor | 13 | 9 | 4 (1 partly fixed) |
| Notable | 4 | - | 4 |
| **Total** | **20** | **12** | **8** |

**Agents completed:** 5/5 (Goal Alignment skipped: no PR). External tools disabled with `--no-external`.
**Agents failed:** none

## Findings

Paths are relative to crates/debaser unless they start elsewhere. Lines are those at the time of the review (457f32d).

### Important, fixed (round 1, 34848f2)

| ID | Place | What was wrong and why it matters | Source | Resolution |
|----|-------|-----------------------------------|--------|------------|
| F-1 | src/steps/attribute.rs:262-273 | No test covered a partial reproduction. Counting every original failure, or every failure of the reproduction, survived all tests and would hand off patches for a flaky or unrelated test. | Test quality | `only_tests_that_failed_originally_and_again_count` |
| F-2 | src/steps/attribute.rs:266, 437 | No test had the same test name in two failing files, so comparing by name alone survived and would find the wrong merge. | Test quality | `tests_of_the_same_name_in_two_files_are_told_apart` |
| F-3 | src/steps/attribute.rs:141-147, 410-419 | One test with a pair next to one without (FR-008), and "each pair named once" (US1.4), were untested. | Test quality | `a_test_without_a_pair_clashes_next_to_one_that_has_its_pair`, `a_pair_two_tests_end_at_is_named_once` |

### Minor, fixed

| ID | Place | Finding | Source | Resolution |
|----|-------|---------|--------|------------|
| m-1 | src/steps/attribute.rs:470-478 | A merge that conflicted was taken as the latest run, so the estimate dropped to almost nothing (FR-013). Display only. | Stage 1, correctness, production | 4d8ab8d, with a test that failed before |
| m-2 | src/core/runstate.rs:288-294 | A state from before spec 016 claimed "no merge shows the failure", although no merge was searched (FR-019). | Architecture | 39e4c47 |
| m-3 | src/steps/isolated.rs:112-113 | Comment said worktree names are never reused; the reproduction's are. | Architecture | 1c6c8ef |
| m-4 | README.md:265, docs/guide recipe-toml.adoc:273 | `{tests}` described only for the flaky rerun. | Architecture | 1c6c8ef |
| m-5 | tests/parity/scenarios/harness-check-fixed.toml:1-3 | Comment described the removed rule on files of the fix. | Architecture | 1c6c8ef |
| m-6 | tests/support/mask.rs:264 | Comment named the wrong versions. | Architecture | 1c6c8ef |
| m-7 | src/steps/attribute.rs:281-296 | A file named only in a header was not shown to make no candidate (FR-007). | Test quality | 34848f2 |
| m-8 | src/run/stop.rs:202 | No test for a stop after a committed fix (FR-001). | Test quality | 34848f2 |
| m-9 | specs/016-attribution-precision/data-model.md:11 | Said how an absent reason reads, which m-2 changed. | Re-review (round 2) | corrected with this report |

### Minor, open

| ID | Place | Finding | Source | What it needs |
|----|-------|---------|--------|---------------|
| o-1 | src/steps/attribute.rs:252-262 | Test file names from a log become arguments unchecked. A patch could print a header such as `--preload=/x.test.ts:` and influence the runs of other patches, so a wrong handoff is possible. No new code execution: the patch's code runs anyway, and the flaky rerun on `main` does the same. Not tried against bun. | Security | Fall back to the full step when a name starts with `-` or leaves the tree, best together with the flaky rerun |
| o-2 | specs/012-attribute-stage/spec.md:42, 69, 108 | Three passages still describe the removed estimate fallback. FR-015 does not list them. | Architecture | Resolved after the review: Roland agreed, FR-015 is extended and the passages are marked |
| o-3 | src/run/live.rs:130-132 | No test has a history with an `attribute` time, so not subtracting it would go unnoticed. The other half of this finding (a full run estimated from a narrowed one) is fixed. | Test quality | One test with a saved history |
| o-4 | tests/parity.rs:551-553 | The `attribution` tag skips all of `report.md` and the report files against 0.1.2, which is more than the feature changed. `expected-v2/` pins them. | Test quality | Cut only the attribution lines, or keep the comparison for the two scenarios whose reports are unchanged |

## Notable Observations

### NOTABLE-1
- **File:** src/plugins/parsers/mod.rs:31-37 (architecture)
- **Description:** `failed_tests` and `failures` hold the same tests twice, and only parser tests read the first.
- **Rationale:** A new parser that fills only `failed_tests` would silently never be narrowed.

### NOTABLE-2
- **File:** src/steps/attribute.rs `reproduce`, `first_failing`, `confirm` (production readiness)
- **Description:** The step can run several times on the same tree: the last merge when no fix follows it, and the first patch alone when it merges cleanly.
- **Rationale:** With one patch and a slow full step, three runs have the same content. The spec asks for these runs, so reusing a result needs a spec change.

### NOTABLE-3
- **File:** src/report/report.rs:361-368 (production readiness)
- **Description:** An error while creating a worktree for an attribution ends a finished build before its report is written.
- **Rationale:** Not new, but more worktrees are created now.

### NOTABLE-4
- **File:** src/steps/attribute.rs:462-469 (production readiness)
- **Description:** `attribute-rerun:` items are still saved to the timing history, and nothing reads them from there any more.
- **Rationale:** Growth is bounded by the 20 runs kept, so this is only unused data.

## Post-Fix Spec Coverage

No fix removed requirement code. All 19 functional requirements verified after the fix loop.

## Test Suite Results

After the last code change, with the tests skipped that need `killpg`:

| Suite | Result |
|---|---|
| unit (debaser) | 834 passed, 14 skipped |
| recipe_schema, smoke, xtask | 8, 57 and 94 passed |
| integration | 481 passed, 1 ignored |
| parity | 116 passed |
| upgrade, git_process_count, fetch_timing | 66, 52 and 51 passed (2, 1 and 0 ignored) |
| live_cadence, signals | 52 and 58 passed (14 signal tests skipped) |

fmt, clippy with `-D warnings`, `cargo xtask lint` and `cargo xtask inventory check` pass.
