---

description: "Task list for the upstream pin and patch list export/import"
---

# Tasks: Pin the upstream, and share a patch list to rebuild from

**Input**: Design documents from `specs/014-pin-and-share-patchlist/`

**Prerequisites**: plan.md, spec.md, research.md (R1 to R12), data-model.md, contracts/cli.md, contracts/shared-json.md, quickstart.md

**Tests**: Requested. Every user story names an independent test and acceptance scenarios, and the project works test-first. Unit tests sit beside the code (`#[cfg(test)] mod tests`); integration tests go in `crates/debaser/tests/integration/` (new modules `pin.rs` and `share.rs`). Write each test task, or the test part of a "tests first" task, before the code it covers and see it fail.

**Organization**: Tasks are grouped by user story. Paths are relative to the repository root; source lives in `crates/debaser/src/`, tests in `crates/debaser/tests/`.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: Which user story this task belongs to (US1 to US3)

## Rule for every task

Copied from plan.md "Global Constraints"; every task inherits them.

- FR-001: "Without a pin, every build, report and `--json` output MUST behave exactly as before this feature."
- FR-004: "A build of a pinned list MUST merge onto the recorded commit and never use the branch tip as its base. Own branches MUST be rebased onto the pin by replaying only their own commits"
- FR-007: "`status --json` and the manifest MUST add a `pin` object (`commit`, `tag` or null) under `upstream` only when a pin is set"
- FR-014: "The file MUST NOT contain source code, credentials, the agent harness configuration, the build directory, the publish target, the rebase mode or retired patches."
- FR-016: "`debaser import <file>` MUST validate the file against its schema version before changing anything"
- FR-019: "`import` MUST refuse, without changing anything, a target that already holds a patch list"
- FR-021: "When the file brings commands or agent prompts (...), `import` MUST show every one of them and get confirmation in a terminal before writing; without a terminal it MUST require `--yes`."
- FR-022: "`import` MUST NOT build, fetch patches, need a `gh` login or write access"
- FR-023: "An imported list MUST be evolvable with the existing commands (...) without any import-specific state."

Output goes through returned lines, `Outcome` and `cli/output.rs` only (`cargo xtask lint`); `run/base.rs` and `share/*` return data; stdin is read only in `ask/`. Every text the user reads follows `contracts/cli.md`; the shared file follows `contracts/shared-json.md`. Every new serialized field is optional with `#[serde(default, skip_serializing_if = "Option::is_none")]` so unpinned output keeps its bytes. `docs/test-inventory.md` and `docs/behavior-contract.md` are not touched. No em-dash or en-dash characters anywhere.

Test commands (machine is shared, see plan.md Testing): after each task `CARGO_TARGET_DIR=<scratchpad>/tgt-014 nice -n 15 rtk proxy cargo test`; per touched integration module `nice -n 15 rtk proxy cargo test --features debaser/slow-tests --test integration <module>::` with the same target directory; `cargo test-all` niced only at the checkpoints.

---

## Phase 1: Setup

**Purpose**: test world support used by all stories

- [ ] T001 Add a tag helper to the integration world (`tag(&self, name, commit)` creating and pushing an annotated tag in `github/acme/widget.git`, and `move_tag`) in crates/debaser/tests/support/world.rs and expose it through crates/debaser/tests/integration/common.rs
- [ ] T002 Create empty integration modules crates/debaser/tests/integration/pin.rs and crates/debaser/tests/integration/share.rs and register them in crates/debaser/tests/integration/main.rs

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: the pin's data model, which build, status, export and import all read

