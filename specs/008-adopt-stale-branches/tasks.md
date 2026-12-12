---

description: "Task list for taking origin's copy of stale own branches"
---

# Tasks: Adopt stale own branches from origin

**Input**: Design documents from `specs/008-adopt-stale-branches/`

**Prerequisites**: plan.md, spec.md, research.md (R1 to R17), data-model.md, contracts/ (cli.md, json.md), quickstart.md

**Tests**: Requested. Every user story names an independent test and acceptance scenarios, and the project works test-first. Unit tests sit beside the code (`#[cfg(test)] mod tests`), integration tests go in `crates/debaser/tests/integration/origin_copy.rs` (research R16). Write each test task before the code it covers and see it fail.

**Organization**: Tasks are grouped by user story. Paths are relative to the repository root; source lives in `crates/debaser/src/`, tests in `crates/debaser/tests/`.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: Which user story this task belongs to (US1 to US3)

## Rule for every task

Copied from plan.md "Global Constraints"; every task inherits them.

- FR-001: "A merge commit never counts as having an equivalent."
- FR-003: "debaser MUST NOT move a branch that is checked out in a worktree with uncommitted changes to tracked files, or with an untracked file at a path that `origin/<branch>`'s commit tracks"
- FR-006: "The merge phase's patch fetch never moves a branch ... so a build that fails while fetching moves nothing. A branch is moved at most once per run, including across `continue`."
- FR-010: "These are the only additions: every other field and value, and every exit code, MUST stay as they are."
- FR-010a: "User-visible text, flags and JSON ... MUST NOT use the word "adopt"". Every text says "older copy" and "take origin's copy".
- SC-002: "a branch with at least one local-only commit is never moved, in every recorded test."
- SC-005: "Every parity scenario without an own-branch divergence keeps its recorded output byte for byte."

Output goes through `ctx.progress` and returned lines only (`cargo xtask lint`). Moves happen only in `build()` (via `before_build`) and `rebase_command()`, before the run's first `save`; `proceed`, `rebase_loop` and `resume_rebase` never move (research R7).

## Checks

Every cargo command sets its own target directory; never share it with another session. Per-task checks use the fast tier plus the targeted integration module, not the full suite.

- **Fast check**: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo test`
- **Module check**: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration origin_copy::`
- **Carried modules** (story checkpoints only), one command each:
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration build::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration rebase::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration status::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test parity`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test git_process_count`

## Review Focus

Failure modes the spec implies but does not list, each pinned by a test in the owning task:

- The worktree changes between `hold` (planning) and `take` (the move): `take` checks again and refuses (T017, T022).
- Origin cannot be fetched with rebasing off: nothing is compared or moved, the local branch is merged (T015, FR-001).
- A move that fails with rebasing off: the note names git's error and origin's commit is merged (T015, FR-005a).
- The commit comparison fails: counted as a divergence, never as an older copy (T010, T037).
- A pinned own branch whose local copy is older: no `older` mark, no note, merged at its pin (T014, T026).
- A PR opened from a diverged own branch: still merges the PR's head (T035, T027).
- Many paths added upstream: `untracked_among` answers them all, across argument chunks (T007).

## Interfaces

Names and types that cross task boundaries; the owning task is in parentheses. A task that uses one of them uses it as written here.

```text
git/cherry.rs (T009)
  pub struct LocalCommit { pub sha: String, pub subject: String, pub equivalent: bool }
  pub fn local_commits(cwd: &Path, origin: &str, local: &str) -> Result<Vec<LocalCommit>, String>
      // commits of <origin>...<local>, right side, newest first; Err: git's first error line

git/refs.rs (T005)
  pub fn replaced_local(b: &str) -> String                       // "refs/debaser/replaced_local/<b>"
  pub fn try_update_refs(cwd: &Path, updates: &[RefUpdate], message: &str) -> Result<(), String>
      // one update-ref --stdin transaction with reflog message `message`; Err: git's first error line

git/rebase.rs (T006)
  pub fn bisecting_branch(cwd: &Path) -> Option<String>           // the branch BISECT_START names

git/worktree.rs (T007)
  pub fn added_paths(cwd: &Path, from: &str, to: &str) -> Result<Vec<String>, String>
  pub fn untracked_among(worktree: &Path, paths: &[String]) -> Result<Vec<String>, String>

core/runstate.rs (T003)
  pub struct Replaced { pub local: String, pub origin: String, pub worktree: Option<String> }
  pub struct Divergence { pub local_only: Vec<String>, pub more: usize,
                          pub error: Option<String>, pub worktree: Option<String> }
  RebaseTarget.replaced: Option<Replaced>
  RebaseResult.replaced: Option<Replaced>; RebaseResult.stale: Option<bool>;
  RebaseResult.divergence: Option<Divergence>
  PlannedPatch.older: Option<String>; PlannedPatch.replaced: Option<Replaced>

plugins/sources/mod.rs (T004)
  FetchedPatch.older: Option<String>

rebase/origin_copy.rs
  pub enum Comparison { Older, Diverged(Divergence) }                               (T010)
  pub fn compare(repo: &Path, origin: &str, local: &str) -> Comparison              (T010)
  pub enum Hold { Free { worktree: Option<String> }, Uncommitted(String),
                  Untracked(String, Vec<String>), Rebasing(String), Bisecting(String),
                  Unreadable(String, String) }                                      (T021)
  pub fn hold(snap: &RepoSnapshot, repo: &Path, branch: &str, local: &str, origin: &str) -> Hold  (T021)
  pub fn take(ctx: &Context, branch: &str, r: &Replaced) -> Result<(), String>      (T022)
  pub fn take_selected(ctx: &Context, sel: &mut Selection)                          (T025)
  pub fn take_planned(ctx: &Context, run: &mut RunState) -> Result<()>              (T028)
  texts (T021), each returning String: progress_line(branch, &Replaced), move_line(branch, &Replaced),
      undo_command(branch, &Replaced), held_reason(branch, &Hold),
      failed_reason(branch, error), live_detail(&Replaced),
      hold_why(branch, &Hold)              // "<why>; <fix> to take origin's copy"
      unmoved_note(branch, why: Option<&str>)
          // "local branch is an older copy of origin/<branch>; using origin/<branch>",
          // with `why` followed by " without moving the local branch: <why>"
  texts (T039): divergence_block(branch, origin, &Divergence) -> Vec<String>,
      take_command(branch, origin, worktree: Option<&str>), keep_command(branch, origin)
```

`Context` is `crate::core::context::Context`; `RepoSnapshot` is the snapshot `ctx.snapshot()?.fresh()` returns; `Selection` is `crate::rebase::select::Selection`.

