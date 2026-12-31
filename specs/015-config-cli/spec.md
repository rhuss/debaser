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

**Independent Test**: In a checkout whose patch list has no harness set, run the config command and check that the harness settings say there is no agent and that the timeout and attempts values are named as built-in defaults.

**Acceptance Scenarios**:

1. **Given** a patch list with no `harness` section, **When** the user runs `debaser config`, **Then** every setting is listed with its effective value, values that come from a built-in default are marked as such, the harness settings say there is no agent, and the timeout (`15m`) and attempts (`3`) defaults are shown.
2. **Given** a harness set with a custom command, **When** the user runs `debaser config`, **Then** that value is marked as set, so an override is visible at a glance.
3. **Given** the user asks for one subtree, **When** they run `debaser config harness`, **Then** only the harness settings and their values are shown.
4. **Given** no patch list exists yet, **When** the user runs `debaser config`, **Then** the command says the list does not exist and names the command that creates it (`debaser add`).
5. **Given** a key path that names no setting, **When** the user asks for that subtree, **Then** it is refused and the known key paths are listed.

---

### User Story 2 - Choose an agent with one command (Priority: P1)

A user with Claude Code, Codex, pi or OpenCode installed names it once, and debaser calls it correctly, with the prompt in the right place and the flags that agent needs. A user with another agent gives their own command, and debaser still reads its output the way that agent reports it.

**Why this priority**: This is the setup pain the feature exists to remove: no command arrays, no prompt placeholder, no permission flags to get right.

**Independent Test**: In a fresh patch list, set the agent to each of the four known ones in turn and check that the displayed effective command is complete and runnable where the agent is installed, and that a custom command runs unchanged.

**Acceptance Scenarios**:

1. **Given** a known agent, **When** the user sets it as the harness kind, **Then** the effective command is the exact built-in call for that agent (FR-014), including the prompt file and the tool set that call grants.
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
3. **Given** a setting that was set, **When** the user clears it, **Then** the built-in default applies again (or the setting is unset when it has no default), and the display marks it so.
4. **Given** a key that a command owns, **When** the user sets it, **Then** it is refused with the name of the command that owns it.
5. **Given** an unknown key, **When** the user sets it, **Then** it is refused and the known keys are listed.
6. **Given** another debaser command holds the run lock, **When** the user sets a value, **Then** the change is refused as a concurrent run.
7. **Given** the agent's executable is not installed, **When** the user sets that agent, **Then** the value is saved and a warning says the agent is not on the path.
8. **Given** no publish target, **When** the user sets `publish.branch`, **Then** the target is created and the display shows it.
9. **Given** the `plain` kind, **When** the user clears the command, **Then** it is refused, naming the missing setting, and the patch list is unchanged.

---

### User Story 4 - Durations instead of seconds (Priority: P3)

A user writes `10m` or `1h30m` where the file used to want a number of seconds.

**Why this priority**: Comfort, not a blocker; it rides on the settings the earlier stories expose.

**Independent Test**: Set the timeout with a bare number, with `90s`, and with `1h30m`, and check the value stored in the patch list and the duration shown.

**Acceptance Scenarios**:

