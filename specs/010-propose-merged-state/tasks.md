# Tasks: Merged-upstream detection in `move --propose` without `--fetch`

**Input**: Design documents from `/specs/010-propose-merged-state/`

**Tests**: Included, test-first (this feature is a behavior contract; every task's tests are part of its definition). Fast tier `cargo test` per task; `nice -n 15 cargo test-all` only at the final checkpoint.

**Organization**: Tasks are grouped by user story (spec.md): US1 plain proposal agrees with the fetching one, US2 a sensible fallback when GitHub cannot be asked.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies)
- **[Story]**: Which user story this task belongs to

## Phase 1: Setup (Test Doubles)

- [x] T001 In `crates/debaser/tests/support/world.rs`: make the `GhMode::Stub` script append `<repo>#<n>` to `<root>/gh/calls.log` on every `gh pr view` and answer from a PR without an answer file by printing `GraphQL: Could not resolve to a PullRequest with the number of <n>.` on stderr and exiting 1; extend `GhAnswer` (crates/debaser/tests/integration/common.rs:112) with an optional merge commit written into the stub JSON (`mergeCommit.oid`); add `GhMode::NotLoggedIn` (exit 1, stderr `To get started with GitHub CLI, please run: gh auth login`) and a `gh_calls(&World)` helper reading the calls log (empty when absent). Existing tests stay green: `cargo test --test integration order status`

## Phase 2: Foundational (Blocking Prerequisites)

- [x] T002 Write inline unit tests in `crates/debaser/src/github/gh.rs` (in the existing `#[cfg(test)]` stub-script-in-tempdir pattern, gh.rs:193-346) for the new `lookup_pr`: valid JSON → `PrLookup::Answered` with the parsed `PrInfo`; exit 1 + stderr `Could not resolve to a PullRequest`, `HTTP 404`, `HTTP 403`, `Resource not accessible` → `Missing`; exit 1 + `HTTP 403: API rate limit exceeded` → `Unavailable("gh: HTTP 403: API rate limit exceeded")`; exit 0 with state `DRAFT` or unparseable stdout → `Missing`; empty PATH → `Unavailable("gh: not installed")`; `gh auth login` in stderr → `Unavailable("gh: not logged in")`; a stub that sleeps 5 s with `timeout` of 300 ms → `Unavailable("gh: timed out")` and the call returns in under 2 s; other failures → `Unavailable` with `gh: <first non-empty stderr line>`, or `gh failed` when stderr is empty; `pr_info` still returns `None` for a failing `gh` and the cached answer on a second call (60 s timeout, `ANSWERS` memo cache intact)
- [x] T003 Implement `pub enum PrLookup` and `lookup_pr(repo, number, env, timeout, cancel)` in `crates/debaser/src/github/gh.rs` (plan.md "Interfaces" and Design Notes "Lookup"): the same `Cmd` as `ask_gh` with `Cmd::timeout(timeout)` and cancellation, classified from `ProcOutput` (code, stderr, `timed_out`) per T002; reimplement `pr_info`/`pr_info_with` on it with the 60 s timeout, the `ANSWERS` cache and the `Option<PrInfo>` contract unchanged (FR-009); make T002 pass and keep `cargo test --test integration status build` green
- [x] T004 Write inline unit tests in the new `crates/debaser/src/run/merged_state.rs` for `decide_skip` and `note_for` (plan.md Design Notes "Skip decision" and "Notes", exact wordings in contracts/cli.md): `contained` skips whatever the lookup; `Lookup::Answered` with `merge_commit_contained` skips and ignores `report_merged: false`; answered without `merge_commit_contained` does not skip even with `report_merged: true`; `Missing`, `Unavailable`, `Skipped` lookups skip iff `!pinned && report_merged`; a pinned PR (`Lookup::NotAsked`, `pinned: true`, `report_merged: true`) does not skip; a branch (`Lookup::NotAsked`) skips only by `contained`. `note_for`: `Unavailable("gh: not logged in")` with a fallen-back PR → exactly `note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged`; two `Missing` lookups → `note: PR state unavailable for acme/widget#12, acme/widget#15; using the last build report`; a `Missing` followed by an `Unavailable` → only the unavailable note; all answered, or no `upstream_pr` input, or only `Skipped`/`NotAsked` with nothing fallen back → `None`
- [x] T005 Implement `crates/debaser/src/run/merged_state.rs` (`Lookup`, `PatchInput`, `decide_skip`, `note_for`, plan.md "Interfaces") so T004 passes

## Phase 3: User Story 1 - Plain proposal agrees with the fetching one (P1) 🎯 MVP

**Goal**: On the same fetched state with `gh` answering, plain `move --propose` and `move --propose --fetch` skip the same patches (FR-001 to FR-004, FR-010, SC-001).

**Independent Test**: `cargo test --test integration propose_merged` for scenarios 1.1-1.5.

