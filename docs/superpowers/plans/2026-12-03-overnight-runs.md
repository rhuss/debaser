# Overnight Runs 8 to 14 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Runs 8 to 14 of `specs/006-rust-port/implementation-runbook.md` done unattended, each with a fresh agent, an independent exit check, and deep reviews after runs 8, 10, 11 and 13.

**Architecture:** This session coordinates. Each run, continuation, repair and deep review is one fresh `general-purpose` agent (no model setting). The coordinator checks every result itself before the next one starts and stops the night at the first run that stays red after one repair.

**Tech Stack:** Claude Code agents, `/speckit-implement`, `/speckit-spex-deep-review-run`, cargo, the parity suite.

**Spec:** `docs/superpowers/specs/2026-12-03-overnight-runs-design.md`

## Global Constraints

- No `git push`, no tag, nothing on `main`, no deletion of `src/` or `tests/` (TypeScript).
- Work only inside the run's task range; commits as the runbook says: `feat(rust): run <n> <title> (T<from>-T<to>)`, `wip(rust): run <n> stopped after T<id>`, `fix(rust): run <n> …`, `fix(rust): deep review after run <n>`, each ending with `Assisted-By: 🤖 Claude Code`.
- One repair attempt per run (a deep review whose fixes turn the check red uses it); then stop the night.
- Agents never ask questions: they take the runbook's or the skill's default answer, skip the optional hooks, and do not invoke the deep review from `review-code`.
- Shell rules of `~/.claude/CLAUDE.md`: no shell variable assigned and reused in one command; no polling of background output files.

## Review Focus

- A run agent reports green while its own exit check was never run in full: the coordinator always reruns it.
- A run ends in a `wip` commit because its context got tight: continue the run, don't count it as a repair.
- The parity compare run is slow (about 4 minutes per 43 scenarios against the TypeScript binary) and can time out a shell call: run it with a 600 s timeout, or in the background with its completion notification.
- A deep review's fix loop touches files outside the reviewed range: its commit is kept separate so the morning can revert it.
- A timing test (run 12) fails once under load: rerun that test alone once before counting it red.

---

## Agent prompts

**Run agent** (fill `<n>`, `<kickoff>`, `<open items>`):

> You run run `<n>` of `specs/006-rust-port/implementation-runbook.md` unattended overnight in `/Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port` (branch `006-rust-port`). Nobody can answer questions. Invoke the Skill tool with skill `speckit-implement` and args `<kickoff>` and follow it and the runbook exactly: read the spec, plan, data model, contracts, tasks.md (porting rules, global constraints, interfaces) and `parity-notes.md` first; work only on the run's task range in ID order; tick tasks; record notes under `## Run <n>`; update the runbook's progress log; run the exit check from the runbook table until it passes; commit as the runbook says; never push. Run the mandatory hooks; skip the optional ones (deep review, git commit); when `review-code` says to invoke the deep review, don't (the coordinator runs it later). Whenever a skill would ask, take the default the runbook or the skill implies and note it. If your context gets tight, follow the runbook's procedure (finish and tick the current task, commit `wip(rust): run <n> stopped after T<id>`, note where you stopped) and report that. Open items from earlier runs: `<open items>`. Report at the end: the commit SHA, each exit-check command with its result, deviations, and items open for the next run.

**Continuation agent:** the run agent prompt with "Continue run `<n>` from the first unticked task in its range; the last commit is the `wip` commit `<sha>`."

**Repair agent:** "Run `<n>` of the runbook (`<range>`) failed its exit check in `<worktree>`. Failing commands and output: `<output>`. Fix the cause within the run's task range (use superpowers:systematic-debugging), rerun the full exit check of the run, update `parity-notes.md` under `## Run <n>`, commit as `fix(rust): run <n> <what>` (with `Assisted-By: 🤖 Claude Code`), never push, never ask. Report the commit and each command's result."

**Deep review agent:** "In `<worktree>`, invoke the Skill tool with skill `speckit-spex-deep-review-run` and args `<hint>`, unattended (no questions). Hint: `Review only these files, changed since <base>: <files>. Ignore findings elsewhere.` Use the external tools as configured. Commit the fix loop's changes (if any) as `fix(rust): deep review after run <n>` with `Assisted-By: 🤖 Claude Code`, and commit `review-findings.md` with it. Never push. Report the commit, the findings by severity, and what was fixed or left."

## Exit checks