- [ ] T003 Tests first, then add `UpstreamPin { commit, tag }` and `Upstream.pin` (data-model.md `UpstreamPin.commit`, `UpstreamPin.tag`) with serde skip attributes, schemars description and example, and hand parsing in `validate()` (commit 40 lowercase hex, tag non-empty without whitespace; unit tests for a valid pin, a bad commit, an empty tag, and an unpinned list round-tripping byte for byte) in crates/debaser/src/core/patchlist.rs
- [ ] T004 Regenerate schemas/patches-2.json with `cargo xtask schema`, add the pin to the key corpus test that "covers every key", and confirm `cargo xtask schema --check` and the description/example tests pass (crates/debaser/src/core/patchlist.rs tests, schemas/patches-2.json)
- [ ] T005 Add optional `tracked: Option<String>` and `pin: Option<UpstreamPin>` to `UpstreamTip` (data-model.md `RunState.upstream.tracked`, `RunState.upstream.pin`) with a unit test that an unpinned `run.json` keeps its bytes, in crates/debaser/src/core/runstate.rs

**Checkpoint**: an unpinned list, `list --json` and `run.json` are unchanged; a pinned list loads and saves.

---

## Phase 3: User Story 1 - Build on a release exactly (Priority: P1) 🎯 MVP

**Goal**: `debaser pin <ref>|--clear` and pinned builds that merge onto the recorded commit, with every surface naming the pin.

**Independent Test**: in the world, tag an upstream commit behind the tip, `debaser pin <tag>`, build, check the base and the named pin in status, manifest and report; clear the pin, build, check the base is the tip.

### Tests for User Story 1

- [ ] T006 [P] [US1] Integration tests for the `pin` verb per contracts/cli.md "`debaser pin`" (show pinned/unpinned, pin a tag, pin a full commit, pin an abbreviated commit, refuse a branch name and `#12`, refuse an unknown abbreviation, `--clear` twice, `--clear` with a ref is a usage error, refuse with no list and while a run is stopped, `--json` shape, `(not on upstream/main)` for a tag off the branch) in crates/debaser/tests/integration/pin.rs
- [ ] T007 [P] [US1] Integration tests for pinned builds (US1 acceptance 2, 4, 6 and edge cases): base equals the pinned commit, upstream commits newer than the pin are absent from the build, an own branch based on the newer tip carries only its own commits on the pin and moved, a PR based on the newer tip warns `brings N upstream commits newer than the pin` and is still merged, a moved tag warns and builds the recorded commit, an unreachable pin with no local copy stops before merging with both hints, an unreachable pin present locally builds with a warning, `pin --clear` then build uses the tip, in crates/debaser/tests/integration/pin.rs
- [ ] T008 [P] [US1] Integration tests for pinned reporting: `status` header and `status --json` `upstream.pin {commit, tag, newerCommits, onBranch}` with `upstream.tip` still the branch tip, a patch merged upstream after the pin labeled `merged upstream after the pin`, `move --propose` treating it as still needed, manifest `upstream.pin` and `upstream.commit`, report text, ending line, and publish subject/body per contracts/cli.md "Pinned output changes", in crates/debaser/tests/integration/pin.rs

### Implementation for User Story 1

