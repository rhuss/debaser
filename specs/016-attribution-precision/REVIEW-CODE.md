# Code Review: Precise and Cheaper Attribution

**Spec:** specs/016-attribution-precision/spec.md
**Date:** 2026-12-22
**Reviewer:** Claude (speckit.spex-gates.review-code)

## Compliance Summary

**Overall Score: 98% (46/47)** after the fix for FR-013 (96%, 45/47, before it)

- Functional Requirements: 19/19 (18/19 before the fix)
- Acceptance Scenarios: 11/11
- Edge Cases: 11/11
- Success Criteria: 5/6. SC-006 needs the maintainer's machine and is not checked yet.

## Detailed Review

### Functional Requirements

`attribute.rs` is crates/debaser/src/steps/attribute.rs, `isolated.rs` is next to it.

| ID | Implementation | Status | Notes |
|----|----------------|--------|-------|
| FR-001 | attribute.rs `reproduce`; report.rs `write_report` (`<fix>^`); stop.rs `blame` (current commit) | Compliant | |
| FR-002 | attribute.rs `reproduce`; bun_test.rs `failures` | Compliant | Narrowed first, then the full step, else not reproduced, said in plain output and `report.md`. |
| FR-003 | attribute.rs `Counting`, `failing`, `failures_in` | Compliant | Tests compared by file and name. The intersection had no test; added. |
| FR-004 | attribute/search.rs `walk`; attribute.rs `first_failing` | Compliant | |
| FR-005 | attribute/search.rs `bisect`, `most_runs` | Compliant | Bound tested for 0 to 12 merges. |
| FR-006 | attribute.rs `confirm` | Compliant | |
| FR-007 | attribute.rs `candidates`, `confirm` | Compliant | |
| FR-008 | attribute.rs `confirm` | Compliant | Both first-patch exceptions covered. |
| FR-009 | `attribute` no longer receives the files of the fix | Compliant | |
| FR-010 | isolated.rs `run_selected` against `run_isolated` | Compliant | |
| FR-011 | one code path, `fix: Option<usize>` | Compliant | |
| FR-012 | `narrowed_args` unchanged | Compliant | |
| FR-013 | attribute.rs `isolated`, `say`; run/live.rs `attribute_progress` | Compliant (fixed) | A merge that conflicted ran nothing, but its duration replaced the time per run, so the next pairs looked almost free (4d8ab8d). |
| FR-014 | runstate.rs `unattributed` is optional and only in `run.json` | Compliant | |
| FR-015 | marks in specs 001 and 012 | Compliant | Every listed item is marked. See the evolution candidate below. |
| FR-016 | guide, behavior contract, `expected-v2/` | Compliant | README and the recipe key table still described only the flaky rerun; corrected (1c6c8ef). |
| FR-017 | stop.rs `cause`; attribute.rs `clash_groups`; report.rs `attribution_summary` | Compliant | |
| FR-018 | attribute.rs `shown_by_no_merge` | Compliant | |
| FR-019 | runstate.rs `Unattributed::words`, `unattributed_words` | Compliant | A state from before this feature claimed a merge search that never ran; reworded (39e4c47). |

### Acceptance Scenarios, Error Handling and Edge Cases

All acceptance scenarios and edge cases have a unit test in attribute.rs or isolated.rs, or an integration test in handoffs.rs. The edge case "some of the originally failing tests do not reproduce" had none; added (34848f2).

### Success Criteria

SC-001 to SC-004 are tested. SC-005 is recorded in quickstart.md. SC-006 (two minutes on the corgi runs) is open for the maintainer.

### Extra Features (Not in Spec)

- `Unattributed::Unclear`: a third reason, for a step that is gone from the recipe, a single merged patch that no merge shows failing, or tests that end empty for different reasons. FR-019 names two reasons that would both be wrong there. Keep.
- `combine` in handoff.rs shows a problem several clashes share only once. Follows from "one clash entry per pair". Keep.

### Spec-Declared Constants

The spec has no `## Constants` section; check skipped.

## Recommendations

### Spec Evolution Candidates
- [ ] Spec 012: the third edge case, the assumption on recorded rerun durations and US2 scenario 2 still describe the removed estimate fallback. FR-015 does not list them, so they are not marked.

### Optional Improvements
- [ ] See the open Minor and Notable findings in [review-findings.md](review-findings.md).

## Conclusion

One deviation was found and fixed. No requirement is unmet in the code. SC-006 is the only item without evidence.

## Deep Review Report

**Gate: PASS** (after fix round 1 and a narrowed round 2; no Critical or Important findings remain)

| Agent | Found | Fixed | Remaining | Status |
|-------|-------|-------|-----------|--------|
| Correctness | 1 | 1 | 0 | completed |
| Architecture & Idioms | 7 | 5 | 1 Minor, 1 Notable | completed |
| Security | 1 | 0 | 1 Minor | completed |
| Production Readiness | 4 | 1 | 3 Notable | completed |
| Test Quality | 7 | 5 (1 more partly) | 2 Minor | completed |
| Goal Alignment | - | - | - | skipped (no PR found) |
| CodeRabbit, Copilot, Codex (external) | - | - | - | skipped (`--no-external`) |
| Re-review (round 2) | 1 | 1 | 0 | completed, one agent for all perspectives |
| Test Suite (regression) | 0 | - | 0 | passed |
| **Total** | **21 raw, 20 merged** | **12 merged** | **4 Minor, 4 Notable** | |

MVP: Architecture & Idioms (7 findings)

Key fixes applied:

1. A conflicting merge no longer changes the time per run of the estimate.
2. Tests for which tests count: failed originally and again, told apart by file and name.
3. Tests for a fallback clash next to a confirmed pair, and for a pair named once.
4. Tests for files named only in a header, the estimate of a full run after a narrowed one, and a stop after a fix.
5. An older state no longer claims a merge search.

Each new test was checked by breaking the code it guards: eight mutations, all caught.

Post-fix spec coverage: 19/19 FRs still implemented (no requirement code removed).
