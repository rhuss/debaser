# Data Model: Clearer harness failure stops

In-memory only; no state file changes (FR-012). `run.json`, `report.md` and the handoff files keep their content.

## StopView

What a stop shows, built once by the stop site and rendered as plain lines and as the end card (R1).

| Field | Type | Notes |
|---|---|---|
| `headline` | text | What stopped and where, without the harness's words (FR-006). Plain: `debaser stopped: <headline>`. Card: `✗ stopped after <clock> at <stage> <i>/<n>: <headline>`. |
| `cause` | text, optional | Plain words for the cause, for example `claude-private is not logged in`. Absent when the headline says it all (a merge conflict without a harness). |
| `quote` | text, optional | The harness's last non-empty output line, in full (FR-001). |
| `fix` | list of `Command` | Commands that fix the cause, ending with `debaser continue` (FR-014, FR-004); at a rebase stop they move to an alternative for the next run, without `continue`. Empty for stops that only have the by-hand route. |
| `by_hand` | `ByHand`, optional | The alternative of resolving it yourself (FR-005). |
| `alternatives` | list of `ByHand` | Further ways on: `Or let an agent do it:` (a stop without a fix block whose site wrote an agent prompt), `Or skip this branch:` (rebase). |
| `undo` | text, optional | `Undo the run: debaser rollback` (`End the rebase run: …` for a rebase); absent for upstream broken, whose by-hand block is the rollback. |
| `details` | list of `Detail` | Aligned label and value rows (FR-009), in this order when present: Conflicts, Step, Checks (failing acceptance checks), Failing, Caused by, Command, Log, Worktree, Build dir, Report, Handoffs, Harness log. |
| `tried` | `Tried`, optional | For the card: the try reason the cause stands for and its short name (`not logged in`, `command not found`, `timed out`, `failed`, `rejected`), shown on try rows with that reason (FR-006). |

Rules: the harness's text appears only in `quote`; no field repeats another (FR-006, SC-001). Upstream-broken stops have no `continue` anywhere (as today). Each stop site builds its own blocks, `debaser continue` included; `stop()` adds the failing summary (as the cause line, or as the Failing detail when there is a cause), Caused by, Build dir, Report, Handoffs and the agent route.

## Command

| Field | Type | Notes |
|---|---|---|
| `run` | text | The command, never broken across lines (FR-007). |
| `why` | text, optional | A few words, aligned in a second column. |

## ByHand

| Field | Type | Notes |
|---|---|---|
| `text` | text | For example `Or resolve the conflicts yourself in the build directory, git add the files, then:` |
| `commands` | list of `Command` | Usually `debaser continue`; for unrecognized harness failures also the ready-to-run agent prompt command. |

## Detail

| Field | Type | Notes |
|---|---|---|
| `label` | text | One of the labels above; aligned by display width. |
| `value` | text | A path, command or short text; paths and commands are never broken. |
| `count` | number, optional | For Handoffs: the number of files (FR-008); the value is the handoffs folder. |

## HarnessFailure

Derived from the stop's item's last failed try (R3): a `kind` (`FailureKind`, the variants below), the exit code and the quote. `from_reason` classifies a recorded try reason (`it exited 1: …`, `it timed out after 900s`, a stream failure), so every stop site, rebases included, works from the run state.

| Variant | Data | Cause text |
|---|---|---|
| `NotLoggedIn` | exit code, quote | `<cmd> is not logged in` |
| `CommandNotFound` | exit code, quote | `<cmd> could not find a command it needs` |
| `TimedOut` | seconds, tries | `the harness timed out after <N>s` (every try) |
| `Unrecognized` | exit code, quote | `the harness exited <code>` (or `… and printed nothing`) |

Matching order: NotLoggedIn, CommandNotFound, TimedOut.

## RunEvent::End (changed)

Gains `stop: Option<StopView>`. `lines` stays for outcomes that are not stops (errors, refusals, finished runs). The card renders `stop` when present, and `lines` otherwise, as today.
