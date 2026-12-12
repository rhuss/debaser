# Code Review: Adopt stale own branches from origin

**Spec:** specs/008-adopt-stale-branches/spec.md
**Date:** 2026-12-12
**Reviewer:** Claude (speckit.spex-gates.review-code)
**Scope:** `git diff main...HEAD` (425830b, the trimmed scope) plus the review's uncommitted fixes

## Compliance Summary

**Overall Score: 97%** (37 of 38)

- Functional requirements: 12.5/13 (FR-009 partial, see below)
- Acceptance scenarios: 9/9
- Edge cases: 11/11
- Success criteria: 5/5 (SC-002 after the fix of COR-1)

The deep review found two deviations the compliance pass had missed, both fixed in this review: SC-002 was violated by many-to-one matching (a change made again after its revert was dropped by the move, COR-1), and FR-003 missed a worktree whose stacked rebase (`--update-refs`) rewrites the branch (SEC-1). The remaining partial item is FR-009 with `"rebase": "off"` in the patch list, a spec clarification candidate rather than a code fix.

## Functional Requirements

| FR | Implementation | Status | Notes |
|---|---|---|---|
| FR-001 | git/cherry.rs `local_commits`; rebase/origin_copy.rs `compare`; rebase/select.rs `assess` (lease); plugins/sources/branch.rs `fetched` (rebasing off) | Compliant | Compares with the push lease (fetched, else `origin/<branch>`, else debaser's record); with rebasing off, with the fetched copy, nothing when the fetch fails. Merges never equivalent. Same change, whitespace and full message required, one origin commit per local commit (after COR-1). |
| FR-002 | origin_copy.rs `take_selected`, `take`; run/rebase_phase.rs `plan_own_branches` | Compliant | Moves before any rebase; targets start from origin's commit; the merge phase takes the new tip. |
| FR-003 | origin_copy.rs `hold`, `held_reason`; select.rs; rebase_phase.rs `Choice::Origin` | Compliant (after SEC-1, COR-3) | Checked out (main checkout included), rebasing, bisecting, and now stacked rebases; `take` re-checks on a fresh snapshot. Note gives `git -C <worktree> reset --keep <origin commit>`; the build merges origin's commit. |
| FR-004 | origin_copy.rs `progress_line`, `move_line`, `undo_command`, `live_detail`; push.rs `lines`, `attention`; live/state.rs `rebase_item`, `from_run` | Compliant | One line with old, new and the shell-quoted undo; live row in the rebase stage, or the fetch stage with rebasing off. |
| FR-005 | origin_copy.rs `take` (reflog message, no ref of its own) | Compliant | Integration test: rollback leaves the move, the printed undo restores the old commit. |
| FR-005a | origin_copy.rs `failed_reason`, `take_selected`, `take_planned` | Compliant | Failed move: skipped/stale result or note with git's error; merged at origin's commit; run goes on. |
| FR-006 | branch.rs (fetch never moves); rebase_phase.rs `before_build` (`take_planned` after the fetch, before the reset); moves before the first save | Compliant | Every mode (all, conflicting, off); once per run across `continue` (tests for both modes). |
| FR-007 | select.rs `Comparison::Diverged`; branch.rs | Compliant | Left alone; local branch merged. |
| FR-008 | origin_copy.rs `divergence_block`, `take_command`, `keep_command` | Compliant | Up to five local-only commits, "and N more", both commands on lines of their own, shell-quoted, explicit lease. |
| FR-009 | cli/commands/status.rs `own_state`; views/status.rs `Own::Stale` | Partial | Correct with rebasing on (`! older copy of origin`, hint; checked-out variant with the update command). With `"rebase": "off"` in the list, status shows no own-branch state at all (as before), so it does not announce the move the next build makes. Spec evolution candidate. |
| FR-010 | report/report.rs `plan_entry` (`replacedLocal`); views/status.rs (`stale`) | Compliant | Only on existing `patches` entries; `rebase --json` unchanged (test); `"rebase": "stale"`, `"rebaseDetail": {"kind": "stale"}`. |
| FR-010a | all texts | Compliant | No "adopt" in any added text, flag or key (integration test asserts it). |
| FR-011 | none | Compliant | No setting. |

## Acceptance Scenarios

All 9 are covered by integration tests in `crates/debaser/tests/integration/origin_copy.rs`: US1 AS1 (build and rebase take origin's copy, one line each, origin's commit merged), AS2 (checked out in a worktree or the main checkout: not moved, origin merged, update command), AS3 (undo restores, rollback leaves the move), AS4 (rebasing off moves after the fetch, before the reset); US2 AS1 to AS3 (note with local-only commits and both commands, merge-phase warning, more than five); US3 AS1 and AS2 (status `stale` and `diverged`, nothing moved).

## Edge Cases

All 11 are handled and tested: a local merge commit, commits changed on the other machine (reworded, re-indented, swapped messages, squashed, resolved differently, and now a change made again after its revert), behind, ahead, push pending, no `origin/<branch>`, the main checkout, a pinned branch and the published branch (now with rebasing on and off), a branch being rebased or bisected in a worktree (now including stacked rebases), and a stopped run continued (both modes).

## Success Criteria

- SC-001: several older copies taken in one build (`a_build_takes_origins_copy_of_older_copies...`), including commits rebased over upstream changes to their own files (new unit test).
- SC-002: compliant after COR-1; every recorded way a local-only commit could pass for equivalent is tested.
- SC-003: `following_either_printed_command_ends_the_divergence`.
- SC-004: `each_printed_undo_puts_the_branch_back_and_rollback_leaves_the_move`.
- SC-005: the parity suite passes unchanged (116/116 in `cargo test-all`).

## Extra Behavior (Not in Spec)

- `take` refuses an empty commit (an empty value would make `update-ref` delete the branch).
- A comparison that git cannot make (or whose output cannot be split by commit) counts as a divergence, with git's error in place of the local-only commits; the branch is never moved.
- Commit subjects shown in notes have control characters made visible.

## Code Quality Notes

The comparison is strict by design: git's cherry-mark finds candidates, and each needs its own origin commit with byte-identical change and full message. The remaining items are architecture polish (duplicated move-line plumbing, two `spread` helpers, a third `short7`, module layering) and production notes (moves before the first save, process count per divergence, memory for large binary patches), listed in review-findings.md.

## Deep Review Report

**Invocation:** ship pipeline stage 7 (quality gate)
**Rounds:** 1 fix round, re-reviewed by one agent and CodeRabbit
**Gate Outcome:** PASS (no Critical or Important finding remains; one Important downgraded to Notable with a stated reason)

### Review Agents

| Agent | Found | Fixed | Remaining | Status |
|-------|-------|-------|-----------|--------|
| Known findings (interrupted review) | 2 | 2 | 0 | verified, fixed |
| Correctness | 5 | 3 | 2 Notable | completed |
| Architecture & Idioms | 10 | 0 | 9 Minor, 1 Notable | completed |
| Security | 1 | 1 | 0 | completed |
| Production Readiness | 7 | 1 | 4 Minor, 2 Notable | completed |
| Test Quality | 7 | 6 | 1 Notable | completed |
| Goal Alignment | 0 | 0 | 0 | skipped (no PR) |
| CodeRabbit (external) | 4 verified + 12 questions | 2 | 1 Important downgraded to Notable | completed (2 runs; round 2: 0 findings) |
| Codex (external) | 0 | 0 | 0 | failed (usage limit) |
| Copilot (external) | 0 | 0 | 0 | skipped (disabled in config) |
| Re-review of round 1 | 1 | 1 | 0 | completed |
| Test Suite (regression) | 0 | 0 | 0 | passed |

Raw counts per source; several overlap (one-to-one matching came from correctness, test quality and CodeRabbit; the re-check in `take` from correctness, production and CodeRabbit). After deduplication: 30 findings, 12 fixed, 18 remaining (13 Minor, 5 Notable).

MVP: Architecture & Idioms (10 findings)

### Key Fixes Applied

1. One-to-one matching: each origin commit stands for one local commit, so a branch that made a change again after its revert is no longer moved over origin's copy that lacks it (Critical, SC-002; correctness, test quality, CodeRabbit).
2. `git show` records split only at a NUL followed by a requested commit id and a line break, so a text patch holding a NUL is compared like any other; a forged record start fails safe (known finding).
3. A stacked rebase (`--update-refs`) in another worktree holds the branches it rewrites (security, FR-003).
4. `take` re-runs the full hold check on a fresh snapshot, covering a rebase or bisect started after the selection, and refuses empty commits (correctness, production, CodeRabbit).
5. Tests: the message field separator, a commit rebased over upstream changes to its file (the header filter, mutation-checked), the revert and re-apply cases, the unreachable origin with a fresh stale record, the `conflicting` mode, pinned and published with rebasing off, and `continue` reporting once in both modes.

### Remaining Findings

No Critical or Important findings remain. Remaining items, Minor or Notable, are in review-findings.md. The main ones:

- **EXT-1 (CodeRabbit major, downgraded to Notable):** equivalence drops hunk headers, so the same edit at a different copy of a repeated block counts as the same change. That is git's patch-id semantics, which the spec adopts, and a location check would break real rebases; one-to-one matching now also limits it.
- **FR-009 with rebasing off (Notable):** status does not announce older copies when the patch list has `"rebase": "off"`.
- **PROD-1 and PROD-2 (Minor):** moves are not reported if the build dies before its first save; held and failed reasons do not reach the live end card with rebasing on.
- **Architecture (Minor):** duplicated move-line plumbing, two `spread` helpers, a third `short7`, `fetch_phase` used only by tests, module cycles via origin_copy.rs, and protected-branch checks written twice (with rebasing off, reserved names are not excluded).

### Test Suite Results

| Round | Command | Exit | Failures | Status |
|-------|---------|------|----------|--------|
| baseline (known fixes) | `cargo test` | 0 | 0 | passed |
| round 1 | `cargo test`; `cargo test -p debaser --features slow-tests --test integration origin_copy::` | 0 | 0 | passed (621 lib, 29 integration) |
| final | `cargo fmt --check` | 0 | 0 | passed |
| final | `cargo clippy --workspace --all-targets --locked --features debaser/slow-tests,xtask/slow-tests -- -D warnings` | 0 | 0 | passed |
| final | `cargo test-all` | 0 | 0 | passed (lib 621, integration 390 with 1 ignored, parity 116, smoke 47, signals 63, upgrade 57, fetch timing 42, git process count 43, live cadence 43, xtask 101) |

## Conclusion

The implementation matches the trimmed spec except for status with rebasing off (FR-009, partial), which needs a spec decision. The deep review found and fixed one Critical defect (a reapplied change could be dropped by the move) and one FR-003 gap (stacked rebases), plus the two known cherry.rs findings. No Critical or Important finding remains.