---

## Phase 1: Setup

- [X] T001 Create `crates/debaser/src/git/cherry.rs` (module doc: FR-001, research R2) and register `pub mod cherry;` in `crates/debaser/src/git/mod.rs`; create `crates/debaser/src/rebase/origin_copy.rs` (module doc: compare, hold, take, take_selected, take_planned and every text about older copies and divergences; FR-001 to FR-008, research R1, R4 to R6, R10, R11) and register `pub mod origin_copy;` in `crates/debaser/src/rebase/mod.rs`. Run the fast check.
- [X] T002 [P] Prepare the test world: create `crates/debaser/tests/integration/origin_copy.rs` with a module doc and add `mod origin_copy;` to `crates/debaser/tests/integration/main.rs`; move the private `checked_out(w, name) -> PathBuf` from `crates/debaser/tests/integration/rebase.rs:143` to `crates/debaser/tests/integration/common.rs` as `pub fn`, together with the private helpers it and the own-PR setup need: `fresh` with its `FRESH` counter (`rebase.rs:18-28`; one counter only, or two modules could hand out the same directory), `text` (`rebase.rs:34`) and `pr_from` (`rebase.rs:112`) (keep `rebase.rs` using them through `common::*`); add to `common.rs`: `other_machine_rebases(w, branch) -> String` (in `w.seed`: fetch `<branch>` from `fork(w)`, detach at `FETCH_HEAD`, `git rebase -q` onto the seed's `main` (upstream's tip), push `HEAD:refs/heads/<branch>` to `fork(w)` with `-f`, switch back to `main`, return the pushed commit; modeled on `crates/debaser/tests/integration/rebase.rs:663-669`; upstream must have moved since the branch was made, or the rebase is a no-op and nothing diverges), `other_machine_commits(w, branch, files, message) -> String` (the same, but one new commit instead of the rebase), and `replaced_local(w, branch) -> Option<String>` (`try_git rev-parse --verify -q refs/debaser/replaced_local/<branch>` in `w.clone`). Run the fast check and the module check.

---

## Phase 2: Foundational (blocks every user story)