- [ ] T009 [US1] Tests first, then implement `fetch_base(ctx, list) -> Result<Base>` per research.md R2 (tracked fetch unchanged; pinned: fetch commit into `refs/debaser/pin`, tag into `refs/debaser/tags/<tag>`, moved-tag warning, offline-but-local warning, explained stop naming `debaser pin <ref>` and `debaser pin --clear`) with data-model.md `Base` in new crates/debaser/src/run/base.rs, registered in crates/debaser/src/run/mod.rs
- [ ] T010 [US1] Wire `fetch_base` into the build: replace `fetch_remote` in `fetch_all` (crates/debaser/src/run/fetch.rs:87) so `run.upstream.tip` is the base, set `tracked`, `pin` and `r#ref = refs/debaser/pin` when pinned (crates/debaser/src/run/build.rs:94), and push `Base.warnings` into the run's warnings
- [ ] T011 [US1] Under a pin, count `rev-list --count <pin>..<merge-base(patch, tracked)>` for each PR and fork-branch patch after its fetch and add the `<patch> brings N upstream commits newer than the pin` warning (research.md R4) in crates/debaser/src/run/fetch.rs
- [ ] T012 [US1] Own branches under a pin (research.md R3): add `exclude: Option<String>` to `Env` and rebase with `--onto <pin> <tracked> <branch>` when set, in crates/debaser/src/rebase/rebase.rs; set it from `run.upstream.tracked` in `env_of` and use `fetch_base` instead of `fetch_remote` at crates/debaser/src/run/rebase_phase.rs:491 and :472
- [ ] T013 [US1] Change the up-to-date rule under a pin (a branch is current only when `merge-base(branch, tracked) == pin`) in crates/debaser/src/rebase/select.rs, with unit tests for both rules
- [ ] T014 [US1] Add the `pin` verb: `Verb` entry (positionals 0..=1, `--clear`, `--json`, `locks: true`) and `Opt::Clear` in crates/debaser/src/cli/args.rs, dispatch in crates/debaser/src/cli/commands/mod.rs, usage line in crates/debaser/src/cli/usage.rs, `ADDED_USAGE_LINES` in crates/debaser/tests/support/mask.rs
- [ ] T015 [US1] Tests first (pure classifier: 40 hex, tag via `ls-remote`, 4 to 39 hex, refused forms), then implement show/pin/clear per research.md R5 and contracts/cli.md (refuse with no list via `list_of`, while running via `refuse_while_running`; write data-model.md `UpstreamPin.commit`/`UpstreamPin.tag`; update or delete `refs/debaser/pin`) in new crates/debaser/src/cli/commands/pin.rs
- [ ] T016 [US1] Pinned status (research.md R6): per-patch merge checks and `SelectEnv.upstream` use the pin, a second check against the tracked tip labels `merged upstream after the pin`, text header in crates/debaser/src/views/status.rs, JSON `upstream.pin` only when pinned in crates/debaser/src/cli/commands/status.rs
- [ ] T017 [US1] Pinned `move --propose`: use the pinned commit as the base for `ask_upstream_prs`, `merge_commit_in` and containment, with and without `--fetch`, in crates/debaser/src/run/propose.rs
- [ ] T018 [P] [US1] Manifest and report: `ManifestUpstream.pin` (data-model.md "Manifest and report additions") in crates/debaser/src/report/manifest.rs; report text lines and JSON `upstream.pin` in crates/debaser/src/report/report.rs
- [ ] T019 [P] [US1] Ending line `built <b> on upstream <tag> (<short>) with N patches` in crates/debaser/src/run/finish.rs and the rebase line in crates/debaser/src/run/rebase_phase.rs:602
- [ ] T020 [P] [US1] Publish message: subject `debaser: <repo>@<tag> with N patches` and body `Pinned: <tag> <commit>` when pinned, carried through `BuildRecord.upstream`, in crates/debaser/src/publish/message.rs and crates/debaser/src/publish/record.rs, with unit tests for pinned and unpinned messages
- [ ] T021 [US1] Checkpoint: run `pin::`, `build::`, `rebase::`, `status::` integration modules and `--test parity` (unchanged), then `cargo test-all` niced; fix regressions

**Checkpoint**: Story 1 is complete and independently usable (MVP).

---

## Phase 4: User Story 2 - Export the patch list as one portable file (Priority: P2)

**Goal**: `debaser export [--output <file>]` writes the shared file per contracts/shared-json.md.

**Independent Test**: export a world list with a PR, a fork branch, a pushed own branch, a pin and a local recipe with a prompt file; validate against `schemas/shared-1.json` and compare each field with the list.

### Tests for User Story 2

- [ ] T022 [P] [US2] Integration tests for export (US2 acceptance 1 to 7 and contracts/cli.md "`debaser export`"): every patch kind, own branch as `fork-branch` of `me/widget`, pinned and unpinned upstream, inlined recipe and prompt file, stdout vs `--output`, never-pushed own branch stops with `debaser push <b>`, ahead and diverged warnings, own-branch pin not on the pushed copy stops, absolute prompt path stops, and a scan that the file contains no `harness`, `tree`, `publish`, `rebase`, `retired`, `file://`, absolute path or credential (SC-006), in crates/debaser/tests/integration/share.rs

### Implementation for User Story 2

