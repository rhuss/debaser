---

description: "Task list for the config CLI and harness profiles"
---

# Tasks: Config CLI and harness profiles

**Input**: Design documents from `specs/015-config-cli/`

**Prerequisites**: plan.md, spec.md, research.md (R1 to R8), data-model.md, contracts/cli.md, contracts/json.md, quickstart.md

**Tests**: Requested. Every user story names an independent test and acceptance scenarios, and the project works test-first. Unit tests sit beside the code (`#[cfg(test)] mod tests`); integration tests go in `crates/debaser/tests/integration/` (the new module `config.rs`, plus `harness.rs`). Write each test task, or the test part of a "tests first" task, before the code it covers and see it fail.

**Organization**: Tasks are grouped by user story. Paths are relative to the repository root; source lives in `crates/debaser/src/`, tests in `crates/debaser/tests/`.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: Which user story this task belongs to (US1 to US5)

## Global Constraints (every task inherits these)

Copied from the spec and the plan; every task inherits them.

- Rust 1.93.0, edition 2024 (`rust-toolchain.toml`); existing crates only, no new dependency.
- The patch list stays the single source of settings; no second store.
- No em-dash or en-dash characters in any artifact or user-visible string.
- FR-004: "Every command-line key MUST be the key path in the patch list, character for character; there are no aliases or shorthands."
- FR-007: an unknown key is refused naming the known keys; a command-owned key is refused naming the command; `branch` warns.
- FR-010/FR-011/FR-012: a known kind with no command runs the built-in call; a command wins and keeps the adapter; `plain` without a command is refused.
- FR-016/FR-017: `harness.timeout` takes a duration (bare number = seconds; `s`, `m`, `h`, combined; default `15m`); the old key is refused naming the new one.
- FR-023: the display reuses the terminal theme; plain output carries no escape code.
- FR-025: a set or unset that would leave the patch list unloadable is refused.

## Interfaces

Shared APIs the later tasks call. One task implements each row; later tasks use these names and signatures and must not rename them.

- T001, `crates/debaser/src/core/duration.rs`: `pub enum Timeout { Text(String), Seconds(f64) }` (untagged serde); `pub fn parse(text: &str) -> Result<f64, String>` returning seconds; `pub fn render(seconds: f64) -> String`.
- T005, `crates/debaser/src/core/shellwords.rs`: `pub fn split(command: &str) -> Result<Vec<String>, String>`.
- T003, `crates/debaser/src/harness/profiles.rs`: `pub fn builtin(kind: &str) -> Option<Vec<String>>`; `pub fn known() -> &'static [(&'static str, &'static str)]` (name, one-line description) for T012.
- T003, `crates/debaser/src/harness/select.rs`: `Harness.command: Vec<String>` holds the expanded argv; `Harness.timeout: f64` holds seconds.
- T006, `crates/debaser/src/core/settings.rs`: `pub const SETTINGS: &[Setting]`; `Setting::get(&PatchList) -> Option<serde_json::Value>` (`None` = default), `Setting::set(&mut PatchList, serde_json::Value) -> Result<()>`, `Setting::unset(&mut PatchList) -> Result<()>`; `pub fn find(key: &str) -> Option<&'static Setting>`; `pub fn known_keys() -> Vec<&'static str>`.

Output goes through `ctx.progress`, returned lines and the view only (`cargo xtask lint`): `views/settings.rs` and `core/settings.rs` return data or lines, and the command decides. Every text the user reads follows `contracts/cli.md` exactly; JSON follows `contracts/json.md`. `data-model.md` is the canonical source for every key's type and default; tasks cite it instead of repeating it. No em-dash or en-dash characters anywhere.

## Checks

Per-task checks use the fast tier plus the integration modules the task touches, not the full suite (the machine is shared; the slow tier is heavy). Run cargo commands `nice -n 15`; do not share a target directory with another session.

