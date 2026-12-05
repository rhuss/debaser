# Data Model: Port debaser to Rust

**Feature**: [spec.md](./spec.md) | **Research**: [research.md](./research.md)

Conventions for all v2 state files:

- JSON, two-space indentation, a trailing newline, `snake_case` keys, and `"version": 2` as the first key (after `$schema` where a file has one).
- Written atomically (temporary file in the same directory, then rename).
- Timestamps are UTC ISO 8601 strings with milliseconds (`2026-11-30T10:00:00.000Z`), as `toISOString` produced in 0.1.2.
- Durations are integer milliseconds.
- Naming rule: stored files use `snake_case`; JSON printed with `--json` uses camelCase; key paths in messages and provenance use the file spelling (contracts/recipe-v2.md "Naming rule").

Where 0.1.2 behavior stays and only key names change, the 0.1.2 data model (`specs/001-standalone-patch-build-tool/data-model.md` and spec 002's additions) remains the reference for meaning.

## Patch list (`patches.json`)

The user's main data. Users and agents may read and edit it, so its structure stays close to 0.1.2 and it gets a published schema (`schemas/patches-2.json`).

| Key | Type | 0.1.2 | Notes |
|---|---|---|---|
| `$schema` | string | none | written by debaser: `https://ro14nd.de/debaser/schemas/patches-2.json` |
| `version` | `2` | `1` | |
| `upstream` | `{repo, remote, branch}` | same | `repo` must match `owner/repo`; `remote` defaults to `upstream`, `branch` to `main` |
| `branch` | string | same | the integration branch; must differ from `upstream.branch` |
| `base_recipe` | string, optional | `recipe` | names a built-in base recipe (contracts/recipe-v2.md) |
| `rebase` | `all` \| `conflicting` \| `off`, optional | same | |
| `harness` | `{command, kind?, timeout_seconds?, attempts?, tasks?}`, optional | `timeoutSeconds` | `kind` is one of `claude`, `codex`, `pi`, `opencode`, `plain` |
| `tree` | string, optional | same | the recorded build directory |
| `patches` | array of Patch | same | the merge order |
| `retired` | array of RetiredPatch | same | |

**Patch**: `source` (Source), `description` (string), `added` (date `YYYY-MM-DD`), `pin` (commit, optional), `acceptance` (`{run, exit?, match?, timeout?}`, optional).

**RetiredPatch**: a Patch plus `retired` (date) and `reason` (string).

**Source**, tagged by `kind`:

| `kind` | Fields |
|---|---|
| `branch` | `name` |
| `pr` | `repo`, `number` |
| `fork-branch` | `repo` or `url`, and `branch` |

Validation rules carry over from `patchlist.ts:112-167`, including the 0.1.2 error wording, with the v2 key names.

`list --json` keeps printing the 0.1.2 shape (`recipe`, `timeoutSeconds` do not appear there, so the output is unaffected).

## Run state (`run.json`)

Exists only while a run is running or stopped. Restructured to match the Rust types. This file has no readers outside debaser.

| Key | Type | From 0.1.2 |
|---|---|---|
| `version` | `2` | none |
| `command` | `build` \| `rebase` | `kind` (the `rebuild` alias is gone) |
| `started_at` | timestamp | `startedAt` |
| `report_dir` | path | `reportDir` |
| `start` | `{tip, head, branch, artifact, tree}` | `startTip`, `startHead`, `startBranch`, `startArtifact`, `tree` |
| `upstream` | `{ref, tip}` | same |
| `phase` | Phase (tagged, below) | `phase` plus the scattered cursors |
| `push` | boolean | same |
| `plan` | array of PlannedPatch | `plan` |
| `merged` | array of `{source, commit, description}` | same |
| `events` | array of `{kind, patch?, step?, detail?}` | same |
| `conflicts` | array of `{patch, files, by}` | same; `by` is `user` \| `harness` \| `rerere` \| null |
| `fixes` | array of Fix | same, `snake_case` |
| `acceptance` | array of `{patch, result, log?, exit?}` | same |
| `accept_attempts` | map from patch to number, omitted when empty | `acceptAttempts` |
| `stop` | `{code, snapshot}` or null | `stopped` |
| `stop_failure` | `{step, acceptance?, head, log, attribution}`, omitted when none | `stopFailure`: the failure the last stop worked out; `continue` clears `stop` but keeps it |
| `harness` | `{calls, current?, uses}` | `calls`, `harnessCall`, `harnessUsage` |
| `timing` | Timing | same |
| `rebased` | array of RebaseResult, omitted until a rebase phase ran | same, `snake_case` |

**Phase**, tagged by `name`. Each variant carries only what that phase needs:

| `name` | Fields |
|---|---|
| `rebase` | `targets` (array of RebaseTarget), `cursor`, `stop` (RebaseStop or null) |
| `merge` | `cursor` |
| `verify` | `step`, `attempts` |
| `accept` | `cursor` |
| `report` | none |
| `rollback` | none |

Three things sit outside the phase on purpose:

- The harness tries per acceptance check are the top-level `accept_attempts`, not part of `accept`. `continue` sends an accept stop back to `verify`, and spec 002's FR-021 keeps the tries until the check passes, so they must survive that change of phase.
- The merge phase stores no harness attempt count, because 0.1.2 reset it on `continue`. The merge loop keeps it in a local variable.
- Code that read 0.1.2's `run.cursor` or `run.step` across phases uses `RunState::merge_cursor()` (the cursor while merging, every patch after the merge phase, none before it) and `RunState::step()`.

**PlannedPatch**: `source`, `display`, `description`, `commit` (or null when skipped), `ref`, `pr_link`, `pr_body?`, `pr_state?` (`OPEN` \| `MERGED` \| `CLOSED`), `pin?`, `acceptance?`, `skip` (`merged` \| `contained` \| null), `merge?`.

**Snapshot**: the files of the tree at a point in time, each mapped to a SHA-256 prefix (16 hex digits) or `missing` or `other`. 0.1.2 used `Bun.hash`; snapshots never cross versions, so the hash may change.

**State transitions** (unchanged from 0.1.2):

```text
build:    (rebase) -> merge -> verify -> accept -> report -> [run.json removed]
                       \         \         \
                        stop ---- stop ---- stop    (exit 2..6, run.json kept)
continue: stop -> the phase it stopped in
rollback: any stop -> rollback -> [run.json removed]
```

## Trust record (`trust.json`)

| Key | Type | From 0.1.2 |
|---|---|---|
| `version` | `2` | `1` |
| `trusted` | map from `owner/repo` to `{sha256, trusted_at}` | `trustedAt` |

The hash input is the 0.1.2 scheme over v2 recipe content: the raw `.debaser/recipe.toml` text, then for each `prompts.<name>.file` path, sorted, `\0<path>\0<content>`.

## Timing history (`timings.json`)

| Key | Type | From 0.1.2 |
|---|---|---|
| `version` | `2` | `1` |
| `runs` | array (at most 20) of `{command, finished_at, partial, active_ms, items, harness_ms}` | camelCase keys |

`items` maps item ids (`fetch`, `merge:<patch>`, `step:<name>`, `accept:<patch>`, ...) to milliseconds. Estimates use the same median rules as 0.1.2.

## Manifest (`manifest.json`)

Read by recipe steps through `DEBASER_MANIFEST`. It is documented in the guide, and the release notes list the change.

| Key | Type | From 0.1.2 |
|---|---|---|
| `version` | `2` | `1` |
| `upstream` | `{repo, branch, commit}` | `tip` renamed `commit` |
| `commit` | string | same: the integration commit that was built |
| `fork_url` | string or null | `fork`, still without credentials |
| `patches` | array of `{source, display, commit, pinned}` | `pin?` replaced by `pinned` (boolean) |

`DEBASER_PATCHES`, `DEBASER_COMMIT` and `DEBASER_FORK_URL` keep their 0.1.2 values.

## Report result (`reports/<id>/result.json`)

```json
{
  "version": 2,
  "result": { "...": "exactly the document build --json and rebase --json print" }
}
```

The inner document keeps the 0.1.2 shape (`report.ts:229-277`), including its own `"version": 1`, because it is output (FR-003). `status` reads the newest build's envelope for "since the last build".

## Lock (`lock`)

Unchanged from 0.1.2, with no version on purpose: `{pid, command, startedAt}`, created with `O_EXCL`, with the same waiting, staleness and takeover rules (`lock.ts:27-58`). Keeping it unchanged means a 0.1.2 process and this release exclude each other.

## Recipe (input, not state)

Defined in [contracts/recipe-v2.md](./contracts/recipe-v2.md). In Rust: `RecipeFile` (one layer as written, with `deny_unknown_fields` and spans), `Layer {id, file, base_dir}` and `EffectiveRecipe {base, project, steps, dependencies, artifact, temporary_files, prompts, provenance, layers}`. `RecipeFile` derives `JsonSchema` behind the `schema` feature (R12).

## Run event (`RunEvent`)

The only input to every view (FR-021). It is a Rust enum with the variants of `LiveEvent` (`live/events.ts:7-81`), with fields unchanged:

| Variant | Fields |
|---|---|
| `Begin` | `command`, `rebase_run`, `branch`, `upstream {name, tip, new_commits}`, `stages`, `items`, `estimate`, `links`, `harness`, `harness_median_ms`, `elapsed_ms` |
| `Stage` | `stage`, `state` (start \| done), `summary?`, `upstream?`, `ms?`, `links?` |
| `Item` | `stage`, `id`, `state` (start \| done \| failed \| skipped), `outcome?`, `detail?`, `ms?` |
| `Retry` | `stage`, `id`, `why` (flaky \| harness \| upstream), `detail` |
| `Harness` | `state` (start \| activity \| end), `stage`, `id`, `attempt`, `limit`, `files?`, `text?`, `usage?`, `ok?`, `reason?` |
| `Log` | `text` |
| `Estimate` | `estimate` |
| `End` | `ok`, `code`, `headline`, `lines`, `report`, `active_ms?`, `brief?`, `handoffs?`, `artifact?` |

`Stage` is `fetch` \| `rebase` \| `merge` \| `verify` \| `accept` \| `after-build` \| `push`.

The plain sink turns `Log` events into the 0.1.2 standard error lines. The live view reduces events into `LiveState` with the pure `apply` function of `live/state.ts:155`, keeping at most 500 log lines.

## Question (`Question` and `Answer`)

The single prompting point (FR-022, R24).

| Variant | Asked by | Answer |
|---|---|---|
| `TrustRecipe {repo, path, sha7, text, changed}` | runs and `debaser trust` | yes / no |
| `ForcePush {branches}` | the rebase phase | yes / no |
| `MovePick {count}` | interactive `move` | a number, or empty to finish |
| `MoveTarget {count}` | interactive `move` | a number |
| `MoveAnother` | interactive `move` | yes / no |
| `ApplyProposal` | `move --propose` | yes / no |

The wording and the re-asking on invalid input are those of 0.1.2. In `TrustRecipe`, `text` is the whole question as a terminal shows it, because a run and `debaser trust` word it differently, and `changed` says whether an earlier version of the recipe was trusted ("changed since you trusted it" rather than "not trusted yet" in the refusal).

`Asker` has three implementations in this feature: the live view, the plain terminal, and no terminal (refuse with the 0.1.2 hint, for example `--trust-recipe`). `Asker::terminal()` tells whether anyone can answer. `move`, `move --propose` and `trust` word their own refusals and check it before asking, as 0.1.2 checked for its `ask` and `line` functions.

## Parity scenario

Defined in [contracts/parity.md](./contracts/parity.md):

- `id`, `title`, `covers`
- `world` (clock, gh, steps), `recipe {v1, v2}`
- `setup` actions
- `run` steps (`args`, `tty`, `answers`, `env`, `expect_code`)
- `tags` (for example `recipe-format`)

Expected results are stored per run step under `tests/parity/expected/<id>/`.

## Inventory entry

A row in `docs/test-inventory.md` or `docs/behavior-contract.md`: `reference` (`<file> :: <title>`, or the contract row id), `status` (`carried` \| `dropped`), and `target` (a Rust test path, `parity:<id>`, `+` for several) or a reason.
