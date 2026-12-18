# Feature Specification: Config CLI and harness profiles

**Feature Branch**: `015-config-cli`

**Created**: 2026-12-18

**Status**: Draft

**Input**: Brainstorm `brainstorm/14-config-cli.md`

## Background

Every setting debaser has lives in `patches.json`, inside the checkout's shared git directory, and no command writes it. Setting up a coding agent means hand-writing the `harness` object: the command array, the `kind` that must match it, the `{prompt_file}` placeholder in the right position, and the tool-permission flags that differ per agent. Each `kind` already appends its own flags (`claude` adds `--output-format stream-json --verbose`, `codex` adds `--json` after `exec`, `pi` adds `--mode json`, `opencode` adds `--format json`), so debaser knows part of the calling syntax but not the part the user has to type. There is also no way to read the effective configuration or see where a value came from.

This feature makes the agent a single named choice, gives every setting a built-in default, and adds one command to read and change any setting without opening the file.

## Clarifications

### Session 2026-12-18

- Q: Where does a harness choice live? → A: In the patch list's `harness` section, which stays the only source. No machine-wide config file in this round.
- Q: Unfolded options or a kind that knows the calling syntax? → A: `kind` becomes the profile: `{"kind": "claude"}` runs the built-in Claude Code call, and `command` overrides it while keeping the same output adapter.
- Q: How do the command-line keys relate to the file? → A: One rule: every command-line key is the key path in `patches.json`, character for character. No shorthand.
- Q: `timeout_seconds` or `timeout`? → A: `timeout`, taking a duration.
- Q: How is `harness.command` typed on the command line? → A: One argument, split like a shell command line with single and double quotes honored; no JSON array syntax.
- Q: Does the display show the agent each task would use? → A: Yes; `debaser config harness` lists every task that names its own kind or command, with its effective call.
- Q: Switching `harness.kind` while a custom command is set: clear the command or keep it? → A: Keep it, because an explicit command wins, and warn that a custom command is still set.
- Q: Clearing `harness.kind` while a command remains: no agent, or a plain one? → A: A command without a kind means `plain`, as everywhere else; without a command there is no agent.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Read every effective setting (Priority: P1)

A user runs one command and sees every setting debaser uses, its value, and whether it is a built-in default or something they set. They never open `patches.json`.

**Why this priority**: Seeing the effective configuration and its source is the base everything else builds on; without it, changing a setting stays guesswork.

**Independent Test**: In a checkout whose patch list has no harness set, run the config command and check that the harness line shows the built-in defaults and names them as defaults.

**Acceptance Scenarios**:

1. **Given** a patch list with no `harness` section, **When** the user runs `debaser config`, **Then** every setting is listed with its value, and each value is marked as a built-in default.
2. **Given** a harness set with a custom command, **When** the user runs `debaser config`, **Then** that value is marked as set, so an override is visible at a glance.
3. **Given** the user asks for one subtree, **When** they run `debaser config harness`, **Then** only the harness settings and their values are shown.
4. **Given** no patch list exists yet, **When** the user runs `debaser config`, **Then** the command says the list does not exist and names the command that creates it.

---

### User Story 2 - Choose an agent with one command (Priority: P1)

A user with Claude Code, Codex, pi or OpenCode installed names it once, and debaser calls it correctly, with the prompt in the right place and the flags that agent needs. A user with another agent gives their own command, and debaser still reads its output the way that agent reports it.

**Why this priority**: This is the setup pain the feature exists to remove: no command arrays, no prompt placeholder, no permission flags to get right.

**Independent Test**: In a fresh patch list, set the agent to each of the four known ones in turn and check that the displayed effective command is complete and runnable, and that a custom command runs unchanged.

**Acceptance Scenarios**:

1. **Given** a known agent, **When** the user sets it as the harness kind, **Then** the effective command is the built-in call for that agent, including the prompt file and a base set of allowed tools.
2. **Given** a known agent with a custom command, **When** the user sets the command, **Then** that command runs and the output is still read with that agent's adapter.
3. **Given** an agent name debaser does not know, **When** it is set, **Then** the command is refused and the known names are listed.
4. **Given** the `plain` kind, **When** no command is set, **Then** the setting is refused, because a plain agent has no built-in call.
5. **Given** a command without a kind, **When** the run starts, **Then** it runs as `plain` exactly as before.

