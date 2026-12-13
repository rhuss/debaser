# Data Model: Older copies in worktrees, and notes that say what to do

All new fields are optional (`#[serde(default, skip_serializing_if = "Option::is_none")]`), so `run.json` v2 written by 0.2.1 loads, and a stopped run continues across the upgrade. No public JSON shape changes (research R7).

## Commit comparison (`git/cherry.rs`)

`LocalCommit { sha, subject, equivalent }` keeps its shape.

Rules (FR-001, FR-002, research R1):

- The two sides come from one `git log --left-right` over `origin...local`; `%P` with two or more parents marks a merge, which is never equivalent and never in origin's pool.
- A local commit is a candidate when its full message (trailing whitespace trimmed) equals the message of a non-merge commit on origin's side.
- A candidate is equivalent when a pool commit has the same change bytes from `git show -U0 --inter-hunk-context=0 --binary --no-renames` without `index ` and `@@` lines, and the same message. Each pool commit matches at most one candidate, oldest local commit first.

## `Replaced` (`core/runstate.rs`)

| Field | Type | Meaning |
|---|---|---|
| `local` | `String` | the old local commit (unchanged) |
| `origin` | `String` | origin's commit the branch moves to (unchanged) |
| `worktree` | `Option<String>` | NEW: absolute path of the worktree whose files move with the branch (FR-004); `None` for a branch no worktree has checked out |

Undo command: `git -C <worktree> reset --keep <local>` with a worktree, `git branch -f <branch> <local>` without (FR-007).

## `Held` (new, `core/runstate.rs`)

An older copy the run did not move (FR-005, FR-006, FR-009).

| Field | Type | Meaning |
|---|---|---|
| `worktree` | `String` | absolute path of the worktree that holds the branch |
| `origin` | `String` | origin's commit the build merges and the update command names |
| `why` | `HeldWhy` | why it was not moved |

`HeldWhy` (serialized lowercase, kebab-case):

