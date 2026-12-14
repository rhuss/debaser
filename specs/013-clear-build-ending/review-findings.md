# Deep Review Findings

**Date:** 2026-12-13
**Branch:** 013-clear-build-ending
**Rounds:** 3 plus a final check (round 1 full review; rounds 2 and 3 re-review the previous round's fixes; a final re-check of the round 3 fixes, whose findings were fixed and covered by tests, without a further agent review)
**Gate Outcome:** PASS
**Invocation:** quality-gate (ship pipeline, review-code stage, oversight "never")

## Summary

| Severity | Found | Fixed | Remaining |
|----------|-------|-------|-----------|
| Critical | 4 | 4 | 0 |
| Important | 15 | 15 | 0 |
| Minor | 48 | 43 | 5 |
| Notable | 9 | - | 9 |
| **Total** | **76** | **62** | **14** |

Counts are after deduplication: a finding several sources reported counts once (the record written after the refs moved was reported by the correctness, production and security agents and by CodeRabbit). Findings outside this branch's diff (CodeRabbit on spec 011's `origin_copy.rs` and `own_block.rs` commands) and unverified CodeRabbit questions that the code refutes are listed at the end, not counted.

**Agents completed:** 5/5 internal in round 1 (Goal Alignment skipped: no PR, the branch lands locally), 2 re-review agents in round 2, 1 in round 3, 1 in the final check; external tools CodeRabbit and Codex in every round (Copilot disabled in config).
**Agents failed:** none (CodeRabbit's first call failed on the 300-file limit and on an unknown `--files` option; it was rerun on `crates/debaser/src` and, in rounds 2 and 3, on `crates/debaser` with `--base-commit`).

## Findings

### FINDING-1
- **Severity:** Critical
- **Confidence:** 70
- **File:** crates/debaser/src/rebase/fixes.rs (`after_rebase`), crates/debaser/src/rebase/rebase.rs (`finish`)
- **Category:** correctness
- **Source:** correctness-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:**
A rebase carried a branch's recorded fixes only when the branch was a pending push. `push_pending` also needs the lease ref to equal origin's tip, so a held branch whose copy on origin went away (a merged PR with its head branch deleted) or moved was no pending push. Its next rebase dropped the entry and returned a `Rebased` result without a review.

**Why this matters:**
The next `build --push` or `rebase --push` pushed the agent's unaccepted fix to origin (SC-003), without a word about it.

**How it was resolved:**
`after_rebase` carries the entry of any branch that has one. A recorded fix whose copy is not among the branch's commits drops out by itself (matching by id, then by subject and author time), so stale entries go away. The integration test `a_held_branch_whose_copy_on_origin_went_away_stays_held` fails on the old code (checked by reverting the line).

### FINDING-2
- **Severity:** Critical
- **Confidence:** 85
- **File:** crates/debaser/src/cli/commands/push.rs (pruning of record entries)
- **Category:** correctness
- **Source:** round 2 correctness and security re-review
- **Round found:** 2
- **Resolution:** fixed (round 2)

**What is wrong:**
The round 1 pruning in `debaser push` dropped every record entry whose branch was not in the set this run selected. `select` leaves out an own PR's head branch when gh gives no answer, a pinned patch, every branch on a fork problem, and a patch removed for a while, while the branch stays a pending push.

**Why this matters:**
A `debaser push` run offline dropped the entry of a held PR head branch; the next push, back online, pushed the agent's fix unasked (SC-003).

**How it was resolved:**
`fixes::holds_nothing` decides: an entry goes only when its branch is gone or none of its recorded fixes is on it, checked as `attach` checks (by id, by subject and author time, and with the ancestor fallback). Whether the run selected the branch no longer matters. Test: `debaser_push_drops_the_entry_of_a_branch_whose_fixes_were_rejected` (an entry pruned by a refused push).

### FINDING-3
- **Severity:** Important
- **Confidence:** 80
- **File:** crates/debaser/src/rebase/rebase.rs (`finish`)
- **Category:** correctness, production-readiness, security
- **Source:** production-agent (also reported by: correctness-agent, security-agent, coderabbit)
- **Round found:** 1
- **Resolution:** fixed (round 1, completed in round 2)

**What is wrong:**
`finish` moved `refs/heads/<b>` and `refs/debaser/rebased/<b>` first and wrote `fixes.json` afterwards. A Ctrl-C, a kill or a failed write between the two left the branch a pending push with fix commits the record did not name.

**Why this matters:**
`attach` found no entry, so the next `debaser push`, `build --push` or `rebase --push` pushed the fix unaccepted (SC-003). A build's rebase phase has no run state, so `debaser push` was not even refused.

**How it was resolved:**
Before the ref transaction, `finish` writes a bridge entry that names the fixes of the old and the new tip, with the new base. After the refs moved it writes the entry of the new tip; a failed final write is a warning, since the bridge already holds every fix. When the refs did not move, the old record is put back, except for a branch rebased in its own worktree (it moved already, with this run's fixes; CodeRabbit round 2) and for a worktree that changed during the checks (round 2 correctness re-review), which keep the bridge. data-model.md describes the two writes. Test: `a_held_branch_that_moves_during_its_rebase_keeps_its_record_and_its_review`.

**External tool analysis (CodeRabbit):**
> The ref transaction commits before `fixes::save`. If the save fails, `finish` returns an error after changing the branch and its rebase refs. The persisted review record does not describe the new tip. (Round 2:) If `update_refs` fails, this restores the original record even when the worktree branch already contains a new harness fix.

### FINDING-4
- **Severity:** Important
- **Confidence:** 72
- **File:** crates/debaser/src/rebase/rebase.rs (in-worktree exits of `finish`)
- **Category:** correctness
- **Source:** round 2 correctness and security re-review (also reported by: coderabbit round 2)
- **Round found:** 2
- **Resolution:** fixed (round 2)

**What is wrong:**
In the in-worktree path the branch already holds this run's fix commits when `finish` runs. On `!moved` the round 1 fix put the old record back, and the "changed during the checks" exit returned before any record write.

**Why this matters:**
The branch kept an agent fix no record named; once upstream moved, a later rebase saw no fixes and pushed the branch with the old fix.

**How it was resolved:**
The bridge is computed once, saved and kept on both exits. See FINDING-3.

### FINDING-5
- **Severity:** Important
- **Confidence:** 85
- **File:** crates/debaser/tests/integration/push.rs
- **Category:** test-quality
- **Source:** test-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:**
No test ran a later `build --push` or `rebase --push` while a held branch still waited, and the FR-012a test re-rebased without a push, so its `on_fork == ""` could not fail. The push question was untested.

**Why this matters:**
Removing the build path's `attach` would have pushed an unaccepted fix in a later run (SC-003, "also when the push happens in a later run") with every test green.

**How it was resolved:**
`later_builds_and_rebase_runs_with_a_push_never_push_the_held_branch` (both commands, then a re-rebase with `--push`) and `the_push_question_names_only_the_branches_it_pushes`.

### FINDING-6
- **Severity:** Important
- **Confidence:** 80
- **File:** crates/debaser/tests/integration/push.rs
- **Category:** test-quality
- **Source:** test-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:**
No test checked that `debaser push` pushes with the lease of the rebase; every origin in the tests was unchanged since the rebase.

**Why this matters:**
A regression to a plain force push would overwrite another machine's commit unnoticed.

**How it was resolved:**
`debaser_push_keeps_the_lease_of_the_rebase`: the other machine pushes a commit, `debaser push two` is refused (exit 1), origin keeps the other machine's commit, and `status` still lists `two` as waiting.

### FINDING-7
- **Severity:** Important
- **Confidence:** 85
- **File:** crates/debaser/tests/integration/live.rs
- **Category:** test-quality
- **Source:** test-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:**
The `--json` half of the escape-code test could not fail (debaser's JSON writer turns ESC into `\u001b`, and the slice dropped the stderr details), and the files a live run writes were never checked.

**Why this matters:**
Terminal names leaking into `result.json`, `report.md` or the `--json` stderr details (FR-019) would pass.

**How it was resolved:**
The test now checks the whole pty output of `build --json` for both forms, and `report.md` and `result.json` of a live build.

### FINDING-8
- **Severity:** Important
- **Confidence:** 75
- **File:** crates/debaser/tests/integration/live.rs
- **Category:** test-quality
- **Source:** test-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:**
End to end, only refused pushes and a branch left alone were tested as failure items of the card.

**Why this matters:**
Broken wiring would hide a failed rebase or a failed after-build command from the short ending (FR-005a).

**How it was resolved:**
`a_live_ending_names_a_failed_after_build_command_and_a_branch_it_could_not_rebase`.

### FINDING-9
- **Severity:** Important
- **Confidence:** 80
- **File:** crates/debaser/src/rebase/fixes.rs (`attach`, `matched`)
- **Category:** test-quality
- **Source:** round 2 test and architecture re-review
- **Round found:** 2
- **Resolution:** fixed (round 2)

**What is wrong:**
The fail-closed fallback of `attach` and the ordering of `matched` had no test.

**Why this matters:**
Putting back the old `continue` on a failed log would push held fixes silently; without the ordering, the reject command would name the base of a later fix.

**How it was resolved:**
`attach_holds_the_fixes_the_tip_contains_when_their_base_is_gone` and `matched_fixes_come_in_the_branchs_order`.

### FINDING-10
- **Severity:** Important
- **Confidence:** 75
- **File:** crates/debaser/src/rebase/rebase.rs (bridge record)
- **Category:** test-quality
- **Source:** round 2 test and architecture re-review
- **Round found:** 2
- **Resolution:** fixed (round 2)

**What is wrong:**
No test covered the bridge write or the restore on `!moved`.

**Why this matters:**
The in-worktree restore bug of FINDING-4 went unnoticed by the tests.

**How it was resolved:**
`a_held_branch_that_moves_during_its_rebase_keeps_its_record_and_its_review` moves the branch during the checks and asserts the record, the review block and that `debaser push` still holds the branch.

### FINDING-11
- **Severity:** Important
- **Confidence:** 72
- **File:** crates/debaser/src/rebase/fixes.rs (`attach`)
- **Category:** security
- **Source:** security-agent (also reported by: coderabbit unverified, architecture-agent Notable, correctness-agent Notable)
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:**
`attach` failed open: a failed `rev-list` left the review unset, and fixes were recognized by exact id only, so a user's `rebase -i` that dropped one of two fixes, or a `commit --amend` of a fix, lost the hold.

**Why this matters:**
A rewritten fix was pushed by `build --push` or a plain `debaser push` without the question FR-014 asks.

**How it was resolved:**
`attach` reads `git log <base>..<tip>` and matches by id, then by subject and author time, as after a rebase; a failed log holds every recorded fix the tip still contains. A rejected fix is deleted, not copied, so FR-015 still holds. Test: `an_amended_fix_is_still_held`. (Severity raised from the agent's Minor: it is an SC-003 path.)

### FINDING-12
- **Severity:** Critical
- **Confidence:** 65
- **File:** crates/debaser/src/rebase/rebase.rs (`finish`, failed checks of an in-worktree rebase)
- **Category:** correctness
- **Source:** round 3 re-review
- **Round found:** 3
- **Resolution:** fixed (round 3, reworked in the final check)

**What is wrong:**
A branch rebased in its own worktree carries the harness's fix as soon as it is committed. When the worktree changed during the checks and they then failed, `restore` left the branch alone (its guards protect the user's commit or edits), so the fix stayed on the branch, and no record named it.

**Why this matters:**
Once upstream moved, the next rebase saw no recorded fix and `rebase --push` pushed it unaccepted (SC-003).

**How it was resolved:**
Round 3 wrote an entry after the failed check concluded; the final check replaced that with an entry written the moment the harness commits a fix on such a branch (`record_fixes_now`), which also covers FINDING-13 and FINDING-18. Test: `a_fix_a_worktree_kept_while_it_changed_during_the_checks_stays_held` (checks passing and failing; it fails without the write, checked by removing it).

### FINDING-13
- **Severity:** Critical
- **Confidence:** 70
- **File:** crates/debaser/src/rebase/rebase.rs (between a harness fix commit and the record write)
- **Category:** correctness
- **Source:** final re-check
- **Round found:** final check
- **Resolution:** fixed (final check)

**What is wrong:**
An interruption (Ctrl-C, then `rollback` or `continue`) or an error between an in-worktree fix commit and the end of the checks left the fix on the branch whenever the worktree had changed, with nothing recording it.

**Why this matters:**
The same SC-003 path as FINDING-12, reached through the interrupt and rollback paths.

**How it was resolved:**
The fix is recorded right after the harness commits it (see FINDING-12). No interrupt test was added (FINDING-67).

### FINDING-14
- **Severity:** Important
- **Confidence:** 85
- **File:** crates/debaser/tests/integration/push.rs
- **Category:** test-quality
- **Source:** round 3 re-review
- **Round found:** 3
- **Resolution:** fixed (round 3)

**What is wrong:**
No test covered the in-worktree bridge paths, `keep_review` in `resume_rebase`, or the round 2 pruning rule (an entry of a branch off the list must stay); one assertion could not fail.

**Why this matters:**
Reverting any of those would reopen an SC-003 path with every test green.

**How it was resolved:**
`a_fix_a_worktree_kept_while_it_changed_during_the_checks_stays_held`, `skipping_a_held_branch_at_a_stop_still_names_its_fixes`, `a_held_branch_off_the_list_for_a_while_keeps_its_entry`; the dead assertion is gone.

### FINDING-15
- **Severity:** Important
- **Confidence:** 80
- **File:** crates/debaser/src/cli/commands/push.rs, crates/debaser/src/rebase/push.rs (`push_build`)
- **Category:** correctness
- **Source:** coderabbit round 3 (also reported by: codex round 3)
- **Round found:** 3
- **Resolution:** fixed (round 3)

**What is wrong:**
After round 2 moved the build-tip check before the own-branch pushes, a build branch moved during those pushes was pushed at its new, unplanned tip.

**Why this matters:**
`debaser push` would publish a build that no failed `build --push` left waiting.

**How it was resolved:**
The tip is checked again right before the build push, and `push_build` pushes the planned commit itself (`<tip>:refs/heads/<b>`); git's refusal line names the branch again. A scratch check confirmed git still leases against `origin/<b>` and updates it on success.

**External tool analysis (CodeRabbit):**
> If another process moves the build branch while `push_each` runs, this earlier comparison leaves `build_moved` false. The later `push_build` reads and pushes the new live tip, not the recorded tip.

### FINDING-16
- **Severity:** Important
- **Confidence:** 75
- **File:** crates/debaser/src/rebase/fixes.rs (`holds_nothing`), crates/debaser/src/cli/commands/push.rs
- **Category:** correctness
- **Source:** codex round 3 (also reported by: round 3 re-review, coderabbit unverified)
- **Round found:** 3
- **Resolution:** fixed (round 3)

**What is wrong:**
Pruning read a failed git lookup as "branch gone", and its fallback after a failed log looked for the original fix ids only, missing a rewritten copy.

**Why this matters:**
A transient git failure, or a rewritten fix whose base was gone, dropped an entry that still held a fix; the next push sent it unasked.

**How it was resolved:**
The branch's tip comes from the command's snapshot; a log that fails keeps the entry. Unit test `an_entry_holds_nothing_only_when_that_is_certain`.

### FINDING-17
- **Severity:** Important
- **Confidence:** 80
- **File:** crates/debaser/src/rebase/rebase.rs (after `conclude` on failed checks)
- **Category:** correctness
- **Source:** final re-check
- **Round found:** final check
- **Resolution:** fixed (final check)

**What is wrong:**
The round 3 record write ran after `conclude`, which deletes the checking ref; an error there reached `failed()`, whose `restore` without that ref skips its guards and runs `git reset --hard` in the user's worktree.

**Why this matters:**
Uncommitted edits in an agent's worktree would be lost for good.

**How it was resolved:**
Nothing fallible runs after `conclude`: the record is written before (FINDING-12), and the review is read best effort.

### FINDING-18
- **Severity:** Important
- **Confidence:** 85
- **File:** crates/debaser/src/rebase/rebase.rs ("changed during the checks" exit)
- **Category:** correctness
- **Source:** final re-check (also reported by: coderabbit unverified)
- **Round found:** final check
- **Resolution:** fixed (final check)

**What is wrong:**
The review shown on that exit was computed against the fix commit, not the branch's tip, so with a commit made after the fix it printed `reset --keep <base>` (FR-015 asks for `rebase -i` then).

**Why this matters:**
Following the printed reject would drop the user's commit.

**How it was resolved:**
The review is read from the branch's current tip; the test asserts the `rebase -i` form.

### FINDING-19
- **Severity:** Important
- **Confidence:** 70
- **File:** crates/debaser/src/rebase/rebase.rs (recording this run's fixes)
- **Category:** correctness
- **Source:** coderabbit final check (also reported by: final re-check)
- **Round found:** final check
- **Resolution:** fixed (final check)

**What is wrong:**
This run's fixes were matched by id only, so a fix amended in the worktree during the checks was not found and not recorded.

**Why this matters:**
The amended fix went unrecorded and could be pushed unaccepted after the next rebase.

**How it was resolved:**
`fixes::described` gives this run's fixes their subject and author time, and they are matched like recorded fixes. Tests: `a_fix_amended_during_failing_checks_in_a_worktree_stays_held`, `described_fixes_find_their_amended_copies`.

**External tool analysis (CodeRabbit):**
> If a check amends harness fix `F` into `F'` and then fails, `conclude` preserves `F'` because its tip differs from `F`. This call passes the original ID `F` to `after_rebase`, but supplies history containing only `F'`.

### FINDING-20 to FINDING-67 (Minor)

Each Minor finding with its resolution, in the order found.

| ID | Round | Source | File | Finding | Resolution |
|----|-------|--------|------|---------|------------|
| 20 | 1 | security | rebase/fixes.rs `load` | Record ids reach git unvalidated (option or range injection, a bogus reject command) | fixed: ids must be 40 or 64 hex digits, else the record is unreadable |
| 21 | 1 | security | rebase/push.rs, live/render.rs, live/term.rs | `styled` interprets escapes in outside text; an OSC 8 target passes unchecked | fixed: `safe_url` (http, https, file, no control character) in `styled` and `link`; `printable` strips control characters from refusal lines, reasons, warnings and fix subjects |
| 22 | 1 | security, coderabbit | views/names.rs | Markdown link text and targets unescaped in report.md | fixed: text escapes `\ [ ] < >`, targets percent-encode `( ) < >`, space, backslash |
| 23 | 1 | security | rebase/push.rs | Refusal logs of `Fix/A` and `fix-a` share a file | fixed: unique names within a push; test |
| 24 | 1 | coderabbit | rebase/fixes.rs `matched` | A user commit with a fix's subject and author time could be taken for it | fixed: ids first; test |
| 25 | 1 | coderabbit, production | rebase/push.rs | A failed refusal-log or record write aborted after pushes went through | fixed: best-effort writes; a failed record update is a warning line |
| 26 | 1 | coderabbit | rebase/push.rs `push_build` | The build branch pushed by short names (a tag of that name on origin) | fixed: full refs on both sides |
| 27 | 1 | coderabbit (unverified, confirmed) | cli/commands/push.rs | A build branch moved during a question was pushed | fixed: the tip is checked again before the push and before the progress line |
| 28 | 1 | coderabbit (unverified, confirmed) | cli/commands/status.rs | With the list's rebase off, status named no waiting branch | fixed: hints, block, table and `--json` from a full selection; test |
| 29 | 1 | correctness | cli/commands/status.rs | A held pending branch behind upstream again showed as `behind`, without `fixes` in `--json` | fixed: `! rebased, fixes to review` and kind `pending`; test |
| 30 | 1 | coderabbit (unverified, confirmed) | views/status.rs | Without patch rows the build branch's push hint was lost | fixed |
| 31 | 1 | coderabbit (unverified) | run/rebase_phase.rs | A resumed rebase run read the record only inside `finish` | fixed: read first |
| 32 | 1 | codex | run/rebase_phase.rs | `build --rebase off` did not stop on an unreadable record (data-model rule) | fixed |
| 33 | 1 | codex, compliance | cli/commands/push.rs | Held notes and "nothing to push" lines named branches without links | fixed |
| 34 | 1 | compliance (FR-018) | run/rebase_phase.rs, live/render.rs | The card of a rebase run ended by rollback had no links or colors | fixed: `card_name_mode`, outcome cards draw styled lines; test |
| 35 | 1 | coderabbit, test | run/ending.rs | Any failure item hid "the run failed" | fixed: only a push or publish item explains the exit; test |
| 36 | 1 | production | status, rebase/push.rs | Extra git processes in `status` (rev-parse per call, attach twice) | fixed: snapshot lookups, `attach` skips reviewed results |
| 37 | 1 | production | cli/commands/push.rs | One push call per branch (two `remote get-url` each, record I/O each) | fixed: one `push_each` call; progress line |
| 38 | 1 | production, architecture | rebase/fixes.rs | Entries that hold nothing were never dropped | fixed: pruning in `debaser push` (see FINDING-2) |
| 39 | 1 | production | run/rebase_phase.rs `offer_push` | Accepted fixes not in run.json before the push | fixed: the run is saved with the record |
| 40 | 1 | architecture | several | The "fixes to review" and "push due" predicates copied nine times | fixed: `RebaseResult::{unaccepted_fixes, push_due, fixes_to_review}`, `Review::unaccepted`; wrappers removed in round 2 |
| 41 | 1 | architecture | several | "held" names two concepts | fixed in part: `fixes_to_review`, `fix_entry`; `PushOutcome::Held` kept (its JSON value is `held`, as data-model.md names it) |
| 42 | 1 | architecture | several | Dead code | fixed: `Pushed.held`, `move_line` removed; `carry`, `Names::mode`, `Names::tone` test-only; `Extra.published` kept (a run stopped before the publish target was set can still have the published branch due) |
| 43 | 1 | architecture | several | Stale comments and test names | fixed (rounds 1 and 2) |
| 44 | 1 | architecture | rebase/fix_block.rs | The status block at 0/2/4/6 read as nested under the last entry | fixed: 2/4/6/8 like the own-branch block; contract and guide updated (the contract's "as spec 011's block in status" was wrong: that block starts at 2) |
| 45 | 1 | architecture | cli/agent-help.md | Said `fixes` lists only unaccepted fixes | fixed: names `fixesAccepted`, and says never to run `command`; contract updated |
| 46 | 1 | architecture | run/ending.rs, cli/commands/push.rs, live/render.rs | Output matched by its English text | fixed in part: the "with the agent's fixes" line is built from the outcome; `add_warnings` and `is_command_line` left (same module's texts, pinned by tests) |
| 47 | 1 | architecture | run/live.rs | `continue` lost the color and link of own PR head branches | fixed: `replay` merges `own_marks` |
| 48 | 1 | architecture | several | Short-id fallback copied five times | fixed: `git::short_of`; `line_of` keeps its own 7-digit ids for from, to and fixes alike |
| 49 | 1 | architecture | rebase/rebase.rs | A pending branch whose re-rebase failed or was skipped lost its review in the run's output | fixed: `keep_review` (build, rebase loop and, round 2, `resume_rebase`); `line_of` shows only this run's tries |
| 50 | 1 | test | tests/integration/push.rs | Reject variants not run through a shell | fixed: the worktree `reset --keep` reject runs via `sh -c` |
| 51 | 1 | test | tests/integration/push.rs | Record and refs not checked after a re-rebase | fixed |
| 52 | 1 | test | tests/integration/push.rs | US3 AS4 (a plain push skips the held branch and pushes the rest) untested | fixed; AS3 with two held branches left (the question loop is per branch and one branch is tested) |
| 53 | 1 | coderabbit | rebase/fix_block.rs | A printed `reset --keep` reject drops commits made after the report | not fixed: FR-015 prescribes the command; it is computed from the branch as it is when printed and `status --verbose` always prints the current one; the reflog keeps the commits |
| 54 | 1 | coderabbit | rebase/fix_block.rs | `rebase -i` linearizes merges made after the fix | not fixed: FR-015 prescribes `git rebase -i <base>`; debaser rebases own branches linearly, so a merge exists only if the user made one after the rebase |
| 55 | 1 | security | report/report.rs | git's refusal text goes into report.md unescaped | not fixed: report.md is a local file and the line is git's own `!`/`error:`/`fatal:` line; escaping would garble `! [remote rejected]` in the raw file |
| 56 | 2 | codex | cli/commands/push.rs | The progress line names branches without links | not fixed: progress goes to stderr, which may not be a terminal when stdout is (FR-019); runs print the same line plainly |
| 57 | 2 | test-arch re-review | tests | Tests for pruning, `keep_review`, status with rebase off, `styled`/`link` targets, outcome cards with names, log names | fixed (round 2) |
| 58 | 2 | test-arch re-review | several | Comments and names after round 1 (`replay` doc, `log_commits` parameter, stale invariant in `push_each`, a test that claimed status coverage) | fixed (round 2) |
| 59 | 2 | test-arch re-review | cli/commands/push.rs | The build branch's move decided after the progress line named it | fixed (round 2); contract row updated |
| 60 | 2 | correctness re-review | run/rebase_phase.rs | `keep_review` missing in `resume_rebase` | fixed (round 2) |
| 61 | 3 | round 3 re-review | rebase/push.rs, cli/commands/push.rs | A failed record update after a push was appended to a branch's lines that `debaser push` replaces | fixed: returned apart and printed after the branch lines; comment corrected |
| 62 | 3 | round 3 re-review | run/rebase_phase.rs `before_build` | The review of a pending branch was read from the record as it was before the run's rebases | fixed: `with_kept_review` reloads it |
| 63 | 3 | round 3 re-review | rebase/rebase.rs | The "changed during the checks" exit kept the fixes in the record but did not show them | fixed: the result carries the review (read from the current tip, FINDING-18) |
| 64 | 3 | round 3 re-review | live/term.rs | `link`'s doc sat above `printable` | fixed |
| 65 | final | final re-check | rebase/fix_block.rs, run/ending.rs | `accept and push: debaser push <b>` offered for a branch that kept fixes without a rebase waiting (it answers "nothing to push") | fixed: no accept way or line for such a branch; contract notes it |
| 66 | final | codex | rebase/rebase.rs | Fixes kept after failed checks were recorded but not shown for review | fixed: the failed result carries their review |
| 67 | final | test gap (FINDING-13) | tests | No integration test interrupts a run between an in-worktree fix commit and the end of its checks | not fixed: the eager write it needs is the one the failing-check test goes through; an interrupt test needs signal timing inside a check step |

## Notable Observations

### NOTABLE-1
- **File:** crates/debaser/src/cli/commands/push.rs
- **Category:** production-readiness
- **Source:** production-agent
- **Description:** `debaser push <b>` accepts whatever fixes the record holds when it runs, not the ones the caller saw; an agent replaying a remembered command could accept a fix made since.
- **Rationale:** Follows FR-014 ("naming accepts"); a token from `status` would close it.

### NOTABLE-2
- **File:** crates/debaser/src/cli/commands/status.rs
- **Category:** security
- **Source:** security-agent
- **Description:** `status --json` keeps `rebaseDetail.command`, a raw `git push` that includes unaccepted fixes (FR-022 keeps it). `--agent-help` now says never to run it.
- **Rationale:** The gate is advisory against the agent itself; a later spec could blank the command when fixes are unaccepted.

### NOTABLE-3
- **File:** crates/debaser/src/views/names.rs
- **Category:** architecture
- **Source:** architecture-agent
- **Description:** Names bake escape codes into plain strings that `styled` parses back; FR-019 rests on each caller choosing the right mode.
- **Rationale:** A typed styled-text value would make plain and terminal text distinct.

### NOTABLE-4
- **File:** crates/debaser/src/rebase/push.rs
- **Category:** architecture
- **Source:** architecture-agent
- **Description:** `fixes.json` has no single owner: several commands load it, and `push_each` reloads and saves on its own.
- **Rationale:** Passing one `&mut Record` would make the SC-003 guarantee structural.

### NOTABLE-5
- **File:** crates/debaser/tests/parity.rs
- **Category:** test-quality
- **Source:** test-agent
- **Description:** Scenarios tagged `ending` skip the 0.1.x comparison of terminal frames entirely, not only the end card.
- **Rationale:** Comparing frames with escapes stripped up to the card would keep the live view's frames guarded.

### NOTABLE-6
- **File:** crates/debaser/src/rebase/fixes.rs
- **Category:** correctness
- **Source:** correctness-agent
- **Description:** A held branch whose copy on origin moved shows as a divergence, and spec 011's "keep" command pushes the local copy, agent fixes included.
- **Rationale:** That command is an explicit raw push the user runs; FR-008 keeps spec 011's commands as they are.

### NOTABLE-7
- **File:** specs/013-clear-build-ending/data-model.md
- **Category:** architecture
- **Source:** round 2 test and architecture re-review
- **Description:** The data-model edits match the code.
- **Rationale:** Observation only.

### NOTABLE-8
- **File:** crates/debaser/src/rebase/push.rs, crates/debaser/src/cli/commands/push.rs
- **Category:** correctness
- **Source:** final re-check (also verified in a scratch repository)
- **Description:** `git push --force-with-lease origin <sha>:refs/heads/<b>` leases against `origin/<b>` (refused as stale info when it is old) and updates it on success, so pushing the planned build tip keeps today's lease.
- **Rationale:** Verification note.

### NOTABLE-9
- **File:** crates/debaser/src/rebase/fixes.rs, crates/debaser/src/live/term.rs
- **Category:** security
- **Source:** round 3 re-review
- **Description:** `holds_nothing` keeps entries for a branch checked out elsewhere, a rewritten base, an amended fix and a branch off the list; `safe_url` drops no link debaser draws (every source is `https://github.com/...` or `file://`), so parity output is unchanged.
- **Rationale:** Verification note.

## Out of scope and refuted

- CodeRabbit round 1 on `rebase/origin_copy.rs` (three findings about `take_in_worktree` and its recovery) and `rebase/own_block.rs:272` (worktree undo commands): spec 011 code this branch does not change, and FR-008 keeps spec 011's commands as they are.
- CodeRabbit unverified questions refuted by the code: an old run.json with fixes and no review (out of scope by the spec's single-user assumption); the render golden hashes (the test passes); a pinned divergence (spec 011); the grouped `debaser push` with the build branch (it pushes everything that waits, the build branch included); a pending target turned into a result (`attach` runs after `waiting`); targets not attached (their entries are carried in `finish`); a PR and a branch with the same display (displays are unique in a list); `status`'s bare `debaser push` next to a held branch (by contract; the held branch is asked about or held).

## Post-Fix Spec Coverage

Code was removed in the fix loop (`Pushed.held`, `move_line`, wrappers); every FR still has its implementation:

| Requirement | Implementation | Status |
|-------------|----------------|--------|
| FR-001 to FR-008 (ending, details) | run/ending.rs, live/render.rs, cli/commands/mod.rs, rebase/push.rs, run/finish.rs, run/rebase_phase.rs | ✓ |
| FR-009 to FR-011 (`debaser push`) | cli/commands/push.rs, rebase/push.rs | ✓ |
| FR-012 to FR-017 (agent fixes) | rebase/fixes.rs, rebase/rebase.rs, run/rebase_phase.rs, rebase/fix_block.rs, cli/commands/push.rs | ✓ |
| FR-018 to FR-020 (links, colors) | views/names.rs, live/render.rs, live/term.rs, status, report | ✓ |
| FR-021, FR-021a (status) | views/status.rs, cli/commands/status.rs | ✓ |
| FR-022 to FR-024 | report.rs JSON keys, parity notes, docs and help | ✓ |

All spec requirements verified after the fix loop.

## Test Suite Results

| Round | Test Command | Result |
|-------|-------------|--------|
| baseline | `cargo test` (fast tier) | passed |
| 1 | `cargo test --lib`; integration `push::`, `rebase::`, `build::`, `live::`, `status::`, `origin_copy::`, `publish::`; `--test parity` | all passed (734 unit; parity 116/116) |
| 2 | the same | all passed (739 unit; push 25, rebase 49, build 29, live 22, status 13, origin_copy 43, publish 60; parity 116/116) |
| 3 and final | the same | all passed (741 unit; push 29, rebase 49, build 29, live 22, status 13, origin_copy 43, publish 60; parity 116/116) |
| end | `cargo test-all` (once) | passed (747 unit, 461 integration with 1 ignored, parity 116/116, every other suite green) |

`cargo clippy --all-targets --features slow-tests` and `cargo fmt --check` are clean.
