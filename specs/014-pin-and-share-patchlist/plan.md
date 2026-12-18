# Implementation Plan: Pin the upstream, and share a patch list to rebuild from

**Branch**: `014-pin-and-share-patchlist` | **Date**: 2026-12-17 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/014-pin-and-share-patchlist/spec.md`

## Summary

Two features, delivered in order:

1. **Upstream pin** (Stories 1, P1): `upstream.pin {commit, tag?}` in `patches.json` (optional, skipped when absent, R1). A new `run/base.rs::fetch_base` decides the base: the tracked tip as today, or the pinned commit fetched into `refs/debaser/upstream_pin` with moved-tag and offline handling (R2). It feeds `run.upstream.tip`, so every reader of the base follows the pin. Own branches replay only their own commits with `rebase --onto <pin> <cut>` (cut = the branch's own base) (R3); PRs that drag in post-pin upstream commits warn (R4). New verb `debaser pin [<ref>|--clear]` (R5). Status, propose, report, manifest, ending and publish message name the pin; JSON gains optional keys only (R6).
2. **Export/import** (Stories 2 and 3, P2/P3): a new `share/` module and `schemas/shared-1.json` (R7). `debaser export [--output]` writes upstream as a GitHub HTTPS URL, own branches as public fork branches, and the local recipe with its prompt files inlined, after push-state checks (R8, R9). `debaser import <file> [--into] [--branch] [--yes]` runs without a repository, validates, confirms commands, clones or adopts, refuses existing lists and branches, writes an ordinary patch list and prints the next commands (R10).

## Technical Context

**Language/Version**: Rust 1.93.0 (pinned in `rust-toolchain.toml`)

**Primary Dependencies**: existing crates only (serde, serde_json, schemars behind the `schema` feature). git 2.38+ at run time; new git uses: `fetch <remote> +<sha>:<ref>`, `ls-remote --tags`, `ls-remote --get-url`, `clone`, `rebase --onto` (already used).

**Storage**: `patches.json` v2 gains optional `upstream.pin`; `run.json` v2 gains optional `upstream.tracked` and `upstream.pin`; manifest/report JSON gain optional `upstream.pin`; private refs `refs/debaser/upstream_pin` and `refs/debaser/upstream_tags/<tag>`; new file format `shared-1.json` (outside debaser's directory, user-chosen location).

**Testing**: fast tier after each task: `CARGO_TARGET_DIR=<scratchpad>/tgt-014 nice -n 15 rtk proxy cargo test`. Slow tier per touched module: `--features slow-tests --test integration pin::` / `share::` / `build::` / `status::` / `rebase::`, and `--test parity`, same target dir, niced. `cargo test-all` niced only at checkpoints. Also `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, `cargo xtask lint`, `cargo xtask schema --check`, `cargo xtask schema check-guide`, `cargo xtask inventory check`.

**Target Platform**: macOS and Linux, amd64 and arm64.

**Project Type**: CLI (crate `crates/debaser` plus `xtask`).

**Performance Goals**: no extra git process for unpinned lists; a pinned fetch adds one commit fetch and one tag fetch; FR-004a adds one `merge-base` and one `rev-list` per PR/fork patch under a pin only; export does not fetch.

**Constraints**: unpinned output byte-identical (FR-001, SC-002, parity); JSON gains optional keys only; import changes nothing before validation and confirmation and leaves an existing list untouched (FR-019, SC-005); no credentials or local paths in exported files (FR-014, SC-006); import never writes outside the clone and debaser's directory (prompt path validation, R10).

**Scale/Scope**: patch lists of tens of patches; shared files of a few kilobytes.

## Global Constraints

Copied from the spec; every task inherits them.

- FR-001: "Without a pin, every build, report and `--json` output MUST behave exactly as before this feature."
- FR-004: "A build of a pinned list MUST merge onto the recorded commit and never use the branch tip as its base. Own branches MUST be rebased onto the pin by replaying only their own commits"
- FR-007: "`status --json` and the manifest MUST add a `pin` object (`commit`, `tag` or null) under `upstream` only when a pin is set"
- FR-014: "The file MUST NOT contain source code, credentials, the agent harness configuration, the build directory, the publish target, the rebase mode or retired patches."
- FR-016: "`debaser import <file>` MUST validate the file against its schema version before changing anything"
- FR-019: "`import` MUST refuse, without changing anything, a target that already holds a patch list"
- FR-021: "When the file brings commands or agent prompts (...), `import` MUST show every one of them and get confirmation in a terminal before writing; without a terminal it MUST require `--yes`."
- FR-022: "`import` MUST NOT build, fetch patches, need a `gh` login or write access"
- FR-023: "An imported list MUST be evolvable with the existing commands (...) without any import-specific state."

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

