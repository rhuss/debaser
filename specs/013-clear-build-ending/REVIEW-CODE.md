# Code Review: A clear end of a build, `debaser push`, reviewed agent fixes, and clickable links

**Spec:** specs/013-clear-build-ending/spec.md (with contracts/cli.md, contracts/json.md and data-model.md)
**Date:** 2026-12-13
**Reviewer:** Claude (speckit.spex-gates.review-code)

## Compliance Summary

**Overall Score: 100%** (98.6% at the first pass, 71 of 72 checks; the one deviation, FR-018, was fixed in the fix loop)

- Functional Requirements: 28/28 (100%), FR-001 to FR-024 with FR-005a, FR-009a, FR-012a and FR-021a (27/28 at the first pass)
- Edge Cases: 14/14 (100%)
- Success Criteria: 5/5 (100%)
- Acceptance Scenarios: 25/25 (100%)

## Detailed Review

### Functional Requirements

| ID | Implementation | Status | Notes |
|----|----------------|--------|-------|
| FR-001 | cli/commands/mod.rs `detailed`, `end_view`; live/render.rs `ending_lines`; run/finish.rs, run/rebase_phase.rs `rebase_loop` | Compliant | The card draws the ending after its head, bars, timings and counts; `--verbose` (of the invocation, so `continue --verbose` too) drops the ending and the card draws the details; no live view (not a terminal, `NO_COLOR`, `TERM=dumb`, `--json`) prints the details. A stop keeps its layout (`ending` ignored when `stop` is set). |
| FR-002 | cli/args.rs `status` accepts `Verbose`; cli/commands/status.rs `short: ctx.color && !o.verbose` | Compliant | |
| FR-003 | render.rs `ending_lines` | Compliant | Needs-you section, done section, then the details line with the report link, handoffs and `or run with --verbose`; it replaces the report row. |
| FR-004 | render.rs `ending_lines`, ending.rs `Ending::worst` | Compliant | Header bold in red or amber with its `✗`/`!` marker; items marked red `✗` or amber `!`. |
| FR-005 | run/ending.rs `of_parts`, `Groups`, `add_reason`, `replace_whole` | Compliant | Failures first; one item per refusal reason with the branch name left out (whole-word replacement, the pushed id read as the branch name); only the fixes item has several commands. |
| FR-005a | ending.rs `of_parts` | Compliant | Failed run (when no failure item explains it), refused own and build pushes, not-rebased branches, after-build failure, refused and failed publishes; fixes to review, divergences, waiting pushes (published branch excluded), rebase-run left-alone branches (with the `rebase --in-worktree` hint turned into the command), collected warnings, counted notes. |
| FR-006 | ending.rs `own_push_reason`, push.rs `refusal_line`, `push_reason` | Compliant | The reason comes from the push log; the log path stays in the details. |
| FR-007 | ending.rs done lines, render.rs dim section | Compliant | Moves, held older copies, flaky checks, pushes, pushes with accepted fixes, publication; no per-branch commands; 40-digit ids cut by `cut_ids`; the card drops its own branch list and flaky `↻` lines with an ending. |
| FR-008 | push.rs `lines`/`line_of`/`push`; finish.rs `summary`; fix_block.rs; rebase_phase.rs `ended_lines`; report.rs `pushes_items`, `fixes_section` | Compliant | Each fact once (no `took origin's copy of` line), refusals with reason and log then `retry: debaser push <b>`, waiting branches with `push: debaser push <b>`, the build branch's failure with reason and log; commands drawn unwrapped (`is_command_line`). |
| FR-009 | cli/commands/push.rs `run`, `plan`; push.rs `waiting`, `build_waiting` | Compliant | Pending results and pending targets, in list order, with their rebase lease; the build branch when `refs/debaser/unpushed_build` names its tip and origin's tracking ref does not hold it. |
| FR-009a | push.rs `refuse_while_running`, `unknown`; args.rs `locks: true` | Compliant | Refused before anything is pushed. |
| FR-010 | push.rs `headline`, `held_note`, exit `Usage` (1) on refusal | Compliant | |
| FR-011 | push.rs `nothing waits for a push` | Compliant | Changes nothing except dropping a stale `unpushed_build` ref when the build branch no longer waits. |
| FR-012 | rebase_phase.rs `offer_push`; push.rs `push` (second guard) | Compliant | Held branches get `PushOutcome::Held` and are left out of the question; `push` itself never pushes an unaccepted review. |
| FR-012a | rebase/fixes.rs (`fixes.json`), rebase.rs `finish`, `fixes::attach` in build, rebase, status and push | Compliant | Fixes carried through a re-rebase by subject and author time; the record written only after the ref update; `refs/debaser/rebased/<b>` set to the commit before the first fix. |
| FR-013 | ending.rs fixes item | Compliant | One `<b>: git show <id>` per fix, then `accept and push: debaser push <b>...`. |
| FR-014 | push.rs accept loop, ask/mod.rs `Question::AcceptFixes` | Compliant | Named branches accepted, a terminal asks per branch, no terminal holds with a note. |
| FR-015 | fix_block.rs `shown` | Compliant | `reset --keep` / `branch -f` when the fixes are newest, else the `rebase -i` label and command; no rejected state (attach finds no fixes left). |
| FR-016 | push.rs and rebase_phase.rs save the record before pushing | Compliant | |
| FR-017 | args.rs `AcceptFixes`; `RunState.accept_fixes`; rebase_phase.rs `offer_push`; ending.rs `pushed with accepted agent fixes` | Compliant | `continue` keeps it through run.json. |
| FR-018 | views/names.rs; render.rs `styled`; status, push, own_block, fix_block, report | Compliant (fixed) | At the first pass a Minor deviation: the card of a `rebase` run ended by `rollback` carried no links or colors (`run_name_mode` is `Plain` without a live sink). Fixed: `card_name_mode` and outcome cards that draw styled lines; `debaser push` held notes linked too. |
| FR-019 | `run_name_mode` (`Plain` without a live view, with `--json` or the event hook), `Names::with_mode(Markdown)` in report.rs | Compliant | |
| FR-020 | views/list.rs `kind_tone` reused by `Names`, status `Row.tone`, live `tones` | Compliant | The build branch keeps its style. |
| FR-021 | views/status.rs `push_hints` | Compliant | |
| FR-021a | views/status.rs `push_hints`, `fix_lines`, `own_cell` | Compliant | |
| FR-022 | report.rs `fixes`/`fixesAccepted`; status.rs `unpushedBuild`; held is not a refusal (exit 0) | Compliant | |
| FR-023 | parity `ending` tag, specs/006-rust-port/parity-notes.md "013" | Compliant | 24 tagged and 5 re-recorded scenarios, each with its reason. |
| FR-024 | docs/guide pages, cli/usage.rs, cli/agent-help.md | Compliant | |

