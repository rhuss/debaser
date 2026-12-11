# Implementation Plan: Publish builds to an append-only branch

**Branch**: `009-append-only-publish` | **Date**: 2026-12-10 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/009-append-only-publish/spec.md`

## Summary

debaser keeps rebuilding the integration branch from upstream. A patch list may now name a publish target (a remote and a branch). After a fully successful run, `build --publish` (or a yes on a terminal, or `debaser publish` later) creates one commit with the build's tree and the parents `<published head>`, `<build>`, and pushes it without force. Commits on the published branch that this patch list did not publish need consent (`--adopt` or a yes) after debaser lists them and summarizes what the build would change. Each publish commit lists upstream and the merged patches and ends with trailers that let the next run recognize debaser's own publishes from the remote alone.

The work splits into: the patch list field and its checks; a new `publish` module (classify the published head, summarize changes, render the message and trailers, create and push the commit, keep a record of finished builds); hooks into the build's fetch phase (start check) and finish (publish step); the `publish` command; `status`, `list`, `rollback`, reports, the live view and the rebase phase; tests, the parity mask, docs.

## Technical Context

**Language/Version**: Rust 1.93.0 (pinned in `rust-toolchain.toml`), edition as in `crates/debaser/Cargo.toml`

**Primary Dependencies**: existing crates only (serde, serde_json, schemars behind the `schema` feature, libc). No new dependency.

**Storage**: files in debaser's data directory (`<git-common-dir>/debaser/`): `patches.json` gains `publish`; `run.json` gains optional fields; new `builds/<commit>.json` records (only with a publish target); new ref `refs/debaser/last_build` (only with a publish target).

**Testing**: `cargo test --workspace` (unit tests beside modules, integration tests in `crates/debaser/tests/integration/`, parity in `crates/debaser/tests/parity.rs`), `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, `cargo xtask schema --check`, `cargo xtask lint`, `cargo xtask inventory check`.

**Target Platform**: macOS and Linux, amd64 and arm64; git 2.38 or newer at run time.

**Project Type**: CLI (single crate `crates/debaser` plus `xtask`).

**Performance Goals**: a publish adds at most a few seconds over the push it replaces: one `ls-remote`, one fetch of the published branch, a first-parent log scan, one `commit-tree`, one push.

**Constraints**: with no publish target configured, every existing output, recording and file stays byte for byte as it is (SC-006); the only allowed difference is the usage text, masked by the parity runner. The published branch is never force-pushed (FR-016). No interactive question without a terminal.

**Scale/Scope**: patch lists of tens of patches; published branches with thousands of commits (a downstream `main` taken over once). Foreign-commit and change lists are capped at 20 entries per kind.

## Global Constraints

Copied from the spec; every task inherits them.

- FR-001: "Without it, every command MUST behave exactly as before this feature."
- FR-016: "It MUST NOT force-push, delete or rewrite the published branch under any circumstances."
- FR-012: "list the foreign commits (the 20 newest, with a count of the rest; see Key Entities) and a summary of what the build changes relative to the published head: the number of files added, removed and changed, and the paths of up to 20 files of each kind with a count of the rest."
- SC-006: "With no publish target configured, every existing test and recorded output passes unchanged, except the usage text, which lists the new `publish` command and the `--publish` and `--adopt` flags; the parity runner masks those new usage lines, as it masks the `recipe schema` line."
- Assumptions: "Pushing uses git's own credentials, as `--push` does today; debaser adds no authentication of its own."

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

`.specify/memory/constitution.md` is the unfilled template, so there are no ratified principles to check. The plan follows the project's working rules instead, as earlier specs did:

- **Parity with recorded behavior** (spec 006 contract): no new output, key or file appears without a publish target. Pass by design (research R13, R18).
- **Test world over mocks**: every behavior is covered by integration tests that run the binary against bare repositories (research R19). Pass.
- **Boundary lint** (`cargo xtask lint`): the new `publish` module sits beside `run` and `rebase`, uses `git::*` helpers and is called from `run` and `cli`; views receive data, never call git. Pass, to be confirmed by the lint.
- **Frozen inventories**: `docs/test-inventory.md` and `docs/behavior-contract.md` are not touched (row counts are fixed). Pass.

Post-design re-check: unchanged; the design adds no exception.

## Project Structure

### Documentation (this feature)