- **Fast check**: `nice -n 15 cargo test`
- **Module checks**: `nice -n 15 cargo test -p debaser --features slow-tests --test integration config::` and `... --test integration harness::`
- **Parity check**: `nice -n 15 cargo test -p debaser --features slow-tests --test parity`
- **Boundary checks**: `nice -n 15 cargo xtask lint`, `cargo xtask inventory check`, `cargo xtask schema --check`, `cargo xtask schema check-guide`
- **Full suite** (T029 only): `nice -n 15 cargo test-all`

## Review Focus

Failure modes the spec implies but does not list, each pinned by a test in the owning task:

- A task entry with neither `kind` nor `command` would expand to nothing: refused at load and at set (T002, T007).
- `harness.command` set while `harness.kind` is absent means `plain`, also for a task entry (T003).
- Changing the kind keeps a custom command and says so (T013).
- Unsetting a task's last leaf removes the task entry and leaves the file loadable (T006, T016).
- The display and `--json` agree on the expanded call (T008, T022).

---

## Phase 1: Setup

- [x] T001 Add `core/duration.rs` with `Timeout` (untagged `Text`/`Seconds`, written back as read), `parse` (bare seconds, `90s`, `10m`, `1h30m`; refuse decimals, days, zero, negative, empty) and `render` (largest exact unit, default `15m`), per research R3 and `data-model.md` "Timeout"; unit tests beside it (`crates/debaser/src/core/duration.rs`).

## Phase 2: Foundational (blocks every user story)

- [x] T002 Reshape the harness config in `crates/debaser/src/core/patchlist.rs`: `HarnessCommand.command` becomes `Option<Vec<String>>`, `HarnessConfig.timeout_seconds` becomes `timeout` (`Timeout`), a never-written `timeout_seconds` sentinel is refused with `harness.timeout_seconds is now harness.timeout`, and `load`/`validate` refuse an unknown kind, `plain` without a command, and a task entry with neither kind nor command (research R2; `data-model.md` "Agent profile"). Unit tests for each refusal.
- [x] T003 [P] Expand profiles in `crates/debaser/src/harness/profiles.rs` (`builtin(kind)` for `claude`, `codex`, `pi`, `opencode`; none for `plain`; table exactly as `research.md` R1) and in `crates/debaser/src/harness/select.rs` (`configured` takes the command when present, else the profile; `Harness.timeout` in seconds from `core::duration::parse`); unit tests for every kind and for a custom command keeping the adapter.
- [x] T004 [P] Carry the runtime `Harness.timeout` rename (the value stays seconds) through `crates/debaser/src/harness/invoke.rs`, `crates/debaser/src/harness/verify.rs`, `crates/debaser/src/rebase/rebase.rs`, `crates/debaser/src/run/accept.rs`, `crates/debaser/src/run/harness_fix.rs`, `crates/debaser/src/run/harness_merge.rs`, `crates/debaser/src/run/stop.rs`, `crates/debaser/src/run/mergeloop.rs` and `crates/debaser/src/run/harness_common.rs`; change the stop text in `crates/debaser/src/harness/failure.rs` and `crates/debaser/src/run/stop_view.rs` from `harness.timeout_seconds` to `harness.timeout`; change the test worlds' JSON key and struct field in `crates/debaser/tests/support/world.rs` and the assertions in `crates/debaser/tests/integration/stop_layout.rs` and `run/harness_common.rs`. Finish with `rg timeout_seconds crates/debaser`: only the v1 format mapping may keep the old spelling. Tests in those modules follow.
- [x] T005 [P] Add `crates/debaser/src/core/shellwords.rs`: split one argument like a shell command line (whitespace, single and double quotes; refuse an unterminated quote and an empty result), per research R6; unit tests beside it.
- [x] T006 Add `crates/debaser/src/core/settings.rs`: the settings table of `data-model.md` "Settings table" (key, kind, get/set/unset over `PatchList`), presence-based provenance, group pruning (a task whose last leaf goes, `harness`/`publish` when empty) and the refused-key list naming the owning command; unit tests for every key's get/set/unset and for the provenance of absent, present and default-equal values.
- [x] T007 Make `crates/debaser/src/core/settings.rs` validate a write by running the loader's checks on the result (`data-model.md` "State transitions of a write", FR-025): a write that would not load is refused and names what is missing; unit test with a task entry left empty and with `plain` and no command.

