# Deep Review Findings

**Date:** 2026-12-13
**Branch:** 011-older-copy-worktrees
**Rounds:** 3 (round 1 full review, round 2 narrowed re-review of the fixes, round 3 external re-check of the last fix)
**Gate Outcome:** PASS
**Invocation:** quality-gate (ship pipeline, review-code stage)

## Summary

| Severity | Found | Fixed | Remaining |
|----------|-------|-------|-----------|
| Critical | 0 | 0 | 0 |
| Important | 7 | 7 | 0 |
| Minor | 32 | 9 | 23 |
| Notable | 8 | - | 8 |
| **Total** | **47** | **16** | **31** |

Counts are after deduplication. Findings that several sources reported count once (for example the `reset --keep` race was reported by the correctness agent, the production agent and CodeRabbit).

**Agents completed:** 5/5 internal (Goal Alignment skipped: no PR, the branch lands locally) + 2 external tools (CodeRabbit, Codex; Copilot disabled in config)
**Agents failed:** none

## Findings

### FINDING-1
- **Severity:** Important
- **Confidence:** 85
- **File:** crates/debaser/src/rebase/origin_copy.rs (`take_in_worktree`)
- **Category:** correctness
- **Source:** correctness-agent (also reported by: production-agent, coderabbit)
- **Round found:** 1
- **Resolution:** fixed (round 1, hardened in round 2)

**What is wrong:**
`take_in_worktree` checked that the worktree's HEAD was at the planned commit, then ran `git status` and the bisect probe, and only then `git reset --keep <origin>`. `reset --keep` has no compare-and-swap: it moves from wherever HEAD is when it runs.

**Why this matters:**
These worktrees belong to agent sessions that commit often. A commit made in the window drops off the branch (only the reflog keeps it), and the printed undo restores the planned old commit, not the new one. That breaks SC-004.

**How it was resolved:**
The HEAD check is now the last check before the reset. After the reset, `put_back_if_moved_on` reads the commit the reset moved from out of HEAD's reflog (`HEAD@{1}`, written in the same ref transaction) and, when it is not the planned commit, puts the branch back on it and fails the move with "moved on during the move". Round 2 showed that the first version, which read ORIG_HEAD, could reset to an unrelated old commit when a stale `ORIG_HEAD.lock` kept ORIG_HEAD from being written (git ignores that error), and CodeRabbit showed that it could reset over a commit made after the move. The put-back now uses the reflog and runs only while HEAD is still at origin's copy. A unit test covers the three cases (as planned, commit before the reset, commit after it).

### FINDING-2
- **Severity:** Important
- **Confidence:** 85
- **File:** crates/debaser/src/rebase/origin_copy.rs (`held_of`), crates/debaser/src/rebase/own_block.rs
- **Category:** security
- **Source:** security-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:**
`hold()` returns `Rebasing(w)` both when `w` rebases the branch itself and when `w` runs a stacked rebase (`--update-refs`) of another branch that rewrites this one. The end block then printed `git -C <w> reset --keep <origin>` for both.

**Why this matters:**
In the stacked case, `w` has the other branch checked out once its rebase ends; pasting the command resets that other branch to this branch's copy on origin and drops its commits, while the labelled branch stays untouched (SC-003).

**How it was resolved:**
`held_of` takes the branch and keeps the worktree only when that worktree rebases the branch itself; for a stacked rebase the held entry has no worktree, so the block prints `git branch -f <branch> <origin>` (which git refuses until the rebase is over) with the label "finish or abort that rebase, then update the branch". Unit tests cover both cases; data-model.md documents it.

### FINDING-3
- **Severity:** Important
- **Confidence:** 80
- **File:** crates/debaser/src/rebase/origin_copy.rs (`failed_held`)
- **Category:** external
- **Source:** codex
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:**
When a planned move failed because a worktree had started rebasing or bisecting the branch since the plan, `failed_held` only kept a worktree for `CheckedOut` and dropped the path for `Rebasing` and `Bisecting`.

**Why this matters:**
The block then printed `git branch -f`, which git refuses for a branch being rebased or bisected, so the printed way out could not work.

**How it was resolved:**
`failed_held` maps the branch's fresh hold: checked out names that worktree with git's error, rebasing or bisecting is held as such (via `held_of`, with the busy label), free keeps git's error without a worktree.

**External tool analysis (Codex):**
> If a branch planned as free becomes checked out in a worktree that is rebasing or bisecting before the move, `take` reports the operation but `hold` returns `Rebasing` or `Bisecting`, which this match discards. The end block then emits `git branch -f` instead of a worktree-specific reset command, so the suggested resolution cannot update the branch.