```text
specs/009-append-only-publish/
├── plan.md              # This file
├── research.md          # Phase 0: decisions R1-R20
├── data-model.md        # Phase 1: config, run state, build record, outcome, marker
├── quickstart.md        # Phase 1: end-to-end validation in a scratch setup
├── contracts/
│   ├── cli.md           # commands, flags, usage lines, questions, output lines, exit codes
│   ├── json.md          # result.json / --json publication record, status --json, list --json
│   └── commit-message.md # publish commit message and trailer grammar
├── checklists/requirements.md
└── tasks.md             # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
crates/debaser/src/
├── publish/                 # NEW module
│   ├── mod.rs               # publish(): fetch head, classify, summarize, consent, commit, push -> Publication
│   ├── target.rs            # PublishTarget helpers, destination checks (FR-002, FR-016)
│   ├── marker.rs            # trailer format and parsing; find the newest own publish (FR-012, FR-015)
│   ├── message.rs           # render the publish commit message from a BuildRecord (FR-015)
│   ├── record.rs            # BuildRecord save/load/prune, refs/debaser/last_build (FR-008)
│   └── summary.rs           # foreign commits and change summary (FR-012), shared by status
├── lib.rs                   # pub mod publish
├── core/paths.rs            # builds/<commit>.json path
├── core/patchlist.rs        # PatchList.publish: Option<PublishTarget>, hand validation
├── core/runstate.rs         # RunState.publish: Option<PublishRun>, RunState.publication
├── core/tree.rs             # ConfigInfo.publish (skip when None)
├── core/errors.rs           # Exit::Usage doc covers a failed or refused publish
├── cli/args.rs              # Opt::Publish, Opt::Adopt, Options fields, VERBS += publish
├── cli/usage.rs             # two removable usage entries
├── cli/commands/{mod,build,publish(NEW),status,list}.rs
├── run/{build,fetch,finish,preflight,rollback}.rs
├── run/{rebase_phase,resume}.rs  # call publish_preflight (rebase, continue); pass the published branch to rebase::push
├── rebase/select.rs         # published branch is never rebased or pushed
├── rebase/push.rs           # second guard: never push the published branch
├── ask/mod.rs               # Question::Publish
├── live/{events,state,render,term}.rs  # Stage::Publish
├── views/{config,status}.rs # header line, status publish line
├── report/report.rs         # "Publish" section, result.json "publication"
└── git/{remotes,git,refs}.rs  # push without force, commit-tree with message on stdin, helpers, refs/debaser/last_build

crates/debaser/tests/
├── integration/publish.rs   # NEW: all publish scenarios
├── integration/main.rs      # mod publish; usage-line guard covers the new lines
├── integration/common.rs    # shared ls_remote, a bare "downstream" repository helper
├── support/mask.rs          # drop the new usage lines too
└── parity.rs                # unchanged call site, mask list grows

schemas/patches-2.json       # regenerated (cargo xtask schema)
README.md, docs/guide/content/modules/ROOT/{nav.adoc,pages/...}
specs/006-rust-port/contracts/parity.md  # "usage" allowed-difference row names the new lines
```

**Structure Decision**: single crate as today; the publish logic gets its own module so `run/finish.rs` and `cli/commands/publish.rs` share one code path (FR-008: "the same rules as a publish at the end of a build").

## Design Overview

### Flow in `build --publish`

1. `preflight` (run/preflight.rs): with a publish target, run the destination checks (R2, `publish_preflight`) and refuse before anything changes. Only `build` calls `preflight`, so `rebase_command` (run/rebase_phase.rs) and `resume` (run/resume.rs) call `publish_preflight` themselves.
2. `fetch_phase` (run/fetch.rs), right after the upstream fetch (fetch.rs:71) and before the recipe load and patch fetch: when the run publishes (`run.publish` set), fetch the published branch (R5), classify its head (R6), keep it as `run.publish.seen`. Without `--adopt` and without a terminal, refuse when consent would be needed (FR-013). Errors here leave nothing behind (run.json is not saved yet).
3. The run proceeds unchanged (merge, verify, accept).
4. `finish` (run/finish.rs), after the integration push (finish.rs:159) and before `write_report` (finish.rs:165): write the build record and move `refs/debaser/last_build` (R10), then call `publish::publish`, which asks the one terminal question itself when publishing was not requested or consent is needed (R11, FR-007), store the `Publication` in `run.publication`, adjust `code`, `lines`, `brief`, `reason`. Publishing never returns `Err` for expected failures; it returns an outcome, so the run still finishes cleanly.

### `debaser publish`

Lock, refuse while a run is stopped or running, refuse unless `refs/heads/<branch>` equals `refs/debaser/last_build` (FR-008), load the build record for that commit, preflight destination checks, then the same `publish::publish` with `Consent::from(--adopt, terminal)`. Prints lines or, with `--json`, the publication record. No run report.

### Other commands

- `status`: one line after the header, and a top-level `publish` key in `--json`, only with a target (R13). `--fetch` also fetches the published branch.
- `list`: the header shows `publish  <remote>/<branch>`; `list --json` `config.publish` (R13).
- `rollback` (`restore_previous`): move `refs/debaser/last_build` to `-prev`, add the hint line (FR-018).
- Rebase phase (`rebase/select.rs`): a patch whose branch is the published branch in the repository the publish remote pushes to is never rebased or pushed (R16).

## Complexity Tracking

No constitution violations to justify.