- [ ] T023 [US2] Tests first (round trip, `deny_unknown_fields`, version check), then add the shared format types (data-model.md `SharedList.version`, `SharedList.upstream.url`, `SharedList.upstream.branch`, `SharedList.upstream.pin`, `SharedList.branch`, `SharedList.base_recipe`, `SharedList.patches`, `SharedList.recipe`, `SharedPatch.source`, `SharedPatch.description`, `SharedPatch.added`, `SharedPatch.pin`, `SharedPatch.acceptance`, `SharedRecipe.text`, `SharedRecipe.prompts`) with schemars descriptions and examples in new crates/debaser/src/share/format.rs and crates/debaser/src/share/mod.rs, registered in crates/debaser/src/lib.rs
- [ ] T024 [US2] Generate schemas/shared-1.json: add `shared()` in crates/debaser/src/schemas.rs and write/check it in xtask/src/schema.rs (drift test like `the_committed_schemas_are_the_generated_ones`)
- [ ] T025 [P] [US2] Tests first, then the URL functions of research.md R8 (`upstream_url`, `github_repo_of` for HTTPS, `git@`, `ssh://` and `DEBASER_GITHUB` URLs, `public_fork` with GitHub, other-host HTTPS without credentials, and refusals for other-host SSH, `file://` and paths) in new crates/debaser/src/share/urls.rs
- [ ] T026 [US2] Implement `export(ctx) -> Result<(SharedList, Vec<String> /*warnings*/)>` per research.md R9: live patches only, own branches through `copy_of` and `public_fork`, push-state checks and stops, own-branch pin ancestry, recipe text plus relative prompt files with path safety, nothing from data-model.md's excluded list, in new crates/debaser/src/share/export.rs
- [ ] T027 [US2] Add the `export` verb (`--output <file>` as `Opt::Output`, read-only, no lock) in crates/debaser/src/cli/args.rs, dispatch and new crates/debaser/src/cli/commands/export.rs (stdout pretty JSON with trailing newline or atomic write plus `exported N patches to <file>`; warnings to stderr), usage in crates/debaser/src/cli/usage.rs, `ADDED_USAGE_LINES` in crates/debaser/tests/support/mask.rs
- [ ] T028 [US2] Checkpoint: run `share::` export tests and `cargo xtask schema --check`; fix regressions

**Checkpoint**: Story 2 is independently usable (the file is a readable record even without import).

---

## Phase 5: User Story 3 - Rebuild someone else's build from the file (Priority: P3)

**Goal**: `debaser import <file> [--into] [--branch] [--yes]` recreates an ordinary patch list and prints the next commands.

**Independent Test**: export from the world, import into an empty temp directory with `DEBASER_GITHUB` pointing at the world, compare the list with the export, build without credentials, compare the merged patch commits and base with the sharer's build.

### Tests for User Story 3

- [ ] T029 [P] [US3] Integration tests for import (US3 acceptance 1 to 8, contracts/cli.md "`debaser import`", quickstart.md 5 and 6): clone into the repository name and into `--into`, adopt a clone of the same upstream (remote matched, `--into` refused), refuse a clone of another repository, refuse an existing list leaving `patches.json` and `recipe.toml` byte-identical (SC-005), refuse an existing local branch and `--branch main`, `--branch` override, refuse a non-empty target directory, confirmation listing without a terminal refused unless `--yes`, no prompt for a file without commands, refuse version 2, unknown field, non-GitHub upstream and a `..` prompt path with nothing written, next-commands output including `debaser trust` for an untrusted `.debaser/recipe.toml`, `--json` shape, in crates/debaser/tests/integration/share.rs
- [ ] T030 [P] [US3] Integration test for the full loop (SC-003, SC-004, FR-023): sharer builds and exports; receiver imports in an empty directory and builds with no `gh` and no credentials; same base and same merged patch commits; then `pin --clear`, `pin <newer tag>`, `add`, `move`, `remove` work on the imported list, in crates/debaser/tests/integration/share.rs

### Implementation for User Story 3

