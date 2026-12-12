# Contract: plain output, live view, status, exit codes

No new command, flag or question. Placeholders: `<branch>` the own branch, `<patch>` its patch's display name (the same for a `branch` patch), `<old>` the local commit before the move, `<origin>` origin's commit the run compared with (research R3), `<short>` the first seven characters of a commit id. Command text is quoted with `word()` (rebase/push.rs:205), which leaves `[A-Za-z0-9_./@+:-]` bare and single-quotes anything else, as the existing `push:` lines do; prose around it is not quoted.

The examples use `fix-jump-to-blocked` with `<old>` = `1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b` and `<origin>` = `9f8e7d6c5b4a39281706f5e4d3c2b1a098765432`.

## Progress line of a move

Printed (with the usual `debaser: ` prefix) right before each move:

```text
debaser: taking origin's copy of fix-jump-to-blocked (1a2b3c4 to 9f8e7d6)
```

Only a branch no worktree has checked out is ever moved (revision 2026-12-12). In a build with rebasing on and in `rebase`, it comes after the fetch lines and before the first `rebasing <branch> onto upstream` line; with `--rebase off`, after the patch fetches and before `resetting <integration branch> to ...`.

## The move line (FR-004)

One line per moved branch:

```text
took origin's copy of <branch> (<old short> to <origin short>); undo: git branch -f <branch> <old>
```

The undo command names the old commit by its id, which the branch's reflog keeps; debaser keeps no ref of its own for it (FR-005).

It appears, indented by two spaces as the other rebase lines are:

- in the summary of `build` and of `rebase`, right before the branch's own rebase line, also when that line is left out because the branch is current;
- with `--rebase off`, in the build summary where the rebase lines would be, right after the first line;
- in `report.md`: under "Rebased branches" before the branch's line, or with `--rebase off` under "Notes";
- in the card's short summary of a live run;
- in the output of `rollback` of a stopped `rebase` run, for a moved branch whose rebase had not finished.

Build summary, rebasing on, one branch already on upstream after the move, one rebased after it:

```text
debaser: built debaser on upstream 4c5d2f9 with 2 patches
  took origin's copy of fix-jump-to-blocked (1a2b3c4 to 9f8e7d6); undo: git branch -f fix-jump-to-blocked 1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b
  took origin's copy of 010-workspace-auto-order (7c6b5a4 to 3e2d1c0); undo: git branch -f 010-workspace-auto-order 7c6b5a4f3e2d1c0b9a8f7e6d5c4b3a2f1e0d9c8b
  rebased 010-workspace-auto-order: 3e2d1c0 to 5e4d3c2 (clean); undo: git branch -f 010-workspace-auto-order refs/debaser/rebase-backup/010-workspace-auto-order
  merged fix-jump-to-blocked 9f8e7d6 Jump to blocked
  merged 010-workspace-auto-order 5e4d3c2 Order workspaces
  report: /repo/.git/debaser/reports/20261212-101500/report.md
```

`report.md`, the same run:

```text
## Rebased branches

- took origin's copy of fix-jump-to-blocked (1a2b3c4 to 9f8e7d6); undo: git branch -f fix-jump-to-blocked 1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b
- fix-jump-to-blocked: current
- took origin's copy of 010-workspace-auto-order (7c6b5a4 to 3e2d1c0); undo: git branch -f 010-workspace-auto-order 7c6b5a4f3e2d1c0b9a8f7e6d5c4b3a2f1e0d9c8b
- rebased 010-workspace-auto-order: 3e2d1c0 to 5e4d3c2 (clean); undo: git branch -f 010-workspace-auto-order refs/debaser/rebase-backup/010-workspace-auto-order
```

The rebase's own undo goes back to origin's commit; the move's undo goes back to the old local commit. After an undo, the next run finds the same older copy and takes origin's copy again, unless the old commit is pushed (the documentation says so).

## An older copy that is not moved (FR-003, FR-005a)

debaser never moves an older copy that a worktree has checked out, the main checkout included, or that a detached worktree is rebasing or bisecting, and it never changes another worktree's files for this (revision 2026-12-12). Rebase phase (`build` and `rebase`), the branch's line:

```text
  <patch>: skipped: the local branch is an older copy of origin/<branch>; a build merges origin's copy and leaves the branch and its worktree as they are: <why>
  <patch>: skipped: the local branch is an older copy of origin/<branch>, but taking origin's copy failed: <git's first error line>
```

| Case | `<why>` |
|---|---|
| checked out in a worktree (with or without changes) | `it is checked out in <worktree>; update both with: git -C <worktree> reset --keep <origin>` |
| a rebase in progress | `<worktree> is rebasing it` |
| a bisect in progress | `<worktree> is bisecting it` |

A branch checked out in more than one worktree (`worktree add --force`) names the first one git lists.

Example:

```text
  fix-jump-to-blocked: skipped: the local branch is an older copy of origin/fix-jump-to-blocked; a build merges origin's copy and leaves the branch and its worktree as they are: it is checked out in /home/me/src/widget-fix; update both with: git -C /home/me/src/widget-fix reset --keep 9f8e7d6c5b4a39281706f5e4d3c2b1a098765432
```

The build merges origin's commit for it (its `merged` line shows `9f8e7d6`). `rebase --in-worktree` leaves it alone too.

With `--rebase off`, a note instead:

```text
  note: fix-jump-to-blocked: local branch is an older copy of origin/fix-jump-to-blocked; using origin/fix-jump-to-blocked without moving the local branch: it is checked out in /home/me/src/widget-fix; update both with: git -C /home/me/src/widget-fix reset --keep 9f8e7d6c5b4a39281706f5e4d3c2b1a098765432
  note: fix-jump-to-blocked: local branch is an older copy of origin/fix-jump-to-blocked; using origin/fix-jump-to-blocked without moving the local branch: taking origin's copy failed: <git's first error line>
```