## Phase 3: User Story 1 - Read every effective setting (Priority: P1, MVP)

**Goal**: one command shows every setting, its value and its source.

**Independent Test**: on a list without a harness, `debaser config` shows the defaults marked as such; with a harness set, the value is marked set.

- [ ] T008 [US1] Write `crates/debaser/src/views/settings.rs`: sections in the `views/config.rs` style, the `default`/`set` markers (dimmed/plain), the expanded harness call with `no agent` when there is none, the tasks that name their own agent, wrapping to the terminal width, no escape codes off a terminal (`contracts/cli.md` "Display"); unit tests for colored and plain output.
- [ ] T009 [US1] Add the `config` verb to `crates/debaser/src/cli/args.rs` and `crates/debaser/src/cli/usage.rs` (`config [<key path>] [--json]`, no patch, no `--json` elsewhere), and dispatch it in `crates/debaser/src/cli/commands/mod.rs`.
- [ ] T010 [US1] Write `crates/debaser/src/cli/commands/config.rs`'s show path: no list refuses with `no patch list yet; create one with debaser add <source>`, a prefix filters, an unknown prefix is refused with the known prefixes; no lock is taken.
- [ ] T011 [US1] Extend the existing `crates/debaser/tests/integration/config.rs` (already registered as `mod config;` in `crates/debaser/tests/integration/main.rs`) with the show scenarios of `quickstart.md` 1 and 4 (defaults marked, subtree, unknown prefix, no list).

## Phase 4: User Story 2 - Choose an agent with one command (Priority: P1)

**Goal**: naming a known agent gives a working call; a custom command still works.

**Independent Test**: setting each kind in turn shows a complete call; a custom command is shown and used unchanged.

- [ ] T012 [US2] In `crates/debaser/src/cli/commands/config.rs`, make `config set harness.kind` and `config set harness.tasks.<task>.kind` with no value list the five profiles with a one-line description and whether the executable is found (reuse `proc::which_in` and `profiles::known`), per FR-019.
- [ ] T013 [US2] Implement `config set harness.kind <name>`: refuse unknown names listing the known ones, refuse `plain` with no command, keep an existing custom command with a warning, warn when the executable is not on `PATH` while still saving (FR-013, FR-020).
- [ ] T014 [US2] Make the run-time path use the expansion: `crates/debaser/src/harness/select.rs` `harness_for` checks the expanded first element, and the stop text and logs name the call the display shows; integration test in `crates/debaser/tests/integration/harness.rs` that a profile (an `exec`-based stand-in, as the existing worlds do) is the call that runs.
- [ ] T015 [US2] Extend `crates/debaser/tests/integration/config.rs` with the agent scenarios of `quickstart.md` 2 (each kind, custom command, plain refused, unknown refused, kind change keeping the command).

## Phase 5: User Story 3 - Change any setting without knowing the schema (Priority: P2)

**Goal**: set and unset any editable key, validated, with refusals that teach.

**Independent Test**: every key sets and unsets; every invalid value is refused and the file is unchanged.

- [ ] T016 [US3] Implement `config set` and `config unset` over the registry: acquire the run lock (research R5), re-read the list under it, validate, write, print `old → new` and the resulting harness; `unset` of a value never set succeeds as "already the default" (FR-005, FR-006, FR-008).
- [ ] T017 [US3] Implement the refusals: unknown key with the known key paths (including a top-level-only key placed in a task entry, such as `harness.tasks.check.timeout` or `harness.tasks.check.attempts`), command-owned key with the owning command, `branch` with a warning, invalid value with the expected shape, empty argv, and the load check from T007 (FR-007, FR-018, FR-025).
- [ ] T018 [US3] Extend `crates/debaser/tests/integration/config.rs` with the set/unset scenarios of `quickstart.md` 4 and 5, including the lock refusal while another command runs and the file unchanged after every refusal.

## Phase 6: User Story 4 - Durations instead of seconds (Priority: P3)

**Goal**: `harness.timeout` takes a duration everywhere.

**Independent Test**: a bare number, `90s`, `10m` and `1h30m` are accepted and displayed; `timeout_seconds` is refused at load.