- [X] T003 [P] Run state in `crates/debaser/src/core/runstate.rs`: add `Replaced { local, origin, worktree: Option<String> }` and `Divergence { local_only: Vec<String>, more: usize, error: Option<String>, worktree: Option<String> }` (data-model.md: `local_only` "up to five local-only commits, `<short7> <subject>`, newest first"; `error` "git's first error line; `local_only` is then empty"; `worktree` "the worktree that has the branch checked out, for the "take origin's copy" command"); add `RebaseTarget.replaced`, `RebaseResult.replaced`, `RebaseResult.stale: Option<bool>` (styled like `diverged`), `RebaseResult.divergence`, `PlannedPatch.older: Option<String>`, `PlannedPatch.replaced`, every one `#[serde(default, skip_serializing_if = "Option::is_none")]` with a `///` doc; keep `Divergence` apart from `RebaseResult.worktree` (status reads that as "in worktree"); add `replaced: None` / `stale: None` / `divergence: None` / `older: None` to every struct literal in the crate; unit tests first: a `run.json` without the new keys loads, one with them round-trips with snake_case keys (`replaced`, `local`, `origin`, `worktree`, `stale`, `divergence`, `local_only`, `more`, `error`, `older`), and a value without them serializes byte for byte as before
- [X] T004 Add `FetchedPatch.older: Option<String>` (doc: "the local branch is an older copy of the copy fetched; holds the local commit") to `crates/debaser/src/plugins/sources/mod.rs`, and `older: None` in every `FetchedPatch` literal: `crates/debaser/src/plugins/sources/branch.rs` (three), `crates/debaser/src/plugins/sources/pr.rs:90`, `crates/debaser/src/plugins/sources/fork_branch.rs:244` and the pinned fallback in `crates/debaser/src/run/fetch.rs:200` (after T003, which also edits `run/fetch.rs`)
- [X] T005 [P] Refs in `crates/debaser/src/git/refs.rs`, test first: `replaced_local(b)` returning `refs/debaser/replaced_local/<b>` (underscore namespace, research R6) next to `rebase_backup` and `fork`; `try_update_refs(cwd, updates, message) -> Result<(), String>` running `update-ref -m <message> --stdin` with the existing `script()`, returning git's first stderr line on failure (`update_refs` at `refs.rs:91-98` stays as it is); unit tests: the ref name, a transaction that sets two refs and writes the reflog message, `Old::Is` refusing when the ref moved, a `refs/heads/<b>.lock` file making it return an error that names the lock
- [X] T006 [P] `bisecting_branch(cwd) -> Option<String>` in `crates/debaser/src/git/rebase.rs` next to `rebasing_branch` (`rebase.rs:115-126`, which already reads both `rebase-merge/head-name` and `rebase-apply/head-name`): read `BISECT_START` through `git_path`, return its trimmed content (the short branch name) or `None` when absent or holding a commit id; unit tests first with `crate::git::git::tests::Repo`: no bisect, `git bisect start` on a branch, a bisect started from a detached HEAD
- [X] T007 [P] Worktree helpers in `crates/debaser/src/git/worktree.rs`, test first: `added_paths(cwd, from, to)` (`git diff --name-only --no-renames --diff-filter=A -z <from> <to>`) and `untracked_among(worktree, paths)` (`git --literal-pathspecs ls-files --others -z -- <path>...` run in `worktree`, the paths passed as arguments after `--` in chunks of at most 64 KiB of path text per call, so a long list stays under the OS argument limit; `ls-files` has no `--pathspec-from-file`, research R5; no `--exclude-standard`, so ignored files count; an empty `paths` returns an empty list without running git); unit tests: added versus modified and renamed paths, an untracked file and an ignored file at an added path are both listed, a file elsewhere is not, a path with spaces and glob characters is taken literally, a list longer than one chunk is answered in full
- [X] T008 [P] Write failing unit tests for `local_commits` in `crates/debaser/src/git/cherry.rs` with `crate::git::git::tests::Repo`: commits rebased onto a newer base are `equivalent`; a local merge commit and the side commit it brought in are not (FR-001); a commit reworded on origin's side is not; a commit whose conflict was resolved differently is not; two local commits squashed into one on origin's side are not; a local commit with no counterpart is not; upstream commits the local branch has and origin's copy lacks are listed too (the symmetric difference, research R2); newest first; `subject` is the first message line; an unknown commit returns `Err` with git's first error line
- [X] T009 Implement `local_commits(cwd, origin, local)` in `crates/debaser/src/git/cherry.rs` per research R2: (1) `git log --right-only --cherry-mark --format=%m%x1f%H%x1f%B%x00 <origin>...<local>`, `=` meaning an equivalent patch exists, `>` none; (2) only when every mark is `=`, `git log --left-only --cherry-mark --format=%m%x1f%B%x00 <origin>...<local>`, keeping the full messages of origin's `=` commits; a local `=` commit whose full message is not among them gets `equivalent: false`. Makes T008 pass (depends on T008)
- [X] T010 `Comparison` and `compare(repo, origin, local)` in `crates/debaser/src/rebase/origin_copy.rs`, unit tests first (with `Repo`): every local commit equivalent gives `Older`; otherwise `Diverged(Divergence)` with up to five local-only commits as `<short7> <subject>` newest first and `more` the count of the others; a git failure gives `Diverged` with `error` set and `local_only` empty (never `Older`, SC-002); `worktree` is left `None` for the caller to fill (depends on T003, T009)

**Checkpoint**: the fast check passes; no behavior changed yet; the module check still runs (empty module).

---

## Phase 3: User Story 1 - An older copy of a branch is replaced by origin's (Priority: P1) 🎯 MVP

**Goal**: an own branch whose every local commit has an equivalent on origin is moved to origin's commit (keep-ref, one report line with the undo command) and the run continues with origin's commit; a branch held by a worktree is not moved and the build merges origin's commit.

**Independent Test**: in the test world, rebase and force-push an own branch from the seed clone (`other_machine_rebases`), then build in the clone; the build moves the local branch to the pushed commit, reports it, and merges the pushed version.

### Tests for User Story 1 (write first, see them fail)

- [X] T011 [US1] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` for a build (AS1, SC-001, FR-002, FR-004, FR-005, FR-010): two own branches made older copies with `other_machine_rebases`, not checked out: `build` prints `debaser: taking origin's copy of <b> (<old7> to <new7>)` for each, after the fetch lines and before the first `rebasing <b> onto upstream` line; the summary has `  took origin's copy of <b> (<old7> to <new7>); undo: git branch -f <b> <old full id>` right before the branch's own rebase line, also when the branch is `current`; no `diverged` anywhere; `git rev-parse <b>` equals `ls_remote` of the fork; `replaced_local(w, b)` is the old commit; `result.json` and `build --json` carry `"replacedLocal": "<old>"` right after `rebase` and before `merges` on each moved entry (contracts/json.md), and an own PR opened from a moved branch carries it too (set up as `rebase::a_branch_named_by_two_patches_is_rebased_once_and_both_merge_its_new_tip` does: `own_pull_request` deletes the local branch, so recreate it from `origin/<b>` before the other machine rebases, and stub gh with `pr_from`); the merged commits are origin's (or its rebased tip); `report.md` has the move lines under "Rebased branches" before the branch's line; exit code 0
- [X] T012 [US1] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` for a rebase run: `rebase` moves one older copy already on upstream (`current`) and one behind upstream, which is then rebased; the rebase's undo goes back to origin's commit and the move's undo to the old local commit; `rebase --json` lists, before any retired patches, one entry per moved patch shaped `{"source", "display", "state": "not-merged", "rebase", "replacedLocal", "acceptance": "none"}` exactly as contracts/json.md; a rebase run that moves nothing still prints `"patches": []`
- [X] T013 [US1] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` for worktrees (AS2, AS3, FR-003, edge cases): a clean worktree (`checked_out`) moves with the branch (`git -C <wt> status --short` empty, its HEAD is origin's commit), the progress line reads `taking origin's copy of <b> in <wt> (...)` and the undo `git -C <wt> reset --keep <old>`; with upstream moved again after the other machine's rebase (so origin's copy is behind upstream; otherwise the moved branch is `current`), afterwards without `--in-worktree` the rebase line is today's "checked out in" note, and with `rebase --in-worktree` it is rebased there; the main checkout with the branch checked out and clean is moved too; never moved, with `<b>: skipped: the local branch is an older copy of origin/<b>, but <why>; <fix> to take origin's copy` and the build's `merged <b>` line showing origin's commit, branch and keep-ref unchanged: a worktree with an uncommitted change to a tracked file (`<wt> has uncommitted changes`, `commit or set them aside`); an untracked file at a path origin's commit adds (a file upstream added, which origin's rebased copy tracks) (`<wt> has untracked files that origin/<b> tracks: <f1>`, `move them away`); the same path as an ignored file; a worktree in the middle of rebasing the branch (stopped at a conflict, detached) (`<wt> is rebasing it`, `finish or abort that rebase`); a worktree bisecting it (`<wt> is bisecting it`, `end that bisect with git bisect reset`)
- [X] T014 [US1] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` for undo and safety (AS4, SC-004, FR-005, FR-005a, edge cases): running each printed undo command puts the branch back on its old commit; `debaser rollback` after the build leaves the moved branch where the build moved it; a second move of the same branch replaces the keep-ref; a `refs/heads/<b>.lock` file makes the move fail: `<b>: skipped: the local branch is an older copy of origin/<b>, but taking origin's copy failed: <git's first error line>`, the build goes on, merges origin's commit and exits as it would without the older copy; a pinned older copy is never moved, is merged at its pin, and gets no older-copy note; with a publish target `{"remote": "origin", "branch": "<b>"}` (set with `set_publish(w, Some("origin"), "<b>")`, `common.rs:750`) the published own branch is never moved; an older copy whose patch the rebase phase does not look at (for example skipped because upstream contains it) keeps origin's commit with the note `<b>: local branch is an older copy of origin/<b>; using origin/<b>` (research R9)
- [X] T015 [US1] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` for rebasing off (AS5, FR-001, FR-006): `build --rebase off` prints the progress line after the patch fetches and before `resetting <integration branch> to ...`, the summary's move line right after its first line, the move line under "Notes" in `report.md`, and `replacedLocal` on an entry without a `rebase` key; a held older copy gives `note: <b>: local branch is an older copy of origin/<b>; using origin/<b> without moving the local branch: <why>; <fix> to take origin's copy` and merges origin's commit; a `refs/heads/<b>.lock` file gives `note: <b>: local branch is an older copy of origin/<b>; using origin/<b> without moving the local branch: taking origin's copy failed: <git's first error line>` and merges origin's commit (FR-005a); a build whose other patch fails to fetch (`no-such-branch`) exits 1 before resetting and moves nothing (`git rev-parse <b>` unchanged, no keep-ref); with origin unreachable (`git remote set-url origin` to a missing path), `build --rebase off` merges the local branch with today's `could not fetch origin/<b>; using the local branch` note and moves nothing (FR-001: no comparison without a fetched copy)
- [X] T016 [US1] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` for once per run and the live view (FR-006, research R7, R14): a `rebase` run that moves branch A and stops at branch B's conflict: `continue` neither moves again nor prints A's move line twice; `rollback` of that stopped rebase run prints the move line of a moved branch whose rebase had not finished; a build that moves a branch and stops at a failing step prints the move line once after `continue`; with `With::live()` (as `crates/debaser/tests/integration/live.rs` does) the rebase stage's rows read `<b>  current: took origin's copy (<old7> to <new7>)` and `rebased: took origin's copy (...)`, and with `--rebase off` the fetch stage's row reads `fetched: took origin's copy (...)`; `continue` replays these rows
- [X] T017 [P] [US1] Failing unit tests in `crates/debaser/src/rebase/origin_copy.rs`: texts exactly as contracts/cli.md (`progress_line` both forms, `move_line` both forms with the full old id in the undo, `undo_command` quoted with `rebase::push::word` for `it's` and `/tmp/my tree`, `held_reason` for each `Hold` with the why/fix texts of data-model.md including three file names then ` and <n> more`, `failed_reason`, `live_detail` as `took origin's copy (<old7> to <new7>)`, `hold_why` and `unmoved_note` with and without a `why`, matching the rebasing-off notes of contracts/cli.md); `hold` against real repositories (`Repo`): `Free { worktree: None }`, `Free { worktree: Some }` for a clean worktree, `Uncommitted`, `Untracked` (an ignored file too), `Rebasing`, `Bisecting`, `Unreadable` for a worktree whose directory was removed; `take` against real repositories: a branch not checked out moves with the keep-ref set in one transaction, the compare-and-swap refuses when the branch moved after planning, a branch checked out in a clean worktree moves with its files, a worktree that gained an uncommitted change to a tracked file after `hold` said `Free` is refused (branch, files and keep-ref unchanged; `reset --keep` alone would keep the change and move, FR-003), a refused `reset --keep` puts the keep-ref back to its previous value or deletes it
- [X] T018 [P] [US1] Failing unit tests in `crates/debaser/src/rebase/push.rs` for `lines()` and `attention()`: a result with `replaced` gets the move line right before its own line, also a `current` result whose own line `lines()` leaves out; `attention()` includes the move lines; results without `replaced` give exactly today's lines
- [X] T019 [P] [US1] Failing unit tests in `crates/debaser/src/report/report.rs`: `result()` puts `replacedLocal` right after `rebase`, or after `state`/`pr`/`link` when the entry has no `rebase`, always before `merges`; a rebase run lists one entry per moved patch before the retired ones, shaped as contracts/json.md; nothing changes without `replaced`; `report_text` puts move lines under "Rebased branches" before the branch's line, and with rebasing off under "Notes"
- [X] T020 [P] [US1] Failing unit tests in `crates/debaser/src/live/state.rs` (`rebase_item` gives a result with `replaced` the detail `took origin's copy (<old7> to <new7>)`, followed by `; <reason>` when there is one; `from_run` replays the fetch-stage row `fetched` with that detail from `PlannedPatch.replaced`) and in `crates/debaser/src/live/render.rs` (`outcome()` prints a detail after `rebased`)

### Implementation for User Story 1

- [X] T021 [US1] `Hold`, `hold()` and the US1 texts in `crates/debaser/src/rebase/origin_copy.rs` (research R5, data-model.md "Hold"): `hold` finds the worktree that has the branch checked out (`snap.checked_out_in`, `git/query.rs:374`) and the detached worktrees of `snap.worktrees()`; held when (a) `git::git::modified_files` (no optional locks) lists a change: `Uncommitted`; (b) `untracked_among(wt, added_paths(repo, local, origin))` is not empty: `Untracked`; (c) a detached worktree's `rebasing_branch` or `bisecting_branch` names the branch: `Rebasing` / `Bisecting`; (d) the directory is gone or git fails: `Unreadable`; else `Free`. Why/fix texts verbatim: `<path> has uncommitted changes` / `commit or set them aside`; `<path> has untracked files that origin/<branch> tracks: <f1>, <f2>, <f3>` and ` and <n> more` past three / `move them away`; `<path> is rebasing it` / `finish or abort that rebase`; `<path> is bisecting it` / `end that bisect with git bisect reset`; `cannot read <path>: <error>` / `fix or remove that worktree`. `hold_why`: `<why>; <fix> to take origin's copy`; `held_reason`: `the local branch is an older copy of origin/<branch>, but ` followed by `hold_why`; `unmoved_note` as in the Interfaces block (the notes of T027 and T028); `failed_reason`: `the local branch is an older copy of origin/<branch>, but taking origin's copy failed: <error>`; `progress_line`, `move_line`, `undo_command`, `live_detail` as contracts/cli.md, commands quoted with `rebase::push::word` (`push.rs:205-212`). Makes the text and `hold` tests of T017 pass
- [X] T022 [US1] `take(ctx, branch, r)` in `crates/debaser/src/rebase/origin_copy.rs` (research R5, R6): print `progress_line` through `ctx.progress`; not checked out: a fresh `git::worktree::checked_out_in(repo, branch)` (`worktree.rs:79`) must still find no worktree, then one `try_update_refs` transaction with reflog message `debaser: took origin's copy of <branch>`: `refs/debaser/replaced_local/<branch>` set to `r.local` (`Old::Any`) and `refs/heads/<branch>` set to `r.origin` with `Old::Is(r.local)`; checked out: check the worktree still has the branch checked out at `r.local` (as `in_own_worktree` does, `rebase.rs:177-185`) and that `git::git::modified_files` still lists nothing (the user may have edited it since `hold`, and `reset --keep` keeps such changes instead of refusing, FR-003), set the keep-ref (remembering its previous value), then `git -C <wt> reset --keep --quiet <origin>`; when the reset fails put the keep-ref back (or delete it with `ZERO`); return git's first error line on any failure. Makes the `take` tests of T017 pass
- [X] T023 [US1] Plan the move in `crates/debaser/src/rebase/select.rs` `assess` (the diverged case at `select.rs:327-337`, research R3, R4): call `origin_copy::compare(e.repo, <lease>, <local>)`; `Diverged` stays as today; `Older`: `hold(e.snap, ...)`; held gives a `Skipped` result with `from` = origin's commit, `stale: Some(true)` and `held_reason` as its reason; free sets `Replaced { local, origin: <lease>, worktree }` and continues the decision as for a branch at origin's commit (the `local` used for `rebasable_there` at `select.rs:374` and for `RebaseTarget.local` at `select.rs:365` is origin's commit), so the branch ends `current` (`select.rs:354-359`), a target, or "checked out in" (`select.rs:370-394`); every target and result built from there carries `replaced`. `select` stays read only: no ref is written (status calls it)
- [X] T024 [US1] Carry `replaced` from the target into the result in `result_of` (`crates/debaser/src/rebase/rebase.rs:101-123`), and check every other `RebaseResult` built from a `RebaseTarget` in `crates/debaser/src/rebase/rebase.rs` keeps it
- [X] T025 [US1] `take_selected(ctx, sel)` in `crates/debaser/src/rebase/origin_copy.rs`: for each target and result with `replaced`, `take`; a failed target leaves `sel.targets` and becomes a `Skipped` result with `from` = origin's commit, `stale: Some(true)`, `replaced: None` and `failed_reason`; a failed result is turned into the same in place. Wire it in `crates/debaser/src/run/rebase_phase.rs`: in `before_build` right after `select` (`rebase_phase.rs:96-111`) and before `run.rebased` is set and the `rebase_item` signals; in `rebase_command` right after its `select` (`rebase_phase.rs:312-327`) and before `save` (`:335`), moving the rebase stage's start (now `:336`) up to just before the moves so their progress lines belong to that stage (a run without a move sends the same events in the same order)
- [X] T026 [US1] Fetch picks origin's commit for an older copy: in `fetched()` of `crates/debaser/src/plugins/sources/branch.rs` (the diverged case at `branch.rs:138-142`), call `origin_copy::compare` with the fetched copy; `Older` returns origin's commit and ref as the "behind" case does (`branch.rs:125-134`), sets `older: Some(<local>)` and adds no note; `Diverged` stays as today; when the origin fetch failed (`branch.rs:99`) nothing is compared; the fetch never moves a branch (FR-006). In `finish()` of `crates/debaser/src/run/fetch.rs` (`fetch.rs:186-297`) copy `FetchedPatch.older` into `PlannedPatch.older`, except for a pinned patch (it merges its pin, so it is never an older copy to move or to note)
- [X] T027 [US1] Plan updates in `before_build` of `crates/debaser/src/run/rebase_phase.rs` (research R9): extend `moved_tip` (`rebase_phase.rs:151-175`): a result with `replaced` gives `to` when rebased or pending, else `from`; a result with `stale` gives `from` (origin's commit); every unpinned plan entry naming the branch gets that commit, `ref` = `refs/heads/<branch>` for a moved one, and `replaced` copied from the result; a result with `diverged` gives `from` (the local commit, `ref` = `refs/heads/<branch>`) only to a plan entry with `older` (the fetch took origin's copy, the rebase phase then found local-only commits); every other entry of a diverged branch, a PR's above all, keeps the fetch's choice as today (FR-007, FR-010); a plan entry with `older` that the rebase phase did not look at keeps origin's commit and gets the note event `unmoved_note(<branch>, None)`
- [X] T028 [US1] Rebasing off (research R8): `take_planned(ctx, run)` in `crates/debaser/src/rebase/origin_copy.rs`, called first in `before_build`'s `Off` branch (`crates/debaser/src/run/rebase_phase.rs:83-85`), which runs after `fetch_phase` returned `Ok` and before `save` and the reset (`crates/debaser/src/run/build.rs:121-129`); a plan without an `older` entry returns at once (no snapshot, no `published_own_branch`, no git process): for each plan entry with `older`, a `Branch` source, no pin, no `skip`, and not `publish::target::published_own_branch` (as `select.rs:151`), run `hold` on `ctx.snapshot()?.fresh()` and `take` with `Replaced { local: older, origin: <entry commit>, worktree }`; on success set `PlannedPatch.replaced` and signal `Item { stage: Fetch, id: <patch>, state: Done, outcome: "fetched", detail: live_detail }`; held or failed adds the note event `unmoved_note(<branch>, Some(hold_why(..)))` (or with `taking origin's copy failed: <error>` as the `why`), printed as `note: <patch>: local branch is an older copy of origin/<branch>; using origin/<branch> without moving the local branch: <why>; <fix> to take origin's copy`, and the entry keeps origin's commit; an `older` entry that is not looked at gets `unmoved_note(<branch>, None)` as in T027
- [X] T029 [P] [US1] Plain rebase lines in `crates/debaser/src/rebase/push.rs`: `lines()` (`push.rs:150-202`) emits `move_line` right before a result's own line whenever it has `replaced`, also for a `current` result it otherwise leaves out; `attention()` (`push.rs:95`) adds the move lines (the live row has no room for the undo command). Makes T018 pass
- [X] T030 [P] [US1] Rebasing-off summary in `crates/debaser/src/run/finish.rs`: `summary()` (`finish.rs:343`) and `attention()` (`finish.rs:329`) add the move lines of plan entries with `replaced` where the rebase lines would be, right after the summary's first line, indented two spaces as the other rebase lines
- [X] T031 [P] [US1] Reports in `crates/debaser/src/report/report.rs`: `result()` (`report.rs:694-816`) inserts `"replacedLocal"` from `PlannedPatch.replaced` per contracts/json.md; for a rebase run (no plan, `report.rs:766-773`) add, before the retired patches, one entry per result with `replaced`: `source` from the patch list, `display`, `state: "not-merged"`, `rebase`, `replacedLocal`, `acceptance: "none"`; `report_text` (`report.rs:377`) prints move lines under "Rebased branches" (from the results) and, with rebasing off, under "Notes". `result.json`, `build --json` and `rebase --json` print the same document. Makes T019 pass
- [X] T032 [US1] `rollback_rebase` in `crates/debaser/src/run/rebase_phase.rs` (`rebase_phase.rs:606-645`): print the move lines of the targets with `replaced` that are not yet recorded in `run.rebased` (the stopped one and those after it), since no other output names them
- [X] T033 [P] [US1] Live view: `rebase_item` in `crates/debaser/src/live/state.rs` (`state.rs:713-730`) gives a result with `replaced` the detail `live_detail` plus `; <reason>` when there is one; `from_run` (`state.rs:826`) replays the fetch-stage row from `PlannedPatch.replaced` (`item_of` creates the row when the one-job fetch sent none, `state.rs:412`); `outcome()` in `crates/debaser/src/live/render.rs` (`render.rs:666-698`) prints a detail after `rebased`. Makes T020 pass
- [X] T034 [US1] Story check: run the fast check, the module check (T011 to T016 pass), and the carried modules `build::`, `rebase::`, `--test parity` (no recording changed, SC-005) and `--test git_process_count` (unchanged count for a branch that has not diverged); fix what fails

**Checkpoint**: User Story 1 works on its own: older copies are moved and reported, held ones are merged at origin's commit, a real divergence behaves as before.

---

## Phase 4: User Story 2 - A real divergence says what to do (Priority: P2)

**Goal**: a branch with local-only commits stays left alone, and the rebase note and the merge warning name the local-only commits and two copyable commands.

**Independent Test**: commit a new change to an own branch locally and push a different change to origin from the seed clone (`other_machine_commits`); the run leaves the branch alone and the note lists the local-only commit and the two commands.

### Tests for User Story 2 (write first, see them fail)

- [X] T035 [US2] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` (AS1 to AS3, FR-007, FR-008, SC-002, edge cases): a local commit plus `other_machine_commits`: `rebase` prints `  <b>: skipped: the local branch and origin/<b> have diverged`, then `    local only: <short7> <subject>`, `    take origin's copy (drops the local-only commits): git branch -f <b> <origin id>` and `    keep the local commits (replaces origin's): git push --force-with-lease=refs/heads/<b>:<origin id> origin <b>:refs/heads/<b>`; the branch does not move and no keep-ref exists; `build` prints `  warning: <b>: local branch and origin/<b> have diverged; using the local branch` with the same block and merges the local commit, so a build with rebasing on shows the block twice; with the branch checked out in a worktree the take command is `git -C <wt> reset --keep <origin id>`; seven local-only commits give five lines newest first then `and 2 more local-only commits`, six give `and 1 more local-only commit`; a local merge commit, a commit reworded on the other machine, and a conflict resolved differently there each leave the branch alone and listed (never moved); an own PR opened from a diverged branch still merges the PR's head, as today (T027); `report.md` prints the block indented two spaces under the branch's `- ` item under "Rebased branches", and under "Notes" for the warning; the carried tests in `crates/debaser/tests/integration/build.rs` and `crates/debaser/tests/integration/rebase.rs` that cover divergence still pass unchanged
- [X] T036 [US2] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` for SC-003 and the card: running the printed `keep the local commits` command, then `build`, shows no divergence lines and handles the branch like any own branch; diverging again and running the printed `take origin's copy` command, then `build`, shows no divergence lines and the local-only commit is gone from the branch; a live `rebase` run's card summary (`With::live()`) lists the block
- [X] T037 [P] [US2] Failing unit tests in `crates/debaser/src/rebase/origin_copy.rs` for `divergence_block`, `take_command` and `keep_command`: one, five, six (singular `and 1 more local-only commit`) and eight (`and 3 more local-only commits`) commits; the error variant `cannot list the local-only commits: <error>` in place of the `local only:` lines, both commands still following; the worktree variant; `it's` checked out at `/tmp/my tree` giving `git -C '/tmp/my tree' reset --keep <origin>` and `git push --force-with-lease='refs/heads/it'\''s:<origin>' origin 'it'\''s:refs/heads/it'\''s'` exactly as contracts/cli.md
- [X] T038 [P] [US2] Failing unit tests for the block in plain output: `lines()` in `crates/debaser/src/rebase/push.rs` puts the block after a diverged result's line, each entry starting with two spaces; the note and warning printers in `crates/debaser/src/run/finish.rs` print the first line as today and each further line of a `\n`-joined detail indented under it; `report_text` in `crates/debaser/src/report/report.rs` prints entries that start with a space as they are instead of as a new `- ` item

### Implementation for User Story 2

- [X] T039 [US2] `divergence_block(branch, origin, d)`, `take_command(branch, origin, worktree)` and `keep_command(branch, origin)` in `crates/debaser/src/rebase/origin_copy.rs` (research R10): `local only: <short7> <subject>` lines (at most five), `and <n> more local-only commit[s]`, or `cannot list the local-only commits: <error>`; then `take origin's copy (drops the local-only commits): <take_command>` and `keep the local commits (replaces origin's): <keep_command>`; `take_command` is `git -C <worktree> reset --keep <origin>` when checked out, `git branch -f <branch> <origin>` otherwise; `keep_command` is `git push --force-with-lease=refs/heads/<branch>:<origin> origin <branch>:refs/heads/<branch>`; quote each word with `rebase::push::word` as `push_command` (`push.rs:215-225`) does; `<origin>` is always the commit id, never `origin/<branch>`. Makes T037 pass
- [X] T040 [US2] Record the divergence in `assess` of `crates/debaser/src/rebase/select.rs` (`select.rs:327-337`): from `Comparison::Diverged(d)` set `RebaseResult.divergence` with `worktree` = the path of `e.snap.checked_out_in(<branch>)`; keep today's reason `the local branch and origin/<branch> have diverged` and `diverged: Some(true)`; do not set `RebaseResult.worktree`
- [X] T041 [US2] Plain divergence block: `lines()` in `crates/debaser/src/rebase/push.rs` emits `divergence_block` after a diverged result's line, each entry prefixed with two spaces (plain callers add two more, `rebase_phase.rs:384`, `finish.rs:353`); `rebase_loop`'s brief in `crates/debaser/src/run/rebase_phase.rs` (`rebase_phase.rs:393-395`) adds the divergence blocks of a rebase run, one entry per line (the card renders each entry as one line, so no entry holds a newline)
- [X] T042 [US2] Merge warning in `fetched()` of `crates/debaser/src/plugins/sources/branch.rs` (`branch.rs:139-141`): keep the first line `local branch and origin/<branch> have diverged; using the local branch` and append the `divergence_block` lines joined by `\n`, with the worktree found in `FetchContext.snap` (a fetch does not change worktrees) and `<origin>` the fetched copy's commit
- [X] T043 [US2] Multi-line notes and warnings: the printers of note and warning events in `crates/debaser/src/run/finish.rs` (`finish.rs:329-339` and `:393-395`) and in `crates/debaser/src/report/report.rs` (`report.rs:509-514`) print the first line as today and each further line indented under it (four spaces in plain output, two under the `- ` item in `report.md`), each line its own entry of the returned list, so no entry of `attention()`'s card summary holds a newline (research R11; the card's `detail_line` drops a line that does); `report_text` (`report.rs:401-411`) prints entries that start with a space as they are. Makes T038 pass
- [X] T044 [US2] Story check: run the fast check, the module check (T035, T036 pass, T011 to T016 still pass) and the carried modules `build::`, `rebase::` and `--test parity` (the `status-own-branches` recording holds a real divergence and stays byte for byte); fix what fails

