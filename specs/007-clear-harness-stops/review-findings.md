# Deep Review Findings

**Date:** 2026-12-05
**Branch:** 007-clear-harness-stops
**Rounds:** 2
**Gate Outcome:** PASS
**Invocation:** quality-gate (from `/speckit-implement`)

## Summary

| Severity | Found | Fixed | Remaining |
|----------|-------|-------|-----------|
| Critical | 0 | 0 | 0 |
| Important | 9 | 9 | 0 |
| Minor | 16 | 11 | 5 |
| Notable | 7 | - | 7 |
| **Total** | **32** | **20** | **12** |

Counts are after deduplication. Several findings were reported by more than one reviewer; see "Also reported by".

**Agents completed:** 5/6 (Goal Alignment skipped: no PR for the branch) + 2 external tools (CodeRabbit, Codex). Copilot is disabled in the config. Re-review after round 1: one correctness/test agent and CodeRabbit (0 findings).

## Findings

### FINDING-1
- **Severity:** Important
- **File:** crates/debaser/tests/support/mask.rs:203-230
- **Category:** correctness (parity harness)
- **Source:** coderabbit (also reported by: codex)
- **Resolution:** fixed (round 1)

**What is wrong:** `cut_stop_block` passed the rest of the stream, not the current line, to `stop_starts_at`. A progress line starting `debaser: ` followed later by 0.1.2's ` still has unmerged files: ` line counted as the stop, so progress output before it was cut too.

**Why this matters:** The cut hid real differences in the output that precedes a stop, which the parity suite must keep guarding (FR-012, FR-013).

**How it was resolved:** The matcher now sees one line at a time. A test covers progress before the legacy marker.

### FINDING-2
- **Severity:** Important
- **File:** crates/debaser/src/run/stop.rs, run/harness_common.rs, harness/failure.rs
- **Category:** correctness
- **Source:** architecture-agent (also reported by: production-readiness-agent, correctness-agent, security-agent, codex)
- **Resolution:** fixed (round 1)

**What is wrong:** The "run it by hand" command was built from the top-level `harness.command`, while the cause named the task's harness (a `harness.tasks` override). The login fix commands printed the configured program unresolved and unquoted, so `./wrapper` or a path with spaces could not be pasted.

**Why this matters:** FR-004 asks for the failed harness's own call, to see its whole output; with an override the user would run a different program.

**How it was resolved:** `rerun(ctx, dir, h, prompt)` builds the call from the failed task's `Harness`. `harness_program` resolves a path against the build directory and shell-quotes it for `auth status` and `/login`.

### FINDING-3
- **Severity:** Important
- **File:** crates/debaser/src/run/harness_common.rs (`failed_tries`)
- **Category:** correctness
- **Source:** correctness-agent (also reported by: codex)
- **Resolution:** fixed (round 1; refined in round 2)

**What is wrong:** The tries walked back to the last accepted call, across `debaser continue`. A login failure before `continue`, followed by timeouts after it, read as "last attempt rejected", with no timeout fix.

**Why this matters:** US1 acceptance scenario 2: a timeout must propose `harness.timeout_seconds`.

**How it was resolved:** The walk stops at the stop's first attempt. Round 2: an accepted try within those attempts counts as a non-timeout, so "timed out in every attempt" is only claimed when it is true.

### FINDING-4
- **Severity:** Important
- **File:** crates/debaser/src/run/rebase_phase.rs (`rebase_cause`)
- **Category:** correctness
- **Source:** correctness-agent (also reported by: test-quality-agent)
- **Resolution:** fixed (round 1)

**What is wrong:** The rebase `Broken` reason kept the `the harness failed to run: ` prefix, so it never equalled the try's recorded reason. The card's try row then showed the harness's words again (FR-006, SC-001).

**How it was resolved:** The prefix (now the `HARNESS_DOWN` constant) is stripped. An integration test checks the live card shows `try 1 ✗ not logged in` and quotes the harness once.

### FINDING-5
- **Severity:** Important
- **File:** crates/debaser/src/run/rebase_phase.rs
- **Category:** correctness
- **Source:** codex
- **Resolution:** fixed (round 1)

**What is wrong:** A rebase stop offered "`debaser continue`: ask the harness again", but a rebase run's `continue` refuses while files are unmerged and never asks the harness again.

**How it was resolved:** At a rebase stop the harness's fix commands move to `Fix the harness for the next run:` without `debaser continue`. The by-hand route reads `Resolve the conflicts in the worktree, git add the files, then:`. The contract has been updated to match.

### FINDING-6
- **Severity:** Important
- **File:** crates/debaser/src/harness/failure.rs (`with_full_quote`)
- **Category:** correctness
- **Source:** codex
- **Resolution:** fixed (round 1)

**What is wrong:** Classification ran on the verdict's 200-unit cut. A login or missing-command marker past the cut was quoted but not recognized.

**How it was resolved:** Once the full last line is read from the harness log, it is classified again. A test covers a login error past the cut.

### FINDING-7
- **Severity:** Important
- **File:** run/harness_common.rs, harness/failure.rs, run/rebase_phase.rs, harness/invoke.rs
- **Category:** architecture
- **Source:** architecture-agent
- **Resolution:** fixed (round 1)

**What is wrong:** The reason strings (`it timed out after `, `it exited `, `the harness failed to run: `) and the `prompts/NN-task.*` file naming were copied as literals across 3 modules.

