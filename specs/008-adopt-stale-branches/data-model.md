# Data Model: Adopt stale own branches from origin

Names below are the Rust names; `run.json` keys are the field names in snake_case, as for every other run state field. "Origin's commit" is the commit the run compared with (research R3): the lease in the rebase phase, the fetched copy with rebasing off.

## LocalCommit (computed, not stored)

One commit of the local branch that origin's copy lacks (`<origin>...<local>`, right side), from `git::cherry::local_commits` (research R2).

| Field | Type | Meaning |
|---|---|---|
| `sha` | string | the full commit id |
| `subject` | string | the first line of its message |
| `equivalent` | bool | git's cherry-pick check found the same patch on origin's side, and origin's side has a commit with the same full message; always false for a merge commit |

Newest first. A local-only commit is one with `equivalent` false.

## Comparison (computed, not stored)

| Outcome | When | What follows |
|---|---|---|
| older copy | every local commit is equivalent | check the worktree (Hold), then plan the move |
| diverged | at least one local-only commit | left alone, `Divergence` with the local-only commits |
| diverged, unknown | the git calls failed | left alone, `Divergence` with the error; never moved (SC-002) |

Computed only when neither commit is an ancestor of the other and no push of an earlier debaser rebase is pending (select.rs:310-337, branch.rs:125-142); every other case is handled as today.

## Hold (computed, not stored)

Whether a worktree keeps an older copy where it is (`origin_copy::hold`, research R5 as trimmed on 2026-12-12). debaser never moves a branch a worktree has checked out, rebases or bisects, so there is no check of the worktree's files.

| Value | Condition | `why` text |
|---|---|---|
| `Free` | no worktree has the branch checked out or in progress | |
| `CheckedOut(path)` | a worktree, the main checkout included, has it checked out (the first git lists, with or without changes, and also during `bisect start --no-checkout`) | `it is checked out in <path>; update both with: git -C <path> reset --keep <origin>` |
| `Rebasing(path)` | a detached worktree whose `rebase-merge` or `rebase-apply` `head-name` is `refs/heads/<branch>` | `<path> is rebasing it` |
| `Bisecting(path)` | a detached worktree whose `BISECT_START` holds `<branch>` | `<path> is bisecting it` |

## Replaced (run state)

A move of the local branch to origin's commit, planned by `select` and done by `take_selected` or `take_planned`.

| Field | Type | Meaning |
|---|---|---|
| `local` | string | the local branch's commit before the move (the old commit; JSON `replacedLocal`) |
| `origin` | string | origin's commit the branch was moved to |

Only a branch no worktree has checked out is moved, so a move has no worktree.

Held on:

- `RebaseTarget.replaced` (`run.json`, `Phase::Rebase.targets`): set by `select`; once the targets are saved, the move has happened (a target whose move failed is not a target any more).
- `RebaseResult.replaced`: copied from the target by `result_of` (rebase.rs:101), or set by `select` on a result that is no target (current, checked out). Cleared when the move fails.
- `PlannedPatch.replaced`: set by `before_build` on every unpinned plan entry naming the moved branch, or by `take_planned` with rebasing off. The source of `replacedLocal`.

## Divergence (run state, `RebaseResult.divergence`)

| Field | Type | Meaning |
|---|---|---|
| `local_only` | list of strings | up to five local-only commits, `<short7> <subject>`, newest first |
| `more` | number | how many local-only commits are not in `local_only` |
| `error` | string or absent | why the commits could not be compared (git's first error line); `local_only` is then empty |
| `worktree` | string or absent | the worktree that has the branch checked out, for the "take origin's copy" command |

Set together with the existing `diverged: true`. Kept apart from `RebaseResult.worktree`, which `status` reads as "in worktree" (status.rs:59-64) and a diverged branch must not show.

## Other new fields

| Where | Field | Type | Meaning |
|---|---|---|---|
| `RebaseResult` | `stale` | bool or absent | `true`: an older copy the rebase phase did not move (a worktree has it checked out, rebases or bisects it, or the move failed); `reason` says why |
| `PlannedPatch` | `older` | string or absent | the fetch found the local branch an older copy of the copy it fetched, and planned that copy; holds the local commit; never set on a pinned patch |
| `FetchedPatch` | `older` | string or absent | the same, from `fetched()` to `run/fetch.rs` |

All optional, absent by default, so a `run.json` written before this feature reads unchanged and one written by it reads in an older build of the same format version.

## No keep-ref

Removed on 2026-12-12: debaser keeps no ref of its own for the old commit. The undo command names it by its id, which the branch's reflog keeps. `rollback` does not undo a move.

## Status `Own::Stale` (views/status.rs)

| Variant | JSON | Plain cell |
|---|---|---|
| `Stale { blocked: None }` | `"rebase": "stale"`, `"rebaseDetail": {"kind": "stale"}` | `! older copy of origin` |
| `Stale { blocked: Some(reason) }` | the same | `! older copy, checked out` |

`blocked` is skipped when serializing; it holds the result's reason for the hint line, which says that the next run merges origin's copy and leaves the branch and the worktree as they are, and ends with the command that updates them (FR-009). Chosen when a result has `replaced` or `stale`, or a target has `replaced`; checked after `Checking` and before every other state.

## JSON `replacedLocal`

A string, the old local commit (`Replaced.local`), on a patch entry in `patches` of `build --json` and a build's `result.json`; absent when the run did not move that patch's branch. A rebase run's `patches` stays as before, without entries for moved patches. See contracts/json.md for its place.

## Validation rules

- A branch is moved only when the comparison found no local-only commit (SC-002); a failed comparison counts as a divergence.
- Never moved: a pinned patch (select.rs:116-121 leaves it out; `take_planned` skips it), the published branch (select.rs:196-206 skips it; `take_planned` skips it too, by `published_own_branch` as select.rs:151 does), a plan entry skipped as merged or contained, a held branch.
- Never moved: a branch a worktree has checked out (the main checkout included), rebases or bisects; debaser never changes another worktree's files for this feature.
- The move is a compare-and-swap of the branch's ref alone on the old commit (`update-ref` with the old value), after checking that no worktree has checked the branch out since the selection.
- Moves happen only before the run's first `save`.
- Every text says "older copy" and "take origin's copy", never "adopt".

## State transitions of one own branch in a run

```text
local L, origin's commit O
  L == O, O ancestor of L, or push pending ────────────────▶ as today (local)
  L ancestor of O ──────────────────────────────────────────▶ as today (origin's, "behind")
  otherwise: compare L with O
    error, or a local-only commit ─▶ left alone: diverged + Divergence; merge phase: L, warning with the block
    every local commit equivalent ─▶ older copy
      fetch: plans O, PlannedPatch.older = L (no note)
      hold?
        checked out, rebasing or bisecting ─▶ left alone: stale, reason names the worktree (and the reset --keep command); merge: O; nothing moved
        free ─▶ Replaced { L, O } planned
          move (rebase phase; with rebasing off after the fetch phase, before the reset)
            fails ─▶ left alone: stale, reason has git's error; merge: O
            done  ─▶ branch = O (the reflog keeps L)
                     then as a branch at O: current │ rebased onto upstream
                     merge: O, or the rebased tip; PlannedPatch.replaced set
  continue ─▶ nothing above runs again; reports print what run.json recorded
```
