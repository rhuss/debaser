# Deep Review Findings

**Date:** 2026-12-10
**Branch:** 009-append-only-publish
**Rounds:** 2 fix rounds, a4a2ef3 and 480060b (plus the spec compliance fix d41ba50)
**Gate Outcome:** PASS
**Invocation:** quality-gate (ship pipeline stage 7)

## Summary

| Severity | Found | Fixed | Remaining |
|----------|-------|-------|-----------|
| Critical | 0 | 0 | 0 |
| Important | 17 | 16 | 0 (1 downgraded to Minor, see EXT-1) |
| Minor | 40 | 14 | 26 |
| Notable | 6 | - | 6 |

Counts are after deduplication across agents and external tools; refuted external questions are listed at the end and not counted.

**Agents completed:** 5/5 internal (goal alignment skipped: no PR), plus CodeRabbit (2 runs), Codex, and one re-review agent for fix round 1.
**Agents failed:** none. Copilot is disabled in the deep-review config.

## Findings

Format: ID, severity, location, source; what was wrong; resolution.

### Spec compliance

- **SPEC-1** Important. `crates/debaser/src/publish/mod.rs` (decide), `crates/debaser/src/ask/mod.rs`. Stage 1. Below the non-verbose live view progress lines are not printed, so the consent question on a color terminal showed neither the foreign commits nor the change summary (FR-007, FR-012, US2-2). **Fixed in d41ba50**: `Question::Publish { shown }` carries the lines; live-view test added.

### Security

- **SEC-1** Important. `publish/marker.rs` last_own. Security agent (also production FINDING-4, CodeRabbit unverified). `git log` records split on `\x1e`/`\x1f`, which a trailer value can contain, so a commit could forge a record whose "commit id" (`--output=...`) reached `git log` as an option, and pick the range the consent list counts. **Fixed in a4a2ef3**: `-z` NUL-separated records, object-id validation, `--end-of-options`, `--no-show-signature`; ownership of the head from its own trailers only. Unit test with a forged record.
- **SEC-2** Important. `git/remotes.rs` remote_tip, `core/patchlist.rs` publish. Security agent. `publish.remote` accepted any string and reached `git ls-remote` without `--end-of-options`; `--upload-pack=<cmd>` ran a command. **Fixed in a4a2ef3 and round 2**: `--end-of-options`; the name must be a git remote name (`refs/remotes/<name>/x` valid, no whitespace).
- **SEC-3** Important. `publish/summary.rs` lines. Security agent. Foreign commit subjects and paths reached the terminal raw; escape sequences could redraw the consent list. **Fixed in a4a2ef3**: `core::text::visible` (moved from recipes/trust.rs) applied; unit test.
- **SEC-4** Minor. `publish/target.rs` push_targets. Security agent, correctness FINDING-1, Codex P2. A value that is no configured remote skipped every FR-002 destination comparison. **Fixed in a4a2ef3 and round 2**: such a name is compared as the path git pushes to, and names git would not accept as a remote are refused at load.
- **SEC-5** Minor. `publish/target.rs` published_own_branch, destination_problem. Security agent. Origin and the publish remote naming the same repository through different hosts (an ssh host alias) are compared by exact repository spelling. **Open**: needs two remotes for one repository; widening with `same_repository` changes existing `--push` semantics. Candidate for a follow-up.

### Correctness

- **COR-1** Minor. See SEC-4 (merged).
- **COR-2** Minor. `git/refs.rs` built. Correctness agent. `refs/debaser/built` collides with patch refs `refs/debaser/<owner>/...` for an owner named `built`. **Fixed in a4a2ef3**: renamed to `refs/debaser/last_build`.
- **COR-3** Minor. `run/finish.rs`, `run/rollback.rs`. Correctness agent. `set_built` results ignored; rollback printed the `debaser publish` hint even when the ref was not updated. **Fixed in a4a2ef3**: warnings, and rollback words the hint by the result. The tracking-ref update after a successful push still ignores its result (Minor, open: status then shows a stale head until the next fetch).

### Production readiness