1. **Given** a bare number, **When** it is set as the timeout, **Then** it means whole seconds and is stored as a number.
2. **Given** `1h30m`, **When** it is set, **Then** the effective timeout is 90 minutes, the patch list stores the duration string, and the display shows `1h30m`.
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
- A custom command with no `{prompt_file}` placeholder: allowed, as today; the prompt goes to a file whose path `DEBASER_PROMPT` names, and the runner closes standard input.
- A timeout of zero, a negative number, a fraction, or text that is not a duration: refused.
- Clearing a value that was never set: reported as already unset, not an error.
- Clearing the command while the kind is `plain`: refused, because a plain agent has no built-in call; setting a command or clearing the kind first resolves it.
- Unsetting the last value of a group (`harness.tasks.<task>`, `publish`, `harness`): the group is removed.
- A patch list from a newer format version: refused as today, before any config work.
- The `branch` setting is editable but warns that the integration branch changes.
- `harness.timeout` and `harness.attempts` stay top level; a task entry that tries to set them is refused as unknown there.
- A command line that ends inside a quote, or that splits to no argument: refused as an invalid command.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: `debaser config` MUST list every setting with its effective value and mark whether the value is a built-in default or set in the patch list. The patch entries themselves are not settings and are shown by `debaser list`, not here.
- **FR-002**: `debaser config <key path>` MUST show only that subtree; a prefix that names no setting MUST be refused, listing the known key paths.
- **FR-003**: The config command MUST show every effective setting of the harness, including the command that will run, expanded from the chosen agent, and MUST list every task that names its own kind or command with the call that task would use.
- **FR-004**: Every command-line key MUST be the key path in the patch list, character for character; there are no aliases or shorthands.
- **FR-005**: `debaser config set <key> <value>` MUST take the command value as one argument split like a shell command line (single and double quotes honored; an empty command or a line that ends inside a quote is refused), MUST validate the value before writing, MUST leave the patch list unchanged when the value is invalid, and MUST print the old and new value when it writes.
- **FR-006**: `debaser config unset <key>` MUST remove the value from the patch list so the built-in default applies again; clearing a value that was never set MUST report that nothing was set and succeed. Clearing the kind leaves a command without a kind, which means `plain`, and MUST warn about that; with no command left either, there is no agent.
- **FR-007**: The tool MUST refuse to set an unknown key, naming the known keys, and MUST refuse a key that another command owns (`upstream.*`, the schema and version fields, `patches`, `retired`), naming that command. `branch` is editable and warns that it changes the integration branch; setting or unsetting it onto a name whose own refs (`<name>` or `<name>-prev`) already hold commits the upstream does not have MUST be refused without writing, because a build resets the branch and replaces its backup (the refs of the branch debaser currently runs are its own, and a ref the upstream already contains loses nothing). The comparison goes through the upstream's remote-tracking ref; without one, what a ref holds cannot be told from the upstream, so an existing ref MUST be refused as unknowable until the upstream is fetched. That tracking ref can be stale, so the refs an accepted change takes over are marked under `refs/debaser/taken_over/` until finished builds have replaced them, and `build` MUST compare the marked commits with the upstream it fetched and refuse, leaving both refs as they are, when the upstream does not have them or cannot be fetched. `rollback` without a stopped run MUST refuse, changing nothing, while `<name>` itself is marked, because no build has finished on it and its `<name>-prev` is no backup of it; a mark on `<name>-prev` alone, which the first finished build leaves, does not stop it.
- **FR-008**: `config set` and `config unset` MUST take the same run lock as other commands that change the checkout, and MUST refuse while another command holds it.
- **FR-009**: The harness `kind` MUST name an agent: `claude`, `codex`, `pi`, `opencode` or `plain`.
- **FR-010**: With a known kind and no command, the built-in call for that agent MUST run.
- **FR-011**: With a command, that command MUST run and the kind's output adapter MUST still apply.
- **FR-012**: The `plain` kind without a command MUST be refused; a command without a kind MUST keep meaning `plain`.
- **FR-013**: An unknown kind MUST be refused, listing the known ones. Changing the kind while a custom command is set MUST keep that command, because an explicit command wins, and MUST warn that it is still set.
- **FR-014**: The built-in calls MUST be exactly these, and debaser MUST append only the per-kind streaming flags it appends today:
  - `claude`: `claude -p "Follow the instructions in {prompt_file}" --allowedTools Read,Edit,Write,Grep,Glob --setting-sources user --strict-mcp-config`
  - `codex`: `codex exec --sandbox workspace-write --skip-git-repo-check "Follow the instructions in {prompt_file}"`
  - `pi`: `pi -p --no-approve --tools read,edit,bash "@{prompt_file}"`
  - `opencode`: `opencode --standalone run --auto "Follow the instructions in {prompt_file}"`, run with `OPENCODE_CONFIG_PROJECT_DISABLE=1` added to its environment
  - `plain`: no built-in call.
  The base allowed set is deliberately read, edit, write, glob and grep; claude's call grants it, pi's call grants the read, edit and bash set that `docs/harness.md` documents, and codex and opencode take no allow-list. The built-in calls run with the build tree as their working directory, so they MUST pin what that tree may grant: claude's call loads only the user's own settings (`--setting-sources user`) and starts no MCP servers (`--strict-mcp-config`), so a `.claude/settings.json` or `.mcp.json` inside the build tree cannot widen the tool set, run hooks or start servers; opencode's call runs a private server (`--standalone`, because a plain `run` attaches to the shared background service, whose environment the call's variables do not reach) with `OPENCODE_CONFIG_PROJECT_DISABLE` set, so it ignores the build tree's `opencode.json`; pi's call passes `--no-approve`, which ignores project-local files, so the build tree's `.pi` files stay unloaded whatever pi's saved trust says. A custom `command` runs without the built-in call's flags and added environment. Project-specific commands (test runners, type checkers, package managers) MUST NOT be part of a built-in call; a project adds them through `command`.
