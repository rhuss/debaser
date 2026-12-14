# Research: A clear end of a build, `debaser push`, reviewed agent fixes, and clickable links

All paths are under `crates/debaser/` unless they start with `specs/`, `docs/` or `tests/`.

## R1: Which ending a run prints (FR-001, FR-002, correcting a spec assumption)

**Today.** `cli/main.rs:64-67` sets `Io.color` when standard output is a terminal, `NO_COLOR` is empty and `TERM` is not `dumb`; `Io.terminal` (:74) is about standard input and only chooses the asker (:169-173). The live view starts only with `ctx.color` and without `--json` (`cli/commands/mod.rs:113`). Without a view, `end_plain` (:273-294) prints `Outcome.lines`. With a view, the card (`live/render.rs:1328`) prints `End.brief`, or `End.lines` when there is no brief (:1632-1635). `--verbose` is never stored in the run: it reaches only `LiveOptions.verbose` (`cli/commands/mod.rs:120`), which pins the view above the log (`live/view.rs:38`). Plain output is the same with or without it. `finish` (`run/finish.rs:110-112`, :211) and `rebase_loop` (`run/rebase_phase.rs:430-435`) are the only producers of a brief; `continue` ends through them too.

**Decision.**

- The short ending is a property of the end card. It is shown when the live view runs (standard output is a terminal with colors, no `--json`) and `--verbose` is not given. Every other case prints the details: plain output (`end_plain`, unchanged path), `--json` (details on stderr as today), and the card with `--verbose`.
- `end_view` (`cli/commands/mod.rs:207-220`) drops the ending from the `End` event when `opts.verbose`; the card then draws `End.lines` (the details) after its bars and counts, exactly as it draws them today when there is no brief. `--verbose` stays out of `run.json`: it belongs to the invocation, so `continue --verbose` shows the details of a run started without it.
- A terminal without colors (`NO_COLOR`, `TERM=dumb`) has no live view today and keeps the details. The spec gains one assumption that says so: "a terminal" in this spec is a terminal debaser draws in (standard output a terminal, `NO_COLOR` not set, `TERM` not `dumb`), the condition under which it shows its live view, colors and links today. The same meaning applies to `status` (FR-002, FR-021).

**Rationale.** FR-003 requires the short ending to keep the card's stage bars, timings and counts, which only exist in the live view. Tying it to `ctx.color` needs no new terminal probe, and the integration tests that answer questions on a pty with `NO_COLOR=1` (`With::answers`, `tests/integration/common.rs:405-491`) keep checking the full text they check today.

**Alternatives considered.** A new `Io.tty` (standard output a terminal regardless of colors) with a plain-text rendering of the short ending: more code, a second rendering of the same section, and a terminal without colors would get a short ending without the stage bars it is supposed to follow. Storing `--verbose` in `run.json`: `continue` already takes its own `--verbose`, and a stored flag would contradict it.

## R2: The short ending's model and where it is built (FR-003 to FR-007)

**Today.** The brief is a list of plain strings: `push::attention` (`rebase/push.rs:97-124`) plus `finish::attention` (`run/finish.rs:365-376`), push offer lines, warnings, publication, then the spec 011 block (`run/finish.rs:110-112`, :147, :170, :182-184, :211; `run/rebase_phase.rs:474-478`). The card draws it with `plain_lines` (`live/render.rs:1333-1335`, `wrap`), except lines indented by exactly 8 spaces, which it draws unwrapped as commands (:1640-1641). Before it, the card lists the branches that need a look (:1560-1595) and one `↻ retried` line per retry (:1596-1630); after it, a ` report ` row (:1653-1669).

**Decision.**

- A new module `run/ending.rs` holds the model and its builder; it returns data and prints nothing (boundary lint):
  - `Ending { needs: Vec<Need>, done: Vec<String>, report: String, handoffs: u32 }`;
  - `Need { severity: Severity, text: String, lines: Vec<NeedLine> }`, `Severity::{Failure, Look}`;
  - `NeedLine { label: Option<String>, command: String }`: a command line, with an optional label before it (`<branch>: git show <id>`, `accept and push: debaser push a b`).