- [ ] T031 [US3] Add `Question::ImportCommands { lines }` with arms in `TerminalAsker`, `NoTerminalAsker` (explained refusal "pass --yes") and the live asker, in crates/debaser/src/ask/mod.rs and crates/debaser/src/ask/live.rs
- [ ] T032 [US3] Make the command listing reusable: a public `commands_of` with a prompt-path prefix parameter (trust keeps `.debaser/`), plus acceptance check `run` arrays, in crates/debaser/src/recipes/trust.rs, unit-tested
- [ ] T033 [US3] Tests first (prompt path safety, target decision, refusal order), then implement the import core per research.md R10 in new crates/debaser/src/share/import.rs: validate (data-model.md `SharedList.version`, `SharedList.upstream.url` mapped back to `owner/repo`), decide adopt vs clone, confirm before any change, `git clone <github_base>/<repo>.git <dir>`, refuse existing list or branch (removing a clone made by this run), write the list via `patchlist::create`/`save` (data-model.md "Import: imported patch list"), `recipe.toml` and prompt files atomically, and return the next commands
- [ ] T034 [US3] Add the `import` verb (`<file>` positional, `--into` as `Opt::Into`, `--branch`, `--yes`, `--json`) in crates/debaser/src/cli/args.rs, the no-repository bypass beside `recipe schema` in crates/debaser/src/cli/main.rs, new crates/debaser/src/cli/commands/import.rs, usage in crates/debaser/src/cli/usage.rs, `ADDED_USAGE_LINES` in crates/debaser/tests/support/mask.rs
- [ ] T035 [US3] Checkpoint: run `share::` and `pin::` integration modules, `--test parity`, then `cargo test-all` niced; fix regressions

**Checkpoint**: all three stories work independently and together.

---

## Phase 6: Polish & Cross-Cutting Concerns

- [ ] T036 [P] Document `pin`, `export`, `import` in docs/guide/content/modules/ROOT/pages/reference/commands.adoc, `upstream.pin` in docs/guide/content/modules/ROOT/pages/reference/patches-json.adoc and docs/guide/content/modules/ROOT/pages/reference/manifest-json.adoc, the pinned header in docs/guide/content/modules/ROOT/pages/user/status.adoc, and a section "Pin a release and share the list" in docs/guide/content/modules/ROOT/pages/user/patch-list.adoc; run `cargo xtask schema check-guide`
- [ ] T037 [P] Update README.md (Quick start, Patch list) and crates/debaser/src/cli/agent-help.md for the three commands
- [ ] T038 [P] Add docs/release-notes/0.2.2.md (new commands `pin`, `export`, `import`; optional `upstream.pin`; `schemas/shared-1.json`)
- [ ] T039 Final gates: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo xtask lint`, `cargo xtask schema --check`, `cargo xtask inventory check`, niced `cargo test-all`; walk quickstart.md scenarios 1 to 6 against the test world

---

## Dependencies & Execution Order

- **Setup (T001, T002)** → **Foundational (T003 to T005)** → stories.
- **US1 (T006 to T021)**: needs Foundational. T009 before T010 to T013 and T016, T017. T014 before T015. T018 to T020 are independent of each other after T010.
- **US2 (T022 to T028)**: needs Foundational (pin model for `upstream.pin`); independent of US1's run wiring. T023 before T024, T026; T025 before T026; T026 before T027.
- **US3 (T029 to T035)**: needs US2's format and URLs (T023, T025). T031, T032 before T033; T033 before T034. The full-loop test T030 also needs US1 (pinned build) and US2 (export).
- **Polish (T036 to T039)**: after the stories it documents.

## Parallel Examples

- US1 tests: T006, T007, T008 together (one file, written as separate test functions by one agent, or sequentially).
- US1 surfaces after T010: T018, T019, T020 in parallel (different files).
- US2: T025 (urls) in parallel with T023/T024 (format, schema).
- Polish: T036, T037, T038 in parallel.

## Implementation Strategy

1. **MVP**: Setup + Foundational + US1. Pinning alone removes the fork-branch workaround. Stop at the T021 checkpoint and validate.
2. **Increment 2**: US2 (export), a readable record of the build.
3. **Increment 3**: US3 (import), closing the sharing loop.
4. Polish and final gates.