### FINDING-4
- **Severity:** Important
- **Confidence:** 80
- **File:** crates/debaser/src/rebase/own_block.rs (dirty label)
- **Category:** correctness
- **Source:** coderabbit (also reported by: production-agent)
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:**
The label of an older copy whose worktree has uncommitted changes read "commit or stash the changes, then update the worktree", followed by `git -C <w> reset --keep <origin>`.

**Why this matters:**
Following the "commit" half and then the command drops the new commit off the branch (SC-004).

**How it was resolved:**
The label now reads "stash the changes, then update the worktree". The wording was a plan-level text (spec Assumptions: exact wording is set in the plan), so contracts/cli.md, data-model.md, the quickstart and the user guide were updated with it.

### FINDING-5
- **Severity:** Important
- **Confidence:** 80
- **File:** crates/debaser/tests/integration/origin_copy.rs
- **Category:** test-quality
- **Source:** test-quality-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:**
SC-003 requires every printed command to run and do what its label says. The new in-worktree undo (`git -C <w> reset --keep <old>`, FR-007), also for the main checkout (`git -C .`) and after `rollback`, was only compared as a string.

**Why this matters:**
`rollback` does not undo an in-worktree move, so the printed undo is the only way back; a wrong commit or a wrong relative path would have passed every test.

**How it was resolved:**
Three integration tests now run the printed undo where debaser ran and assert branch, worktree HEAD, checked-out branch and a clean status.

### FINDING-6
- **Severity:** Minor
- **Confidence:** 75
- **File:** crates/debaser/src/rebase/origin_copy.rs (`hold`)
- **Category:** correctness
- **Source:** correctness-agent (also found in the compliance pass)
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** a worktree running `git bisect start --no-checkout` on the branch keeps it checked out, so `hold()` said `CheckedOut`. With `--in-worktree` the move was planned and then refused, and the row said "taking origin's copy failed" instead of "worktree is bisecting it" (spec Edge Cases).

**How it was resolved:** `hold()` returns `Bisecting` for a checked-out worktree whose `BISECT_START` names the branch; the unit test that pinned `CheckedOut` now pins `Bisecting`.

### FINDING-7
- **Severity:** Minor
- **Confidence:** 78
- **File:** crates/debaser/src/rebase/select.rs, origin_copy.rs
- **Category:** production-readiness
- **Source:** production-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** with `--in-worktree`, planning ran `git status` (with optional locks) in every worktree holding an older copy, dirty ones included, which takes `index.lock` there and can make an agent's `git add` or `git commit` fail.

**How it was resolved:** planning and the pre-move check use `modified_files` (`git --no-optional-locks status`), the same answer without the lock.

### FINDING-8
- **Severity:** Minor
- **Confidence:** 80
- **File:** crates/debaser/src/git/git.rs (`short_ids`)
- **Category:** security
- **Source:** security-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** `%h` is unique among objects only; a branch or tag named like the abbreviation wins when git reads the pasted command, so `reset --keep` or `branch -f` would go to that ref's commit (FR-015: "a short id that git resolves to exactly that commit").

**How it was resolved:** one more `git rev-parse` reads every abbreviation back; one that names something else stays a full id. Unit test with a tag named like an abbreviation.

### FINDING-9
- **Severity:** Minor
- **Confidence:** 85
- **File:** crates/debaser/src/live/render.rs
- **Category:** test-quality
- **Source:** test-quality-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** a rebase run's divergence row with 100 or more local-only commits is 61 characters and wraps next to a 30-character branch name at 100 columns (FR-012); the test sat exactly on the boundary.

**How it was resolved:** from 100 on the row reads `(123 local-only)`; the renderer test includes a 4-digit case.

### FINDING-10
- **Severity:** Minor
- **Confidence:** 70
- **File:** crates/debaser/src/live/render.rs
- **Category:** architecture
- **Source:** architecture-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** contracts/cli.md shows the rebase stage summary with "older copies" dim and "diverged" amber; the summary was drawn as one plain segment.

**How it was resolved:** `summary_line` styles the rebase stage's summary parts; unit test.