- `Outcome.brief: Option<Vec<String>>` (`cli/outcome.rs:15`) and `RunEvent::End.brief` (`live/events.rs:187`) become `ending: Option<Ending>`. `end_from_outcome` (:211-230) copies it, and so does the card's copy of the end (`Ended` in `live/state.rs`, `LiveState.ended`). `warned()` (`cli/commands/mod.rs:171-202`) still prepends the warnings the view collected to `lines` (the details), and turns each into one `Look` item of its own in the ending (`Ending::add_warnings`) instead of prepending lines to the brief.
- `finish` and `rebase_loop` build the ending with `ending::of_run(ctx, run, kind, &extra, &names)` (tasks.md Interfaces) right after the report is written, from the run state (`run.rebased`, `run.events`, `run.branch_push`, `run.publication`, R6, R7) plus what the run state does not hold (the after-build result, the collected warnings).
- The card (`live/render.rs:1328`) draws an ending in place of the brief:
  - the header line ` ✗ needs you` or ` ! needs you`, bold, in `RED` or `AMBER` (:87-88) by the most severe item;
  - each item's marker `✗` (`RED`) or `!` (`AMBER`) and its text through `wrap` (text may wrap);
  - each `NeedLine` as one unwrapped line through `cleaned` (as :1641 does), so a command is never cut by debaser;
  - ` ✓ done for you` with `✓` in `GREEN` and the text dim, then each done line dim;
  - the last line ` details   <report.md>  · <n> handoffs  · or run with --verbose`, label dim, the path linked with `file_url` as the report row is today.
- With an ending, the card no longer prints its own list of branches that need a look (:1560-1595, now items) nor its `↻` lines for flaky retries (now a done-for-you count); harness and upstream retries keep their `↻` lines. The ` report ` row is replaced by the details line. Without an ending (verbose, or any run without one, such as a stop or an error), the card is unchanged.

**Rationale.** The sections need colors per part (header, marker, dimmed section), which plain strings through `cleaned` cannot carry. A small model keeps the grouping testable without a terminal, and the card stays the only place that draws. Building it after the report keeps `report.md` and the ending reading the same state.

**Alternatives considered.** Keep a string brief with markup prefixes: the card would have to parse its own output. Render the ending in `run/` with escape codes: the card strips them (`core/text.rs:173`) and could not wrap or measure them.

## R3: "Needs you" items, severity and grouping by cause (FR-004, FR-005, FR-005a, FR-006, FR-013)

**Today.** A refused own push keeps git's first refusal line in the summary only (`rebase/push.rs:73-83`), while the brief drops it (:114-120). The build branch's failed push prints git's whole output (`run/finish.rs:166-170`). Fixes are announced per branch (`rebase/push.rs:103-113`, `run/rebase_phase.rs:253-263`).

**Decision.** Items, in this order (failures first, FR-005), each with at most one command except the fixes item:

| Severity | Item | Source | Command |
|---|---|---|---|
| `✗` | the run failed, when the exit is not 0 and no other failure item explains it | `reason` of `write_report` | none |
| `✗` | pushes refused or failed, one item per distinct reason | `RebaseResult.push == Refused`, `RunState.branch_push` (R6) | `debaser push` (one branch: `debaser push <b>`) |
| `✗` | branches not rebased, one item per distinct reason | `RebaseOutcome::Failed` | none |
| `✗` | the after-build command failed | `finish` (:146-148) | none |
| `✗` | the publish was refused or failed | `run.publication` | `debaser publish --adopt` (refused), `debaser publish` (failed) |
| `!` | agent fixes to review (FR-013) | `RebaseResult.review` (R7) with `PushOutcome::Held` | one `git show <id>` line per fix, then `accept and push: debaser push <b>...` |
| `!` | real divergences, counted | spec 011 block entries `Diverged` | none ("the details give the two ways out") |
| `!` | rebased branches waiting for a push after a run without `--push` or after a no | due results with `push == None` | `debaser push` |
| `!` | in a `rebase` run, branches left alone, one item per distinct reason | `RebaseOutcome::Skipped` without `held` or `diverged` | `debaser rebase --in-worktree` when the reason ends in the in-worktree hint, else none |
| `!` | each warning the live view collected | `warned()` | none |
| `!` | other notes and warnings in the run state, counted | events `rebase-note`, `skipped-merged`, `closed-warning`, `warning` (not a divergence's), `note` | none ("see the details") |

- Same cause: a new `push::refusal_line(text)` holds today's extraction (`rebase/push.rs:73-77`: the first line starting with `!`, `error:` or `fatal:`, not "failed to push some refs", else the last line). The build branch's push uses it too, so its reason groups with the own branches'. Two items have the same cause when their reason, with every occurrence of the branch name replaced by a placeholder, is the same text. Not-rebased and left-alone reasons group the same way.
- Counting: `n` pushes counts own branches and the build branch together; the text says "the push of `<b>` to origin failed" for one and "`<n>` pushes to origin failed" for more (contracts/cli.md).

**Rationale.** FR-005a lists what must not be lost; the two catch-all items (collected warnings, other notes) make sure nothing the brief shows today disappears without a count. One extraction function keeps "the same text" well defined for both kinds of push.

## R4: "Done for you" lines (FR-007, FR-017)

**Decision.** Counted lines, in this order, each only when its count is not zero, never with a command, a log path or a full commit id:

- older copies moved to origin's copy (block entries `Moved`);
- older copies left in their worktrees (block entries `Held`), worded by run kind as the block is;
- checks that passed only when run again (`RebaseResult.flaky` and `flaky` events);
- branches pushed to origin (own pushes `Pushed` plus a pushed build branch);
- branches pushed with accepted agent fixes, naming each branch with its short fix ids (`review.accepted` and `push == Pushed`);
- the publication when it published or found the build already published (its one line, as the brief shows it today).

A divergence is not here; it is a `!` item (R3).

## R5: The details, and `report.md` (FR-008, FR-015)

**Today.** The plain summary (`run/finish.rs:381-441`, `run/rebase_phase.rs:443-479`) lists moves twice (`took origin's copy of <b>` and the block entry), prints refused pushes with `retry: git push --force-with-lease=…` (`rebase/push.rs:84`) and unpushed branches with `push: git push …` (`run/rebase_phase.rs:269`, :504), and prints the build branch's failure as `push to origin failed: <whole stderr>` (`run/finish.rs:169`). `report.md` has no push section; its "Rebased branches" item says `; push refused` without a reason (`report/report.rs:383-388`).

**Decision.**

- Every branch waiting for a push points to `debaser push <b>`: `retry: debaser push <b>` after a refusal, `push: debaser push <b>` for a branch not pushed (no `--push`, a no, a stopped run's rollback in `ended_lines`). A branch with unaccepted agent fixes never gets a bare `push:` line, since naming it accepts its fixes: it is in the `agent fixes to review:` block instead (`offer_push` holds it, `rollback_rebase` prints the block). `push_command` (`rebase/push.rs:237-247`) stays for `status --json` (R12) and for the push log's first line.
- The build branch's failure reads `push of <b> to origin failed: <reason> (<log>)` and `retry: debaser push <b>`, with git's whole output written to `<report>/push.log` as own pushes write theirs (`rebase/push.rs:78-79`).
- The move lines leave the details (`push::lines` :162-164, `finish::planned_moves` :338-352, `report.rs` `notes_items` :425-431 and the move items of "Rebased branches"): the spec 011 block entry states the move and its undo once. The rebase line's `; pushed` and `; push refused` stay: they are the branch's state, while the push line carries the reason, the log and the command once.
- A new block `agent fixes to review:` (2/4/6/8 indentation, commands alone on their line, as spec 011's block) comes before `own branches:`, one entry per held branch: `look at them:` with one `git show <id>` per fix, `accept them and push:` with `debaser push <b>`, and the reject command of FR-015 (R7). Built by a new `rebase/fix_block.rs` next to `own_block.rs`, with the same `PathStyle` and `short_ids` inputs.
- The rebase line names fixes as `the agent fixed its checks in <ids>, held for your review` (unaccepted) or `the agent fixed its checks in <ids> (accepted)`; nothing in the recordings holds today's wording (`the harness fixed`, research of the parity scenarios).
- `report.md` (always the details) gains, only when not empty: `## Pushes` (each push with its reason, log basename and the `debaser push <b>` command, the build branch included) after "Rebased branches", and `## Agent fixes to review` (the fix block with absolute paths and fenced commands) before "Own branches".

**Rationale.** FR-008 asks for each fact once and whole commands; the block form is already how debaser prints copyable commands (spec 011). Sections that appear only when they have entries keep every other report's text.

## R6: The build branch's waiting push (FR-009)

**Today.** `finish` pushes the integration branch with `git push --force-with-lease origin <b>:<b>` only when `run.push` (`run/finish.rs:150-174`); the outcome lives only in the summary and the exit code. `run.json` is removed at the end (`clear_run`, :205), so nothing remembers a failed push.

**Decision.**

- `RunState.branch_push: Option<BranchPush>` (`pushed`, `reason`, `log`, `tip`) records the outcome for the ending and `report.md`.
- A new ref `refs/debaser/unpushed_build` (`git/refs.rs`, `_` in the name as `last_build` has, :39-44) names the build tip whose push failed. Every build that reaches `finish` updates it: set to the pushed tip when `run.push` and the push failed, deleted otherwise (pushed, or a build without `--push`).
- The build branch waits for a push when the ref exists, `refs/heads/<b>` still equals it, and origin's tracking ref `refs/remotes/origin/<b>` does not. `debaser push` deletes the ref after a successful push, and also when it finds the branch moved or already on origin.

**Rationale.** A ref keeps the commit alive, updates atomically and matches how `last_build` records the last build. The three conditions are FR-009's, read without a network call.

**Alternatives considered.** Reading the last `result.json`: it is pruned with its report and does not say whether the push has happened since. A field in a JSON record: possible, but it would duplicate a commit id that a ref already keeps reachable.

## R7: Agent fixes recorded across runs, and how they are rejected (FR-012a, FR-015, FR-016)

**Today.** A rebase's fix commits exist only in that run's `RebaseResult.fixes` (`rebase/rebase.rs:676`, :777-783, :809-820); `run.json` is removed when the run ends. The fix commit's message is `fix: pass <step> on upstream <sha7>` with a `Fixed-By: harness` trailer (:1031-1043). Fixes are always committed on top of the rebased commits during the checks, so after a first rebase they are the newest commits. A waiting push is recognized by `push_pending` (`plugins/sources/branch.rs:30-46`): `refs/debaser/rebased/<b>` is an ancestor of the local branch and `refs/debaser/rebase-lease/<b>` equals origin's copy. `rebase.rs:858-862` sets `refs/debaser/rebased/<b>` to the rebased tip, fixes included. A pending branch behind upstream is rebased again (`rebase/select.rs:439-449`).

**Decision.**

- A record file `fixes.json` in debaser's directory (`Paths::fixes()`, next to `published.json` and `builds/`) holds, per branch, the commit before the first fix, the fix commits not pushed yet (commit, subject, author time) and whether they are accepted. It is written atomically (`write_json_atomic`), read by `status` without the lock, and changed only by commands that hold the lock (build, rebase, continue, push). It is the only record that survives the run; `RebaseResult.review` (data-model) carries the state through the run and into `run.json` for `continue`.
- When a rebase ends `Rebased` (`rebase.rs` `finish`, before the ref updates at :852-877):
  - for a target that was a pending push (`t.pending == Some(true)`) with a record, one `git log --format=%H%x1f%P%x1f%at%x1f%s <upstream>..<to>` finds the rewritten copies of the recorded fixes by subject and author time, matched one to one in order (a rebase keeps both); fixes no longer found are dropped;
  - the branch's fixes are the carried ones followed by this run's; `accepted` stays true only when it was true and this run added no fix;
  - `refs/debaser/rebased/<b>` is set to the commit before the first fix (its first parent, from `%P`), or to the tip when there is no fix;
  - the record is written for the branch, or its entry removed when it has no fixes, only after the ref update succeeded: when it fails (`the branch moved while it was rebased`), the record and `rebased/<b>` stay as they were, so the branch's commits keep matching its record and it stays held. A target that was not a pending push replaces any entry (an entry left from a branch pushed by hand is not carried).
- For branches not rebased in a run (`rebased earlier, push pending`), `fixes::attach` sets `review` from the record after `select`, in `before_build` and `rebase_command` on its pending results, and in `status` and `push` on `push::waiting`'s list (pending results plus pending targets turned into results, R9): the recorded fixes that are still on the branch (one `git rev-list <base>..<tip>` per branch with an entry, `base` from the record), the base, whether the fixes are the newest commits (every listed commit is a fix), and the worktree that has the branch checked out (`snap.checked_out_in`).
- Reject (FR-015), printed in the details, `report.md` and `status --verbose`:
  - fixes are the newest commits: `git -C <worktree> reset --keep <base>` when a worktree has the branch checked out, else `git branch -f <b> <base>`;
  - other commits after the first fix: the fix commits are listed and the command is `git -C <worktree> rebase -i <base>`, or `git rebase -i <base> <b>` without a worktree (git checks the branch out first; the label says so).
- After either command the branch is still a pending push: `refs/debaser/rebased/<b>` is the base, an ancestor of what the branch now holds, so `push_pending` is unchanged. Its recorded fixes are no longer on it, so `attach` finds none and the next write drops the entry. No "rejected" state exists.
- On a successful push (`rebase/push.rs:41-48`), the branch's entry is removed with its refs; `push()` takes debaser's directory for that. `push()` itself never pushes a result whose `review` is present and not accepted (it marks it `held`), one guard for SC-003 behind the callers' own filtering.
- An unreadable `fixes.json` stops the commands that record fixes or push (`build`, `rebase`, `continue`, `debaser push`) with an error naming the file, and is a warning in `status`. Pushing a branch whose fixes cannot be told apart is never the fallback (SC-003).

**Rationale.** Subject and author time survive a rebase, unlike commit ids and patch ids (a rebase past changed surroundings changes the latter, spec 011 R1). Pointing `rebased/<b>` at the base is the one change that keeps both reject commands inside today's pending rule; it has no other reader (`refs::rebased` is read only by `push_pending`).

**Alternatives considered.** Git notes with `notes.rewriteRef`: they follow a rebase only when every `git rebase --continue` runs with that configuration, including the user's own after a stop. The `Fixed-By: harness` trailer alone: accepted and pushed fixes carry it too, and a rebase rewrites them. Skipping the rebase of a branch with unaccepted fixes: the build would merge a branch on an older upstream, and FR-012a speaks of a run that rebases it again. Extending `push_pending` to read the record: it would need debaser's directory in the fetch code (`plugins/sources/branch.rs`), for the same effect.

## R8: Holding back and accepting in `build` and `rebase` runs (FR-012, FR-014, FR-016, FR-017, FR-022)

**Today.** `offer_push` (`run/rebase_phase.rs:245-294`) prints a review line for each due branch with fixes (:253-263), asks `ForcePush` for all due branches unless `run.push` (:266), and pushes them all (:277-280).

**Decision.**

- `RunState.accept_fixes: bool` (serde default, skipped when false), set from `--accept-fixes` by `build` (`run/build.rs:96-104`) and `rebase_command` (:354), read by `finish` and `rebase_loop` after `continue` as `push` is.
- In `offer_push`, a due branch whose `review` is not accepted is held unless `run.accept_fixes`. A held branch gets `push = Some(PushOutcome::Held)` (new variant) and is left out of the question and the push. The progress line before the question becomes `holding back <b>: the agent fixed its checks in <ids>; review them first (git show <id>)`; with `--accept-fixes`, `pushing <b> with the agent's fixes in <ids> (--accept-fixes)` is printed only when the push happens.
- With `--accept-fixes` and a yes (or `--push`), the fixes of every branch about to be pushed are accepted first (record and `review.accepted`); after a no nothing is accepted (spec edge case). An accepted branch whose push is refused stays accepted.
- No due branch left after holding: no question, no push stage.
- `Pushed` gains `held: Vec<String>`. A held branch is not a refusal, so a run whose only unpushed branches were held exits 0 (FR-022); `rebase_loop` (:420) and `finish` (:114) keep deciding by `pushed.refused`.

## R9: `debaser push` (FR-009 to FR-011, FR-014)

**Today.** `publish` shows the pattern of a command outside a run: a `Verb` with `locks: true` (`cli/args.rs:180-185`), `refuse_while_running` (`run/where.rs:74-79`, exit 1), no report. Commands dispatch by name (`cli/commands/mod.rs:52-68`); positionals are read up to `Verb.positionals` (`cli/args.rs:247-249`).

**Decision.**

- `cli/args.rs`: `Opt::AcceptFixes` (`--accept-fixes`), `Options.accept_fixes`, a `Verb { name: "push", accepts: &[AcceptFixes], positionals: usize::MAX, locks: true }` (the read loop stops at the first option or the end), and `AcceptFixes` added to `build` and `rebase`. `cli/commands/push.rs` (new) is dispatched as `"push"`; `Command::of` gives it no live view.
- Order of work: `refuse_while_running`; load `fixes.json`; `select` with `RebaseMode::All` and `SelectOpts::default()` (no fetch, as `status` does, after `ask_gh_ahead`, with the upstream tip `status` reads); the waiting list `push::waiting` (below); `fixes::attach` on that list, after the conversion, so a pending branch behind upstream again keeps its unaccepted fixes held (SC-003); the build branch's state (R6). Each name must be an own branch `select` saw (a result or a target) or the list's branch; otherwise the command fails before pushing anything (FR-009a, exit 1).
- What waits: results with `pending == Some(true)` and targets with `pending == Some(true)` (a pending branch behind upstream again), turned into results with `to = from` as `select` does for pending results (:424-427), in patch-list order (`push::waiting`, which `status` uses too, R10), then the build branch. With names, only those; a named branch that does not wait (a pinned branch patch included) gets `<b>: nothing to push`.
- Fixes: a named branch's fixes are accepted (FR-014). Unnamed: accepted with `--accept-fixes`; else in a terminal (`ctx.asker.terminal()`) a new `Question::AcceptFixes { branch, shown }` per branch (yes accepts and pushes, no skips); without a terminal the branch is skipped with a note and never asked.
- Pushing reuses `rebase::push::push` (same lease, same ref and record clean-up, and `published_own_branch` as `offer_push` passes it, so the published branch is never pushed) and, for the build branch, the command of `finish` with the same log. Logs go to `reports/push-<stamp>/` (`new_report_dir(ctx, "push-")` creates it; it is removed again when no push was refused); `report::prune` (`report/report.rs:929-937`) keeps the newest of `push-` directories as it does for `rollback-`.
- Exit 0 when everything waiting or named was pushed or held for review; 1 when a push was refused (FR-010). Nothing waiting: `debaser: nothing waits for a push`, exit 0 (FR-011).

**Rationale.** `select` without fetching is how `status` decides own branches and pending pushes, and both read the waiting list through `push::waiting`, so `status` and `push` cannot disagree. The lease protects against an origin that moved since; no fetch is needed to push safely.

## R10: `status`, short and `--verbose` (FR-002, FR-021, FR-021a)

**Today.** `status` accepts `--fetch` and `--json` only (`cli/args.rs:186-191`). Each pending branch gets `<p> was rebased earlier; push it with: <git push …>` (`views/status.rs:399-404`); the cell reads `! rebased, push pending` (:239); the spec 011 block follows the hints, undimmed (:425-429).

**Decision.**

- `status` accepts `--verbose`. `View` gains `short: bool` (`ctx.color && !o.verbose`, R1), the build branch's waiting push and each pending branch's `review`. What waits is `push::waiting`'s list (R9): a pending branch behind upstream again keeps its `behind upstream` row and JSON (today's structure), and is counted or named in the hints like any pending branch, with its fixes (FR-021a).
- Short: one hint `<n> rebased branch(es) [and the build branch] wait for a push: debaser push` for pending branches without unaccepted fixes and the build branch; one hint for branches with unaccepted fixes, followed by one undimmed `<b>: git show <id>` line per fix and one `accept and push: debaser push <b>...` line, and the dim note that `status --verbose` gives the reject commands. The other hints are already grouped and stay.
- Verbose or not a terminal: per-branch hints as today with `debaser push <b>` in place of the raw command; each branch with unaccepted fixes gets the fix block of R5 (status wording); the build branch gets `the build branch <b> was not pushed by the last build; push it with: debaser push <b>`.
- The cell of a pending branch with unaccepted fixes reads `! rebased, fixes to review` (same warning style). The spec 011 block is unchanged in both views.

## R11: Links and colors (FR-018 to FR-020)

**Today.** `live/term.rs:160` `link(text, url, on)` writes OSC 8 when `on`; `views/list.rs:16` `patch_link` links an own branch only when origin's push target starts with `github.com/`; PRs link to `https://github.com/<repo>/pull/<n>` (`plugins/sources/pr.rs:47`), fork branches to their fork (`plugins/sources/fork_branch.rs:209`). Only the `list` and `status` PATCH columns, the status Conflicts section (`views/status.rs:392`) and the live view's ids (`live/render.rs:1072`, :1400, :1555, :1582) are linked. `kind_tone` (`views/list.rs:27`) colors `list` only; status's PATCH cell has no tone (`views/status.rs:344`). The live view finds origin with a crude `fork_path` (`run/live.rs:101`) that does not lowercase or handle `ssh://`. No commit page is ever linked. The card strips every escape from its lines (`cleaned`, `core/text.rs:173`).

**Decision.**

- A new `views/names.rs` holds `Names`, built once per command from the patch list and the snapshot: origin's web base `https://github.com/<owner>/<repo>` from `remote_target(snap, "origin", Push)` when it starts with `github.com/` (as `patch_link` decides today; `run/live.rs` `fork_path` is replaced by it), each patch's source by display, and a mode (`Plain`, `Terminal`, `Markdown`). Methods: `patch(display)`, `branch(name)` (an own branch, kind color blue), `build_branch()` (link only, its style unchanged, FR-020), `commit(full, shown)` for commits known to be on origin. `Plain` returns the text; `Terminal` returns `paint` plus `link` when `ctx.color`; `Markdown` returns `[text](url)`. Without a page, the text alone (FR-019).
- Commits known to be on origin: origin's commits of the spec 011 block (`Replaced.origin`, `Held.origin`, `Divergence.origin`), the tip of a branch pushed in this run, and the fix commits of a branch pushed in this run. Page: `<base>/commit/<sha>`.
- Every builder of lines that names patches, branches or such commits takes `&Names`: `push::lines`, `line_of`, `push`, the push lines of `offer_push`, `finish::summary`, `rebase_run_lines`, `ended_lines`, `own_block::lines`/`markdown`, `fix_block`, `ending::of_run`, `views/status.rs` (PATCH cell tone from `kind_tone`, now public, hints, Conflicts) and `cli/commands/push.rs`. `report.rs` uses the `Markdown` mode, so `report.md` carries Markdown links.
- The card parses the two escape forms debaser itself writes in run output, `term::paint`'s SGR codes and `term::link`'s OSC 8, into `Seg` tones and URLs (a new `styled(line)` in `live/render.rs`), and still drops every other escape. Progress lines and child output stay cleaned as today.
- Live rows: `RunEvent::Begin` gains `tones: BTreeMap<String, Tone>` (patch displays by kind), and the rebase stage's `Stage` start carries links and tones for own branch ids that are not patch displays (an own PR's head branch), through the existing `links: Option<Links>` (`live/events.rs:138-139`) and a new `tones` beside it. Item ids are drawn with their tone and link.

**Rationale.** Embedding links in lines debaser builds keeps one text for plain output, the terminal and the card; the parser only accepts sequences debaser writes. Without colors no escape is written at all, so plain output and the parity recordings of plain runs keep their bytes.

**Alternatives considered.** Linking names in the card by matching words against known names: a branch called `main` or `test` would link words in reasons. Structured lines everywhere: every summary builder would change type for no gain over the parser.

## R12: JSON and exit codes (FR-010, FR-022)

**Finding.** `result.json` entries are built field by field (`report/report.rs:756-799`); `status --json` serializes `Own` as `rebaseDetail` (`cli/commands/status.rs:429`), whose `pending` variant carries the raw `command`.

**Decision.** Only optional additions (contracts/json.md): `fixes` and `fixesAccepted` on `result.json` entries of own patches whose branch has agent fixes in this run's result; `fixes` and `fixesAccepted` on `rebaseDetail` of kind `pending`; a top-level `unpushedBuild` in `status --json` when the build branch waits. `rebaseDetail.command` keeps the raw git command (structure kept). `debaser push` has no `--json`. Exit codes: unchanged, plus `debaser push` (0, or 1 on a refusal, a usage error or a run in progress) and exit 0 for a run whose only unpushed branches were held (R8).

## R13: Parity (FR-023, SC-005)

**Finding.** Parity scenarios run plain unless they set `tty` (26 scenarios, `tests/support/scenario.rs:108-129`); a tty run records `N.pty` and `N.screen`. Recordings that change on purpose:

- every finished live card (the details line replaces the report row; tones on rows): `live-build-sizes`, `live-continue-conflict` (run 4, a `continue` that finishes), `live-continue-rebase`, `live-continue-step`, `live-long-run`, `live-narrow`, `live-plain-terminal` (its colored runs), `live-question-push`, `live-question-trust`, `live-rebase-sizes`, `live-resize`, `live-unicode-names`, `live-verbose`, `rebase-push-no`, `rebase-push-yes`, `selfcheck`;
- live rows only (own branch ids now blue in the pty stream, no finished card): the v2 pin `live-stop-narrow`;
- plain runs with `push: git push …` or `retry: git push …` lines: `build-in-worktree/3`, `build-rebase-modes/5,6`, `rebase-basic/2,3`, `rebase-pending-worktree/2,3`, `rebase-push-refused/2`, `rebase-json/3` (stderr), and the v2 pins `live-rollback/10`, `rebase-continue-skip-branch/5` (`recipe-repo-0-1-x/3` has the line only in its 0.1.x recording, which `compare = "none"` never compares; its v2 pin has none);
- `report.md` gaining `## Pushes` with nothing else changed: `build-push/3` (the build branch pushed by `build --push`), besides the scenarios above whose reports name a push or a waiting branch;
- status push hints: `live-question-push/4:11`, `rebase-push-no/3:11`;
- `report.md` with Markdown links: every scenario whose report names a PR (`pr::link` always gives a github.com page);
- the usage text: a new usage block (R14).

**Decision.**

- A new tag `ending` (`tests/support/scenario.rs:18`, `strictness`, `pins_v2`) works like `stop-layout` for terminal output (the pty and screen files are compared with `expected-v2/` only, `parity.rs:494`) and, against 0.1.x, compares plain stdout and stderr with a new mask `cut_push_commands` (`tests/support/mask.rs`) that removes `push:` and `retry:` lines and the status hint `was rebased earlier; push it with:` on both sides, and removes the `## Pushes` and `## Agent fixes to review` sections from `report.md`. Every scenario above gets the tag and a v2 pin (`cargo xtask parity record --v2`), except the four the next point names; scenarios already pinned are re-recorded.
- `ending` combines with the tag a scenario already has; `strictness` picks one value today, so the tag is read on its own: whenever a scenario has `ending`, `shape` applies `cut_push_commands` and the report cut after the other tag's mask, and the pty and screen comparison with 0.1.x is skipped. Eight of the scenarios above are `stop-layout` already (`live-continue-rebase`, `live-continue-step`, `live-long-run`, `live-narrow`, `live-plain-terminal`, `live-unicode-names`, `live-rollback`, `rebase-continue-skip-branch`): they keep the stop cut and gain the push cut (`live-rollback/10` and `rebase-continue-skip-branch/5` print `push:` lines in plain stdout). The two `recipe-format` scenarios (`live-question-trust`, `recipe-repo-0-1-x`) compare at most exit codes with 0.1.x: they get no `ending` tag, only re-recorded v2 pins, as do `live-continue-conflict` and `live-stop-narrow`, whose changes are only in their terminal files.
- An always-applied mask for comparisons with 0.1.x turns Markdown links `[text](url)` in `report.md` back into `text`; v2 pins compare them as written.
- The new usage lines go into `ADDED_USAGE_LINES` (`tests/support/mask.rs:175-183`, array size; `tests/integration/main.rs:39` checks the list against the binary), so none of the 13 help and usage-error scenarios changes against 0.1.x.
- The reason and the scenario list go into `specs/006-rust-port/parity-notes.md` as a section "## 013: a clear end of a build", in the form of the 011 section (:404-409). The stale tag lists in `specs/006-rust-port/contracts/parity.md:58`, :134-142 and `xtask/src/parity.rs:5-9`, :19 are brought up to date at the same time.

The exact list is confirmed at implementation: every parity failure after the change must be one of the above.

## R14: Help, agent help and guide (FR-024)

**Decision.**

- `cli/usage.rs` keeps the 0.1.2 lines and adds whole lines (masked by `ADDED_USAGE_LINES`): `build --accept-fixes` and `rebase --accept-fixes` with their description, the `push [--accept-fixes] [<branch>...]` block, and `status --verbose` (contracts/cli.md). The tests at `cli/usage.rs:79-108`, `cli/main.rs:342-349`, :389 and `cli/args.rs:402` (which asserts that `status --verbose` is a usage error) change with them.
- `cli/agent-help.md` gains a step "Push what waits": `debaser status --json` shows waiting pushes and `fixes`; `debaser push <b>` accepts that branch's fixes; `--accept-fixes` only when the user asked for it.
- Guide pages (Antora, one sentence per line): `user/own-branches.adoc` (`#push`, the fix review, the end block section), `recipe-author/harness-verification.adoc` (`#rebase-exception`, "Fixes stay in the build"), `user/first-build.adoc` ("Run the build": the short ending), `user/status.adoc` (`#table`, `#hints`, JSON output), `user/headless.adoc` (questions and flags, push without a question, exit codes), `reference/commands.adoc` (a `push` row, `--accept-fixes`, `status --verbose`, "Terminal behavior"), `reference/files-and-codes.adoc` (data directory `fixes.json`, git refs `unpushed_build` and the new meaning of `rebased/<b>`, reports `push-` directories, `result.json`, exit codes), `overview/how-it-works.adoc` ("Install and finish").

## R15: Tests and load

**Decision.** Fast tier per task: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test`. Slow tier per touched module with `--features slow-tests --test integration <module>::` (`rebase::`, `build::`, `status::`, `live::`, `origin_copy::`, new `push::`) and `--test parity`; full `cargo test-all`, niced, only at checkpoints (the machine is shared).

- Unit: `fixes.rs` (record round trip, carry after a rebase by subject and author time, accepted kept or cleared, base and `newest`, unreadable file), `ending.rs` (grouping by reason with the branch name left out, order, counts, at most one command, the corgi situation in at most 10 lines), `fix_block.rs` (both reject forms, worktree and plain), `names.rs` (each mode, no page, ssh and https origins, non-GitHub origin), `render.rs` (`styled`, the ending at 60, 100 and 160 columns, commands unwrapped, verbose draws lines), `views/status.rs` (short and verbose hints), `args.rs` and `usage.rs`, `runstate.rs` (a 0.2.x `run.json` without the new fields loads).
- Integration (new module `tests/integration/push.rs`, plus changes in `rebase.rs`, `build.rs`, `status.rs`, `live.rs`): refused pushes grouped in the live card and listed in plain output; `debaser push` with all, named, nothing waiting, unknown name, a stopped run, a refusal; the build branch after a failed `build --push`; a held branch in `build --push` and `rebase --push` (SC-003); the prompt on a pty (`With::answers`) and the skip note without a terminal; `--accept-fixes` on build, rebase, push and across `continue`; reject with `reset --keep` and with `rebase -i` (scripted with `GIT_SEQUENCE_EDITOR`), after which the branch is still waiting; a re-rebase that keeps unaccepted fixes; every printed command run from the test world (SC-002); links on a colored pty and none in plain runs (SC-004).

The rebase test at `tests/integration/rebase.rs:266` (fix line before the question) changes on purpose: the branch is now held, and the line says so.
