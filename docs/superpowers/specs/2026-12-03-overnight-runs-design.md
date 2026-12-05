# Overnight runs 8 to 14 of the Rust port

## Intent

Keep the Rust port moving overnight without anyone watching. Each run of `specs/006-rust-port/implementation-runbook.md` gets a fresh context, the way the manual `/clear` plus kickoff routine works. In the morning the maintainer finds committed runs with green exit checks, or a clean stop with a clear account of what failed.

## Goals, non-goals, anti-goals

- **Goals:** runs 8, 9, 10, 11, 12, 13 and 14 in that order, each ending with its `feat(rust): run <n> …` commit, ticked tasks, notes in `parity-notes.md` and a row in the runbook's progress log.
- **Non-goals:** runs 15 to 17 (run 15 needs a pushed branch for the `workflow_dispatch` dry run, run 16 depends on run 15, run 17 needs the maintainer's confirmation before deleting TypeScript); Linux CI checks.
- **Anti-goals:** a push, a tag, deleting the TypeScript tree, touching `main`, a run marked done whose exit check is red, a second repair attempt, work outside a run's task range.

## Approaches

1. **This session coordinates, one fresh agent per run (picked).** Same kickoff and hooks as a manual run, and an independent check between runs. The session has to stay alive; its context grows only by short summaries.
2. A background workflow script: mechanical, can't adapt between runs, and up to 14 agents is above the usual size.
3. A loop of headless `claude -p` sessions: true fresh sessions, but any question a skill asks would hang or fail unseen, and the hooks need permission prompts switched off.

## Design

For each run from 8 to 14:

1. **Before.** The coordinator checks that the tree is clean on `006-rust-port` and that `dist/debaser` exists.
2. **Run.** A fresh agent gets the runbook's kickoff line for the run. It invokes `/speckit-implement <range> -- <scope note>` and follows the runbook. It works without asking: a skill's question gets the answer the runbook or the skill's default implies, and the optional hooks (deep review, git commit) are skipped. The agent commits as the runbook says and returns the exit check output, its deviations and anything left open.
3. **Check.** The coordinator runs the run's exit check from the runbook table itself, plus `cargo build`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check` and `git status`. It also confirms that the run's commit exists and its tasks are ticked.
4. **Continue a run that got tight.** If the agent stopped with a `wip(rust): run <n> stopped after T<id>` commit (the runbook's procedure for a tight context), a fresh agent continues the same run from the first unticked task. This doesn't count as a repair.
5. **Repair once.** If the check is red, a fresh repair agent gets the failing output and fixes it within the run's task range, then commits as `fix(rust): run <n> …`. The coordinator checks again. If it is still red, everything stops.
6. **Deep review after runs 8, 10, 11 and 13** (the runbook's suggestion), once the run's check is green. A fresh agent runs `/speckit-spex-deep-review-run` with the external tools as configured (CodeRabbit and Codex). The deep review always covers `main...HEAD`, so its hint text names the files changed since the previous review point (run 7's commit `191a8b6` for the first) and asks the reviewers to report only findings in them. The agent commits the fix loop's changes on their own as `fix(rust): deep review after run <n>`, so they can be inspected or reverted, and leaves `review-findings.md` for the morning. The coordinator then runs the run's exit check again. If the review's fixes turned it red, that is the run's one repair attempt.
7. **Next.** The next agent reads `parity-notes.md` itself; the coordinator adds the previous run's "open for" items to its kickoff.

**Morning report:** the job's final message, with each run's commit, its exit check result and the open items. If the night stopped early, the report names the failing check and the repair's output. A push notification goes out when the job ends.

## Calls made by the coordinator

- The other optional hook (git commit) is skipped: every run commits as the runbook says.
- Run 9's Linux CI part of the exit check is reported as not verified; macOS alone counts as green.
- A flaky timing test (run 12) counts as red like any other failure, after one rerun of that test alone.
- Agents get no model setting and run on the session's model.
