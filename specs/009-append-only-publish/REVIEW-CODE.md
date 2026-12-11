# Code Review: Publish builds to an append-only branch

**Spec:** specs/009-append-only-publish/spec.md
**Date:** 2026-12-10
**Reviewer:** Claude (speckit.spex-gates.review-code)

## Compliance Summary

**Overall Score: 100%** (62 of 62, after fix d41ba50; 59 of 62 before it)

- Functional requirements: 22/22
- Acceptance scenarios: 23/23
- Edge cases: 10/10
- Success criteria: 7/7

The one deviation found in the compliance pass was fixed in d41ba50: below the non-verbose live view, progress lines are not printed, so on a color terminal the consent question appeared without the list of commits debaser did not publish and without the change summary (FR-007, FR-012, US2-2). The list and summary are now part of the question text, as a recipe's commands are part of the trust question. Headless runs and `--adopt` runs still print them as progress lines. A live-view integration test pins the order: list, change summary, question.

Verified on macOS: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (lib 570, integration 353 with 1 ignored, parity 116/116, smoke 47).

## Functional Requirements

| FR | Implementation | Status | Notes |
|---|---|---|---|
| FR-001 | core/patchlist.rs `PublishTarget`, `publish()`; publish/target.rs `remote()` | Compliant | Optional; remote defaults to `origin`. Remote names are now validated as git remote names. |
| FR-002 | publish/target.rs `destination_problem`; run/preflight.rs `publish_preflight` (build, rebase, continue, publish) | Compliant | Names first, then push destinations by repository; loading does not refuse. |
| FR-003 | core/tree.rs `ConfigInfo.publish`; views/config.rs `config_header` | Compliant | Fourth header line in `list` and `status`, and in `--json`. |
| FR-004 | cli/args.rs; cli/commands/build.rs `no_target` | Compliant | Usage error names the setting; `--adopt` implies `--publish`. |
| FR-005 | run/finish.rs `publish_step` | Compliant | Publishes only after a full success and install; after-build failure stays a warning. |
| FR-006 | core/runstate.rs `PublishRun`; run/build.rs | Compliant | Kept in run.json with the start check's head. |
| FR-007 | publish/mod.rs `publish`/`decide`; ask/mod.rs `Question::Publish` | Compliant (after d41ba50) | One question; consent list is part of it. |
| FR-008 | cli/commands/publish.rs | Compliant | Refuses a stopped or running run and a tip that is not the last finished or restored build; no report written. |
| FR-009 | publish/mod.rs `fetch_head` | Compliant | Reads where the remote pushes to (fix a4a2ef3). |
| FR-010 | publish/mod.rs `decide` (`Head::Absent`) | Compliant | Only parent is the build. |
| FR-011 | publish/mod.rs `decide` | Compliant | Equal trees checked before consent. |
| FR-012 | publish/mod.rs `Consent::covers`, `decide`; publish/summary.rs | Compliant (after d41ba50) | 20 newest plus count; change summary by kind; `build --adopt` covers only the head the start check saw. |
| FR-013 | run/fetch.rs `publish_start_check` | Compliant | After the upstream fetch, before patches. |
| FR-014 | publish/mod.rs `decide`, git/git.rs `commit_tree` | Compliant | Tree of the build, parents head then build. |
| FR-015 | publish/message.rs `render`; publish/marker.rs | Compliant | Subject, body, three trailers. |
| FR-016 | git/remotes.rs `push_ff`; rebase/select.rs and rebase/push.rs guard | Compliant | No force, no `+`, no lease; the rebase phase skips the published branch. |
| FR-017 | run/finish.rs; publish/mod.rs `fail` | Compliant | Exit 1 after install, git's reason, build kept. |
| FR-018 | run/rollback.rs `restore_previous` | Compliant | Published branch untouched; hint names the target. |
| FR-019 | cli/commands/status.rs `published`; views/status.rs `Published` | Compliant | Head, age, holds the last build, foreign count; `--fetch` fetches it. |
| FR-020 | report/report.rs `publish_lines`, `result`; runstate `Publication` | Compliant | report.md section, result.json and `--json`. |
| FR-021 | live/events.rs `Stage::Publish`; live/state.rs | Compliant | Own stage after push. |
| FR-022 | README.md; docs/guide user/publish.adoc and references | Compliant | Target, flags, `debaser publish`, takeover, nightly CI. |

## Acceptance Scenarios

All 23 scenarios are implemented and covered by integration tests in `crates/debaser/tests/integration/publish.rs`. Gaps found by the test-quality review (terminal consent for late commits and for `debaser publish`, a stopped `--adopt` run with `continue`, `build --push --publish` failures, a fetch failure at the end) were closed in a4a2ef3, and every successful publish in the suite now checks SC-001 and SC-002 through one helper.

## Edge Cases

All 10 edge cases are handled: upstream target and integration-branch target refused (by name and by destination), `build --push --publish` (both happen; the failing one is named), the published branch unreadable at the start, at the end, and before the question, a missing committer identity (no identity is guessed from user and host names; `EMAIL` is honored), `rebase` without `--publish`, another patch list's publish counted as foreign, `--adopt` over an own head, the published branch as a patch (merged as it is, never rebased or pushed), and concurrent publishes (non-fast-forward rejection).

## Extra Behavior (Not in Spec)