### Acceptance Scenarios

US1 AS1 to AS5, US2 AS1 to AS5, US3 AS1 to AS5, US4 AS1 to AS2, US5 AS1 to AS6 and US6 AS1 to AS2 each map to code above and to tests in crates/debaser/tests/integration/{push,rebase,build,live,status,origin_copy}.rs and the unit tests of ending.rs, names.rs, fix_block.rs and fixes.rs.

### Edge Cases

All 14 are handled: a run with nothing for the user (no needs section), a stopped run (layout kept), a failed build (`the run failed` first), different refusal reasons (one item each), commits after the fix (`rebase -i`), an accepted fix whose push is refused (accepted stays, no new question), a held branch rebased again (carried, still unaccepted), `--accept-fixes` without `--push` (only a yes accepts), a named branch that does not wait (`nothing to push`), an unknown name (usage error), `debaser push` during a run (refused), a name without a page (text alone), OSC 8 support (relied upon as before), a narrow terminal (commands never cut).

### Extra Features (Not in Spec)

- Parity tag `ending`, `mask` changes and the `ADDED_USAGE_LINES` removal: test-harness adaptations for the intended output change, as for `own-block` and `stop-layout`. Keep.
- `debaser push` drops a stale `refs/debaser/unpushed_build` when the build branch moved or reached origin another way. Keep (data-model.md "deleted by the next push or build").

### Spec-Declared Constants

Spec has no `## Constants` section; check skipped.

### Spec and contract edits made in review

