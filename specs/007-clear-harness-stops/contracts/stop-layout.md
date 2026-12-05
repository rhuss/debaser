# Contract: Stop layout

The text debaser prints when a run stops, in plain output (standard output) and in the live view's end card. Both render the same `StopView` (data-model.md) in the same order (FR-010). Paths below are shortened with `…` for this document only; debaser prints them in full.

## Order

1. Headline
2. Cause line, with the quoted harness line after `It said:` (when there is a harness cause)
3. `To fix it:` block (when `fix` is not empty)
4. `Or …` by-hand block
5. Further ways on: `Or let an agent do it:` (a stop without a `To fix it:` block that wrote an agent prompt), `Or skip this branch:` (rebase)
6. `Undo the run: debaser rollback`
7. Details block

Blocks are separated by one empty line. Commands in a block are indented four spaces; their explanations start in one column, four spaces after the longest command; a command wider than 48 columns (a ready-to-run harness call) sets no column, and its explanation follows it after four spaces. Details labels are indented two spaces and padded to the longest label plus two spaces, where `Harness log` counts as a label of every stop, so the values of every stop start in column 15 (the longest label being `Harness log` unless a stop has a longer one).

## Plain output

Harness not logged in, at a merge conflict (exit 5):

```text
debaser stopped: the harness could not resolve the conflict in 010-workspace-auto-order
  claude-private is not logged in. It said: Not logged in · Please run /login

  To fix it:
    claude-private auth status    check the login in this terminal
    claude-private                then /login, if it is not logged in
    debaser continue              ask the harness again

  Or resolve the conflicts yourself in the build directory, git add the files, then:
    debaser continue

  Undo the run: debaser rollback

  Conflicts    010-workspace-auto-order: src/runtime.ts, src/server.ts
  Build dir    /Users/…/corgi-debaser
  Report       /Users/…/reports/20261205-120845/report.md
  Handoffs     /Users/…/reports/20261205-120845/handoffs/ (4 files)
  Harness log  /Users/…/reports/20261205-120845/prompts/02-conflict.log
```

Merge conflict without a harness (exit 2):

```text
debaser stopped: merge conflict in left

  Resolve the conflicts in the build directory, git add the files, then:
    debaser continue

  Or let an agent do it:
    cd <ROOT>/clone-debaser && claude -p 'Follow the instructions in …/fix-conflict.md'

  Undo the run: debaser rollback

  Conflicts    left: a.txt
  Build dir    <ROOT>/clone-debaser
  Report       <DIR>/reports/20261104-100000/report.md
  Handoffs     <DIR>/reports/20261104-100000/handoffs/ (2 files)
```

A step that fails only on the patched tree (exit 3):

```text
debaser stopped: typecheck failed
  failing: src/a.ts(3,1): error TS2304

  Fix it in the build directory (or commit the fix), then:
    debaser continue

  Or let an agent do it:
    cd <ROOT>/clone-debaser && claude "$(cat <DIR>/reports/20261104-100000/fix-typecheck.md)"

  Undo the run: debaser rollback

  Step         typecheck
  Caused by    a and b only together
  Command      sh -c …
  Log          <DIR>/reports/20261104-100000/steps/typecheck.log
  Build dir    <ROOT>/clone-debaser
  Report       <DIR>/reports/20261104-100000/report.md
  Handoffs     <DIR>/reports/20261104-100000/handoffs/ (2 files)
```

Harness out of attempts, every try timed out (exit 5):

```text
debaser stopped: the harness could not fix typecheck in 3 attempts
  the harness timed out after 900s in every attempt

  To fix it:
    harness.timeout_seconds in <DIR>/patches.json    raise the time limit
    debaser continue                                 ask the harness again

  Or fix it yourself in the build directory, then:
    debaser continue

  Undo the run: debaser rollback

  Step         typecheck
  …
```