An older copy the rebase phase did not look at (the patch is skipped as merged or contained, there is no fork to rebase for, it is the published branch, or another patch names the same branch) gets the note the "behind" case has:

```text
  note: fix-jump-to-blocked: local branch is an older copy of origin/fix-jump-to-blocked; using origin/fix-jump-to-blocked
```

## A real divergence (FR-007, FR-008)

Rebase phase: the line as today, then the block, four spaces in plain output:

```text
  fix-jump-to-blocked: skipped: the local branch and origin/fix-jump-to-blocked have diverged
    local only: 4c5d6e7 Fix the jump when the target is blocked
    take origin's copy (drops the local-only commits): git branch -f fix-jump-to-blocked 9f8e7d6c5b4a39281706f5e4d3c2b1a098765432
    keep the local commits (replaces origin's): git push --force-with-lease=refs/heads/fix-jump-to-blocked:9f8e7d6c5b4a39281706f5e4d3c2b1a098765432 origin fix-jump-to-blocked:refs/heads/fix-jump-to-blocked
```

Merge phase (the build's warnings): the warning's first line as today, then the same block:

```text
  warning: fix-jump-to-blocked: local branch and origin/fix-jump-to-blocked have diverged; using the local branch
    local only: 4c5d6e7 Fix the jump when the target is blocked
    take origin's copy (drops the local-only commits): git branch -f fix-jump-to-blocked 9f8e7d6c5b4a39281706f5e4d3c2b1a098765432
    keep the local commits (replaces origin's): git push --force-with-lease=refs/heads/fix-jump-to-blocked:9f8e7d6c5b4a39281706f5e4d3c2b1a098765432 origin fix-jump-to-blocked:refs/heads/fix-jump-to-blocked
```

In a build with rebasing on, both appear (US2 scenarios 1 and 2). Variants of the block:

- Up to five `local only:` lines, newest first, a merge commit among them like any other; with more, a last `and <n> more local-only commits` line (`and 1 more local-only commit` for one).
- The branch checked out in a worktree: `take origin's copy (drops the local-only commits): git -C /home/me/src/widget-fix reset --keep 9f8e7d6c5b4a39281706f5e4d3c2b1a098765432`.
- The comparison failed: `cannot list the local-only commits: <git's first error line>` in place of the `local only:` lines; both commands still follow.
- A name the shell needs quoted, `it's` checked out at `/tmp/my tree`: `git -C '/tmp/my tree' reset --keep <origin>` and `git push --force-with-lease='refs/heads/it'\''s:<origin>' origin 'it'\''s:refs/heads/it'\''s'`.

`report.md` prints the block's lines indented by two spaces under the branch's `- ` item (under "Rebased branches", and under "Notes" for the warning). A `rebase` run's card summary lists the block too; a build's card has it through its warnings.

## Live view (FR-004)

Rebase stage, the moved branch's row (detail after the outcome, as other rows show theirs):

```text
fix-jump-to-blocked        current: took origin's copy (1a2b3c4 to 9f8e7d6)
010-workspace-auto-order   rebased: took origin's copy (7c6b5a4 to 3e2d1c0)
```

A held older copy and a real divergence show their reason, as `left alone: the local branch is an older copy of origin/<branch>; a build merges ...` and `left alone: the local branch and origin/<branch> have diverged`. With `--rebase off` (no rebase stage), the fetch stage's row of the patch:

```text
fix-jump-to-blocked        fetched: took origin's copy (1a2b3c4 to 9f8e7d6)
```

`continue` replays these rows from `run.json`; it moves nothing.

## `status` (FR-009)

The OWN BRANCH cell:

| State | Cell | Tone |
|---|---|---|
| older copy, the next run takes origin's copy | `! older copy of origin` | yellow |
| older copy a worktree has checked out, rebases or bisects | `! older copy, checked out` | yellow |
| real divergence | `! diverged from origin` (unchanged) | yellow |

Hints below the table (dim, after the existing hints of the same block and before `Own branches: <note>`):

```text
Older copies of origin: the next build or rebase takes origin's copy.
other-fix: the local branch is an older copy of origin/other-fix; a build merges origin's copy and leaves the branch and its worktree as they are: it is checked out in /home/me/src/widget-fix; update both with: git -C /home/me/src/widget-fix reset --keep 9f8e7d6c5b4a39281706f5e4d3c2b1a098765432
```

The first line once when at least one row is a free older copy; the second one per held older copy: the reason the run would give, which says the next run merges origin's copy but leaves the branch and the worktree as they are and ends with the command that updates them, so no period follows (FR-009). `status` never moves a branch and never fetches for this.

Example table:

```text
PATCH                  UPSTREAM   OWN BRANCH                     PR         BEHIND   CHECKS   PATCH CHECK
fix-jump-to-blocked    ✓ clean    ! older copy of origin         not a PR   0        pass     -
other-fix              ✓ clean    ! older copy, checked out      not a PR   2        pass     -
split                  ✓ clean    ! diverged from origin         not a PR   1        -        -
```

`BEHIND` and `UPSTREAM` of an older copy are computed for origin's commit, the one the next run merges.

## Exit codes

Unchanged. A move, a held older copy, a failed move and a real divergence never change a run's exit code; `status` exits 0 as before.

## Words

Every text of this feature says "older copy" and "take origin's copy"; none says "adopt", which belongs to `build --publish --adopt` (FR-010a).
