# Brainstorm: Config CLI and harness profiles

**Date:** 2026-12-18
**Status:** active

## Problem Framing

Every setting debaser has lives in `patches.json`, inside `.git/debaser/`, and no command writes it. Setting up a coding agent means hand-writing the `harness` object: the command array, the `kind` that must match it, the `{prompt_file}` placeholder in the right position, and the tool-permission flags that differ per agent. Each `kind` already appends its own flags (`claude` adds `--output-format stream-json --verbose`, `codex` adds `--json` after `exec`, `pi` adds `--mode json`, `opencode` adds `--format json`), so debaser knows part of the calling syntax but not the rest, and the user has to remember the file's location, its schema and those flags.

Success: a new user picks an agent with one command and gets a working call; anyone can read every effective setting, where it came from, and change one without opening the file. The file stays the source of truth, so nothing depends on a hidden database.

Anti-goals: no second copy of the settings that can drift from `patches.json`; no interactive wizard that hides what it wrote; no machine-wide config file in this round; no requirement to learn a schema to use the CLI.

## Approaches Considered

### A: `kind` becomes the profile, `command` optional (chosen)

`{"kind": "claude"}` with no `command` runs the built-in Claude Code call; `command` overrides it while keeping the same adapter; `{"command": [...]}` without a kind stays `plain`, a custom command. One key covers both "which agent" and "how to call it", the schema grows by making `command` optional, and the adapter that parses output and appends flags is the same thing that owns the base command.

### B: A separate `profile` key next to an always-unfolded `command`

Clearer separation, but two keys that must agree (`profile: claude` with a codex-looking command), and the profile and the kind would drift into two names for one thing.

### C: A named harness registry

`"harnesses": {"mine": {...}}` with `"harness": "mine"`. Handles "claude for conflicts, codex for checks" with less repetition, but adds a second format to learn; per-task overrides already cover that case.

### Dropped: a machine-wide config file

Would let one machine-wide file serve every checkout. Dropped for this round: it adds a second source with its own precedence and trust questions. Built-in profiles plus the patch list cover the need; the layer can be added later without breaking the shape below.

## Decision

Approach A, with one uniform rule for the CLI: every command-line key is the key path in `patches.json`, character for character. No shorthand. `timeout_seconds` is renamed to `timeout` and takes a duration.

## Key Requirements

### Storage

- `harness.kind` names the agent: `claude`, `codex`, `pi`, `opencode` or `plain`. It is both the adapter for the output and the built-in command.
- `harness.command` becomes optional. Absent with a known `kind`, the profile's built-in command runs. Present, it replaces that command and keeps the adapter. `kind` absent with a command still means `plain`; `kind: plain` without a command is refused.
- Built-in commands (my call; the leading executable is replaceable through `command`):
  - `claude`: `claude -p "Follow the instructions in {prompt_file}" --allowedTools Read,Edit,Write,Grep,Glob`
  - `codex`: `codex exec --sandbox workspace-write --skip-git-repo-check "Follow the instructions in {prompt_file}"`
  - `pi`: `pi -p --tools read,edit,bash "@{prompt_file}"`
  - `opencode`: `opencode run --auto "Follow the instructions in {prompt_file}"`
- The default `--allowedTools` set is deliberately small (Read, Edit, Write, Grep, Glob); project commands such as `bun test` stay an explicit override. (My call; a broader default grants more than a profile can safely guess.)
- `harness.timeout` replaces `harness.timeout_seconds` and accepts a duration: a bare number is seconds, and `90s`, `10m`, `1h30m` are accepted. Default stays 15 minutes. The old key is refused with a message naming the new one; there is one user and no migration tooling. (My call.)
- `attempts` keeps its name and default (3), and per-task overrides keep working: a task may name its own `kind` and `command`, and no task inherits the top-level `kind` unless it names one.
- Nonexistent agent binary: saving a profile whose executable is not on `PATH` warns but still saves, since the file may be used on another machine. (My call.)

### CLI

- `debaser config` shows every setting with its value and its source: built-in default, or set in the patch list. Defaults are dimmed, explicit values are not, so an override is visible.
- `debaser config <prefix>` shows one subtree, for example `debaser config harness`.
- `debaser config set <key> <value>` validates per key: a duration for `timeout`, a shell-split argument list for `command`, `all|conflicting|off` for `rebase`, a profile name for `kind`. It prints the old and new value plus the resulting effective harness.
- `debaser config unset <key>` removes an explicit value and returns to the default.
- `debaser config set harness.kind` with no value lists the profiles with a one-line description and whether that agent is on `PATH`.
- `debaser config set` refuses keys that belong to commands (`upstream.*`, `$schema`, `version`, `patches`, `retired`), naming the command that owns them. `branch` is allowed with a warning. (My call.)
- `config set` and `unset` take the run lock like every other mutating command.
- `debaser config --json` prints the same values and sources for scripts. (My call.)

### Docs and tests

- The guide's harness page, the `files-and-codes` reference, the commands reference and the schema (`patches-2`) follow the new shape; the `timeout` rename is spelled out.
- `config` has no 0.1.x counterpart, so it is Rust-only and outside the parity suite; the changed `harness` shape needs parity scenarios re-pinned where a harness appears.
- Tests: profile expansion per kind, custom command with and without a kind, duration parsing, per-key validation, refusal of command-owned keys, and the source labels in the display.

## Open Questions

- Should `debaser config` replace the header `list` and `status` print today, or leave it as it is?
- How is `harness.command` typed on the command line: a shell-split string only, or also a JSON array, and how are quotes and spaces documented?
- Does `config` list the effective command for each task when `harness.tasks` sets its own agent?
- Which duration spellings are in scope besides `s`, `m`, `h` and combinations (decimals, days)?
- Should the profile list say which flags debaser appends, next to each profile, so the call is fully visible without the guide?
- Is a `debaser config edit` (open `$EDITOR` at the file) wanted at all, or does it contradict the goal of not learning the schema?