- **PROD-1** Important. `run/finish.rs` publish_step. Production agent, Codex P2, CodeRabbit unverified. The last-build ref moved to the new build before the fetch, question and push; a Ctrl-C at the question left it there, and rolling back the stopped run made `debaser publish` refuse the restored build. **Fixed in a4a2ef3**: the ref is recorded after the publish. Open remainder (Minor): `continue` after an interruption reruns `finish`, and a run interrupted after the push rewrites its own report with `unchanged`.
- **PROD-2** Important. `git/git.rs` committer_ident, commit_tree. Production agent. With no identity configured, git guesses one from user and host names, so the "no committer identity" edge case did not hold on hosts with a resolvable domain. **Fixed in a4a2ef3**: `-c user.useConfigOnly=true`; round 2 keeps git's `EMAIL` fallback (re-review FINDING-2). Integration test now has no identity at all, and an `EMAIL` case.
- **PROD-3** Minor. `publish/marker.rs`, `publish/summary.rs`, `cli/commands/status.rs`. Production agent, architecture FINDING-5. Whole first-parent history walked twice per check. **Partly fixed in a4a2ef3**: whether the head is own is a single-commit query. Open: `ForeignSummary::of` still walks the history for a foreign head, and `status` computes `newest()` it does not use.
- **PROD-4** Minor. `log.showSignature`. **Fixed in a4a2ef3** (see SEC-1; also `newest()` and status).
- **PROD-5** Minor. `run/fetch.rs` publish_start_check. Production agent. With `--json`, a start-check refusal or fetch failure prints no JSON and writes no result.json. **Open, design question**: the refusal happens before a run exists, like other precondition errors (exit 1, stderr).
- **PROD-6** Minor. `git/remotes.rs` push_ff. Production agent. A rejected push's first reason line is `To <url>`, followed by `hint:` lines. **Open**: the full text is kept in the reason; trimming is polish.
- **PROD-7** Notable. Network calls are bounded and non-prompting; push rights are only learned at the end of a build.

### Test quality

- **TEST-1** Important. SC-001/SC-002 were asserted in 4 of the publishing tests only. **Fixed in a4a2ef3**: `assert_published` helper used after every successful publish.
- **TEST-2** Important. No test for `build --push --publish` where one side fails. **Fixed in a4a2ef3**.
- **TEST-3** Important. No test for a stopped `build --adopt` run and `continue`, with and without a push in between. **Fixed in a4a2ef3** (two tests).
- **TEST-4** Important. No terminal consent test for a late commit under `--adopt` or for `debaser publish`. **Fixed in a4a2ef3** (two tests); the refused result's foreign count is now exact.
- **TEST-5** Important. No test for the published branch failing to fetch at the end, or for `debaser publish` then. **Fixed in a4a2ef3**; the terminal not-requested case now checks result.json.
- **TEST-6** Minor. Upstream-target refusals check vacuous negatives. Open.
- **TEST-7** Minor. Rollback of a stopped run is tested with a run that never asked to publish. Open.
- **TEST-8** Minor. "Writes no run report" only checked the `latest` link. **Fixed in a4a2ef3**: result.json, report.md and the report count are compared.
- **TEST-9** Minor. Blame test does not force the second parent. Open.
- **TEST-10** Minor. The second FR-016 guard in `rebase/push.rs` and `rebase --push` with the published branch are untested. Open.
- **TEST-11** Minor. No headless `debaser publish` after a not-requested build; rejected-push retry rebuilds instead of `debaser publish`. Open.
- **TEST-12** Minor. Status "differs from the last build" and never-published foreign counts only unit-tested. Open.
- **TEST-13** Notable. Isolation is fine; `mktemp -d` stays under the world's `TMPDIR`.
- **TEST-14** Notable. Scenario coverage map (all scenarios have a test).

### Architecture and idioms (all Minor unless noted)

- **ARCH-1** "cannot fetch" first-line trimming written three times. Open.
- **ARCH-2** `push_ff` copied git's error extraction. **Fixed in a4a2ef3** (uses `failure`).
- **ARCH-3** Short-sha and plural helpers duplicated. Open.
- **ARCH-4** Same-content check written twice (publish and status). Open.
- **ARCH-5** `is_own` plus `ForeignSummary::of` both walk history. Partly fixed (PROD-3).
- **ARCH-6** `Seen::At.foreign` is never read. Open.
- **ARCH-7** `publish_step` rebuilds `Publication` and stage events outside the publish module. Open.
- **ARCH-8** Exit mapping duplicated in `finish`. **Fixed in a4a2ef3** (uses `Publication::exit`).
- **ARCH-9** `decide` naming, closure parameter shadowing. Branching flattened in d41ba50; naming open.
- **ARCH-10** `NOT_REQUESTED` reason compared as text. Open.
- **ARCH-11** "needs a publish target" usage message written twice. Open.
- **ARCH-12** `ForeignSummary.against` label set apart from the base. Open.
- **ARCH-13** `status` reads the tracking ref outside its snapshot. Open.
- **ARCH-14** Build records carry a version that is never checked. Open.
- **ARCH-15** Notable. `Publication` methods split over two files; two branch-name validators.