| Value | When | Row reason | Headline reason | Block wording (label line) |
|---|---|---|---|---|
| `checked-out` | checked out, run without `--in-worktree` (or with rebasing off) | none | none | update the worktree |
| `dirty` | `--in-worktree`, tracked files changed | `uncommitted changes` | `uncommitted changes in the worktree` | stash the changes, then update the worktree |
| `rebasing` | a worktree is rebasing it | `worktree is rebasing it` | `the worktree is rebasing it` | finish or abort that rebase, then update the worktree |
| `bisecting` | a worktree is bisecting it (also with the branch checked out, `bisect start --no-checkout`) | `worktree is bisecting it` | `the worktree is bisecting it` | finish the bisect (`git bisect reset`), then update the worktree |
| `move-failed` (with git's error) | `reset --keep` or the move's checks failed, or the worktree's state could not be read | `taking origin's copy failed` | none (the label carries it) | taking origin's copy failed: `<error>`; then update the worktree |

A stacked rebase (`--update-refs`) in another worktree that only rewrites the branch below its own is `rebasing` with an empty `worktree`: that worktree holds another branch, so the label ends in "then update the branch" and the command is `git branch -f <branch> <origin>`, which git refuses until the rebase is over. A move that fails because a worktree started rebasing or bisecting the branch since the plan is held as `rebasing` or `bisecting`, not `move-failed`.

The headline is `older copy, <the build used / a build uses / the next build uses> origin's copy`, followed by `; <headline reason>` when there is one (contracts/cli.md example: `older copy, the build used origin's copy; uncommitted changes in the worktree`).

Carried on:

- `RebaseResult.held: Option<Held>` (rebase phase; set together with the existing `stale: true`);
- `PlannedPatch.held: Option<Held>` (with rebasing off, set by `take_planned` for a held older copy or a failed move). An older copy nothing looks at (skipped, pinned, published, or one the rebase phase did not look at in `plan_own_branches`) gets no `held`: no `HeldWhy` fits it, it keeps the plain note without a command, and it is not in the end block.

A free branch whose move failed (no worktree) keeps spec 008's handling; its `held` has `worktree` empty and `why: move-failed`, its label line reads `taking origin's copy failed: <error>; then update the branch`, and its update command is `git branch -f <branch> <origin>`.

## `Divergence` (`core/runstate.rs`)

| Field | Type | Meaning |
|---|---|---|
| `local_only` | `Vec<String>` | up to five `short subject` lines (unchanged) |
| `more` | `usize` | how many more (unchanged) |
| `error` | `Option<String>` | why the commits could not be listed (unchanged) |
| `worktree` | `Option<String>` | where the branch is checked out (unchanged) |
| `origin` | `String` | NEW (serde default empty): origin's commit compared with, for the two commands |

Carried on `RebaseResult.divergence` (unchanged) and NEW `PlannedPatch.divergence` / `FetchedPatch.divergence` (merge phase, also with rebasing off).

## `Context` (`core/context.rs`)

| Field | Type | Meaning |
|---|---|---|
| `cwd` | `PathBuf` | NEW: the directory debaser was run from (`Io.cwd`), for relative worktree paths (FR-015) |

## End block entry (`rebase/own_block.rs`, new; not persisted)

Built from the run state (or, in `status`, from the selection) when the block is printed.

| Kind | Source | Lines |
|---|---|---|
| `Moved { branch, patch, replaced }` | `RebaseTarget.replaced`, `RebaseResult.replaced`, `PlannedPatch.replaced` | headline `took origin's copy (<old> to <new>)`, `undo:` and the undo command |
| `Held { branch, patch, held, in_worktree_hint }` | `RebaseResult.held`, `PlannedPatch.held` | headline `older copy, <the build used / a build uses / the next build uses> origin's copy` plus the headline reason, the label from `HeldWhy` (in `status`, with `in_worktree_hint`, the `--in-worktree` label of contracts/cli.md), the update command `git -C <worktree> reset --keep <origin>` (`git branch -f <branch> <origin>` with an empty `worktree`) |
| `Diverged { branch, patch, divergence }` | `RebaseResult.divergence`, `PlannedPatch.divergence` | headline `diverged, <...> your local copy`, `local only:` lines, two labels each followed by its command |

Ordering: patch-list order. Deduplication: one entry per branch; a rebase-phase entry wins over the merge phase's (FR-013a). `RebaseTarget.replaced` counts only for a stopped rebase run's targets from the cursor on; earlier targets have results that carry `replaced`.

Rendering inputs: `PathStyle::Relative(cwd)` (terminal) or `PathStyle::Absolute` (`report.md`); a map from full to short commit ids (`git::short_ids`); the run kind (build, rebase run, status) for the headline wording.

## Live item outcomes (`live/state.rs`, `live/render.rs`)

| Outcome | Style | Build run text | Rebase run text |
|---|---|---|---|
| `older-copy` | dim | `older copy, building origin's[: <reason>]` | `older copy, builds use origin's[: <reason>]` |
| `diverged` | amber | `diverged, building your local copy (<n> local-only commit[s])` | `diverged, builds use your local copy (<n> …)` |
| `rebased` (moved) | plain | unchanged: `rebased: took origin's copy (<a> to <b>)` | unchanged |

Counts: `BRANCH_OUTCOMES` and `rebase_summary` gain `older copies` (dim: `GRAY` in `BRANCH_OUTCOMES`, as `current`) and `diverged` (amber); `problems()` and the short card's list of branches that need a look count `diverged` where they count `left-alone` and never `older-copy`.

## Status (`cli/commands/status.rs`, `views/status.rs`)

`Own::Stale { blocked }` and `Own::Diverged` keep their JSON (`{"kind": "stale"}`, `{"kind": "diverged"}`); in memory `Own::Stale` gains the `Held` and `Own::Diverged` the `Divergence` (both `#[serde(skip)]`). Cells: `older copy of origin` and `older copy, checked out` lose the warning color (dim); `! diverged from origin` keeps it.