Upstream broken (exit 4): headline, `failing:` line, and `Roll back, then build again once upstream is fixed:` with `debaser rollback` as the by-hand block, without `continue` (as today) and without a separate undo line, then the details.

Rebase conflict (exit 2, or 5 when the harness was involved): headline, the rebase's problem or the harness cause, `Resolve the conflicts in the worktree, git add the files, then:` with `debaser continue`, `Or skip this branch:` with `debaser continue --skip-branch`, and for a harness that failed to run `Fix the harness for the next run:` with its fix commands but no `debaser continue` (a rebase run's `continue` needs the files resolved and does not ask the harness again), `End the rebase run: debaser rollback`, and the details Conflicts, Worktree, Report, Handoffs (and Harness log).

A `continue` that finds the conflict still unresolved (exit 2) prints the same layout: `debaser stopped: <patch> still has unmerged files`, the by-hand block, undo, and the details Conflicts and Build dir.

## Headlines

| Stop | Headline |
|---|---|
| merge conflict, no harness | `merge conflict in <patch>` (unchanged) |
| harness broken at a conflict | `the harness could not resolve the conflict in <patch>` |
| harness out of attempts at a conflict | `the harness could not resolve the conflict in <patch> in <n> attempts` (unchanged) |
| step failed | `<step> failed` (unchanged) |
| harness broken at a step | `the harness could not fix <step>` |
| harness out of attempts at a step | `the harness could not fix <step> in <n> attempts` (unchanged) |
| acceptance check | as above with `the acceptance check of <patch>` |
| rebase conflict | unchanged wording |
| upstream broken | unchanged wording |

The words `the harness failed to run on …: it exited …` no longer appear in a headline; the cause line carries them.

## Cause lines

| HarnessFailure | Cause line |
|---|---|
| NotLoggedIn | `<cmd> is not logged in. It said: <quote>` |
| CommandNotFound | `<cmd> could not find a command it needs. It said: <quote>` |
| TimedOut | `the harness timed out after <N>s in every attempt` |
| Unrecognized | `the harness exited <code>. It said: <quote>` or `the harness exited <code> and printed nothing`; a failure its stream reported: `the harness failed. It said: <quote>` |
| (harness ran, result rejected) | `the harness's last attempt was rejected: <reason>` (no fix block; resolving by hand and `debaser continue` as today) |

A failing step's `failing:` summary is the cause line of a stop that has no other cause; a stop with a harness cause lists it as the `Failing` detail instead.

The harness named in the cause and the fix commands is the one that ran the task (a `harness.tasks` override included); in commands its program is resolved against the build directory when it is a path, and quoted for the shell. The ready-to-run harness command is `cd <build dir> && <harness> <prompt>` (a rebase's worktree for a rebase): the prompt is the stop's `fix-conflict.md` or `fix-<step>.md`; an acceptance check and a rebase, which write no such prompt, use the failed call's own prompt (`prompts/NN-<task>.md`).

## End card

```text
✗ stopped after 0:23 at merge 1/10: the harness could not resolve the conflict in 010-workspace-auto-order
 010-workspace-auto-order  src/runtime.ts, src/server.ts · 1 try · 0 tok
   try 1 ✗ not logged in
  claude-private is not logged in. It said: Not logged in · Please run /login

  To fix it:
    …
```

- The item row and try rows stay (they show which patch and how many tries), but a try whose reason equals the stop's cause shows the short failure name (`not logged in`, `command not found`, `timed out`, `failed`, or `rejected` for a rejected try the cause quotes) instead of the harness's text (FR-006). An item without tries drops a detail that repeats the headline or the cause.
- Below them, the card prints the plain layout's lines 2 onward, with the same blocks and the same alignment; labels are dim, paths are hyperlinks as today.
- Prose lines wrap at spaces only; a word wider than the terminal runs on for the terminal to soft-wrap. Command and path lines are never broken by debaser (FR-007).

## Unchanged

`--json` output, exit codes, `report.md`, handoff files and prompt files (FR-012). The standard error progress lines are unchanged.