The fix loop changed these spec texts to match safer or clearer behavior (each recorded in review-findings.md): data-model.md "Fix record" rules (id-first and subject/author-time matching after a rebase and in `attach`, carrying an entry whether or not the branch was a pending push, the two-step write around the ref update, recording an in-worktree fix as soon as it is committed, ids validated, pruning only of entries that verifiably hold nothing); contracts/cli.md (`status` fix block indented 2/4/6/8 like the own-branch block it precedes, a build branch that moved during a question gets `nothing to push`, no accept command for a branch that kept fixes without a rebase waiting, the `--agent-help` step's wording on `fixesAccepted`).

## Conclusion

The implementation matches the spec: 98.6% at the first pass, 100% after the fix loop. The deep review found 4 Critical and 15 Important issues, all on the paths the review was asked to weigh: ways an unaccepted agent fix could still reach origin (a held branch whose copy on origin went away, the record written after the refs moved, pruning that dropped entries of unselected branches, in-worktree rebases that kept fixes without a record, interruptions between a fix commit and the record), a reset that could destroy a worktree's edits, a reject command that would drop a user's commit, and missing tests for each push path. All are fixed and covered by tests. Details: [review-findings.md](review-findings.md).

## Deep Review Report

**Gate: PASS** (after fix round 3 and a final check; no Critical or Important findings remain)

| Agent | Found | Fixed | Remaining | Status |
|-------|-------|-------|-----------|--------|
| Correctness | 4 | 3 | 1 Notable | completed |
| Architecture & Idioms | 12 | 10 | 2 Notable (2 Minor fixed in part) | completed |
| Security | 7 | 5 | 1 Minor, 1 Notable | completed |
| Production Readiness | 7 | 6 | 1 Notable | completed |
| Test Quality | 9 | 8 | 1 Notable (1 Minor fixed in part) | completed |
| Goal Alignment | - | - | - | skipped (no PR; the branch lands locally) |
| Re-review agents (rounds 2, 3, final) | 30 | 26 | 1 Minor, 3 Notable | completed |
| CodeRabbit (external) | 14 in scope + 9 unverified confirmed or refuted | 12 | 2 Minor (spec-prescribed reject commands) | completed (4 findings on unchanged spec 011 code out of scope) |
| Codex (external) | 6 | 5 | 1 Minor (stderr progress line, declined) | completed |
| Copilot (external) | - | - | - | skipped (disabled in config) |
| Test Suite (regression) | 0 | - | 0 | passed in every round |

Counts per source include duplicates; after deduplication: 76 findings (4 Critical, 15 Important, 48 Minor, 9 Notable), 62 fixed, 5 Minor and 9 Notable left.

MVP: Architecture & Idioms (12 findings in round 1); the most consequential: Correctness (the Critical carry of a non-pending held branch) and the round 2 correctness re-review (the Critical pruning).

Key fixes applied:
1. A rebase carries a branch's recorded fixes whether or not it was a pending push (Critical, correctness).
2. `debaser push` prunes only entries that verifiably hold nothing (Critical, round 2 re-review).
3. A bridge record before the ref update, kept for in-worktree branches; each in-worktree fix recorded the moment it is committed (Critical and Important, several sources).
4. `attach` and pruning fail closed and find rewritten fix copies by subject and author time (Important, security, Codex).
5. Nothing fallible after `conclude`, so a worktree is never reset without its guards (Important, final check).
6. Reject commands read from the branch's current tip (Important, final check, CodeRabbit).
7. `debaser push` pushes the planned build tip after checking it right before the push (Important, CodeRabbit, Codex).
8. Tests for every push path: later runs, the push question, the lease, origin losing the branch, amended and kept fixes, failure items in the card, escape codes in files (Important, test quality and re-reviews).
9. FR-018 in the rollback card, status with rebasing off and held pending targets, Markdown and OSC 8 hardening, shared predicates and helpers (Minor).

Remaining (Minor, by decision): the `reset --keep` and `rebase -i` reject commands as FR-015 prescribes them (CodeRabbit); git's refusal text unescaped in report.md; the `debaser push` progress line on stderr without links; no interrupt test for an in-worktree fix commit. Notable observations are in review-findings.md.

Post-fix spec coverage: 28/28 requirements verified ✓

Test results: fast `cargo test` baseline passed; after the last fixes 741 unit tests, the integration modules push (29), rebase (49), build (29), live (22), status (13), origin_copy (43), publish (60), parity 116/116, `cargo clippy --all-targets` and `cargo fmt --check` clean; `cargo test-all`: passed (747 unit, 461 integration with 1 ignored, parity 116/116, every other suite green).
