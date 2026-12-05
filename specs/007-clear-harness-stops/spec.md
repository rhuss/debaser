# Feature Specification: Clearer harness failure stops

**Feature Branch**: `007-clear-harness-stops`

**Created**: 2026-12-05

**Status**: Draft

**Input**: User description: "Clearer harness failure stops. When the harness (the coding agent debaser runs on conflicts, failed steps, acceptance checks and rebases) fails to run, debaser's stop message today repeats the error three times (headline, patch line, try line), wraps paths and the ready-to-run command mid-line so they can't be copied, lists every handoff file on its own line, and gives only a generic hint ("fix the harness, then continue"). Goal: state the error once; recognize common harness failures from the harness output and propose the matching fix (not logged in / invalid API key, command not found, timeout), and for unknown failures show the command to run the harness by hand; never wrap paths or commands; show the handoff directory with a file count instead of one line per file; keep the details (build dir, report, handoffs, harness log) in an aligned block. Applies to plain output and the live view's end card. This is the first deliberate output change after the Rust port (spec 006): parity scenarios that pin the 0.1.2 harness-stop wording must be re-recorded and the difference documented."

## Background

debaser 0.2.0 stopped a corgi build with this end card (shortened):

```text
✗ stopped after 0:23 at merge 1/10: the harness failed to run on the conflict in 010-workspace-auto-order: it exited 1: Not logged
    in · Please run /login
 010-workspace-auto-order  src/runtime.ts, src/server.ts · 1 try · 0 tok
   try 1 ✗ it exited 1: Not logged in · Please run /login
  ...
  handoff: /Users/.../reports/20261205-120845/handoffs/
    010-workspace-auto-order.md
  handoff: /Users/.../reports/20261205-120845/handoffs/tals-corgi-93.md
  ...
  fix the harness, then continue to let it try again; or resolve the conflicts yourself, `git add` the files, then continue
  run it: cd /Users/.../corgi-debaser && claude-private -p 'Follow the instructions in /Users/
    rhuss/.../fix-conflict.md' --allowedTools ...
```

The cause (the harness is not logged in) is in the harness's own words, but the user has to find it among three copies, the paths and the command break across lines, and the advice does not say how to fix a login. This feature changes what debaser prints when it stops; it does not change when or why it stops.

## Clarifications

### Session 2026-12-05

- Q: Does the new layout (error once, unbroken paths and commands, aligned details, handoff folder with a count) apply to every stop, or only to stops where the harness failed to run? → A: Every stop (conflicts, failed steps, acceptance checks, rebases, harness failures). The cause-and-fix proposals (FR-001 to FR-005) stay specific to harness failures.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - The stop says what is wrong with the harness and how to fix it (Priority: P1)

A user runs `debaser build` (or `rebase`, `continue`) and the harness cannot do its work: it is not logged in, its API key is rejected, its command is missing, or it runs past its timeout. debaser stops and says, once, what went wrong in plain words, quotes what the harness said, and lists the commands that fix it, followed by `debaser continue`.

**Why this priority**: This is the case that triggered the feature. A user who knows the fix gets the run going again in one step instead of reading a log.

**Independent Test**: Run builds in the test world with stub harnesses that print a login error, exit with "command not found", or sleep past their timeout; check the stop names the cause once and lists the matching fix commands.

**Acceptance Scenarios**:

1. **Given** a harness that exits non-zero and prints a login error ("Not logged in", "Please run /login", "Invalid API key", "OAuth session expired", or an HTTP 401), **When** debaser stops, **Then** the stop says the harness is not logged in, quotes the harness's last line once, and proposes the commands to check and renew the login for that harness, then `debaser continue`.
2. **Given** a harness that runs past its timeout, **When** debaser stops, **Then** the stop says the harness timed out after N seconds and proposes raising `harness.timeout_seconds` in the patch list file (naming that file's path, since no command sets the key) or resolving the problem by hand, then `debaser continue`.
3. **Given** a harness whose command exits because a program it runs is missing (exit code 127 or "command not found"), **When** debaser stops, **Then** the stop says a command the harness needs was not found, quotes the harness's last line, and proposes running the harness command by hand to see the full error.
4. **Given** a harness failure debaser does not recognize, **When** debaser stops, **Then** the stop quotes the harness's last line once and shows the ready-to-run harness command so the user can run it by hand and see the whole output.
5. **Given** any of the stops above, **When** the user fixes the cause and runs `debaser continue`, **Then** the run continues as today (the harness is asked again).

---

### User Story 2 - Paths and commands in a stop can be copied (Priority: P1)

A user copies a path or the ready-to-run command from a stop, on a terminal of any width and from piped output, and pastes it into a shell. It works, because debaser never breaks a path or command across lines.

**Why this priority**: The stop exists to be acted on; a command that breaks when copied defeats it.

**Independent Test**: Record stops on terminals of 60, 100 and 200 columns and in plain output; check that every path and command sits on one line of its own text, with no line break inserted by debaser.

**Acceptance Scenarios**:

1. **Given** a terminal narrower than a path or command in the stop, **When** debaser draws the end card, **Then** it does not insert a line break inside the path or command (the terminal may still soft-wrap it).
2. **Given** plain output (piped or redirected), **When** debaser prints the stop, **Then** each path and command is on one line.
3. **Given** a stop with several handoff files, **When** debaser prints it, **Then** it shows the handoffs folder once with the number of files, not one line per file.

---

### User Story 3 - The stop reads as one tidy block (Priority: P2)

A user reads a stop and sees, in this order: a headline with what stopped and where, the cause, what to do (the fix, the alternative of doing it by hand, and how to undo the run), and an aligned block of details (conflicts or failed step, build directory, report, handoffs, harness log).

**Why this priority**: The order matches what a user needs first. It is the same information as today, arranged so the eye finds it.

**Independent Test**: Compare the recorded stops of every parity scenario that stops (harness, conflict, step, acceptance, rebase, upstream broken) against the new layout.

**Acceptance Scenarios**:

1. **Given** a stop, **When** debaser prints it, **Then** the cause appears exactly once (not in the headline, the item line and the try line).
2. **Given** a stop, **When** debaser prints the details, **Then** the labels (Conflicts, Build dir, Report, Handoffs, Harness log) are aligned in one column and each value starts in the same column.
3. **Given** `--json`, **When** debaser stops, **Then** the JSON output keeps its shape and values.

---

### Edge Cases

- The harness prints nothing: the stop says it exited with code N and printed nothing, and shows the command to run it by hand.
- The harness prints a long last line: the stop quotes it in full on its own line (no cutting with `…`), since cutting could hide the fix.
- The harness's output matches more than one known failure (for example a login error that also mentions a timeout): debaser picks the first match in this order: login, command not found, timeout.
- The harness command is a wrapper (such as `claude-private`): the fix commands use the command the user configured, not the underlying program.
- A harness kind without a known login command (`plain`): the login fix says to run the configured command by hand and log in there.
- The harness was never started because it is not executable: unchanged; debaser warns at the start of the run and continues without it, as today.
- Stops where the harness worked but its result was rejected (markers left, extra edits, a commit): the cause is the rejection reason, and the fix is to resolve by hand or continue to let it try again, as today.
- Unicode and wide characters in paths or patch names: alignment uses display width, as the rest of the live view does.

## Requirements *(mandatory)*

### Functional Requirements

**Cause and fix**

- **FR-001**: When the harness fails to run (it exits non-zero, times out, or a program it needs is missing), the stop MUST state the cause once, in plain words, and quote the harness's last non-empty output line in full.
- **FR-002**: debaser MUST recognize these failures from the harness's exit code and output and name them: not logged in or credentials rejected, a command it needs was not found, and timed out. Recognition uses the exit code and the harness's output, whatever the harness kind: the same patterns apply to every kind. A failure that matches none of them is reported as unrecognized.
- **FR-003**: For each recognized failure the stop MUST list the commands that fix it, each on its own line with a short explanation, ending with `debaser continue`. For a login failure of a harness kind with a known login check (Claude Code: `<command> auth status`, then `<command>` and `/login`), the commands use the user's configured harness command. **SUPERSEDED by FR-014**
- **FR-004**: For an unrecognized failure the stop MUST show the ready-to-run harness command (in the build directory, with the prompt file) so the user can run it by hand and see the full output.
- **FR-005**: The stop MUST keep the alternative of resolving the problem by hand (for conflicts: resolve, `git add`, continue; for steps: fix, continue) and the undo command (`debaser rollback`).

**Layout**

- **FR-006**: A stop MUST state its cause exactly once. The headline names what stopped and where (for example "stopped after 0:23 at merge 1/10: the harness could not start"); the cause line carries the detail. In the live view's end card, the item row and its try rows show only a short status (for example `✗ harness could not start` and `1 try`), never the harness's text.
- **FR-007**: debaser MUST NOT insert line breaks inside a path or a command, in plain output or in the live view's end card.
- **FR-008**: A stop with handoff files MUST show the handoffs folder once with the number of files instead of one line per file.
- **FR-009**: The details of a stop (conflicts or failed step, build directory, report, handoffs, harness log) MUST be shown as an aligned block of label and value, after the cause and the fix.
- **FR-010**: The plain stop (piped output) and the live view's end card MUST carry the same information in the same order.
- **FR-011**: FR-006 to FR-010 apply to every stop debaser prints (conflict, failed step, acceptance check, rebase, harness failure, upstream broken), not only to harness failures. Stops without a harness involved (a failed step with no harness configured, upstream broken) get the layout but no harness cause or fix proposal; their cause and next steps stay as today.

**Compatibility**

- **FR-012**: `--json` output, exit codes, the report file and the handoff files MUST NOT change.
- **FR-013**: The parity scenarios whose recorded output changes MUST be re-recorded against the new binary, and each change MUST be listed in the parity notes with this spec as the reason, so the parity suite stays the guard for every other output.
- **FR-014**: For each recognized failure the stop MUST list the commands that fix it, each on its own line with a short explanation, ending with `debaser continue`, except at a rebase stop, where `debaser continue` needs the conflicted files resolved and does not ask the harness again, so the harness's fix commands are listed for the next run, without `debaser continue`. For a login failure of a harness kind with a known login check (Claude Code: `<command> auth status`, then `<command>` and `/login`), the commands use the user's configured harness command.

### Key Entities

- **Harness failure**: why a harness call did not produce a usable result: not logged in, command not found, timed out, unrecognized; with the exit code and the harness's last output line.
- **Stop**: what debaser prints when a run stops: headline, cause, fix commands, by-hand alternative, undo, details.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In every recorded stop, the cause text appears exactly once (today: up to three times in a harness-failure stop).
- **SC-002**: In recorded stops at 60, 100 and 200 columns and in plain output, no path or command contains a line break inserted by debaser.
- **SC-003**: For each recognized failure (login, command not found, timeout), a user following only the printed commands gets the run going again with `debaser continue`, checked with stub harnesses in the test world.
- **SC-004**: A stop with four handoff files uses one line for them (today: four or more).
- **SC-005**: `--json` output, exit codes, report files and handoff files of every parity scenario are unchanged.

## Assumptions

- The harness kinds with a known login check are those debaser already ships an adapter for; today only Claude Code has a documented `auth status` command. Other kinds get the generic "run it by hand and log in there" advice.
- The patterns for "not logged in" cover the messages seen so far ("Not logged in", "Please run /login", "Invalid API key", "OAuth session expired", "Failed to authenticate", HTTP 401) and can grow later without a spec change.
- Exit code 127 is the shell's "command not found"; together with the text "command not found" it identifies a missing program.
- This is the first output change after the Rust port; the 0.1.2 parity reference for the changed stops is replaced by the new recordings, and all other scenarios still compare against the 0.1.2 recordings.
- The cause of the corgi incident (the harness was logged in from one shell but not in the terminal the build ran in) is outside this feature; the feature makes such a failure easy to diagnose and fix.

## Revision Notes

### 2026-12-05: Rebase stops list the harness fix for the next run

- Superseded: FR-003 → FR-014
- Added: FR-014
- Rationale: a rebase run's `continue` needs the files resolved and never asks the harness again, so promising "`debaser continue`: ask the harness again" at a rebase stop would be wrong (found by the deep review, confirmed during verification).