- [x] T006 [US1] Add integration tests in the new `crates/debaser/tests/integration/propose_merged.rs` (registered as `mod propose_merged;` in `tests/integration/main.rs`, fixtures per the `order.rs` propose pattern: `pull_request`, `configure`, a hand-written build report like order.rs:516-527 when needed) for scenarios 1.1 to 1.5. Squash-merge fixture: the PR, the upstream moving with the same files, and the seed repo's `rev-parse HEAD` as the squash commit passed to `stub_gh` as a MERGED answer with that merge commit; no build report. Assertions: 1.1 plain run after a `--fetch` run lists the PR under `skipped (in upstream already; they keep their place):`, exit 0, no `note: PR state` line on stdout; 1.2 `--fetch` then plain print the same skipped section and the same proposed-order lines (SC-001, FR-010); 1.3 a merge commit created after the last fetch (or a sha absent from the local repository) → the PR takes part and stderr contains `debaser: note: acme/widget#<n>: the PR is merged, but not into the fetched main; merging it`; 1.4 OPEN and CLOSED answers → not skipped unless contained; 1.5 a pinned PR is absent from `gh_calls` and is skipped only when upstream contains the pin
- [x] T007 [US1] In the plain path of `commits()` in `crates/debaser/src/run/propose.rs` (after the existing "no fetched commit" check, before today's skip loop at propose.rs:68-75): look up `upstream_pr` patches (unpinned `Source::Pr` with `repo.eq_ignore_ascii_case(&list.upstream.repo)`) once per distinct `(repo, number)` in list order via `lookup_pr(repo, number, &ctx.env, LOOKUP_TIMEOUT, None)` with `const LOOKUP_TIMEOUT: Duration = Duration::from_secs(15)`, stop asking after the first `Unavailable` (`Lookup::Skipped` for the rest, FR-007), compute `merge_commit_contained` with `is_ancestor(repo, merge_commit, upstream_tip)`, build the `PatchInput`s and set each patch's skip from `decide_skip`; emit the `notice` through `ctx.progress("note: <display>: the PR is merged, but not into the fetched <branch>; merging it")` under the `Fetcher::one` condition (MERGED on upstream, merge commit not in the last fetch, own commit not contained); leave the `--fetch` path (lines 78-103) untouched (FR-009); T006 passes and `cargo test --test integration order` stays green (its `no_gh` tests now print the fallback note first)

## Phase 4: User Story 2 - A sensible fallback when GitHub cannot be asked (P1)

**Goal**: `move --propose` never fails or hangs because of `gh`; it falls back to the newest build report plus containment and says so in one note line (FR-005 to FR-008, SC-002, SC-003).

**Independent Test**: `cargo test --test integration propose_merged` for scenarios 2.1-2.4 plus the move_cmd unit tests for note placement.

- [x] T008 [US2] Add integration tests in `crates/debaser/tests/integration/propose_merged.rs` for scenarios 2.1 to 2.4, each after a `--fetch` run that fetched the patches: 2.1 `GhMode::Missing` → exit 0, stdout starts with `note: PR states unavailable (gh: not installed); a PR squash-merged since the last build may be test-merged` and a PR the build report marks `skipped-merged` is skipped; 2.2 `GhMode::NotLoggedIn` with three upstream PRs → note with `gh: not logged in` and `gh_calls` has exactly one entry (SC-002, FR-007 stop-after-first-unavailable); 2.3 `stub_gh` answering two of three PRs (unknown key) → note `note: PR state unavailable for acme/widget#<n>; using the last build report` naming only the unanswered PR, answered PRs still decided by the merged rule; 2.4 only branch patches → `gh_calls` empty and no `note:` line on stdout (FR-008). In cases 2.1 to 2.3 the note line occurs exactly once, also with `--yes` applied
- [x] T009 [US2] Change `compute_proposal` in `crates/debaser/src/run/propose.rs` to return `Result<(Proposal, Vec<String>, Vec<String>)>` (proposal, names, notes; `note_for` on the plain path, always empty with `--fetch`); in `proposed()` of `crates/debaser/src/cli/commands/move_cmd.rs` build the shown lines as `[...notes, ...render(...)]` so the note leads stdout in every outcome; update the injected `compute` closures in move_cmd.rs's inline tests (around lines 205-265) to return an empty notes `Vec` and add an inline test with notes `["note: x"]` asserting the note is the first shown line for kept-order, already-best, off-terminal `run ... --yes`, declined and applied-`--yes` outcomes; T008 passes

## Phase 5: Polish & Cross-Cutting

- [x] T010 [P] Mention in `README.md` (ordering subsection near "`move --propose` test-merges the patches in memory") that without `--fetch`, `move --propose` asks `gh` for PR states and falls back to the last build report with a one-line note
- [x] T011 Run the quickstart automated section: `cargo test merged_state`, `cargo test lookup_pr`, and `cargo test --features debaser/slow-tests --test integration` once per module (`propose_merged`, `order`, `status`, `build`); `cargo clippy --all-targets` and `cargo fmt --check`; fix what appears. Then the final checkpoint with the full suite: `nice -n 15 cargo test-all`

## Dependencies

T001 → T006, T008. T002 → T003. T004 → T005. T003 + T005 → T007 → T009. US1 before US2 (T009 builds on T007). T010 parallel from T008 on; T011 last.

## Implementation Strategy

Foundational test doubles and pure modules first (T001-T005, isolated and unit-tested), then the propose wiring (US1), then the note plumbing (US2), then docs and the full suite. SC-004 is validated manually per quickstart.md; no perf harness is added.

## Coverage

| Requirement | Tasks |
|---|---|
| FR-001 lookup every unpinned upstream PR once | T002, T003, T006, T007 |
| FR-002 merged rule, report mark ignored for answered PRs | T004, T005, T006, T007 |
| FR-003 containment | T004, T005, T006 |
| FR-004 pinned PRs not looked up | T004, T006 (1.5), T007 |
| FR-005 fallback, never fail | T004, T005, T008 (2.1) |
| FR-006 one note, two wordings | T004, T005, T008, T009 |
| FR-007 15 s limit, unavailable stops lookups | T002, T003, T007, T008 (2.2) |
| FR-008 no PR, no gh call, no note | T004, T008 (2.4) |
| FR-009 other commands unchanged | T003, T007, T011 |
| FR-010 both paths agree | T006 (1.2) |
| SC-001 | T006 |
| SC-002 | T008 |
| SC-003 | T002 |
| SC-004 | quickstart.md "Manual validation" step 1 |
