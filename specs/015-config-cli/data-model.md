# Data model: Config CLI and harness profiles

## Setting

One configurable key path in `patches.json`.

| Field | Meaning |
|---|---|
| `key` | the dotted key path, exactly as `debaser config set` takes it |
| `kind` | branch name, repository, path, `rebase` mode, profile name, argv, duration, count, recipe name |
| `get(&PatchList)` | the value as the file holds it, or `None` |
| `set(&mut PatchList, Value)` | validate and write |
| `unset(&mut PatchList)` | remove; drop a group that becomes empty |

**Provenance**: `None` from `get` is `default` (the built-in default applies); `Some` is `set`. Presence-based, not value-based, with one exception: `branch` is always in the file, so it is `set` only when it differs from `debaser`.

**Settings table** (key → type → default):

| Key | Type | Default |
|---|---|---|
| `branch` | branch name | `debaser` |
| `base_recipe` | recipe name | automatic choice |
| `rebase` | `all`, `conflicting`, `off` | `all` |
| `tree` | path | the build worktree beside the checkout |
| `publish.remote` | remote name | none (no publishing) |
| `publish.branch` | branch name | none |
| `harness.kind` | profile | none (no agent) |
| `harness.command` | argv | the profile's built-in call |
| `harness.timeout` | duration | `15m` |
| `harness.attempts` | count, at least 1 | `3` |
| `harness.tasks.<task>.kind` | profile | the top-level harness when the task has no entry; `plain` when the task names a command without a kind |
| `harness.tasks.<task>.command` | argv | the top-level harness when the task has no entry |

`<task>` is one of `conflict`, `check`, `acceptance`, `rebase`.

**Refused keys** (owned by a command): `upstream.repo`, `upstream.remote`, `upstream.branch`, `$schema`, `version`, `patches`, `retired`. `branch` is editable and warns.

## Agent profile

| Field | Meaning |
|---|---|
| `name` | `claude`, `codex`, `pi`, `opencode`, `plain` |
| `adapter` | how the output is read; the same name today |
| `builtin` | the argv that runs the agent, or none for `plain` |
| `appends` | the streaming flags debaser adds (unchanged per kind) |

**Expansion rule**: a `command` that is present wins; otherwise the kind's `builtin` applies; `plain` without a command is invalid.

## Timeout

| Form | Example | Meaning |
|---|---|---|
| bare number | `900` | seconds |
| seconds | `90s` | seconds |
| minutes | `10m` | minutes |
| hours plus minutes | `1h30m` | combined |

Stored as written (string or number); parsed to seconds; displayed as `15m`, `2h`, `90s`. Refused: zero, negatives, decimals, days, other units, empty text.

## Patch list (unchanged container)

`patches.json` v2 with the same sections; the only shape changes are the optional `harness.command`, the meaning of `harness.kind`, and `harness.timeout` in place of `harness.timeout_seconds`.

## State transitions of a write

1. Read the list (under the lock for `set`/`unset`).
2. Validate the value by the setting's type; refuse without writing.
3. Apply get/set/unset; drop empty groups.
4. Run the loader's validation on the result; if it would not load, refuse the whole write (FR-025) and report what is missing.
5. Write the file and print old → new.
