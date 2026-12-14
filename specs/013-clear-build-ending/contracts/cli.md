# CLI contract: the end of a run, `debaser push`, agent fixes, status, links

Placeholders: `<b>` branch name, `<p>` patch display, `<w>` worktree path (relative to the directory debaser was run from when inside it, otherwise absolute; always absolute in `report.md`; as spec 011), `<id>` short commit id (git's unique abbreviation via `git::short_ids`), `<ids>` short ids joined by `, `, `<n>` a count, `<reason>` git's refusal or error line (`push::refusal_line`, research R3), `<log>` absolute path of a push log, `<report>` absolute path of `report.md`. Commands are shell-quoted with `rebase::push::word`. Singular and plural follow the count (`1 branch`, `2 branches`).

"Terminal" means standard output is a terminal debaser draws in (no `NO_COLOR`, `TERM` not `dumb`), where the live view runs (research R1).

## Which ending (FR-001)

| Run | Terminal, no `--verbose` | Terminal with `--verbose` | Not a terminal, or `--json` |
|---|---|---|---|
| build, rebase, continue (ends without a stop) | card: bars, timings, counts, then the short ending | card: bars, timings, counts, then the details | the details (stdout; stderr with `--json`) |
| a stop (spec 007), an error | unchanged | unchanged | unchanged |

## The short ending (FR-003 to FR-007)

Drawn by the card after today's head line, bar, stage timings, `branches` and `patches` counts and token line (all unchanged). Columns: section headers at 1, item markers at 3, item text at 5, item lines at 7, done lines at 3.

```text
 ✗ needs you                                      bold, red (a failure item) or amber (only "!" items); marker "!" when amber
   ✗ <item text>                                  marker red; text may wrap
       <command>                                  one line, never wrapped or cut by debaser
   ! <item text>                                  marker amber
       <label>: <command>
 ✓ done for you                                   ✓ green, text dim
   <done line>                                    dim
 details   <report>  · <n> handoffs  · or run with --verbose
```

- No "needs you" section when nothing needs the user; no "done for you" section when nothing is counted; the details line always (it replaces today's ` report ` row; `· <n> handoffs` only with handoffs).
- No per-branch list, log path, undo command or full commit id in the short ending (FR-007).
- The card's own list of branches that need a look and its `↻ retried … may be flaky` lines are not drawn with a short ending (they are items and a done line now); harness and upstream `↻` lines stay.

### Needs-you items, in this order (FR-005, FR-005a)

| Mark | Item text | Command line(s) |
|---|---|---|
| ✗ | `the run failed: <reason of the exit code>` (only when no item below explains the exit) | none |
| ✗ | one push: `the push of <b> to origin failed: <reason>`; several with the same reason: `<n> pushes to origin failed: <reason>` (own branches and the build branch together; one item per distinct reason with the branch name left out; in a group, a branch name inside the reason reads `<branch>`) | `debaser push <b>` for one, `debaser push` for several |
| ✗ | `<b> was not rebased: <reason>` or `<n> branches were not rebased: <reason>` (per distinct reason) | none |
| ✗ | `the after-build command failed; the build itself succeeded` | none |
| ✗ | `the publish to <target> was refused: it has commits debaser did not publish` | `debaser publish --adopt` |
| ✗ | `the publish to <target> failed: <reason>` | `debaser publish` |
| ! | `<n> branch has agent fixes to review and was not pushed; the details say how to reject them` (plural: `branches have … and were not pushed`) | one `<b>: git show <id>` line per fix commit, then `accept and push: debaser push <b>...` (every listed branch) |
| ! | `<n> branch diverged from origin; the build used your local copy, and the details give the two ways out` (rebase run: `builds use your local copy`) | none |
| ! | `<n> rebased branch waits for a push` (plural: `branches wait`) | `debaser push` |
| ! | rebase run only: `<b> was left alone: <reason>` or `<n> branches were left alone: <reason>` (per distinct reason); a trailing `` ; `rebase --in-worktree` rebases it there`` is removed from the reason and becomes the command | `debaser rebase --in-worktree`, else none |
| ! | each warning the view collected during the run, without its `warning: ` prefix | none |
| ! | `<n> note and warning in the details` (plural: `notes and warnings`), for run notes and warnings no other item covers | none |

### Done-for-you lines, in this order (FR-007, FR-017)

| Line | Counts |
|---|---|
| `<n> older copy moved to origin's copy` (plural: `older copies`) | spec 011 block entries `Moved` |
| `<n> older copy left in its worktree; the build used origin's copy` (plural: `left in their worktrees`; rebase run: `builds use origin's copy`) | block entries `Held` |
| `<n> check passed only when run again` (plural: `checks`) | flaky steps on rebased branches and `flaky` events |
| `<n> branch pushed to origin` (plural: `branches`) | own pushes and the build branch |
| `pushed with accepted agent fixes: <b> (<ids>), <b> (<ids>)` | branches pushed with accepted fixes |
| the publication's line as the brief shows it today | a publish that published or found the build already published |

### Example: the corgi situation (SC-001)

Nine own branches rebased, two of them with one agent fix each (held), the other seven and the build branch refused with the same reason, eight older copies moved to origin's copy. After the head, bar, timings and counts:

```text
 ✗ needs you
   ✗ 8 pushes to origin failed: fatal: Could not read from remote repository.
       debaser push
   ! 2 branches have agent fixes to review and were not pushed; the details say how to reject them
       fix-jump-to-blocked: git show 1a2b3c4
       status-indicator-room: git show 5d6e7f8
       accept and push: debaser push fix-jump-to-blocked status-indicator-room
 ✓ done for you
   8 older copies moved to origin's copy
 details   /Users/me/src/corgi/.git/debaser/reports/20261213-101500/report.md  · or run with --verbose
```

Ten lines. On a terminal, branch names carry their links and the blue of own branches, the build branch only its link, and the report path its `file://` link.

## The details (FR-008, FR-015)

The plain summary of today, with these changes; `report.md` holds the same facts (below).

- Rebase line of a branch with agent fixes: `rebased <p>: <a> to <b> (<how>); the agent fixed its checks in <ids>, held for your review; undo: …` (unaccepted) or `…; the agent fixed its checks in <ids> (accepted); …`. A failed rebase keeps `; the harness's tries: <ids>`.
- Own pushes: `  pushed <b> to origin`; `  push of <b> refused: <reason> (<log>)` then `  retry: debaser push <b>`; `  not pushed <b>: it is the published branch` (unchanged).
- Branches not pushed (no `--push`, a no, or an ended rebase run): `  push: debaser push <b>`, one per branch (was a raw `git push` command). A branch with unaccepted agent fixes has no such line: it is in the `agent fixes to review:` block below, also when a `rebase` run is ended with `rollback`.
- The build branch: `pushed <b> to origin` (unchanged); `push of <b> to origin failed: <reason> (<log>)` then `  retry: debaser push <b>` (was `push to origin failed: <git's whole output>`).
- No `took origin's copy of <b> (<a> to <b>)` line: the move and its undo are in the `own branches:` block once.
- Before `own branches:` (spec 011) and `report:`, the block of held branches:

```text
  agent fixes to review:
    fix-jump-to-blocked: not pushed until you accept the agent's fixes
      look at them:
        git show 1a2b3c4
      accept them and push:
        debaser push fix-jump-to-blocked
      reject them and keep the rebase:
        git -C .claude/worktrees/fix-jump-to-blocked reset --keep 9f8e7d6
    status-indicator-room: not pushed until you accept the agent's fixes
      look at them:
        git show 5d6e7f8
      accept them and push:
        debaser push status-indicator-room
      reject them and keep the rebase: later commits on the branch are yours, so delete only the line of 5d6e7f8 in the editor (this checks status-indicator-room out here first):
        git rebase -i 2c41f0e status-indicator-room
```

A branch that kept agent fixes without a rebase that waits for a push (a branch rebased in its own worktree whose worktree changed during the checks) has no `accept them and push:` way, and the short ending's `accept and push:` line leaves it out: `debaser push` would find nothing to push; its fixes are held until its next rebase.

Reject command (FR-015): fixes are the newest commits: `git -C <w> reset --keep <base>` with a worktree, `git branch -f <b> <base>` without; other commits after the first fix: label `reject them and keep the rebase: later commits on the branch are yours, so delete only the line(s) of <ids> in the editor:` and `git -C <w> rebase -i <base>` with a worktree, or the label with `(this checks <b> out here first)` and `git rebase -i <base> <b>` without. Indentation 2, 4, 6, 8 as spec 011's block; a command line holds the command alone.

Corgi example (plain output, abridged):

```text
debaser: built debaser on upstream 4f5e6d7 with 23 patches
  rebased fix-jump-to-blocked: 3493bd2 to 8c1d2e3 (harness); the agent fixed its checks in 1a2b3c4, held for your review; undo: git branch -f fix-jump-to-blocked refs/debaser/rebase-backup/fix-jump-to-blocked
  rebased sidebar-teammates: 056d569 to 7e8f9a0 (clean); undo: git branch -f sidebar-teammates refs/debaser/rebase-backup/sidebar-teammates; push refused
  …
  push of sidebar-teammates refused: fatal: Could not read from remote repository. (/Users/me/src/corgi/.git/debaser/reports/20261213-101500/rebase/sidebar-teammates-push.log)
  retry: debaser push sidebar-teammates
  …
  push of debaser to origin failed: fatal: Could not read from remote repository. (/Users/me/src/corgi/.git/debaser/reports/20261213-101500/push.log)
  retry: debaser push debaser
  agent fixes to review:
    …
  own branches:
    sidebar-teammates: took origin's copy (3493bd2 to 056d569)
      undo:
        git branch -f sidebar-teammates 3493bd2
    …
  report: /Users/me/src/corgi/.git/debaser/reports/20261213-101500/report.md
```

### `report.md`

- `## Pushes` after `## Rebased branches`, only when something was pushed, refused, held or left waiting: `- pushed <b> to origin`, `- push of <b> refused: <reason> (log: <basename>); retry: \`debaser push <b>\``, `- <b> waits for a push: \`debaser push <b>\``, `- <b> is held for review of its agent fixes (see "Agent fixes to review")`, and the build branch's line.
- `## Agent fixes to review` before `## Own branches`, only with held branches: the block above with absolute paths, each command in a fenced code line as in "Own branches".
- PRs, own branches, the build branch and commits known to be on origin are Markdown links (FR-019).

## Progress lines during a run

| When | Line (stderr in plain output, the log in the live view) |
|---|---|
| a due branch with unaccepted fixes, before the push question | `holding back <b>: the agent fixed its checks in <ids>; review them first (git show <id>)` (replaces `review <b> before pushing: …`) |
| a branch pushed with fixes accepted by `--accept-fixes` | `pushing <b> with the agent's fixes in <ids> (--accept-fixes)` |
| the push | `pushing <b>, <b> to origin` (unchanged; held branches are not named) |

The push question names only the branches that are pushed: `Force-push <n> rebased branch(es) to origin (<b>, <b>)? [y/N] ` (unchanged text). With nothing left to push, no question.

## `debaser push` (FR-009 to FR-011, FR-014)

```text
debaser push [--accept-fixes] [<branch>...]
```

Order: own branches in patch-list order, then the build branch. Output on stdout:

| Case | Headline | Lines |
|---|---|---|
| all pushed | `debaser: pushed <n> branch(es) to origin` | one line per branch |
| some refused or held | `debaser: pushed <k> of <n> branches waiting for a push` | one line per branch |
| nothing waiting (named or not) | `debaser: nothing waits for a push` | `  <b>: nothing to push` per named branch, and for the build branch when it moved since its push failed (during a question) |

Lines:

- `  pushed <b> to origin`, or `  pushed <b> to origin with the agent's fixes (<ids>)` when it had fixes;
- `  push of <b> refused: <reason> (<log>)` then `  retry: debaser push <b>` (own branch; the log under `reports/push-<stamp>/rebase/`);
- `  push of <b> to origin failed: <reason> (<log>)` then `  retry: debaser push <b>` (the build branch; `reports/push-<stamp>/push.log`);
- held (unnamed, no `--accept-fixes`, no terminal or a no):

```text
  not pushed fix-jump-to-blocked: the agent's fixes wait for your review
    git show 1a2b3c4
    accept them and push: debaser push fix-jump-to-blocked
```

Question on a terminal, once per held branch (plain `debaser push`, FR-014):

```text
fix-jump-to-blocked has fixes the agent made after its rebase:
  1a2b3c4 fix: pass test on upstream 4f5e6d7
Accept them and push fix-jump-to-blocked? [y/N] 
```

Errors (exit 1, nothing pushed):

| Case | Message |
|---|---|
| a run is running or stopped (FR-009a) | today's `debaser: a run is stopped or in progress; resume it with \`continue\` or undo it with \`rollback\`` with its lines |
| unknown names | `debaser: <name> is neither an own branch of the patch list nor the build branch` (several: `<a>, <b> are neither own branches of the patch list nor the build branch`) |
| unreadable fix record | `debaser: cannot read <dir>/fixes.json: <error>; fix or remove it: it records which agent fixes wait for review` |
| no origin remote | `debaser: there is no origin remote to push to` |

Exit codes: 0 when every waiting or named branch was pushed or held for review; 1 when a push was refused or failed (FR-010), or on the errors above.

## `debaser status` (FR-002, FR-021, FR-021a)

Cell of a pending branch with unaccepted fixes: `! rebased, fixes to review` (warning style, as `! rebased, push pending`). PATCH column and Conflicts section: names in their kind color and linked (terminal only).

Hints on a terminal without `--verbose`:

```text
3 rebased branches and the build branch wait for a push: debaser push
2 rebased branches have agent fixes to review before they are pushed:
  fix-jump-to-blocked: git show 1a2b3c4
  status-indicator-room: git show 5d6e7f8
  accept and push: debaser push fix-jump-to-blocked status-indicator-room
  status --verbose shows how to reject them
```

Variants: `1 rebased branch waits for a push: debaser push`; without the build branch, `… branches wait for a push: debaser push`; only the build branch, `the build branch <b> waits for a push: debaser push`. Hint text dim; the `git show` and `accept and push` lines undimmed (commands to copy, as spec 011's block). The other hints (behind upstream, in a worktree, older copies, own-branch note) and spec 011's `own branches:` block are unchanged.

With `--verbose`, or not a terminal:

```text
mine was rebased earlier; push it with: debaser push mine
the build branch debaser was not pushed by the last build; push it with: debaser push debaser
  agent fixes to review:
    fix-jump-to-blocked: not pushed until you accept the agent's fixes
      look at them:
        git show 1a2b3c4
      accept them and push:
        debaser push fix-jump-to-blocked
      reject them and keep the rebase:
        git -C .claude/worktrees/fix-jump-to-blocked reset --keep 9f8e7d6
```

The `was rebased earlier` hint is not given for a branch with unaccepted fixes (the block names it). Indentation of the block in `status`: 2, 4, 6, 8, as spec 011's `own branches:` block that follows it in `status`.

## Help (FR-024)

New whole lines in `debaser --help` (0.1.2's lines unchanged; the parity runner removes these, `ADDED_USAGE_LINES`):

```text
  build --accept-fixes  with a push, also push own branches whose checks the
                        agent fixed; their fixes count as accepted
```

after the `build --publish` lines;

```text
  rebase --accept-fixes
                        the same for rebase --push
```

after the `rebase --skip-branch` lines;

```text
  push [--accept-fixes] [<branch>...]
                        push the rebased own branches and the build branch
                        that wait for a push; naming a branch accepts its
                        agent fixes, --accept-fixes accepts them all
```

after the `publish` lines;

```text
  status --verbose      show the hints for each branch
```

after the `status` lines; and after the live-view paragraph:

```text
At the end, the live view says what needs you; --verbose prints the details.
```

`--agent-help` (`cli/agent-help.md`) gains a step:

~~~markdown
5. Push what waits only when the user asks for it.

   ```sh
   debaser status --json
   debaser push <branch>
   ```

   `patches[].rebaseDetail` of kind `pending` names branches waiting for a
   push; `fixes` lists the agent's fixes on them, and `fixesAccepted: false`
   means nobody accepted them yet. Naming a branch accepts its fixes; never
   run its `command`, which pushes them unasked. Pass `--accept-fixes` only
   when the user said so.
~~~

Usage errors: `status --verbose` is accepted; `push` accepts only `--accept-fixes` and branch names.

## Links and colors (FR-018 to FR-020)

Only on a terminal; plain output carries no escape code.

| Name | Page | Color |
|---|---|---|
| PR (`#12`, `owner/repo#12`) | `https://github.com/<repo>/pull/<n>` | cyan |
| own branch | `<origin>/tree/<b>` (origin on github.com) | blue |
| fork branch | its fork's `tree/<b>`, as the PATCH column | magenta |
| build branch | `<origin>/tree/<b>` | unchanged style |
| commit known on origin (origin's copy in the block, a pushed tip, a pushed fix) | `<origin>/commit/<sha>` | unchanged |

Where: live rows (rebase and merge items), the card and short ending, the details, the `own branches:` and `agent fixes to review:` blocks, push lines, `debaser push`, the `status` table, hints and Conflicts section, and `list`. `report.md`: the same names as Markdown links.

## Exit codes

Unchanged for every command, with two additions: a build or `rebase` run whose only unpushed branches were held for review exits 0 (FR-022); `debaser push` exits 0 or 1 as above.
