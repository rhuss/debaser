# Code Review: Attribute Stage in the Live View

**Spec**: `specs/012-attribute-stage/spec.md`
**Branch**: `012-attribute-stage`
**Date**: 2026-12-13
**Review**: Spec compliance, inline correctness/architecture/security/production/test-quality/goal-alignment passes, CodeRabbit, and Codex CLI.

## Compliance Summary

**Score: 100%**

- Functional requirements: 9/9 compliant
- Error handling: 1/1 compliant
- Edge cases: 5/5 covered
- Success criteria: 5/5 met
- Remaining findings: none

The repository's `AGENTS.md` restricts Codex subagents unless parallel work is requested. The six internal perspectives were therefore run inline. CodeRabbit's final pass reported zero findings. Codex CLI review findings were resolved during the fix loop and validated by tests.

## Requirement Coverage

| Requirement | Implementation | Result |
|---|---|---|
| FR-001–002 | `report/report.rs:334-342`; dynamic stage reduction in `live/state.rs` | The row starts only for pending agent attribution and is absent otherwise. |
| FR-003 | `steps/attribute.rs:84-138`; `run/live.rs:78-138`; `live/render.rs` | The current fix is shown before candidate scanning; candidate index, total, and patch update as reruns begin. |
| FR-004 | `report/report.rs:390-427`; `live/render.rs` | The completed summary represents drift, clash groups, and not-attributed results. |
| FR-005 | `run/verifyloop.rs:216-229`; `run/live.rs:78-138`; `timings/mod.rs:377-390` | Estimates prefer the current run's last plain-upstream rerun, then the latest recorded per-patch rerun; no duration is guessed without either. |
| FR-006 | `report/report.rs:339-369`; `timings/mod.rs` | One `attribute` item records the complete stage time. Per-patch detail keys are separate. |
| FR-007 | `timings/mod.rs:334-352`; `live/render.rs:345-358` | Ahead/behind compares shared stage items and excludes rerun detail keys. Older history without `attribute` contributes no zero duration. |
| FR-008 | `report/report.rs:334-339`; `run/stop.rs`; `run/verifyloop.rs` tests | Stop-path reporting has no finished-build artifact, so verify remains active and no attribute stage is emitted. |
| FR-009 | `steps/attribute.rs`; existing report, handoff, and plain-output tests | The original candidate selection and rerun algorithm is shared; existing progress text and report/handoff data are preserved. |

## Error and Edge-Case Review

- An isolated rerun error returns before stage completion; `report/report.rs` has a regression test for the open stage.
- Zero candidates produce a brief `not attributed` row and no patch rerun.
- Multiple fixes use one stage row, reset the per-fix counter, and preserve separate clash groups in the summary.
- Current-run upstream duration and historical per-patch fallback behavior are tested; the no-history case adds no guessed duration.
- Candidate detail timings do not double-count the aggregate attribute stage or distort ahead/behind comparisons.
- Tight live-view frames omit optional detail or fold completed rows while keeping the running attribute row and footer visible; legacy renderer snapshots remain unchanged when no attribute stage exists.

## Validation

`cargo test -p debaser` passed:

- 634 unit tests
- 8 recipe schema tests
- 50 smoke tests
- 0 doc-test failures

`cargo fmt --all` and `git diff --check` also passed.

## Findings Fixed During Review

Earlier review rounds identified and resolved estimate double-counting, missing use of open-stage history, stale estimates during candidate discovery, late fix-step progress during candidate scanning, use of a median instead of the latest per-patch fallback, aggregation of separate clash groups, live-frame row-budget overflow, and resume handling for an open timer and previously saved attribution results. The final review passes reported no remaining findings.
