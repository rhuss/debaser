# Research: Clearer harness failure stops

## R1. One stop model for plain output and the end card

**Decision**: A stop is built once as a structured `StopView` (headline, cause, quote, fix commands, by-hand alternative, undo, details) and rendered twice: `plain_lines(&StopView)` gives the `Outcome` lines printed to standard output, and the live view's end card renders the same `StopView` carried on `RunEvent::End`.

**Rationale**: FR-010 asks for the same information in the same order in both outputs. Today `stop()` (`run/stop.rs`) formats strings (`"  harness log: …"`), and the card re-parses them (`detail_line`, `DETAIL_LABELS` in `live/render.rs`). Carrying the structure removes the parsing and makes "same order" hold by construction.

**Alternatives considered**: Keep strings and mark command or path lines with a prefix the card recognizes; rejected because it keeps the fragile parse and still needs two layouts to agree by convention.

## R2. Not breaking paths and commands in the end card

**Decision**: The card's `wrap()` (`live/render.rs`) keeps breaking prose at spaces, but a `StopView` value that is a path or a command is drawn as one unbroken line; when it is wider than the terminal, the terminal soft-wraps it. Prose lines (headline, cause, quote) never break after `/`.

**Rationale**: `wrap()` deliberately breaks after a `/` inside a path, which is exactly what splits `handoffs/` from `010-workspace-auto-order.md` and the `run it:` command. The end card is the last thing drawn: after it, the screen module writes no more frames, so a soft-wrapped line cannot disturb a later redraw. Copying a soft-wrapped line from a terminal joins it again; a hard break does not.

**Checked**: `Screen::finish` (`live/screen.rs:268`) erases the frame, writes each card line followed by `\n`, then restores the terminal. It does no height accounting after the card, so soft-wrapped card lines are safe.

## R3. Recognizing harness failures

**Decision**: A `HarnessFailure` is derived from the last failed try of the stop's item: `NotLoggedIn`, `CommandNotFound`, `TimedOut { seconds }`, or `Unrecognized`, plus the exit code and the quoted last line. Matching order: login, command not found, timeout (spec edge case).

- `NotLoggedIn`: the call's tail or its stream failure (`Call.tail`, `Call.failed`) matches, case-insensitively, one of `not logged in`, `/login`, `invalid api key`, `oauth session expired`, `failed to authenticate`, `401`, `unauthorized`.
- `CommandNotFound`: exit code 127, or the tail contains `command not found` or `no such file or directory` together with a non-zero exit.
- `TimedOut`: the try's reason is debaser's own `it timed out after Ns` (`harness/verify.rs::judge`). A timeout is not `broken` today, so the run ends as "could not resolve … in N attempts"; the stop names the timeout when every try timed out.
- `Unrecognized`: any other broken call.

**Rationale**: `judge` already reduces a call to `it exited {code}: {tail}` or the stream failure; classification works on the same data, so no new capture is needed. The patterns cover what the stub harness of `harness-fails-to-start` prints ("Failed to authenticate: OAuth session expired") and what corgi printed ("Not logged in · Please run /login").

**Alternatives considered**: Ask each harness adapter to classify; rejected because FR-002 wants the same patterns for every kind and the `plain` kind has no adapter knowledge.

## R4. Fix commands per failure

**Decision**:

| Failure | Fix commands (in this order) |
|---|---|
| NotLoggedIn, kind `claude` | `<cmd> auth status` (check the login in this terminal); `<cmd>` then `/login` (log in if it is not); `debaser continue` |
| NotLoggedIn, other kinds | the ready-to-run harness command (run it by hand and log in there); `debaser continue` |
| CommandNotFound | the ready-to-run harness command (run it by hand to see what is missing); `debaser continue` |
| TimedOut | `harness.timeout_seconds` in `<patch list path>` (raise it); `debaser continue` |
| Unrecognized | the ready-to-run harness command (run it by hand to see the whole output); `debaser continue` |

At a rebase stop the harness's fix commands come without `debaser continue`, listed as the fix for the next run: a rebase run's `continue` needs the conflicted files resolved and does not ask the harness again (FR-014).

`<cmd>` is the first word of the configured `harness.command` (for corgi `claude-private`), so wrappers keep working. The ready-to-run command is the one `conflict_hint`/`agent_hint` already builds (`run it: cd … && …`).

**Rationale**: `auth status` is the documented Claude Code check; it was the command that proved the corgi login fine from another shell.

## R5. Parity suite after the change

**Decision**: Every scenario whose stop output changes gets the tag `stop-layout`. For those scenarios:

- check mode compares the Rust binary with `expected-v2/<id>/` byte for byte (full new output, frames included), recorded with `cargo xtask parity record --v2`;
- the 0.1.2 recordings in `expected/<id>/` stay and are compared byte for byte after the stop block is cut out of both output streams: from the line starting `debaser stopped:` to the end of that stream, in standard output and in standard error alike (with `--json` the stop block goes to standard error and the JSON to standard output, so neither stream can be skipped as a whole). Exit codes, `report.md`, handoff and prompt files are compared in full; frames are compared only with `expected-v2/`. This guards FR-012 and SC-005.

This generalizes today's `recipe-format` handling (`Strictness` in `tests/parity.rs`) with one more strictness, `StopLayout`. `cargo xtask parity record --v2` learns to record `stop-layout` scenarios too. `contracts/parity.md` of spec 006 and the parity notes list the tag and its reason.

**Rationale**: Re-recording `expected/` would erase the 0.1.2 reference for the parts that must not change; a second recording keeps both.

## R6. The corgi incident

`claude-private auth status` reports a valid login from a normal shell, and the exact command debaser ran succeeds when started the way debaser starts it (own process group, stdin from `/dev/null`, same environment). The terminal the build ran in differed; the user has not reported its environment yet. Nothing in this feature depends on that cause; the new stop for `NotLoggedIn` would have told the user to run `claude-private auth status` in that terminal, which is the next diagnostic step.