- [ ] T019 [US4] Wire `harness.timeout` through the registry and the display (`data-model.md` "Timeout"): setting accepts the duration forms, the display renders the normalized value, and clearing returns to `15m` (FR-016).
- [ ] T020 [US4] Extend `crates/debaser/tests/integration/config.rs` and `harness.rs` with `quickstart.md` 3 and the load refusal of a list carrying `timeout_seconds`, asserting the message names `harness.timeout`; move every remaining integration test world's harness JSON from `timeout_seconds` to `timeout` (`rg timeout_seconds crates/debaser/tests`), including `stop_layout.rs`.

## Phase 7: User Story 5 - Read the config from a script (Priority: P3)

**Goal**: one JSON document with values and sources.

**Independent Test**: `debaser config --json` matches `contracts/json.md` for a list with defaults, with a harness, and with a prefix.

- [ ] T021 [US5] Implement `--json` over the same registry: ordered keys, `{value, source}`, expanded argv arrays, the stored timeout (the duration string or whole number as written; the rendered `15m` only for the absent default, per FR-021), task map, prefix filtering (FR-021, `contracts/json.md`); unit tests beside `crates/debaser/src/cli/commands/config.rs`.
- [ ] T022 [US5] Extend `crates/debaser/tests/integration/config.rs` with the JSON scenarios, including piped output and the prefix form.

## Phase 8: Polish & Cross-Cutting Concerns

- [ ] T023 [P] Regenerate `schemas/patches-2.json` with `cargo xtask schema` and check `cargo xtask schema --check`.
- [ ] T024 [P] Update `docs/harness.md`, the guide's `docs/guide/content/modules/ROOT/pages/recipe-author/harness.adoc` and `docs/guide/content/modules/ROOT/pages/reference/patches-json.adoc` to the profile form, the optional command and `timeout`; check `cargo xtask schema check-guide`.
- [ ] T025 [P] Update `docs/guide/content/modules/ROOT/pages/reference/commands.adoc` (`config` and its forms), `reference/files-and-codes.adoc` (the new keys and the rename) and `docs/behavior-contract.md` (rows for the command); check `cargo xtask inventory check`.
- [ ] T026 Re-pin the parity scenarios the rename or the profile change touches on purpose (`cargo xtask parity record --v2 --filter <ids>`); every other scenario keeps its output byte for byte (SC-005).
- [ ] T027 Walk `quickstart.md` end to end in a test world and fix what the walk exposes.
- [ ] T028 Update `docs/test-inventory.md` where a carried test's name or coverage changed.
- [ ] T029 Full gate: `cargo test-all`, `cargo clippy --workspace --all-targets --locked --features debaser/slow-tests,xtask/slow-tests -- -D warnings`, `cargo fmt --check`, `cargo xtask lint`, `cargo xtask inventory check`, `cargo xtask schema --check`, `cargo xtask schema check-guide`.

## Dependencies & Execution Order

- T001 blocks T002 (the timeout type) and T019.
- T002 blocks T003, T006 and every user story.
- T003 blocks T012, T013, T014.
- T005 blocks T016 (command values).
- T006 blocks T007, T008, T016, T021.
- T008 and T009 block T010; T010 blocks T011 and every `set` task.
- T016 blocks T017 and T019; T021 blocks T022.
- T023 to T028 may run after the stories they describe; T029 is last.
- US1 is the MVP. US2 follows it; US3 adds the writes. US4 is carried by the foundational parser and needs only its wiring. US5 reads the same registry.

## Parallel Example

After T006:

```
T008 views/settings.rs          T012 profiles listing
T003 harness/profiles.rs         T005 core/shellwords.rs
```

T023 (schema), T024 (harness docs) and T025 (reference docs) touch different files and can run together.

## Implementation Strategy

1. Shape first: duration, patch list, profiles, settings registry (T001 to T007) with tests, so every later task is small.
2. US1 delivers the MVP: `debaser config` reads.
3. US2 makes one command enough to choose an agent.
4. US3 adds writes; US4 wires durations; US5 adds JSON.
5. Polish closes schema, docs, parity and the full gate.