### External tools

- **EXT-1** Important (CodeRabbit major, Codex P1 "Reject pushes when the reviewed head has changed"). `publish/mod.rs` push. The push does not require the remote head to still be the head that was checked. **Downgraded to Minor, open**: the push is a plain fast-forward, so it only succeeds over a head that is an ancestor of the publish commit (the checked head's history or the build's); no commit becomes unreachable and nothing the build does not contain is dropped (SC-001, SC-003). Closing the window needs `--force-with-lease`, which FR-016's "without force" rules out. Spec question.
- **EXT-2** Important (CodeRabbit major "Read the head from the push destination", Codex P1). **Fixed in a4a2ef3**: `fetch_head` reads `git remote get-url --push`; integration test with a stale fetch mirror.
- **EXT-3** Important (CodeRabbit major "partial success across push URLs", unverified twin). **Fixed in a4a2ef3**: a remote with several push URLs is refused.
- **EXT-4** Important (CodeRabbit round 1 major). `run/rollback.rs`. The last-build ref was recorded before the artifact and dependencies were restored. **Fixed in round 2**: recorded after restoration.
- **EXT-5** Minor (Codex P2 "Publish the commit that passed the build checks"). **Fixed in a4a2ef3 and round 2** (`verified` kept in run.json, re-review FINDING-3); integration test.
- **EXT-6** Minor (Codex P1 symlinked local paths). Open: local path remotes through symlinks are compared by spelling.
- **EXT-7** Minor (Codex P2 "Check publication before creating the build worktree"). Open: a first build creates the build directory before the start check, as it does before the upstream fetch; the spec's "changing nothing" holds for run state, branches and the published branch.
- **EXT-8** Minor (Codex P2 JSON stdout prompts). Open: questions with `--json` on a terminal go to stdout, as the existing push and trust questions do.
- **EXT-9** Minor (Codex P2, CodeRabbit unverified: adoption consent not bound to the target). Open: needs the target changed while a run is stopped and the new branch at the same commit, where the same commits are covered.
- **EXT-10** Minor (Codex P2 "Recheck saved rebase targets on continue"). Open: a branch that becomes the target while a rebase run is stopped can be rewritten locally; the push guard still never pushes it.
- **EXT-11** Minor (Codex P3 status count without a build or upstream). **Fixed in a4a2ef3**.

### Re-review of fix round 1

- **RR-1** Minor. Paths passed remote validation but give an invalid tracking ref. **Fixed in round 2** (git remote name rules).
- **RR-2** Minor. `useConfigOnly` also disabled `EMAIL`. **Fixed in round 2**.
- **RR-3** Minor. `verified` re-read on a resumed `finish`. **Fixed in round 2** (kept in run.json).
- **RR-4** Minor. Helper inserted under `publishing()`'s doc comment. **Fixed in round 2**.
- **RR-5** Minor. Late-push step written three times in tests. **Fixed in round 2** (`sneak_step`).
- **RR-6** Notable. With an after-build command that commits, `status` reports "differs from the last build" right after a publish, since FR-019 compares with the integration branch tip. Spec question.

### Refuted external questions (not counted)

CodeRabbit asked whether rollback updates the last-build ref and keeps the record (it does; tested), whether `lines.remove(0)` can panic (the first line always exists), whether `--publish` without a target builds silently (refused as a usage error), whether `regex-lite` is a dependency (it is), and whether renaming the ref needs a migration (unreleased; single user).

## Post-Fix Spec Coverage

No fix removed a code path. All 22 functional requirements were rechecked against the code after round 2; all are still implemented.

## Test Suite Results

| Round | Test Command | Exit Code | Failures | Status |
|-------|-------------|-----------|----------|--------|
| baseline | `cargo test --workspace` | 0 | 0 | passed |
| round 1 | `cargo test --workspace` | 101 | 1 | smoke version check: the build script's `git rev-parse` raced a concurrent git process; passed on rerun |
| round 2 | `cargo test --workspace --no-fail-fast` | 0 | 0 | passed |
