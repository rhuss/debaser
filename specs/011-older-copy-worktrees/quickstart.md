# Quickstart: validating older copies in worktrees

Validation scenarios for spec 011. Each one runs against a scratch world made of bare repositories; the integration tests in `tests/integration/origin_copy.rs` build the same worlds (`world`, `checked_out`, `other_machine_rebases`). The exact texts are in [contracts/cli.md](contracts/cli.md), the fields in [data-model.md](data-model.md).

## Prerequisites

- A debaser build of this branch: `cargo build -p debaser` (binary `target/debug/debaser`).
- git 2.38 or newer.
- A scratch directory with: a bare `upstream` repository, a bare `fork` repository (`origin`), a clone `a` (this machine) and a clone `b` (the other machine), a patch list in `a` with two own branches `one` and `two`, and `upstream` one commit ahead of the branches' base.

## 1. A held older copy is shown in one dim row, with its command at the end (US1)

1. In `b`, rebase `one` onto the new upstream and force-push it to `origin`.
2. In `a`, check `one` out in a worktree: `git worktree add ../a-one one`.
3. In `a`, run `debaser build`.

Expected:

- the rebase row for `one` reads `older copy, building origin's`, dim, on one line;
- before `report:`, the block shows `one: older copy, the build used origin's copy`, `update the worktree:` and `git -C <absolute path of a-one> reset --keep <short id>` (absolute, never `../a-one`, because `a-one` is outside the directory the build ran in);
- running that command from the same directory moves `one` and `../a-one` to origin's commit.

Result (T027, 2026-12-13, debug binary, plain output): as expected. The summary read `one: skipped: the local branch is an older copy of origin/one`, and before `report:` the block read `one: older copy, the build used origin's copy`, `update the worktree:` and `git -C <absolute path of a-one> reset --keep 937cbb0`. Pasted in `a`, that command moved `one` and `../a-one` to origin's commit. The live row is pinned by `the_live_view_gives_each_held_or_diverged_branch_one_row_without_a_path_or_command`.

## 2. A rebase past changed surroundings is an older copy (US2)

1. In `upstream`, change the line right next to `two`'s change.
2. In `b`, rebase `two` onto it and force-push.
3. In `a`, run `debaser build`.

Expected: `two` is moved to origin's copy (row `rebased: took origin's copy (… to …)`); no `diverged` row.

4. Amend `two`'s commit in `a` with one more added line, and repeat step 2 in `b` first. Expected: the row reads `diverged, building your local copy (1 local-only commit)` in amber, and the block gives both ways out.

Result (T027): as expected. `two`, which `a` had rebased itself earlier (push pending), was taken at origin's copy (`took origin's copy of two (d842e37 to 73169eb)`), with no divergence. After the amendment, the summary read `two: skipped: the local branch and origin/two have diverged` and `warning: two: diverged from origin/two; using the local copy (1 local-only commit)`, and the block listed `local only: fe19fc1 two: change` with both commands.

## 3. `--in-worktree` moves and rebases the held worktree (US3)

1. Recreate scenario 1, then run `debaser build --in-worktree --rebase all`.

Expected: `../a-one` is at the rebased version of origin's copy; the block lists `one: took origin's copy (… to …)` with `undo:` and `git -C <absolute path of a-one> reset --keep <old>`; no update command for `one`.

2. Make an uncommitted change to a tracked file in `../a-one` and repeat. Expected: nothing in `../a-one` changes; the row reads `older copy, building origin's: uncommitted changes`; the block says to stash first.

Result (T027): as expected. The run printed `debaser: taking origin's copy of one in <absolute path of a-one> (937cbb0 to a7a3cb5)` and rebased `one` there; `../a-one` ended at the rebased commit, 0 behind upstream. The block listed only `one: took origin's copy (937cbb0 to a7a3cb5)` with `undo:` and `git -C <absolute path of a-one> reset --keep 937cbb0`. With an uncommitted change, `../a-one` stayed at its commit with its change, and the block read `older copy, the build used origin's copy; uncommitted changes in the worktree` with `commit or stash the changes, then update the worktree:`.

## 4. Status (FR-017)

Run `debaser status` in scenario 1's state. Expected: the cell `older copy, checked out` is dim; the hint block shows the same command, with the label mentioning `--in-worktree`.

Result (T027): as expected. The cell read `older copy, checked out` without a warning mark, and below the hints the block read `one: older copy, the next build uses origin's copy`, `update the worktree, or build with --in-worktree once its tracked files are committed:` and the command.

## 5. Automated checks

```bash
nice -n 15 rtk proxy cargo test -p debaser
nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration origin_copy::
nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test parity
```