**How it was resolved:** `harness::verify::{TIMED_OUT, EXITED, HARNESS_DOWN}` are shared by the producers and `from_reason`. `harness::invoke::call_files` is the one place that names a call's files. `prompt_of` is gone.

### FINDING-8
- **Severity:** Important
- **File:** crates/debaser/src/run/rebase_phase.rs; tests/integration/rebase.rs
- **Category:** test-quality
- **Source:** test-quality-agent
- **Resolution:** fixed (round 1)

**What is wrong:** No test covered a rebase stop with a harness that failed to run.

**How it was resolved:** `a_rebase_harness_that_is_not_logged_in_says_so_once_and_continue_needs_the_files` checks the plain stop (cause once, no `To fix it:`, `Fix the harness for the next run:`, skip branch, the harness log path) and the live card.

### FINDING-9
- **Severity:** Important
- **File:** crates/debaser/src/run/accept.rs; tests/integration/acceptance.rs
- **Category:** test-quality
- **Source:** test-quality-agent
- **Resolution:** fixed (round 1)

**What is wrong:** No test covered an acceptance stop with a broken harness. That is the only path that reruns the harness's own prompt.

**How it was resolved:** `a_failing_harness_at_an_acceptance_check_offers_its_own_call_to_run_by_hand` checks the command, that its `NN-acceptance.md` prompt exists, and the matching harness log. `call_files` has a unit test.

### Minor findings fixed

- `has_401` and `/login` matched too broadly, for example line numbers and `/app/src/login.ts`. The patterns are now `run /login` and an HTTP 401 next to HTTP words, with adjacency tests. (correctness-agent; round 1, tests completed in round 2)
- Item and try rows in a stop card could break inside a path. They now wrap at spaces only. (correctness-agent, production-readiness-agent)
- The undo line could break between `debaser` and `rollback`. It is now `Row::Undo`, drawn unbroken, and tested at 20 and 33 columns. (codex; test strengthened in round 2)
- A rebase stop did not show its handoffs. It now has a counted `Handoffs` detail. (codex)
- A `stop-layout` scenario without `expected-v2/` passed silently. It is now an error. (codex)
- `fix_commands` emitted an empty command when there was no prompt. It now takes an `Option`, with a test. (architecture-agent)
- `last_logged_line` collected every line of the log. It now walks back with `rsplit`. (production-readiness-agent)
- Tests: `failed_tries` and `harness_cause` (all timeouts, mixed, accepted in between), warnings ahead of a stop in the card, every command of every example unbroken at 20 to 200 columns. (test-quality-agent)

## Remaining Minor Findings

These are left as they are; none affects behavior the spec asks for.

- **architecture FINDING-3:** the card finds warnings by slicing `lines` against the stop's row count. A test now pins the behavior; carrying warnings separately would change `RunEvent::End` again.
- **architecture FINDINGS 4 and 5:** the agent-route rule and the conflict by-hand wording exist at more than one site.
- **architecture FINDINGS 7, 8, 9 and 11:** naming (`conflict_hint`, `ByHand`, `stop_view::Command`), the `slash` flag of `wrap_at`, stringly detail labels, and where `fix_by_hand` and `step_details` live.
- **test-quality FINDINGS 5 and 7:** wide characters in a command explanation column; the timeout test replaces the stub instead of raising `timeout_seconds` at the printed path.
- **security FINDING-1:** shell-quoting of the login commands is fixed (Finding 2). The remaining note is that the cause line names the configured program unquoted, which is prose.

## Notable Observations

- **NOTABLE-1** (security): the plain stop prints the harness's quote without `clean()`. The card cleans it. Same exposure as 0.1.2, now with an uncut line.
- **NOTABLE-2** (security): the full, uncut quote can carry more of a long error line (such as tokens in an HTTP error body) to stdout than 0.1.2's 200-character tail did. The spec asks for the uncut line.
- **NOTABLE-3** (production): a multi-megabyte single-line quote is printed whole; a generous cap with a pointer to the Harness log may be worth it.
- **NOTABLE-4** (production): the desktop notification of a stop no longer says why. It could add the short failure name.
- **NOTABLE-5** (architecture): `harness::failure` imports the display type `run::stop_view::Command` for `fix_commands`; `stop_view` could become a top-level module.
- **NOTABLE-6** (test-quality): `--json` byte identity is checked by the parity suite for a step stop only (`build-json-stopped`). Terminal frames of `stop-layout` scenarios are pinned by `expected-v2/` only, not against 0.1.2.
- **NOTABLE-7** (architecture): the `run`/`live` mutual dependency predates this change.

## Post-Fix Spec Coverage

No code that implements a requirement was removed. `prompt_of` and `run_it_in` were replaced by `call_files` and `rerun`. All of FR-001 to FR-013 are still implemented; see review-code.md.

## Test Suite Results

| Round | Command | Result |
|-------|---------|--------|
| 1 | `cargo test --workspace --locked` (after re-recording `expected-v2/`) | passed: lib 532, integration 301, parity 116, others green |
| 2 | `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo fmt --check`, `cargo xtask inventory check`, `cargo xtask lint` (after re-recording `expected-v2/`) | passed: lib 532, integration 301, parity 116, others green; clippy and fmt clean; inventory 537 rows, lint holds |
