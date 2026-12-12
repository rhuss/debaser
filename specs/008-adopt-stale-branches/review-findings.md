# Deep Review Findings

**Date:** 2026-12-12
**Branch:** 008-adopt-stale-branches
**Rounds:** 1 fix round, plus a re-review of it (fixes uncommitted on top of 425830b)
**Gate Outcome:** PASS
**Invocation:** quality-gate (ship pipeline stage 7)

## Summary

| Severity | Found | Fixed | Remaining |
|----------|-------|-------|-----------|
| Critical | 1 | 1 | 0 |
| Important | 3 | 2 | 0 (1 downgraded to Notable, see EXT-1) |
| Minor | 22 | 9 | 13 |
| Notable | 4 | - | 5 (with EXT-1) |
| **Total** | **30** | **12** | **18** |

Counts are after deduplication across agents and external tools. Refuted external questions are listed at the end and not counted.

**Agents completed:** 5/5 internal (goal alignment skipped: no PR), CodeRabbit (2 runs), one re-review agent for the fix round.
**Agents failed:** Codex (usage limit reached, no review). Copilot is disabled in the deep-review config.

## Findings

Format: ID, severity, location, source; what was wrong; resolution.

### Correctness

- **COR-1** Critical. `crates/debaser/src/git/cherry.rs` local_commits. Correctness agent (Important), test-quality agent (Important), CodeRabbit (unverified question). Matching was not one to one: `pairs.contains` let one origin commit vouch for several local commits. A local branch with A, revert of A, A again (cherry-picked, same message) against origin's A and revert counted as an older copy, so the move dropped the reapplied change from the branch and the build (SC-002). Confirmed with a failing unit test before the fix. **Fixed**: each origin (change, message) pair is consumed by one local commit, oldest first; tests for the revert case and for origin having the change twice too.
- **COR-2** Important. `crates/debaser/src/git/cherry.rs` changes. Known finding from the interrupted review. The `git show` output was split at every NUL byte, so a text patch holding a NUL (past git's binary sniff) made the comparison fail: such a branch was never taken from origin, and its divergence note could not list the local-only commits. **Fixed**: records start only at a NUL followed by a requested commit id and a line break (`record_starts`); a forged start in a patch gives a duplicate and fails safe. Tests: a NUL patch compared like any other (same and whitespace-only difference), a forged record start.
- **COR-3** Minor. `crates/debaser/src/rebase/origin_copy.rs` take. Correctness agent, production agent, CodeRabbit (unverified question). `take` re-checked only `git worktree list`, so a worktree that started rebasing or bisecting the branch after the selection (a detached HEAD) was not noticed, and the compare-and-swap still passed (FR-003). **Fixed**: `take` runs `hold` on a fresh snapshot and refuses unless the branch is free.
- **COR-4** Minor. `crates/debaser/src/rebase/origin_copy.rs` take, take_planned. Correctness agent. An empty commit reaching `update-ref --stdin` reads as all zeros, a compare-and-swap deletion of the branch. Not reachable today. **Fixed**: `take` refuses an empty old or new commit; unit test.

### Security

- **SEC-1** Minor. `crates/debaser/src/rebase/origin_copy.rs` hold, `crates/debaser/src/git/rebase.rs`. Security agent. A stacked rebase (`--update-refs`, or `rebase.updateRefs=true`) in another worktree also rewrites the branches listed in `rebase-merge/update-refs`; `hold` did not see them, so such a branch could be moved under the running rebase (FR-003). **Fixed**: `rebase_updates_branch` reads that file; `hold` counts it as rebasing. Tests in git/rebase.rs and origin_copy.rs.

### Test quality

- **TEST-1** Important. `crates/debaser/src/git/cherry.rs` tests. Test-quality agent. No test exercised the stripping of `index` lines and hunk headers, which is what lets a commit rebased over upstream changes to its own file count as the same change (SC-001). **Fixed**: unit test where upstream inserts lines above the change; it asserts that the headers differ and that the commit is equivalent. A mutation run (filter removed) makes it fail.
- **TEST-2** Minor. `crates/debaser/src/git/cherry.rs` tests. Known finding from the interrupted review. Nothing pinned that a message holding U+001F stays whole (`splitn(3, ...)`). **Fixed**: `a_commit_reworded_after_a_field_separator_on_origins_side_is_not_equivalent`; a mutation run (`split`) makes it fail.
- **TEST-3** Minor. `tests/integration/origin_copy.rs` with_rebasing_off_and_origin_unreachable. Test-quality agent. The clone's stale record of origin equalled the local branch, so the test could not tell "compare nothing when the fetch fails" from "compare with the stale record". **Fixed**: the clone fetches the newer copy first; the test asserts the record before breaking origin.
- **TEST-4** Minor. `tests/integration/origin_copy.rs`. Test-quality agent. No test for the `conflicting` rebase mode (FR-006). **Fixed**: an older copy behind upstream that merges cleanly is moved and merged unrebased; the same world checked out in a worktree is merged at origin's commit and not moved.
- **TEST-5** Minor. `tests/integration/origin_copy.rs` pinned and published tests. Test-quality agent. Only rebasing on was covered; with rebasing off, the guard in `take_planned` alone protects the published branch. **Fixed**: both tests loop over rebasing on and off.
- **TEST-6** Minor. `tests/integration/origin_copy.rs` live view test. Test-quality agent. With rebasing off, `continue` was checked only through the replayed event. **Fixed**: `continue` prints no progress line, no failure note, the move line once, and the branch stays moved, for both modes.
- **TEST-7** Minor. `crates/debaser/src/git/cherry.rs` tests. Re-review agent. Nothing pinned the positive one-to-one case (two equal local commits, two on origin). **Fixed**: extended the revert test.

### Architecture (all open, Minor)

- **ARCH-1** Move-line plumbing written in pairs: `finish.rs::planned_moves` and `report.rs::notes_items`/`branch_of`; `live/state.rs::from_run` rebuilds the event `take_planned` emits; `rollback_rebase` and `report.rs::unfinished_moves`. One helper per pair would keep them in step.
- **ARCH-2** Two `spread` helpers (2 and 4 spaces) exist because the divergence block travels as one newline-joined note string.
- **ARCH-3** A third private `short7` (push.rs, rebase.rs, origin_copy.rs).
- **ARCH-4** The diverged warning literal is written twice in `plugins/sources/branch.rs`; the origin_copy.rs module doc claims every older-copy text lives there.
- **ARCH-5** `run/fetch.rs::fetch_phase` is now called only by tests; build.rs calls `fetch_all` and `end_fetch_stage`.
- **ARCH-6** `take_planned` doc and `looked_at` mention pinned patches, which never get `older`.
- **ARCH-7** The `Replaced` doc names only the selection as its planner, not the rebasing-off path.
- **ARCH-8** origin_copy.rs mixes comparison, worktree inspection, run-state orchestration and text, and adds module cycles (`plugins::sources::branch` now depends on `rebase`, `run`, `live`).
- **ARCH-9** Which own branches may be moved is decided twice (`select` and `take_planned`); with rebasing off, reserved names (integration, `-prev`, upstream branch) are not excluded.

### Production readiness (open, Minor)

- **PROD-1** In a build with rebasing on, moves happen before the first save; an interruption or error before the save leaves no output naming the moves (the reflog keeps the old commit, nothing is lost).
- **PROD-2** With rebasing on, the held reason (with the `reset --keep` command) and a failed move's error reach plain output and report.md, but not the live view's end card; with rebasing off a note carries them to the card.
- **PROD-3** Per diverged branch, two `--cherry-mark` passes plus `git show`, and a build compares twice (fetch and selection); `status` pays this for every real divergence left in place.
- **PROD-4** `changes` holds the whole `git show --binary` output and a copy per record; a large binary asset in an own branch costs memory on every build and status. Hashing each record would bound it.

### Notable

- **NOTE-1** Status with `"rebase": "off"` in the patch list shows no own-branch state, so it does not announce an older copy the next build moves (FR-009 has no mode qualifier). Correctness and test-quality agents. Spec clarification candidate.
- **NOTE-2** A build that moves branches, stops in the merge phase and is rolled back prints the undo only in report.md; rebase runs print it on rollback. Correctness and production agents.
- **NOTE-3** With rebasing on, a real divergence's block is printed twice (under the rebase line and under the fetch warning), in plain output and report.md.
- **NOTE-4** One concept, five names (`older`, `stale`, `replaced`, `Hold`, `unmoved`); `RebaseResult.stale` means "older copy not moved" while `Own::Stale` means any older copy.
- **EXT-1** Notable (CodeRabbit major, downgraded). `cherry.rs` changes drops hunk headers, so a commit that makes the same textual change, with the same context and message, at a different copy of a repeated block counts as the same change. This is git's patch-id semantics, which the spec's Assumptions adopt ("ignoring where it sits in history"), and a real rebase may shift a hunk the same way, so a location check would break SC-001. One-to-one matching (COR-1) now also requires a counterpart per local commit.

## Refuted external questions (CodeRabbit, unverified)

- A commit made on the branch after the fetch could be overwritten: refuted, `take` is a compare-and-swap on the planned old commit.
- A local merge with its own resolution could count as an older copy: refuted, merges are never `=`; covered by `a_local_merge_and_the_side_commit_it_brought_in_are_never_equivalent`.
- Key-order tests could pass by accident: refuted, `serde_json` has `preserve_order`.
- Rollback after `continue --skip-branch` could lose a move line: refuted, the skipped result comes from `result_of`, which carries `replaced`.
- Swapped messages and whitespace-only differences (data-model.md): refuted, both are handled and tested.
- A moved branch could keep a containment skip, and origin moving between the fetch and the selection: pre-existing behavior for branches behind origin, not introduced by this feature.
- Spec-artifact comments (quickstart.md, tasks.md, research.md): out of scope for code review.

## Post-Fix Spec Coverage

No code was removed by the fix round (only replaced: the NUL split and the `contains` check). All FRs verified after the loop; see REVIEW-CODE.md.

## Test Suite Results

| Round | Command | Exit | Failures | Status |
|-------|---------|------|----------|--------|
| baseline (known fixes) | `cargo test` | 0 | 0 | passed |
| round 1 | `cargo test`, `cargo test -p debaser --features slow-tests --test integration origin_copy::` | 0 | 0 | passed (621 lib; 29 integration) |
| final | `cargo fmt --check`, clippy (all targets, slow-test features, `-D warnings`), `cargo test-all` | 0 | 0 | passed (parity 116/116, integration 390) |