---

### User Story 3 - Change any setting without knowing the schema (Priority: P2)

A user sets or clears a setting by naming its key path. debaser validates the value, shows the old and new value, and refuses keys that belong to another command.

**Why this priority**: Reading covers diagnosis; changing is what removes the editor. It depends on the key-path rule from Story 1.

**Independent Test**: Set and clear each editable setting, including an invalid value for each, and check the stored patch list and the display after every step.

**Acceptance Scenarios**:

1. **Given** a valid key and value, **When** the user sets it, **Then** the patch list holds the new value and the command prints what changed.
2. **Given** a value of the wrong shape, **When** the user sets it, **Then** it is refused with the expected shape, and the patch list is unchanged.
3. **Given** a setting that was set, **When** the user clears it, **Then** the built-in default applies again and the display marks it as a default.
4. **Given** a key that a command owns, **When** the user sets it, **Then** it is refused with the name of the command that owns it.
5. **Given** an unknown key, **When** the user sets it, **Then** it is refused and the known keys are listed.
6. **Given** another debaser command holds the run lock, **When** the user sets a value, **Then** the change is refused as a concurrent run.
7. **Given** the agent's executable is not installed, **When** the user sets that agent, **Then** the value is saved and a warning says the agent is not on the path.

---

### User Story 4 - Durations instead of seconds (Priority: P3)

A user writes `10m` or `1h30m` where the file used to want a number of seconds.

**Why this priority**: Comfort, not a blocker; it rides on the settings the earlier stories expose.

**Independent Test**: Set the timeout with a bare number, with `90s`, and with `1h30m`, and check the stored value and the displayed duration.

**Acceptance Scenarios**:

1. **Given** a bare number, **When** it is set as the timeout, **Then** it means seconds.
2. **Given** `1h30m`, **When** it is set, **Then** the effective timeout is 90 minutes.
3. **Given** the old key name, **When** the patch list is loaded, **Then** it is refused with a message naming the new key.

---

### User Story 5 - Read the config from a script (Priority: P3)

A script asks for the effective configuration as JSON and gets values with their sources.

**Why this priority**: Useful for automation and agents; the human-readable display covers the everyday case.

**Independent Test**: Run the JSON form and check every setting appears with its value and source.

**Acceptance Scenarios**:

1. **Given** a terminal or not, **When** the user asks for JSON, **Then** the output is one JSON document with every setting, its value and its source.

---

### Edge Cases

