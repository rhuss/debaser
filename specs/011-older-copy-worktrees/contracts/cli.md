# CLI contract: rows, the end block, status

Placeholders: `<b>` branch name, `<p>` patch display, `<w>` worktree path (relative to the directory debaser was run from when inside it, `.` for that directory itself, otherwise absolute; always absolute in `report.md`), `<old>`/`<new>`/`<o>` short commit ids (git's unique abbreviation, `%h` of one `git log --no-walk=unsorted` call; research R4). Commands are shell-quoted with `rebase::push::word`.

## Live rows (FR-009 to FR-012)

Rebase stage (or the fetch stage's patch row with rebasing off). Nothing after the text: no path, no full id, no command. A rebase run's rows say "builds use" (the end block says "a build uses"), so the longest of them fits the 60 columns a 100-column view leaves next to a 30-character branch name (FR-012).

| Case | Build run | Rebase run | Style |
|---|---|---|---|
| held older copy | `older copy, building origin's` | `older copy, builds use origin's` | dim |
| held, dirty worktree | `older copy, building origin's: uncommitted changes` | `older copy, builds use origin's: uncommitted changes` | dim |
| held, busy worktree | `…: worktree is rebasing it` / `…: worktree is bisecting it` | same | dim |
| held, move failed | `…: taking origin's copy failed` | same | dim |
| real divergence | `diverged, building your local copy (1 local-only commit)` | `diverged, builds use your local copy (2 local-only commits)` (from 100 on `(123 local-only)`, so it still fits) | amber |
| divergence, commits not listable | `diverged, building your local copy` | `diverged, builds use your local copy` | amber |
| moved and rebased (also in a worktree) | `rebased: took origin's copy (<old> to <new>)` (unchanged from spec 008) | same | plain |

Stage summary (`rebase_summary`) and end card counts: `… · 2 older copies · 1 diverged · …`; "older copies" dim, "diverged" amber, "left alone" unchanged for other skipped branches.

## Plain progress lines during the run

Unchanged: `debaser: taking origin's copy of <b> (<old> to <new>)`. A move in a worktree says `debaser: taking origin's copy of <b> in <w> (<old> to <new>)`. No other per-branch line is added.

## The end block (FR-013 to FR-016)

Printed in plain output and the live end card right before the `report:` line, and in `report.md` as the section `## Own branches` (left out when there is no entry). Indentation in the terminal: heading at 2, branch at 4, labels at 6, commands at 8; in `report.md` the commands are fenced code lines. A command line holds the command alone and is never wrapped or cut by debaser.

Build run example (terminal, run from the repository's top level):

```text
  own branches:
    fix-jump-to-blocked: older copy, the build used origin's copy
      update the worktree:
        git -C .claude/worktrees/fix-jump-to-blocked reset --keep bcd8195
    status-indicator-room: older copy, the build used origin's copy; uncommitted changes in the worktree
      stash the changes, then update the worktree:
        git -C .claude/worktrees/status-indicator-room reset --keep 2c41f0e
    004-workspace-section-tint: diverged, the build used your local copy
      local only: 857cfb4 sidebar: tint the workspace section
      take origin's copy (drops the local-only commits):
        git -C .claude/worktrees/004-workspace-section-tint reset --keep ecbc00a
      keep the local commits (replaces origin's):
        git push --force-with-lease=refs/heads/004-workspace-section-tint:ecbc00a origin 004-workspace-section-tint:refs/heads/004-workspace-section-tint
    sidebar-teammates: took origin's copy (3493bd2 to 056d569)
      undo:
        git -C .claude/worktrees/sidebar-teammates reset --keep 3493bd2
  report: /…/report.md
```

Rules:

- The branch line is `<b>:` when the patch display equals the branch, otherwise `<b> (<p>):`.
- Headline wording by run: build `the build used`, rebase run `a build uses`, status `the next build uses`.
- A free branch (no worktree) uses `git branch -f <b> <o>` for "take origin's copy" and `git branch -f <b> <old>` for "undo", as in spec 008.
- `local only:` lines: up to five, then `and N more local-only commit(s)`; when they cannot be listed: `cannot list the local-only commits: <error>`.
- Held reasons (row, headline and label line): see data-model `HeldWhy`. A free branch whose move failed: label `taking origin's copy failed: <error>; then update the branch:` and `git branch -f <b> <o>`.
- Order: patch-list order; one entry per branch.
- No block when there is no entry.

Removed from human output (FR-013a): the inline `; undo: …` after a move line, the divergence lines under a rebase result and under the merge phase's warning, the held-copy notes with their commands, and the held reason with its command on a rebase result's line. The merge phase's warning stays as one line: `warning: <p>: diverged from origin/<b>; using the local copy (N local-only commits)` (without the count when the commits cannot be listed). A held older copy's rebase result line reads `<p>: skipped: the local branch is an older copy of origin/<b>`.

## Stops (FR-014)

A stopped build or rebase run writes the block into `report.md`. The stop's terminal output keeps its spec 007 layout.

## `debaser status` (FR-017)

Cells: `older copy of origin` and `older copy, checked out` in the dim style; `! diverged from origin` keeps its warning style.

Hints below the table: the block with the heading `own branches:` and status wording (`the next build uses …`). For a held older copy whose worktree has it checked out (not rebasing or bisecting), the label reads `update the worktree, or build with --in-worktree once it has no uncommitted changes:`. Relative paths as in the terminal; short ids.

## Exit codes and JSON

Unchanged. `replacedLocal` appears for a worktree move wherever spec 008 puts it for a move.