- **FR-015**: A per-task entry (`conflict`, `check`, `acceptance`, `rebase`) MAY name its own kind and command, and its rules are the same as the top-level ones.
- **FR-016**: The harness timeout key MUST be `timeout`, taking a duration both in the patch list and on the command line. A bare number MUST mean whole seconds; `s`, `m` and `h` MUST be accepted as integer units, also combined (`1h30m`); days, fractions and other units MUST be refused. The default MUST stay 15 minutes. The patch list stores the value as written (a duration string such as `"1h30m"`, or a whole number of seconds); the display shows a duration with units (`900s`, `1h30m`), and the default shows as `15m`.
- **FR-017**: The previous timeout key name MUST be refused with a message naming `timeout`.
- **FR-018**: `attempts` MUST keep its meaning and default of 3, and the time and attempt limits MUST remain top-level only.
- **FR-019**: Asking to set a `kind` key with no value, at the top level or in a task, MUST list the known agents, each with a one-line description and, for agents that run an executable, whether it is available; `plain` is listed as having no built-in call.
- **FR-020**: Setting an agent whose executable is not available MUST save the value and warn.
- **FR-021**: `debaser config --json` MUST print one JSON object mapping every setting shown to `{"value": <effective value>, "source": "default" | "set"}`, in display order, whether or not standard output is a terminal; `debaser config --json <key path>` prints the same shape for that subtree. A command's value is a JSON array of its arguments, a timeout's value is the stored duration string or number, and a setting with no effective value in the current state (`harness.kind` without an agent, `publish.branch` without a publish target) has `null` as its value and `default` as its source.
- **FR-022**: The patch list keeps its format version; the additions are the profile expansion, the optional command and the `timeout` key (a duration string or a whole number of seconds). The documented schema, the user guide and the command reference MUST describe the new shape and the rename.
- **FR-023**: The display MUST follow the existing terminal theme: defaults dimmed, set values plain, warnings colored, plain output without escape codes when piped.
- **FR-024**: The command MUST NOT change any other setting while writing one. The rest of the document stays byte for byte as it was written, a custom `$schema`, unknown fields and the layout included. The other commands that write the patch list (`add`, `remove`, `move`, `pin`, and a build that records the default `tree`) keep to the same rule: an entry that moves, within `patches` or to `retired`, keeps its text. They MUST refuse, changing nothing, when the live patches in the file are no longer the ones they read. The first `add` and `import` write a new file.
- **FR-025**: A set or unset MUST leave a patch list that loads: when the result would be invalid, the command MUST refuse, name the missing or invalid setting (for example `harness.command` for a `plain` kind, or `publish.branch` before a publish remote), and change nothing. Unsetting the last value of a group (`harness.tasks.<task>`, `publish`, `harness`) MUST remove the group.

### Settings and Their Effective Defaults

The config command covers these settings; every other key belongs to another command or to a patch entry.

| Key | Value | Default |
|-----|-------|---------|
| `branch` | a branch name, different from `upstream.branch` | `debaser` |
| `base_recipe` | a built-in base recipe name | `auto` (the automatic choice) |
| `rebase` | `all`, `conflicting` or `off` | `all` |
| `tree` | a path to the build directory, kept as written | `../<checkout>-debaser` beside the main worktree |
| `publish.remote` | a git remote name | `origin`, only while a publish target exists |
| `publish.branch` | a branch name | none; a publish target exists once this is set |
| `harness.kind` | `claude`, `codex`, `pi`, `opencode` or `plain` | `plain` when a command is set without one; none when neither is set |
| `harness.command` | a shell-split command line | the chosen kind's built-in call, or none without an agent |
| `harness.timeout` | a duration (FR-016) | `15m` |
| `harness.attempts` | a whole number, at least 1 | `3` |
| `harness.tasks.<task>.kind` | as `harness.kind`, for `conflict`, `check`, `acceptance` or `rebase` | the top-level harness when the task has no entry (an entry that sets neither kind nor command counts as none); `plain` when the task names a command without a kind |
| `harness.tasks.<task>.command` | as `harness.command` | the top-level harness when the task has no entry (an entry that sets neither kind nor command counts as none) |

The task keys appear only for tasks that set their own kind or command.

`$schema`, `version`, `upstream.repo`, `upstream.remote`, `upstream.branch`, `patches` and `retired` belong to other commands. A patch entry's fields (`description`, `added`, `pin`, `acceptance`, a retired entry's `retired` and `reason`) belong to the patch commands and are shown by `debaser list`, not here.

### Key Entities

- **Setting**: one configurable key path in the patch list, with an effective value, its source (built-in default or set) and a validator for its type.
- **Agent profile**: a named agent (`claude`, `codex`, `pi`, `opencode`, `plain`) with a built-in command and the output adapter of that kind; a command replaces the built-in call and keeps the adapter.
- **Patch list**: the file that holds every setting and the patches; unchanged as the single source.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: A user with one supported agent installed reaches a working harness in one command, and the displayed command is complete without opening any file.
- **SC-002**: Reading, changing and clearing every setting needs no editor and no knowledge of `patches.json`'s location: one `debaser config` and one `debaser config set` or `unset` per change.
- **SC-003**: Finding out whether a value is a default or an explicit choice takes one `debaser config` and no further lookup.
- **SC-004**: A wrong value never reaches the file: every invalid set is refused, including one that would leave the patch list unable to load, and the file is unchanged.
- **SC-005**: A script gets every setting and its source from one JSON document, with no parsing of the patch list.
- **SC-006**: The rename is not silent: a patch list with the old timeout key fails with a message that names the new key.

## Assumptions

- One user, the maintainer; the rename needs no migration command, and refusing the old key is enough.
- The patch list stays the only source of settings; a machine-wide config file is out of scope for this version.
- The supported agents keep the command-line flags the user guide documents; debaser appends per-kind flags as it does today, and the built-in calls (FR-014) follow the guide's safe examples.
- The base allowed-tools set is deliberately small; project-specific commands stay explicit overrides.
- Settings that name another command's job (`upstream.*`, the schema and version fields, the patches and retired arrays) stay out of the config command's reach.
- The feature builds on the existing config header and terminal views rather than adding a new display style.
