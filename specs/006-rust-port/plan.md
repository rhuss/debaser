# Implementation Plan: Port debaser to Rust

**Branch**: `006-rust-port` | **Date**: 2026-11-30 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/006-rust-port/spec.md`

## Summary

Replace the TypeScript/Bun implementation of debaser with a Rust one that users cannot tell apart from 0.1.2. Commands, flags, plain output, `--json` output, the live view and exit codes stay the same. Releases shrink from 90 to 110 MB to a few MB. The port translates the existing structure module by module. Run logic stays synchronous on the main thread, and a drawing thread replaces the Bun `Worker`. The run event stream stays the only boundary between a run and its output, and all questions go through one `ask` point.

Three deliberate changes ride along:

- The state files and recipes get fresh, versioned formats. The recipe format is redesigned for people and agents and published as a JSON Schema that `debaser recipe schema` prints.
- Patch fetches run in parallel.
- `list` and `status` batch their git queries.

Faithfulness is enforced by a parity suite that runs scripted scenarios against the TypeScript and Rust binaries and compares their output, files and terminal frames. Deterministic test hooks make both outputs repeatable.

## Technical Context

**Language/Version**: Rust 1.93 (pinned in `rust-toolchain.toml`), edition 2024. The TypeScript on Bun 1.4.4 implementation stays as the parity reference until it is removed at the end of the feature.

**Primary Dependencies**: `serde`, `serde_json`, `toml`, `sha2`, `libc`, `signal-hook`, `unicode-width`, `unicode-segmentation`, `regex-lite` (R3). Development only: `schemars` (behind a feature, for schema generation), `jsonschema`, `vt100`. External tools as before: `git` 2.38 or newer, `gh` (optional).

**Storage**: Files under the debaser directory (layout unchanged). State files use the v2 JSON formats with `version: 2` ([data-model.md](./data-model.md)). Recipes use TOML format v2 ([contracts/recipe-v2.md](./contracts/recipe-v2.md)).

**Testing**: `cargo test --workspace`: unit tests beside modules, integration tests that drive the binary in a Rust port of the test world, the parity suite (`tests/parity.rs`, custom harness), the schema tests and the smoke test. Inventory checks via `cargo xtask inventory check`.

**Target Platform**: Linux (amd64 and arm64, static musl) and macOS (arm64 and amd64), each built natively on its own GitHub runner.

**Project Type**: CLI tool (single binary) with a release pipeline.

**Performance Goals**:

- fetch phase for 8 patches at a 1 s delay each: under 3 s (SC-004)
- `--version`: under 20 ms warm and under 100 ms cold (SC-005)
- `list` and `status`: at most half of 0.1.2's git processes (SC-006)
- live-view animation: updates at least every 200 ms during blocking git calls (User Story 2)

**Constraints**:

- binary at most 10 MB, checked in CI (FR-023)
- no TUI framework and no git library (FR-024)
- byte-identical output apart from the allowed differences of FR-002a
- no changes to `src/` TypeScript during the freeze beyond test hooks and 0.1.x fixes

**Scale/Scope**: About 11.4k lines of production TypeScript across 33 modules. 526 test cases (183 unit, 277 integration, 66 release-helper). 141 behavior-contract rows. 4 built-in recipes. 968 guide source citations.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

`.specify/memory/constitution.md` is still the unfilled template. It defines no principles and no gates, so there is nothing to violate or justify.

The project conventions observed in specs 001 to 005 apply instead:

- tests with every change
- one behavior per test, with a sentence-style name
- documentation updated with behavior
- no runtime dependency without a reason

The plan follows them. Every runtime crate replaces one Bun API (R3). Every TypeScript test is carried or dropped with a reason (R20). The guide and README are updated in phase 7.

**Post-design re-check**: The design adds one user-visible command (`recipe schema`), new file formats, and a developer tool crate (`xtask`), all required by the spec. No gate applies, and the conclusion holds.

## Project Structure

### Documentation (this feature)

```text
specs/006-rust-port/
├── spec.md
├── plan.md                  # This file
├── research.md              # Phase 0: decisions R1 to R26
├── data-model.md            # Phase 1: v2 state files, events, questions
├── quickstart.md            # Phase 1: how to validate the port
├── contracts/
│   ├── recipe-v2.md         # recipe format v2, errors, recipe schema, recipe --json
│   ├── state-files.md       # v2 versions, upgrade check, refusal message
│   ├── parity.md            # scenarios, hooks, masking, allowed differences, inventories
│   └── release.md           # build, size check, CI, release helpers, removal
├── checklists/requirements.md
├── measurements.md          # written in phase 7 (SC-005)
└── tasks.md                 # Phase 2 output (/speckit-tasks)
```

### Source Code (repository root)

```text
Cargo.toml                   # workspace; [workspace.package] version is the single version source
Cargo.lock
rust-toolchain.toml
crates/debaser/
├── Cargo.toml               # features: schema (schemars derive, dev/xtask only)
├── src/
│   ├── main.rs              # thin: calls debaser::cli::main
│   ├── lib.rs
│   ├── cli/                 # args.rs, usage.rs, output.rs (one Output sink), commands/{add,remove,move,list,build,rebase,continue,rollback,status,recipe,trust}.rs
│   ├── core/                # paths, errors (exit codes), clock (test hook), lock, patchlist, runstate, order, tree, context, json (JsNumber), upgrade (0.1.x check)
│   ├── proc/                # child processes, process groups, timeouts, interrupt registry
│   ├── git/                 # git runner, RepoSnapshot (batched queries), refs, remotes, worktree, rebase, snapshot, index
│   ├── github/              # gh lookups (parallel per command)
│   ├── plugins/             # sources/{pr,fork_branch,branch}, harness/{claude,codex,pi,opencode,plain}, parsers/{bun_test,tsc,cargo_test,generic}
│   ├── recipes/             # format.rs (v2 types), load, resolve, merge, validate (spans, suggestions), trust, builtin/*.toml
│   ├── prompts/             # *.md harness prompt templates (include_str!)
│   ├── run/                 # build, fetch (parallel), rebase_phase, merge, verifyloop, accept, harness_*, stop, resume, rollback, finish, live (event builders)
│   ├── steps/               # step commands, install, leftovers (glob)
│   ├── harness/             # invoke, verify, select
│   ├── report/              # report.md, result envelope, manifest v2, handoffs
│   ├── timings/
│   ├── views/               # plain renderings: list, status, recipe, outcome lines
│   ├── ask/                 # Question, Answer, Asker (live, terminal, none)
│   └── live/                # events, state (reducer), render, screen, term, width, view thread, task_view
└── tests/
    ├── support/             # testworld (world.rs), pty.rs, mask.rs, binary.rs
    ├── data/                # width-corpus.json, glob-corpus.json (generated from Bun)
    ├── parity.rs            # custom harness (harness = false)
    ├── parity/enabled.txt   # scenario ids CI runs; grows story by story
    ├── parity/scenarios/*.toml
    ├── parity/expected/     # recorded from TypeScript
    ├── parity/expected-v2/  # Rust-only pins for recipe-format scenarios
    ├── smoke.rs             # release platform check against DEBASER_BINARY
    ├── upgrade.rs, recipe_schema.rs, fetch_timing.rs, git_process_count.rs, signals.rs, live_cadence.rs
    └── integration/...      # carried integration tests (per R20 inventory)
xtask/
└── src/                     # schema (generate/check/check-guide), size-check, lint (output and prompt boundaries, forbidden crates), inventory (init/check), parity record, release (parse-tag, is-prerelease, is-newer, sums, render)
schemas/
├── recipe-2.json            # generated, committed, served at https://ro14nd.de/debaser/schemas/
└── patches-2.json
scripts/measure-startup.sh   # SC-005
docs/test-inventory.md       # FR-012a
docs/behavior-contract.md    # rewritten (FR-012)
.github/workflows/{ci,release,channel-homebrew,channel-copr,channel-aur}.yml   # Bun steps replaced (contracts/release.md)
packaging/                   # unchanged templates

# Kept until phase 7, then removed (FR-026):
src/  tests/  scripts/release/*.ts  scripts/test-parallel.sh  package.json  bun.lock  bunfig.toml  tsconfig.json
```

**Structure Decision**: A Cargo workspace with the CLI in `crates/debaser` and tooling in `xtask`, side by side with the TypeScript tree until it is removed (R1). Rust modules mirror the TypeScript directories one to one, so each TypeScript file has an obvious Rust counterpart during the port and in reviews. The new pieces are `proc` (process handling that Bun hid), `ask` (the single question point) and `core/upgrade` (the 0.1.x check).

## Implementation phases

The order is R25 in [research.md](./research.md). Each phase ends with its parity scenarios passing on macOS and Linux. The branch merges to main once.

| Phase | Content | Exit criterion |
|---|---|---|
| 0. Freeze setup | TypeScript test hooks (`DEBASER_TEST_CLOCK`, `DEBASER_TEST_FRAMES`); inventory generated; Cargo workspace, toolchain, CI jobs beside Bun | the TypeScript suite still passes; hooks covered by TypeScript tests |
| 1. Parity harness | Rust test world, pty capture, masking, scenario runner, scenarios for the contract rows, results recorded from TypeScript | compare mode runs; TypeScript-versus-TypeScript runs show no differences (runner self-check) |
| 2. Foundation | errors and exit codes, paths, args and usage, clock, proc, state v2 and upgrade check, lock, recipes v2 with schema and `recipe schema` | `--version`, `--help`, usage-error and upgrade scenarios pass; schema tests pass |
| 3. Read-only and editing commands | `list`, `status` (batched), `recipe`, `add`, `remove`, `move` (numbered, propose), `trust` | their scenarios pass; process-count test passes |
| 4. Build engine, plain output | parallel fetch, merge, rerere, steps, verify loop, harness, acceptance, reports, handoffs, stop, `continue`, `rollback`, `rebase`, push | all non-terminal scenarios pass; fetch-timing test passes |
| 5. Live view | events into state, render, screen, term, width, view thread, task view, notifications, signals | all terminal scenarios pass; cadence and signal tests pass |
| 6. Release | workflows, `xtask release`, size check, musl targets, smoke test | release dry run passes (quickstart 9) |
| 7. Wrap-up | docs, README upgrade section, release notes, guide citations and recipe pages, measurements, TypeScript removal, parity switched to check mode | inventories pass; guide drift check passes; all quickstart steps pass |

## Risks

| Risk | Mitigation |
|---|---|
| Frames differ in details such as rounding, width or UTF-16 lengths | width and glob corpora generated from Bun (R8, R22); `js_round` and `utf16_len` helpers; pty byte comparison from phase 1 |
| Parity scenarios are flaky because of timing | event-driven clock and frames (R17); `DEBASER_TEST_FETCH_JOBS=1` in parity runs |
| The maintainer is new to Rust | modules mirror TypeScript one to one; no async, no macros beyond derive; Rust concepts explained in reviews (global instructions) |
| Concurrent fetches into one repository interfere | distinct private refs, `--no-write-fetch-head`, gc off for fetches (R15); a stress test with 16 patches on 4 remotes |
| The port stalls halfway | one branch, phases with exit criteria, feature freeze; main never carries a half port |
| Rust release builds are slower than Bun builds (about 20 s per target in 0.1.2) | fat LTO and one codegen unit cost minutes when nothing is cached; a cargo cache in the release build job, and the dry run reports per-target time against spec 005's 20-minute budget (R19) |

## Complexity Tracking

> Only deviations from the spec's literal wording are listed. No constitution gates exist.

| Deviation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| `patches.json` gets a published schema too (`schemas/patches-2.json`), beyond FR-028's recipe schema | the same user-experience goal as recipes: agents and editors check the patch list as well | none simpler; it costs one derive and one generated file |
| `DEBASER_TEST_FETCH_JOBS` exists only in Rust | the TypeScript fetches are sequential, so the hook means nothing there | comparing fetch frames with masks would hide real differences |
