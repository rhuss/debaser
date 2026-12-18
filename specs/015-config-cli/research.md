# Research: Config CLI and harness profiles

## R1: Where the built-in calls live

**Decision**: a new module `harness/profiles.rs` with one function `builtin(kind: &str) -> Option<Vec<String>>` returning the argv for `claude`, `codex`, `pi` and `opencode`, and `None` for `plain` and unknown kinds. `harness::select::configured` calls it when `harness.command` is absent, and `views/settings.rs` calls it to show the effective call.

**Rationale**: the adapter flags already live per kind in the harness plugin modules; the base argv is the same kind of knowledge and belongs in one table next to them. A table keeps the calls testable without starting an agent.

**Alternatives considered**: a `profile` field beside `kind` (rejected: two keys that must agree); a named-harness map (rejected: second format, per-task overrides already cover the case).

**Built-in calls** (from the spec's FR-014, as reviewed):

| Kind | argv |
|---|---|
| `claude` | `claude -p "Follow the instructions in {prompt_file}" --allowedTools Read,Edit,Write,Grep,Glob` |
| `codex` | `codex exec --sandbox workspace-write --skip-git-repo-check "Follow the instructions in {prompt_file}"` |
| `pi` | `pi -p --tools read,edit,bash "@{prompt_file}"` |
| `opencode` | `opencode run --auto "Follow the instructions in {prompt_file}"` |
| `plain` | none; a command is required |

## R2: Refusing the old `timeout_seconds` key

**Decision**: keep `HarnessConfig` without `deny_unknown_fields` (it cannot carry one next to `#[serde(flatten)]`), and add one field `timeout_seconds: Option<serde_json::Value>` that is never written; `load` refuses the list when it is present, with `harness.timeout_seconds is now harness.timeout`.

**Rationale**: serde's `deny_unknown_fields` and `flatten` are mutually exclusive; a sentinel field is the smallest way to catch the one rename that matters without hand-rolling a JSON walk. Unknown *other* keys stay ignored as today.

**Alternatives considered**: scanning the raw JSON before deserializing (more code, same result); accepting the old key as an alias (the spec refuses it, SC-006).

## R3: Durations

**Decision**: new `core/duration.rs` with

- `Timeout` (untagged serde enum): `Text(String)` or `Seconds(f64)`, so a value read from the file is written back as written.
- `parse(text: &str) -> Result<f64>`: integer units `s`, `m`, `h`, combined (`1h30m`, `90m`), and a bare number meaning seconds; anything else (decimals, days, empty, zero, negative) is refused with the accepted shapes.
- `render(seconds: f64) -> String`: the largest exact unit (`15m`, `1h30m`, `90s`), used by the display.

The harness's `Harness.timeout` becomes `f64` seconds, filled by `parse`; `invoke.rs`, `verify::judge` and `rebase.rs` keep taking seconds, so only the parsing and rendering are new.

**Rationale**: store what the user wrote, compare in seconds; one parser serves the file, the CLI and the display. The timeout default stays 900 seconds, shown as `15m`.

**Alternatives considered**: always normalizing the file to seconds (loses the user's wording, and the spec says the file keeps the duration as written); a new crate (`humantime`) for a 30-line parser (not worth a dependency).

## R4: The settings registry and provenance

**Decision**: `core/settings.rs` holds `const SETTINGS: &[Setting]`, one row per key path: `branch`, `base_recipe`, `rebase`, `tree`, `publish.remote`, `publish.branch`, `harness.kind`, `harness.command`, `harness.timeout`, `harness.attempts`, and `harness.tasks.{conflict,check,acceptance,rebase}.{kind,command}`. Each row has a `Kind` (branch name, repo, path, enum `rebase`, profile, argv, duration, count, recipe name) that decides validation and rendering, plus get/set/unset closures over `&mut PatchList`.

Provenance is presence-based: `get` returns `Option<Value>`; `Some` is `set`, `None` is `default`. Enumerated settings (`rebase`) and optional groups (`publish`, `harness.tasks`) follow the same rule.

`set` writes the value, then `validate` runs the same checks `load` runs; `unset` removes the leaf, drops a task entry whose last leaf is gone, and drops `harness` or `publish` when empty.

**Rationale**: one table feeds the display, `set`, `unset`, `--json` and the "known keys" error, so a key cannot exist in one and not another. Validation by re-using `load`'s checks guarantees FR-025.

**Alternatives considered**: per-command match arms (drift); a generic JSON pointer editor (no type validation, no help).

## R5: Command surface and the lock

**Decision**: `debaser config [<key path>] [--json]`, `debaser config set <key> <value>`, `debaser config unset <key>`. `args.rs` takes the verb and the positionals; the first positional `set` or `unset` selects the action, everything else is a prefix. `config` does not appear in `start_view` (no live view). The verb has `locks: false`; `config::run` acquires `lock::acquire` for `set`/`unset` only, then re-reads the list under it as `main` does for mutating commands, and releases on return.

**Rationale**: reading must answer during a run (FR-013's spirit is unaffected), writing must not race a run (FR-008). Reusing the lock module keeps one lock file and one message.

**Alternatives considered**: locking every config call (blocks `config` during a long build for no reason); no lock (a `set` during a build would be lost by the build's own write).

## R6: Value parsing on the command line

**Decision**: `harness.command` and task commands take one shell-style argument: `core/shellwords.rs` splits on whitespace, honors single and double quotes, and refuses an unterminated quote or an empty result. `--json` is not accepted in a value; a JSON array is not a second syntax.

**Rationale**: one rule matches the spec's clarification and keeps the CLI small; quoting is familiar from every shell.

**Alternatives considered**: repeated `--arg` flags (verbose); accepting JSON arrays (two syntaxes to document).

## R7: Display

**Decision**: new `views/settings.rs` renders sections in the style of the existing `views/config.rs` header and `live/term.rs` helpers: a key column, the value, and a dimmed `default` or a plain `set` marker; the harness section prints the expanded call, each task that names its own agent, and `no agent` when there is none. Plain output drops the markers' styling but keeps the words.

**Rationale**: FR-023 asks for the existing theme; the product already has one place for "config header" and one for terminal painting.

**Alternatives considered**: extending `views/config.rs` (it is the path header for `list`/`status`, a different job).

## R8: Ripple

**Decision**: `schemas/patches-2.json` is regenerated (`cargo xtask schema`), `docs/harness.md` and the guide's harness page show the profile form and the `timeout` rename, `reference/commands.adoc` gains `config`, `reference/files-and-codes.adoc` gains the new keys, `docs/behavior-contract.md` gains rows for the command, `cargo xtask inventory check` and `cargo xtask schema check-guide` must pass. Integration tests that set `timeout_seconds` use `timeout`; parity scenarios whose harness config or output changes are re-pinned on purpose (`cargo xtask parity record --v2`), every other scenario stays byte for byte.

**Rationale**: the project's CI checks the schema, the guide examples and the inventory; the boundary lint (`cargo xtask lint`) keeps views and commands apart.

**Alternatives considered**: leaving `docs/harness.md` (it is the source the guide quotes); keeping parity untouched (the rename makes that impossible where a harness is configured).