### FINDING-11
- **Severity:** Minor
- **Confidence:** 90
- **File:** docs/guide/content/modules/ROOT/pages/user/own-branches.adoc, contracts/cli.md, data-model.md
- **Category:** architecture
- **Source:** architecture-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** the guide and the contract documented the moved row as `rebased, took origin's copy (...)`; the code prints spec 008's `rebased: took origin's copy (...)`, which the contract itself calls unchanged.

**How it was resolved:** the guide, contract, data model and quickstart now show the colon form.

### FINDING-12
- **Severity:** Minor
- **Confidence:** 85
- **File:** crates/debaser/src/rebase/origin_copy.rs, core/runstate.rs, live/events.rs
- **Category:** architecture
- **Source:** architecture-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** doc comments still described removed or extended behavior (the `Hold` doc said debaser never moves a checked-out branch, the module doc, `held_reason`, `RebaseResult.stale`, `RunEvent` fields), and `unmoved_note` kept a parameter no caller used.

**How it was resolved:** comments updated; the unused parameter and its dead branch removed.

### FINDING-13
- **Severity:** Important
- **Confidence:** 75
- **File:** crates/debaser/src/rebase/origin_copy.rs (put-back after the move)
- **Category:** external
- **Source:** coderabbit (round 2, on the FINDING-1 fix)
- **Round found:** 2
- **Resolution:** fixed (round 2)

**What is wrong:** the first put-back reset unconditionally to the commit the move went from; a commit made on origin's copy after the move would have been reset over.

**How it was resolved:** the put-back runs only while HEAD is still at origin's copy (see FINDING-1); unit-tested.

### FINDING-14
- **Severity:** Minor
- **Confidence:** 75
- **File:** crates/debaser/src/rebase/origin_copy.rs (put-back after the move)
- **Category:** correctness
- **Source:** round-2 re-review agent
- **Round found:** 2
- **Resolution:** fixed (round 2)

**What is wrong:** ORIG_HEAD stays at an old value when git cannot lock it (git exits 0 anyway), so the first put-back could reset the worktree to an unrelated commit.

**How it was resolved:** the commit the move went from is read from HEAD's reflog (see FINDING-1).

### FINDING-15
- **Severity:** Important
- **Confidence:** 70
- **File:** crates/debaser/src/rebase/origin_copy.rs (`put_back_if_moved_on`)
- **Category:** external
- **Source:** coderabbit (round 3, on the round 2 fix)
- **Round found:** 3
- **Resolution:** fixed (round 3), with a residual window (R-22)

**What is wrong:** HEAD and `HEAD@{1}` were read by two git calls; a commit made on origin's copy between them made `HEAD@{1}` read as origin's commit, which the put-back would then reset to, dropping that commit.

**How it was resolved:** both are read in one `git rev-parse HEAD HEAD@{1}` call, and the put-back never runs when the entry before is origin's commit itself. git has no compare-and-swap for moving a worktree, so a commit made in the moment between that read and the put-back is still a risk (R-22); it stays in the reflog.

## Remaining Findings

All remaining findings are Minor or Notable; none blocks the gate. The ones marked **needs a human decision** touch command forms or wording the spec fixes.

### Minor, remaining

- **R-1 (needs a human decision; production-agent, round-2 agent).** A move that fails because the branch gained a commit since the plan (`no longer at`, or the new "moved on during the move") is held as `MoveFailed`, and the block still offers `git -C <w> reset --keep <origin>`, which would drop that commit if pasted. The label names the reason. Options: a separate failure kind without an update command, or re-comparing and reporting a divergence. The double-failure case (putting the commit back failed) names the commit only inside the label.
- **R-2 (round-2 agent).** For a stacked rebase the entry no longer names the rebasing worktree; the headline still says "the worktree is rebasing it". Showing the path needs an optional field on `Held`.
- **R-3 (production-agent).** A Ctrl-C during a build's rebase phase after a worktree move writes no run.json or report, so the move's undo command is only in the progress line (same gap as spec 008's free moves).
- **R-4 (production-agent).** A deleted but unpruned worktree gives a "cannot run git" error and a command that fails; `git worktree prune` would be the right advice.
- **R-22 (CodeRabbit, round 3).** The put-back of a commit made during a worktree move (FINDING-1) can still reset over a commit made within the moment between its read and its `reset --keep`: git cannot move a worktree only from a given commit. It needs two commits in the worktree within milliseconds of the move; both stay in the reflog.
- **R-23 (CodeRabbit, round 3).** Without a HEAD reflog (`core.logAllRefUpdates=false`) the put-back check is skipped; ORIG_HEAD is not used as a fallback because a stale lock can leave it at an unrelated commit (FINDING-14).
- **R-5 (CodeRabbit).** If `reset --keep` fails to update HEAD after updating files and index (a locked ref), git leaves them inconsistent; debaser reports git's error but does not repair it.
- **R-6..R-11 (architecture-agent).** `undo_command` is no longer used outside tests while own_block builds the undo itself; `held_reason`/`hold_why` write text only run.json reads (and the dirty case's reason does not mention the changes); `status_block` duplicates the result-to-entry mapping of `entries_of_run`; the divergence count travels as a string in `detail`; pinned patches drop the divergence warning by matching its text; `take_planned` builds the moved fetch row by hand and also signals divergence rows; the older-copy phrase is spelled in several modules.
- **R-12..R-21 (test-quality-agent, CodeRabbit).** Untested: the status `--in-worktree` label limit for busy worktrees; the FR-001 edge cases (a removed-line amendment, an empty file next to a text change, a moved line, reordered hunks); a failed in-worktree move end to end; status and the terminal after a stop (FR-014) beyond the absent heading; a `--rebase off` divergence row and block end to end; a length collision of short ids; the card count colors; an integration precondition that compares whole `git show` output (index lines always differ); `run_printed` splits on spaces, so quoting is checked only by unit tests; one test checks diff stats rather than the rebased edit.

### Notable

- **N-1 (needs a human decision; security-agent, CodeRabbit).** The update and undo commands are not guarded: they move the branch from wherever it is when pasted (and a worktree switched to another branch would reset that branch). FR-007 and FR-015 fix the command forms; a guarded form (`test "$(git -C <w> rev-parse HEAD)" = <id> && ...`) or a label note would be a spec change.
- **N-2 (needs a human decision; round-2 agent).** The status hint "or build with --in-worktree once its tracked files are committed" (FR-017) and US3 AS2 still suggest committing, which turns the older copy into a divergence that the paired update command would drop.
- **N-3..N-5 (architecture-agent).** The end card recognizes command lines by their indentation; module cycles between origin_copy, own_block and live/state; `take` returns string errors, and `stale` and `held` are two discriminators for one state.
- **N-6 (production-agent).** `git show --binary -U0` of every message-matched pool commit is held in memory; a large binary commit with a common message can use a lot of memory.
- **N-7, N-8 (CodeRabbit).** Out of scope for code review: a hard-coded scratch path in tasks.md, and the data-model's comparison row omitting `--no-textconv` (the code passes it).

## Refuted or not applicable

- CodeRabbit: rollback after an in-worktree rebase stop leaves branch, index and files consistent at origin's copy (FR-007 keeps the move; the integration test checks a clean status). An own PR cannot move with rebasing off (only branch sources set `older`). A tracked change after selection is caught by the pre-move check. The parity mask leaves the status table compared in full and parity passes. Rollback prints the undo of the target at the cursor (`entries_of_run` reads targets from the cursor on). A 0.2.1 run state's divergence falls back to the lease. A staged change whose working copy equals HEAD still shows in `status --porcelain` (round 2).

## Post-Fix Spec Coverage

The fix rounds removed only an unused parameter branch (`unmoved_note`) and replaced the ORIG_HEAD check. Every requirement keeps its implementation:

| Requirement | Implementation | Status |
|-------------|---------------|--------|
| FR-001, FR-002 | git/cherry.rs `local_commits`, `changes` (unchanged by the fixes) | ✓ |
| FR-003 | select.rs `assess`, branch.rs `fetched`, status via `select` | ✓ |
| FR-004 | select.rs in-worktree plan, origin_copy.rs `take_in_worktree` | ✓ |
| FR-005, FR-006 | select.rs dirty/busy holds, `failed_held`, `take_selected` | ✓ |
| FR-007 | own_block.rs `Moved` undo, origin_copy.rs `take_command` | ✓ |
| FR-008 | `take_planned` never touches a worktree | ✓ |
| FR-009 to FR-012 | live/state.rs `rebase_item`, `fetch_row`; live/render.rs `outcome` | ✓ |
| FR-013 to FR-016 | own_block.rs; finish.rs, rebase_phase.rs, report.rs | ✓ |
| FR-017 | status.rs `status_block`, views/status.rs cells | ✓ |
| FR-018 | `rebase_summary`, `BRANCH_OUTCOMES`, `problems`, `summary_line` | ✓ |
| FR-019, FR-020 | runstate.rs optional fields; parity `own-block` tag and notes | ✓ |
| FR-021 | user/own-branches.adoc, user/status.adoc | ✓ |

All spec requirements verified after the fix loop.

## Test Suite Results

| Round | Test Command | Exit Code | Failures | Status |
|-------|-------------|-----------|----------|--------|
| baseline | `cargo test` | 0 | 0 | passed |
| 1 | `cargo test` | 101 | 1 | failed: the new 100-commit row case still wrapped with `99+`; the row form was changed to `(123 local-only)` |
| 1 | `cargo test` | 0 | 0 | passed (676) |
| 1 | integration `origin_copy::` | 0 | 0 | passed (43) |
| 1 | integration `status::`, `rebase::`, `build::`; `--test parity` | 0 | 0 | passed (10, 48, 28; parity 116) |
| 2 | unit `origin_copy` | 0 | 0 | passed (16) |
| 2 | `cargo test-all` (at 567e224) | 0 | 0 | passed (1635, 4 ignored) |
| 3 | `cargo test`; integration `origin_copy::` | 0 | 0 | passed (830; 43) |

`cargo fmt --check` and `cargo clippy --all-targets --features slow-tests` are clean after each round.