Common to every run (all must pass): `cargo build`; `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `git status --porcelain` empty; no `- [ ]` task left in the run's range of `specs/006-rust-port/tasks.md`; the last `feat(rust): run <n>` commit exists.

| Run | Range | Run-specific check |
|---|---|---|
| 8 | T067-T073 | every `build-*`, `stop-*`, `harness-*`, `rebase-*`, `precondition-*` scenario id is in `crates/debaser/tests/parity/enabled.txt`; `DEBASER_PARITY_REFERENCE=dist/debaser cargo test --test parity` passes |
| 9 | T074-T078 | `cargo test --workspace` passes; every US1 scenario id but `trust-no` is in `enabled.txt`; the compare run passes (Linux CI: not verified) |
| 10 | T079-T086 | `cargo test -p debaser --lib` passes (render, screen, state, term, width corpus); `live-*` recordings exist under `crates/debaser/tests/parity/expected/` |
| 11 | T087-T092 | every `live-*` id and `trust-no` in `enabled.txt`; the compare run passes; `cargo test --test live_cadence --test signals` passes |
| 12 | T093-T101 | `cargo test --test fetch_timing --test git_process_count --test fetch_failures --test fetch_stress --test live_parallel_fetch` passes; the compare run passes |
| 13 | T102-T106 | `cargo test --test upgrade` passes; the README has the upgrade section; `docs/release-notes/0.2.0.md` exists |
| 14 | T107-T117 | `cargo test --test recipe_schema`, `cargo xtask schema --check` and `cargo xtask schema check-guide` pass; the compare run passes, including `recipe-*` |

## Tasks

### Task 1: Run 8 (T067-T073), then deep review

- [ ] Step 1: Commit the design and this plan (`docs: overnight runs design and plan`).
- [ ] Step 2: Dispatch the run agent with kickoff `T067-T073 -- Run 8 of the runbook. Only T067 to T073. Plain output only; the live branch of start_view stays stubbed.` and run 7's open items: `write_report` is a placeholder to fill in T068 (signature decision in parity-notes Run 7); `continue` must keep the stop's failure (T070); fold the `fetch_phase(&mut Context)` and `write_report` signatures into the Interfaces table; decide the non-UTF-8 echo (T073); enable the six disabled build-dependent `status-*`, `patches-*`, `precondition-*` scenarios.
- [ ] Step 3: Run the exit check for run 8. A `wip` commit: dispatch a continuation agent and check again. Red: dispatch the repair agent once and check again; still red: go to Task 8.
- [ ] Step 4: Dispatch the deep review agent with base `191a8b6`, then run the exit check again (red now: repair once, as in Step 3).

### Task 2: Run 9 (T074-T078)

- [ ] Steps as Task 1, Steps 2 and 3, with kickoff `T074-T078 -- Run 9 of the runbook. Only T074 to T078. This is the MVP checkpoint.` and run 8's open items.

### Task 3: Run 10 (T079-T086), then deep review

- [ ] Steps as Task 1, Steps 2 to 4, with kickoff `T079-T086 -- Run 10 of the runbook. Only T079 to T086.` and the deep review base the commit before run 9.

### Task 4: Run 11 (T087-T092), then deep review

- [ ] Steps as Task 1, Steps 2 to 4, with kickoff `T087-T092 -- Run 11 of the runbook. Only T087 to T092.` and the deep review base the last commit of run 10's review.

### Task 5: Run 12 (T093-T101)

- [ ] Steps as Task 1, Steps 2 and 3, with kickoff `T093-T101 -- Run 12 of the runbook. Only T093 to T101. Parity runs keep DEBASER_TEST_FETCH_JOBS=1.`; a failing timing test is rerun alone once first.

### Task 6: Run 13 (T102-T106), then deep review

- [ ] Steps as Task 1, Steps 2 to 4, with kickoff `T102-T106 -- Run 13 of the runbook. Only T102 to T106.` and the deep review base the last commit of run 11's review.

### Task 7: Run 14 (T107-T117)

- [ ] Steps as Task 1, Steps 2 and 3, with kickoff `T107-T117 -- Run 14 of the runbook. Only T107 to T117.`

### Task 8: Morning report

- [ ] Step 1: Write the final message: per run its commits, exit-check result, deep-review findings and open items; if the night stopped early, the failing check and the repair's output; what is left (runs 15 to 17, deep-review findings left unfixed, Linux CI).
- [ ] Step 2: Send a push notification that the night is over.