- A per-task agent named without a command uses that agent's built-in call.
- A per-task entry names a `plain` kind without a command: refused like the top-level case.
- A custom command with no `{prompt_file}` placeholder: allowed, as today, because some agents take the prompt on standard input.
- A timeout of zero, a negative number, or text that is not a duration: refused.
- Clearing a value that was never set: reported as already a default, not an error.
- A patch list from a newer format version: refused as today, before any config work.
- The `branch` setting is editable but warns that the integration branch changes.
- `harness.timeout` and `harness.attempts` stay top level; a task entry that tries to set them is refused as unknown there.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: `debaser config` MUST list every setting with its effective value and mark whether the value is a built-in default or set in the patch list. The patch entries themselves are not settings and are shown by `debaser list`, not here.
- **FR-002**: `debaser config <key path>` MUST show only that subtree.
- **FR-003**: The config command MUST show every effective setting of the harness, including the command that will run, expanded from the chosen agent, and MUST list every task that names its own kind or command with the call that task would use.
- **FR-004**: Every command-line key MUST be the key path in the patch list, character for character; there are no aliases or shorthands.
- **FR-005**: `debaser config set <key> <value>` MUST take the command value as one argument split like a shell command line (single and double quotes honored), MUST validate the value before writing, MUST leave the patch list unchanged when the value is invalid, and MUST print the old and new value when it writes.
- **FR-006**: `debaser config unset <key>` MUST remove the value from the patch list so the built-in default applies again; clearing a value that was never set MUST report it as already a default and succeed. Clearing the kind leaves a command without a kind, which means `plain`; with no command left either, there is no agent.
- **FR-007**: The tool MUST refuse to set an unknown key, naming the known keys, and MUST refuse a key that another command owns (`upstream.*`, the schema and version fields, `patches`, `retired`), naming that command. `branch` is editable and warns that it changes the integration branch.
- **FR-008**: `config set` and `config unset` MUST take the same run lock as other commands that change the checkout, and MUST refuse while another command holds it.
- **FR-009**: The harness `kind` MUST name an agent: `claude`, `codex`, `pi`, `opencode` or `plain`.
- **FR-010**: With a known kind and no command, the built-in call for that agent MUST run.
- **FR-011**: With a command, that command MUST run and the kind's output adapter MUST still apply.
- **FR-012**: The `plain` kind without a command MUST be refused; a command without a kind MUST keep meaning `plain`.
- **FR-013**: An unknown kind MUST be refused, listing the known ones. Changing the kind while a custom command is set MUST keep that command, because an explicit command wins, and MUST warn that it is still set.
- **FR-014**: The built-in calls MUST place the prompt from the prompt file and MUST grant exactly this base tool set where the agent takes one: read, edit, write, glob and grep. Project-specific commands (test runners, type checkers, package managers) MUST NOT be part of a built-in call; a project adds them through `command`.
- **FR-015**: A per-task entry (`conflict`, `check`, `acceptance`, `rebase`) MAY name its own kind and command, and its rules are the same as the top-level ones.
- **FR-016**: The harness timeout key MUST be `timeout`, taking a duration. A bare number MUST mean seconds; `s`, `m` and `h` MUST be accepted as integer units, also combined (`1h30m`); days, decimals and other units MUST be refused. The default MUST stay 15 minutes.
- **FR-017**: The previous timeout key name MUST be refused with a message naming `timeout`.
- **FR-018**: `attempts` MUST keep its meaning and default of 3, and the time and attempt limits MUST remain top-level only.
- **FR-019**: Asking to set the kind with no value MUST list the known agents, each with a one-line description and whether its executable is available.
- **FR-020**: Setting an agent whose executable is not available MUST save the value and warn.
- **FR-021**: `debaser config --json` MUST print every setting with its effective value and source in one JSON document, whether or not standard output is a terminal.
- **FR-022**: The patch list keeps its format version; the additions are the profile expansion, the optional command and the `timeout` key. The documented schema, the user guide and the command reference MUST describe the new shape and the rename.
- **FR-023**: The display MUST follow the existing terminal theme: defaults dimmed, set values plain, warnings colored, plain output without escape codes when piped.
- **FR-024**: The command MUST NOT change any other setting while writing one.

### Key Entities

- **Setting**: one configurable key path in the patch list, with an effective value, its source (built-in default or set) and a validator for its type.
- **Agent profile**: a named agent (`claude`, `codex`, `pi`, `opencode`, `plain`) with a built-in command and the output adapter of that kind; a command replaces the built-in call and keeps the adapter.
- **Patch list**: the file that holds every setting and the patches; unchanged as the single source.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: A user with one supported agent installed reaches a working harness in one command, and the displayed command is complete without opening any file.
- **SC-002**: Reading, changing and clearing every setting needs no editor and no knowledge of `patches.json`'s location: one `debaser config` and one `debaser config set` or `unset` per change.
- **SC-003**: Finding out whether a value is a default or an explicit choice takes one `debaser config` and no further lookup.
- **SC-004**: A wrong value never reaches the file: every invalid set is refused and the file is unchanged.
- **SC-005**: A script gets every setting and its source from one JSON document, with no parsing of the patch list.
- **SC-006**: The rename is not silent: a patch list with the old timeout key fails with a message that names the new key.

## Assumptions

- One user, the maintainer; the rename needs no migration command, and refusing the old key is enough.
- The patch list stays the only source of settings; a machine-wide config file is out of scope for this version.
- The supported agents keep the command-line flags the user guide documents; debaser appends per-kind flags as it does today.
- The base allowed-tools set is deliberately small; project-specific commands stay explicit overrides.
- Settings that name another command's job (`upstream.*`, the schema and version fields, the patches and retired arrays) stay out of the config command's reach.
- The feature builds on the existing config header and terminal views rather than adding a new display style.