- `builds/<commit>.json` records and `refs/debaser/last_build`: how `debaser publish` knows the last finished build (FR-008). Recorded in the guide's files reference.
- `publish.remote` must be a name git accepts for a remote (no leading `-` or `/`, no whitespace, `:` or `..`). Added in review so the value never reaches git as an option or URL.
- A remote that pushes to several URLs is refused when the published head is fetched, since a publish could land on some of them only.
- The run keeps the verified build (`verified` in run.json) once it reaches its report, so a resumed `finish` publishes what the checks passed.

## Code Quality Notes

The publish logic is one code path (`publish::publish`) shared by the end of a build and `debaser publish`. Expected failures are outcomes, never errors, so the run always ends with a report. The architecture review's remaining items are duplication and naming polish (listed in review-findings.md), not defects.

## Deep Review Report

**Invocation:** ship pipeline stage 7 (quality gate)
**Rounds:** 2 fix rounds after the initial review (d41ba50 compliance fix, a4a2ef3 round 1, 480060b round 2)
**Gate Outcome:** PASS (no Critical; every Important finding fixed, or downgraded with a stated reason)

### Review Agents

| Agent | Found | Fixed | Remaining | Status |
|-------|-------|-------|-----------|--------|
| Spec compliance (stage 1) | 1 | 1 | 0 | completed |
| Correctness | 3 | 3 | 0 (one residual Minor, see below) | completed |
| Architecture & Idioms | 15 | 2 | 13 Minor/Notable | completed |
| Security | 5 | 4 | 1 Minor | completed |
| Production Readiness | 7 | 4 | 3 Minor/Notable | completed |
| Test Quality | 14 | 6 | 8 Minor/Notable | completed |
| Goal Alignment | 0 | 0 | 0 | skipped (no PR) |
| CodeRabbit (external) | 4 (+9 unverified) | 3 | 1 Important downgraded to Minor | completed (2 runs) |
| Codex (external) | 11 | 6 | 5 Minor | completed |
| Copilot (external) | 0 | 0 | 0 | skipped (disabled in config) |
| Re-review of round 1 | 6 | 5 | 1 Notable | completed |
| Test Suite (regression) | 1 | 0 | 0 | transient smoke failure (build script `git rev-parse` raced a concurrent git process); passed on rerun |

MVP: Architecture & Idioms (15 findings)

### Key Fixes Applied

1. The consent question carries the foreign-commit list and change summary, so the live view shows them (spec compliance; d41ba50).
2. Own-publish recognition reads NUL-separated `git log -z` records with a validated object id, and decides ownership from the head's own trailers; a trailer value can no longer forge a record whose "commit" reaches git as an option (security; a4a2ef3).
3. `publish.remote` is validated as a git remote name, and `ls-remote` gets `--end-of-options`; a patch-list value like `--upload-pack=<cmd>` can no longer run a command (security; a4a2ef3, round 2).
4. Foreign commit subjects and file paths have control and bidi characters made visible before they reach the consent list (security; a4a2ef3).
5. No committer identity is guessed from user and host names (`user.useConfigOnly`, unless `EMAIL` is set); the spec's "no identity" edge case now holds on hosts with a resolvable domain (production; a4a2ef3, round 2).
6. The published head is read where the remote pushes to, and a remote with several push URLs is refused (CodeRabbit, Codex; a4a2ef3).
7. The build that passed the checks is published, even when the after-build command commits, and it survives a resumed `finish` (Codex, re-review; a4a2ef3, round 2).
8. The last-build ref is recorded only after the publish, and rollback records the restored build only after everything is restored (production, CodeRabbit; a4a2ef3, round 2).
9. `refs/debaser/built` became `refs/debaser/last_build`, which cannot collide with patch refs of an owner named `built` (correctness; a4a2ef3).
10. Tests: an SC-001/SC-002 helper on every publish, plus new scenarios for terminal consent, stopped `--adopt` runs, push and publish failures, fetch failure at the end, push destinations, after-build commits, forged trailers, escaped subjects, and `EMAIL` identities.

### Remaining Findings

No Critical or Important findings remain. Remaining items, all Minor or Notable, are listed with reasons in review-findings.md. The main ones:

- **Stale consent race (CodeRabbit major, Codex P1), downgraded to Minor:** the push is a plain fast-forward, so a head that moved between the fetch and the push to an ancestor of the publish commit is accepted without a second check. Nothing outside the published history can be lost (SC-001 and SC-003 hold); closing the window needs `--force-with-lease`, which FR-016's "without force" wording rules out. Design question for the spec.
- **Start-check refusals print no JSON** with `--json` (production, Minor): the refusal goes to stderr with exit 1 before a run exists. Design question.
- **Symlinked local paths and ssh host aliases** are compared by spelling, not resolved (Codex, security agent; Minor).
- **Architecture polish:** duplicated short-sha and plural helpers, two "cannot fetch" trimmings, the free-text `NOT_REQUESTED` discriminator, an unused `Seen.foreign`, and the unversioned build record load.

### Test Suite Results

| Round | Command | Exit | Failures | Status |
|-------|---------|------|----------|--------|
| baseline | `cargo test --workspace` | 0 | 0 | passed |
| d41ba50 | publish integration tests | 0 | 0 | passed (44) |
| round 1 | `cargo test --workspace` | 101 | 1 | smoke version check raced a concurrent git process; passed on rerun |
| round 2 | `cargo test --workspace --no-fail-fast` | 0 | 0 | passed |

`cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` pass after every round.

## Conclusion

The implementation matches the spec (100% after the live-view consent fix). The deep review's Critical-free result and the fixes above leave only Minor and Notable items, documented in review-findings.md.