**Checkpoint**: User Stories 1 and 2 both work on their own.

---

## Phase 5: User Story 3 - Status shows an older copy before the run (Priority: P3)

**Goal**: `status` shows an older copy as `! older copy of origin` (or `! older copy, worktree busy`) with hints, and `status --json` as `stale`, without moving anything; a real divergence is shown as today.

**Independent Test**: in US1's test world `debaser status` reports the branch as an older copy; in US2's test world as diverged.

**Depends on**: US1's planning in `select` (T021, T023), which `status` calls read only.

### Tests for User Story 3 (write first, see them fail)

- [X] T045 [US3] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` (AS1, AS2, FR-009, FR-010): for an older copy `status` shows `! older copy of origin` and the hint `Older copies of origin: the next build or rebase takes origin's copy.` once; for one held by a worktree with uncommitted changes `! older copy, worktree busy` and the hint `<b>: the local branch is an older copy of origin/<b>, but <wt> has uncommitted changes; commit or set them aside to take origin's copy.`; a real divergence still `! diverged from origin`; `status --json` gives `"rebase": "stale"` and `"rebaseDetail": {"kind": "stale"}` for both older copies and `diverged` for the divergence, with `behind` and `merges` computed for origin's commit; nothing is moved and no keep-ref is written; with `"rebase": "off"` in the patch list status shows no own-branch state, as today; status exits 0
- [X] T046 [P] [US3] Failing unit tests in `crates/debaser/src/views/status.rs`: `Own::Stale { blocked: None }` gives the cell `! older copy of origin`, `Some(_)` gives `! older copy, worktree busy`, both yellow; `kind()` is `stale`; both serialize as `{"kind": "stale"}` (`blocked` skipped); the hints come after the existing hints of their block and before `Own branches: <note>`: the "Older copies of origin" line once when at least one row is a free older copy, one reason line ending in a period per held one

### Implementation for User Story 3

- [X] T047 [US3] `Own::Stale { #[serde(skip)] blocked: Option<String> }` in `crates/debaser/src/views/status.rs` (`status.rs:11-48`): kind `stale`, cells in `own_cell` (`status.rs:213-234`), hints (`status.rs:379-401`) as contracts/cli.md "`status`". Makes T046 pass
- [X] T048 [US3] `own_state` in `crates/debaser/src/cli/commands/status.rs` (`status.rs:42-75`): right after the `checking` marker and before `pending`, a result with `replaced` gives `Stale { blocked: None }` and one with `stale` gives `Stale { blocked: Some(<reason>) }`; targets with `replaced` (`status.rs:284-287`) give `Stale` instead of `Behind`; confirm the row's `BEHIND`, `UPSTREAM`, `merges` and `conflicts` use origin's commit (the selection's `from`) and fix where they use the local branch. Makes T045 pass
- [X] T049 [US3] Story check: run the fast check, the module check and the carried modules `status::` and `--test parity`; fix what fails

**Checkpoint**: all three stories work on their own.

---

## Phase 6: Polish & Cross-Cutting Concerns

- [X] T050 [P] Guide page `docs/guide/content/modules/ROOT/pages/user/own-branches.adoc` (research R17): the older copy in the decision list (`:103-107`), the merge paragraph (`:129`), a section "Taking origin's copy" next to the rebase undo (`:258-276`) with the move line, the undo command, the keep-ref and the note that the next run takes origin's copy again after an undo unless the old commit is pushed, and the left-alone reasons (`:289`): the held reasons and the divergence block with its two commands. One sentence per line (AsciiDoc)
- [X] T051 [P] Guide page `docs/guide/content/modules/ROOT/pages/user/status.adoc`: `! older copy of origin` and `! older copy, worktree busy` in the state list (`:221`), the two hints, and `stale` in the JSON values (`:394`). One sentence per line
- [X] T052 [P] Guide page `docs/guide/content/modules/ROOT/pages/user/headless.adoc` (`:239`): a rebase run's `patches` now lists the patches whose branch it moved, with `replacedLocal`. One sentence per line
- [X] T053 [P] Guide page `docs/guide/content/modules/ROOT/pages/reference/files-and-codes.adoc`: `refs/debaser/replaced_local/<branch>` in the refs table (`:405-445`) and `replacedLocal` in the patch entry table (`:325-360`). One sentence per line
- [X] T054 [P] `README.md` "Own branches": one sentence saying that debaser takes origin's copy of a local branch that is only an older copy of it, and leaves a real divergence alone with the commands to resolve it
- [X] T055 Word check (FR-010a): `git diff main -- crates/debaser/src docs README.md | rg -n -i '^\+.*adopt'` shows no added line of this feature that uses "adopt" in user-visible text, flags, JSON or reflog messages (publish mode's existing `--adopt` lines are not part of the diff)
- [X] T056 Walk through `specs/008-adopt-stale-branches/quickstart.md` scenarios 1 to 9 in a scratch directory under `/private/tmp/claude-501/s/823575964022/scratchpad/` with the binary from `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo build --release` (`/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008/release/debaser`), and note any difference from the documented output
- [X] T057 Final verification, each from the worktree root, fixing what fails and running all again:
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo test` (fast tier)
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration origin_copy::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo test-all`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 rtk proxy cargo clippy --workspace --all-targets --features debaser/slow-tests,xtask/slow-tests -- -D warnings`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 cargo fmt --check`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 cargo xtask inventory check`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 cargo xtask schema --check`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 cargo xtask lint`

## Phase 7: Scope trim (user decision 2026-12-12)

**Purpose**: cut the implemented feature down to the trimmed spec (clarifications of 2026-12-12, FR-003, FR-005, FR-009, FR-010): less code and less risk, no new mechanism. The revision notes at the top of plan.md and research.md name the decisions this replaces.

- [X] T058 Never move a checked-out older copy (FR-003): `Hold` in `crates/debaser/src/rebase/origin_copy.rs` becomes `Free`, `CheckedOut(path)`, `Rebasing(path)` or `Bisecting(path)`; `hold(snap, branch)` reads only the worktree list, `rebasing_branch` and `bisecting_branch`. Removed: `Uncommitted`, `Untracked`, `Several`, `Unreadable`, the `modified_files` and in-the-way checks, `place()`. `hold_why(branch, origin, hold)` gives `it is checked out in <worktree>; update both with: git -C <worktree> reset --keep <origin>` (quoted with `word()`), `<worktree> is rebasing it` or `<worktree> is bisecting it`; `held_reason` says the local branch is an older copy and that a build merges origin's copy and leaves the branch and its worktree as they are. `assess` in `crates/debaser/src/rebase/select.rs` passes origin's commit and no longer sets `replaced` on a checked-out result; `take_planned` uses the same `hold`.
- [X] T059 Remove the move with the worktree's files: `take` in `crates/debaser/src/rebase/origin_copy.rs` keeps only the not-checked-out path (the fresh `checked_out_in` check, then one compare-and-swap `update-ref` of `refs/heads/<branch>` with a reflog message); the `reset --keep` move, the re-check of modified files, the `read-tree` restore and the keep-ref restore are gone. `Replaced.worktree` is removed from `crates/debaser/src/core/runstate.rs`; `undo_command` is always `git branch -f <branch> <old commit>`, and the progress and move lines have no ` in <worktree>`.
- [X] T060 Remove the untracked-file checks: `added_paths`, `ARGS_BYTES`, `ls_files_among`, `in_the_way` and `nul_separated` with their tests go from `crates/debaser/src/git/worktree.rs`, which is back to its state before the feature.
- [X] T061 No keep-ref (FR-005): `refs::replaced_local` and its test assertion go from `crates/debaser/src/git/refs.rs`; `try_update_refs` stays (FR-005a needs git's error) and its test moves one ref.
- [X] T062 JSON (FR-010): `moved_entries` and the rebase run's extra `patches` entries go from `crates/debaser/src/report/report.rs`, so `rebase --json` and a rebase run's `result.json` are as before the feature; `replacedLocal` stays on the build's plan entries. `unfinished` folds into `unfinished_moves` (report.md of a stopped rebase run).
- [X] T063 `status` (FR-009): the held cell in `crates/debaser/src/views/status.rs` reads `! older copy, checked out`, and the hint is the reason without a trailing period, as it ends in the update command; `status --json` still gives `stale` for both.
- [X] T064 Unit tests: in `crates/debaser/src/rebase/origin_copy.rs` the hold test covers free, the main checkout, a worktree, rebasing, bisecting and `bisect --no-checkout`; the take tests cover the compare-and-swap without a keep-ref and a branch checked out since the plan; the worktree-move and restore tests are gone. Keep-ref and rebase-run entry tests go from `refs.rs` and `report.rs`; `runstate.rs`, `push.rs`, `live/state.rs` and `views/status.rs` follow the new shapes and texts.
- [X] T065 Integration tests in `crates/debaser/tests/integration/origin_copy.rs`: the worktree-move tests become "a checked-out older copy is not moved, origin's commit is merged, the note gives the `reset --keep` command" (a worktree, also under `rebase --in-worktree`, with the printed command run afterwards; the main checkout; a worktree with changes, rebasing or bisecting; rebasing off); `rebase --json` stays as before with moved branches; the status test shows two checked-out older copies with their hints. The keep-ref test and every `replaced_local` assertion go, and the `replaced_local` helper goes from `common.rs`.
- [X] T066 User docs: `own-branches.adoc` (checked-out branches never move, the note with its command, the reflog keeps the old commit), `status.adoc` (`! older copy, checked out` and its hint), `headless.adoc` (back to "a rebase run lists only the retired patches"), `files-and-codes.adoc` (no keep-ref row, no rebase-run entry, `replacedLocal` only in a build) and `README.md`.
- [X] T067 Design docs: contracts/cli.md, contracts/json.md, data-model.md and quickstart.md follow the trimmed behavior; revision notes at the top of plan.md and research.md.
- [X] T068 Final verification as in T057 (fast tier, `origin_copy::`, `build::`, `rebase::`, `status::`, `cargo test-all`, clippy, fmt, inventory, schema, lint); parity unchanged.

---

## Dependencies & Execution Order

### Phase Dependencies

- Setup (Phase 1) has no dependencies.
- Foundational (Phase 2) depends on Setup and blocks every story. T004 follows T003; T009 depends on T008; T010 depends on T003 and T009.
- US1 (Phase 3) depends on Phase 2.
- US2 (Phase 4) depends on Phase 2 (`compare`, `Divergence`). It shares files with US1 (`select.rs`, `push.rs`, `branch.rs`, `finish.rs`, `report.rs`, `origin_copy.rs`), so in a single line of work it follows US1; it does not need US1's behavior.
- US3 (Phase 5) depends on US1's planning (T021 `hold`, T023 `assess`), which produces the `replaced` and `stale` results `status` reads.
- Polish (Phase 6) depends on every story; T057 runs last.

### Within Each Story

- Integration and unit tests first (US1: T011 to T020; US2: T035 to T038; US3: T045, T046), confirmed failing.
- US1: texts and `hold` (T021) before `take` (T022); `take` before `take_selected` (T025) and `take_planned` (T028); planning in `select` (T023) before `take_selected` (T025) and the plan updates (T027); `result_of` (T024) before the plan updates; reporting (T029 to T033) after the run state is filled.
- US2: `divergence_block` (T039) before every printer of it (T041 to T043); `select` (T040) before `lines()` (T041).
- US3: the view (T047) before the command (T048).
- `crates/debaser/src/run/rebase_phase.rs` is touched by T025, T027, T028, T032 and T041: do them in that order.

### Parallel Opportunities

- Phase 1: T002 alongside T001.
- Phase 2: T003, T005, T006, T007 and T008 touch different files and can run together; T004 follows T003 (both edit `run/fetch.rs`).
- US1 tests: T017, T018, T019 and T020 in parallel (different files), alongside the integration tests T011 to T016 (one file, written in order).
- US1 implementation: T029, T030, T031 and T033 in parallel once T025 to T028 are done.
- US2 tests: T037 and T038 in parallel.
- US3: T046 in parallel with T045.
- Polish: T050 to T054 in parallel.

## Parallel Example: User Story 1

```text
tests:  T011..T016 tests/integration/origin_copy.rs (in order)
        T017 rebase/origin_copy.rs   T018 rebase/push.rs   T019 report/report.rs   T020 live/state.rs + live/render.rs
then:   T021 -> T022 (origin_copy.rs);  T023 select.rs;  T024 rebase.rs;  T026 branch.rs + run/fetch.rs
then:   T025 -> T027 -> T028 (run/rebase_phase.rs, origin_copy.rs)
then:   T029 push.rs   T030 finish.rs   T031 report.rs   T033 live/   (in parallel), T032 rebase_phase.rs
then:   T034 story check
```

## Implementation Strategy

### MVP First (User Story 1)

1. Phases 1 and 2.
2. US1: the regular case, older copies built silently from stale branches today. Validate with T034 (module check, carried modules, parity, git process count).
3. Stop and validate: the quickstart scenarios 2 to 6 work by hand.

### Incremental Delivery

US2 (the divergence block) and US3 (`status`) each add value on top and are tested on their own. Docs, the word check, the quickstart walk-through and the full verification run last.

## Notes

- [P] tasks touch different files and do not depend on incomplete tasks.
- Commit after each task or logical group, without AI attribution trailers.
- New tests need no inventory rows: `cargo xtask inventory check` checks that carried rows name existing tests (research R15). Do not edit `docs/test-inventory.md` or `docs/behavior-contract.md`.
- If the parity run shows a difference, it must be a divergence scenario: re-record it with the reason in the parity notes (spec Assumptions); otherwise fix the code.
