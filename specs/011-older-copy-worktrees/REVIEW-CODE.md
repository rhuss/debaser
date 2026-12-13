# Code Review: Older copies in worktrees, and notes that say what to do

**Spec:** specs/011-older-copy-worktrees/spec.md (with contracts/cli.md and data-model.md)
**Date:** 2026-12-13
**Reviewer:** Claude (speckit.spex-gates.review-code)

## Compliance Summary

**Overall Score: 100%** (97.6% at the first pass; the one deviation found then, and two more the deep review found, are fixed)

- Functional Requirements: 22/22 (100%), FR-001 to FR-021 and FR-013a
- Edge Cases: 14/14 (100%)
- Success Criteria: 6/6 (100%)
- Acceptance Scenarios: 11/11 (100%)

## Detailed Review

### Functional Requirements

| ID | Implementation | Status | Notes |
|----|----------------|--------|-------|
| FR-001 | git/cherry.rs `local_commits`, `changes` | Compliant | One `git log --left-right` lists both sides; only local commits whose full message matches a non-merge commit on origin's side are compared, by `git show -U0 --inter-hunk-context=0 --binary --no-renames --no-textconv --no-ext-diff` without `index` and `@@` lines, so context lines and line numbers do not count while file headers, modes, binary data and added and removed lines (whitespace included) do. Each pool commit matches one local commit, oldest first. |
| FR-002 | same | Compliant | A commit without text lines compares by its remaining patch bytes (empty, mode lines, binary data). |
| FR-003 | rebase/select.rs `assess`, plugins/sources/branch.rs `fetched`, status via `select` | Compliant | All three paths call `origin_copy::compare`. |
| FR-004 | select.rs in-worktree arm; origin_copy.rs `take_in_worktree` | Compliant | Planned only with `--in-worktree` and committed tracked files (lock-free probe); `reset --keep` after re-checking branch, commit, cleanliness and bisect; then handled like any in-worktree target (rebased, or left at origin's copy under the conflicting mode). |
| FR-005 | select.rs dirty and busy holds; origin_copy.rs `hold` | Compliant | Dirty, rebasing or bisecting worktrees (also `bisect --no-checkout`, fixed in review) are never touched; the merge phase takes origin's commit. |
| FR-006 | origin_copy.rs `take_selected`, `failed_held` | Compliant | A failed move leaves branch and worktree, keeps git's first error line in `held`, merges origin's commit; a commit made during the move is put back (review fix). |
| FR-007 | own_block.rs `Moved` entry | Compliant | `git -C <worktree> reset --keep <old>`; rollback leaves the move (integration-tested, and the printed undo is now run in three tests). |
| FR-008 | `take_planned` | Compliant | With rebasing off nothing touches a worktree; `--in-worktree` has no effect. |
| FR-009 | live/state.rs `rebase_item`, `held_detail`; render.rs `outcome` | Compliant | `older copy, building origin's[: reason]` dim; rebase runs say `builds use`. |
| FR-010 | `rebase_item` with `replaced` | Compliant | `rebased: took origin's copy (a to b)` as spec 008. |
| FR-011 | `diverged_detail`; render.rs `outcome` | Compliant | Amber, with the local-only count. |
| FR-012 | render.rs; `fetch_row` for rebasing off | Compliant | No path, id or command on rows; pinned at 100 columns with 30-character names, including 4-digit counts after the review fix. Plain output prints no per-branch line beyond the unchanged progress lines (contract). |
| FR-013 | own_block.rs `lines`, `markdown`; finish.rs `summary`, rebase_phase.rs | Compliant | One block after the notes, before `report:`; labels then commands alone on their own lines, never cut (the card draws 8-space command lines unwrapped); divergences list up to five commits and both ways out. |
| FR-013a | push.rs `line_of`, finish.rs, report.rs, branch.rs | Compliant | The old notes, inline undo and divergence lines are gone from human output; one entry per branch, rebase phase first. |
| FR-014 | report.rs `own_section`; stop.rs unchanged | Compliant | Stops write the block into report.md; the stop layout is unchanged; status reads the state at that moment. |
| FR-015 | own_block.rs `shown_path`; git.rs `short_ids` | Compliant | Relative inside the run directory, absolute otherwise and in report.md; short ids that git resolves back to exactly that commit (a ref named like an abbreviation now keeps the full id, review fix); quoted with `word`. |
| FR-016 | `entries_of_run` | Compliant | Moves carry only their undo; branches needing nothing have no entry. |
| FR-017 | cli/commands/status.rs `status_block`; views/status.rs | Compliant | Same block with `the next build uses`, dim older-copy cells, amber divergence, the `--in-worktree` label for a checked-out (not busy) older copy. |
| FR-018 | `rebase_summary`, `BRANCH_OUTCOMES`, `problems`, `summary_line` | Compliant | Older copies counted apart and never a problem; a divergence is a problem in a rebase run only. |
| FR-019 | core/runstate.rs | Compliant | Only optional run.json fields; `--json`, result.json, `status --json` and exit codes unchanged; `replacedLocal` for worktree moves. |
| FR-020 | parity `own-block` tag, parity-notes.md | Compliant | One scenario re-recorded with its reason; parity 116/116. |
| FR-021 | user/own-branches.adoc, user/status.adoc | Compliant | Rows, end block, `--in-worktree` for held older copies, rebases past changed context. Row wording aligned with the code in review. |

### Acceptance Scenarios

US1 AS1 to AS5, US2 AS1 to AS3 and US3 AS1 to AS3 each have integration tests in crates/debaser/tests/integration/origin_copy.rs (one row per branch without a path or command, the block with commands run where debaser ran, relative and absolute paths, status wording, context-only rebases recognized, amendments kept diverged, in-worktree moves with and without the flag, dirty and rebasing worktrees left alone).

### Edge Cases

All 14 are handled. The busy-worktree case also covers `git bisect start --no-checkout` (fixed in review). Untracked files that would be overwritten fail the move with git's error; origin's copy already on upstream is moved without a rebase; `--rebase off --in-worktree` moves nothing; a failed rebase after a move keeps origin's copy and the undo; empty, mode-only and binary commits compare by their whole patch; renamed files and reordered hunks are divergences; a moved line is the accepted limit; worktrees outside the run directory use absolute paths; ambiguous short ids use git's longer abbreviation; a stopped and continued run moves once; status with rebasing off shows no own-branch state.

### Extra Features (Not in Spec)

- Parity tag `own-block`, `Strictness::OwnBlock` and `mask::cut_own_block`: test-harness adaptation for the intended output change, precedented by `stop-layout` and `propose-note`. Keep.
- The block printed when `debaser rollback` ends a stopped rebase run: the same block as a finished run, so the moves' undo commands are not lost. Keep (FR-013 spirit).
- The put-back of a commit made during an in-worktree move (review fix for SC-004). Keep.

### Spec-Declared Constants

Spec has no `## Constants` section; check skipped.

## Conclusion

The implementation matches the spec. The first pass found one edge-case deviation (a `--no-checkout` bisect reported as a failed move); the deep review found two more spec gaps (a 3-digit divergence count wrapping a rebase-run row, FR-012; short ids shadowed by a ref of the same name, FR-015) and several ways a printed or executed command could drop local work, all fixed in three rounds. Details: [review-findings.md](review-findings.md).

## Deep Review Report

**Gate: PASS** (after fix round 3; no Critical or Important findings remain)

| Agent | Found | Fixed | Remaining | Status |
|-------|-------|-------|-----------|--------|
| Correctness | 2 | 2 | 0 | completed |
| Architecture & Idioms | 14 | 5 | 9 (6 Minor, 3 Notable) | completed |
| Security | 3 | 2 | 1 Notable | completed |
| Production Readiness | 6 | 3 | 3 (2 Minor, 1 Notable; R-1 shared) | completed |
| Test Quality | 11 | 2 | 9 Minor | completed |
| Goal Alignment | - | - | - | skipped (no PR; lands locally) |
| CodeRabbit (external) | 6 + 8 unverified (r1), 1 + 1 (r2), 2 (r3) | 4 | 3 Minor, 2 Notable (spec artifacts), 7 unverified refuted | completed |
| Codex (external) | 1 | 1 | 0 | completed |
| Copilot (external) | - | - | - | skipped (disabled in config) |
| Re-review (round 2) | 4 | 1 | 2 Minor, 1 Notable | completed |
| Test Suite (regression) | 1 | 1 | 0 | passed after round 1 |
| **Total (merged)** | **47** | **16** | **31 (23 Minor, 8 Notable)** | |

MVP: Architecture & Idioms (14 findings)

Seven Important findings, all fixed:

1. **`reset --keep` race** (correctness, production, CodeRabbit): a commit made in an agent's worktree between debaser's check and the in-worktree move would drop off the branch (SC-004). The commit check now runs last, and a commit the move went from is put back, read from HEAD's reflog together with HEAD and only while the branch is still at origin's copy (hardened over rounds 2 and 3 after the re-reviews showed ORIG_HEAD can be stale and that a later commit must never be reset over).
2. **Stacked rebase** (security): a branch rewritten by `rebase --update-refs` in another worktree got `git -C <that worktree> reset --keep`, which would reset the other branch; it now gets `git branch -f <branch> <origin>`.
3. **Busy failure lost its worktree** (Codex): a failed move because a worktree started rebasing or bisecting is now held as busy with that worktree.
4. **"commit or stash" label** (CodeRabbit, production): following "commit" and then the update command dropped the commit; the label now says "stash" (contract, data model and guide updated).
5. **Printed in-worktree undo never executed in tests** (test quality): three integration tests now run it.
6. **Round 2 and 3 regressions of fix 1** (CodeRabbit): the put-back could reset over a commit made after the move; fixed as described in 1.

Minor fixes: `--no-checkout` bisect counts as busy; lock-free cleanliness probe in agent worktrees; short ids verified against same-named refs; 3-digit divergence rows fit; rebase stage summary colored as the contract shows; guide row wording; stale doc comments and an unused parameter.

**Needs a human decision** (left as is, spec-level): the printed update and undo commands are not guarded against a branch that moved or a worktree that switched branches (FR-007 and FR-015 fix their form, N-1); a failed move whose branch gained a commit still offers the update command (R-1); the FR-017 status hint and US3 AS2 still say "once its tracked files are committed" (N-2).

Remaining Minor (details in review-findings.md): a residual sub-millisecond window in the put-back (git has no compare-and-swap for moving a worktree), no put-back check without a HEAD reflog, the stacked-rebase entry no longer names its worktree, no undo on Ctrl-C during a build's rebase phase, unpruned worktree errors, partial reset on a locked ref, several duplications and test gaps.

Post-fix spec coverage: 22/22 requirements verified ✓ all covered.

**Suites at gate:** `cargo test-all` 1635 passed, 0 failed, 4 ignored (at 567e224); after the round 3 fix (ed3ac39): fast tier 830/0, integration `origin_copy::` 43/0; integration `status::` 10/0, `rebase::` 48/0, `build::` 28/0 and parity 116/0 after round 1; `cargo fmt --check` and `cargo clippy --all-targets --features slow-tests` clean.