`.specify/memory/constitution.md` is the unfilled template, so there are no ratified principles to check. The plan follows the project's working rules, as specs 007 to 013 did:

- **Parity with recorded behavior**: no recorded scenario uses a pin, export or import; new usage lines go into `ADDED_USAGE_LINES`. Every parity scenario keeps its bytes. Pass by design.
- **Test world over mocks**: pin, export and import are covered by integration tests that run the binary against the bare-repository world, with tags added to the upstream and an empty directory for import. Pass.
- **Boundary lint** (`cargo xtask lint`): `run/base.rs` and `share/*` return data; printing stays in `cli/output.rs`; the import confirmation goes through `ask/`. Pass, to be confirmed by the lint.
- **Frozen inventories**: `docs/test-inventory.md` and `docs/behavior-contract.md` are not touched. Pass.
- **Small features** (user preference): import prints the next commands instead of building; no publish refresh, no `--from`. Pass.

Post-design re-check: unchanged. The one new top-level module (`share/`) holds a new file format with its own schema; it does not add a new kind of persistent state to debaser's directory.

## Project Structure

### Documentation (this feature)

```text
specs/014-pin-and-share-patchlist/
├── plan.md              # This file
├── research.md          # Phase 0: decisions R1-R12
├── data-model.md        # Phase 1: UpstreamPin, refs, RunState, SharedList
├── quickstart.md        # Phase 1: validation scenarios
├── contracts/
│   ├── cli.md           # pin, export, import, pinned output
│   └── shared-json.md   # the shared file with an example
└── tasks.md             # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
crates/debaser/src/
├── core/patchlist.rs        # UpstreamPin, Upstream.pin, validate()
├── core/runstate.rs         # UpstreamTip.tracked, .pin
├── run/base.rs              # NEW: fetch_base (pin fetch, moved tag, offline), known_base (no fetch)
├── git/refs.rs              # refs/debaser/upstream_pin, upstream_tags/<tag>
├── run/fetch.rs             # use fetch_base; FR-004a count
├── run/rebase_phase.rs      # use fetch_base; Env.exclude
├── run/build.rs, finish.rs  # ref name, ending line
├── run/propose.rs           # pinned base for merged lookup
├── rebase/cut.rs            # NEW: cut_point (the branch's own base under a pin)
├── rebase/rebase.rs, select.rs   # --onto <pin> <cut> at every rebase call; SelectEnv.tracked; up-to-date rule
├── cli/commands/{push,trust,recipe}.rs, recipes/load.rs  # read the base through known_base/fetch_base
├── plugins/sources/branch.rs     # pushed_copy, factored out of copy_of
├── cli/args.rs              # verbs pin/export/import; Opt::Clear/Output/Into
├── cli/main.rs              # import runs without a repository
├── cli/commands/{pin,export,import}.rs   # NEW
├── cli/commands/status.rs, views/status.rs  # pinned header, JSON pin
├── report/{report,manifest}.rs, publish/{message,record}.rs  # pin naming
├── ask/{mod,live}.rs        # Question::ImportCommands
├── recipes/trust.rs         # commands_of unchanged; import lists commands through runs_of
├── share/{mod,format,urls,export,import}.rs  # NEW
├── schemas.rs               # shared() schema
└── cli/usage.rs, cli/agent-help.md
schemas/patches-2.json       # regenerated (optional pin)
schemas/shared-1.json        # NEW
xtask/src/schema.rs          # writes/checks shared-1.json
crates/debaser/tests/integration/{pin,share}.rs  # NEW; main.rs registers them
crates/debaser/tests/support/{world.rs,mask.rs}  # tag helper; ADDED_USAGE_LINES
docs/guide/.../reference/{commands,patches-json,manifest-json}.adoc, user/{patch-list,status}.adoc
docs/release-notes/0.2.2.md, README.md
```

**Structure Decision**: single crate, as today. The pin is spread over existing modules because it changes the base every phase already reads; export/import get their own `share/` module because they define a new file format with no ties to the run machinery.

## Delivery Order

1. Pin model + schema (R1) → `fetch_base` and run wiring (R2) → own-branch replay (R3) → FR-004a (R4) → `pin` verb (R5) → status/propose/report/manifest/publish (R6). Checkpoint: Story 1 integration tests, parity, `cargo test-all`.
2. Shared format + schema (R7) → URLs (R8) → export (R9). Checkpoint: Story 2 tests.
3. Import (R10) → docs (R12). Checkpoint: Story 3 tests, full gates.

## Complexity Tracking

No constitution violations to justify.
