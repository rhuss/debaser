# Implementation Plan: A clear end of a build, `debaser push`, reviewed agent fixes, and clickable links

**Branch**: `013-clear-build-ending` | **Date**: 2026-12-13 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/013-clear-build-ending/spec.md`

## Summary

Five changes, one feature:

1. **Short ending** (`run/ending.rs`, `live/render.rs`): a structured `Ending` (needs you, done for you, details line) replaces the card's string brief; the card draws it after its bars and counts. `--verbose` swaps it for the details; plain output and `--json` keep the details (research R1 to R4).
2. **Details** (`run/finish.rs`, `run/rebase_phase.rs`, `rebase/push.rs`, new `rebase/fix_block.rs`, `report/report.rs`): each fact once, `debaser push <b>` instead of raw `git push`, the build branch's push with its log, an `agent fixes to review:` block with reject commands, and `report.md` sections `Pushes` and `Agent fixes to review` (R5).
3. **Agent fixes held for review** (new `rebase/fixes.rs`, `rebase/rebase.rs`, `offer_push`): a record `fixes.json` that survives runs and follows a re-rebase by subject and author time; `refs/debaser/rebased/<b>` points at the commit before the first fix so both reject commands keep the branch waiting; held branches are never pushed without acceptance; `--accept-fixes` on `build`, `rebase`, `push` (R7, R8).
4. **`debaser push`** (new `cli/commands/push.rs`): pushes pending own branches (found by `select` without fetching and read through `push::waiting`, as `status` reads them, pending branches behind upstream again included, their fixes attached after that) and the build branch recorded in `refs/debaser/unpushed_build`, with today's leases, asking per held branch on a terminal (R6, R9).
5. **Status and links** (`views/status.rs`, new `views/names.rs`): `status --verbose`, grouped hints on a terminal; a `Names` helper links PRs, own branches, the build branch and commits on origin (OSC 8 on a terminal, Markdown in `report.md`) and colors names by kind; the card turns debaser's own escapes into styled segments (R10, R11). Public JSON gains optional keys only (R12); parity gets a tag `ending` and a Markdown-link mask (R13).

## Technical Context

**Language/Version**: Rust 1.93.0 (pinned in `rust-toolchain.toml`), edition as in `crates/debaser/Cargo.toml`

**Primary Dependencies**: existing crates only. git 2.38 or newer at run time; every git feature used is older (`log --format=%H%x1f%P%x1f%at%x1f%s`, `rev-list`, `push --force-with-lease`, `update-ref --stdin`, `reset --keep`, `rebase -i`).

**Storage**: `run.json` v2 gains optional fields (`RunState.accept_fixes`, `RunState.branch_push`, `RebaseResult.review`, `PushOutcome::Held`); a new record `fixes.json` in debaser's directory; a new ref `refs/debaser/unpushed_build`; `refs/debaser/rebased/<b>` points at the commit before the first fix when a branch has fixes; `reports/push-<stamp>/` for `debaser push`'s logs, pruned like `rollback-` directories.

**Testing**: fast tier after each task: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test`. Slow tier per touched module: `--features slow-tests --test integration <module>::` (`push::`, `rebase::`, `build::`, `status::`, `live::`, `origin_copy::`), and `--test parity`, same target directory and `nice`. Full `cargo test-all`, niced, only at checkpoints (the machine is shared; the slow tier is heavy). Also `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, `cargo xtask lint`, `cargo xtask inventory check`.

**Target Platform**: macOS and Linux, amd64 and arm64.

**Project Type**: CLI (crate `crates/debaser` plus `xtask`).

**Performance Goals**: no extra git process for a run without agent fixes and without a failed build push; one `git log` per re-rebased branch with recorded fixes; one `git rev-list` per branch with a record entry in `status`, `push` and at the start of a run; `debaser push` costs what `status` costs to select (no fetch) plus the pushes; names and links cost no process.

**Constraints**: no unaccepted agent fix reaches its branch on origin (SC-003); no command line in any ending or block is wrapped or cut by debaser (FR-008, edge case "narrow terminal"); output that is not a terminal carries no escape code (FR-019); public JSON only gains optional keys, exit codes unchanged except FR-022's case (FR-022); every parity scenario not changed on purpose keeps its output byte for byte (SC-005).

**Scale/Scope**: patch lists of tens of patches; up to about ten own branches waiting for a push at a time (nine in the user's run), a handful with agent fixes.

## Global Constraints

Copied from the spec; every task inherits them.

- FR-001: "The end of a build or `rebase` run, also one that `continue` resumed, MUST be the short ending (FR-003 to FR-007) when standard output is a terminal and `--verbose` is not given, and the details (FR-008) otherwise." ("terminal" as the spec's assumption defines it, research R1)
- FR-005: "Items MUST be ordered by severity, failures first, and MUST each name the cause and at most one command; the one exception is the item for agent fixes to review (FR-013)."
- FR-005a: "The short ending MUST NOT leave out anything that needs the user."
- FR-007: "The short ending MUST NOT contain log paths, undo commands or 40-character commit ids."
- FR-008: "The details MUST list each per-branch fact once (...), with every command whole and never wrapped or cut by debaser." "`report.md` MUST always contain the details."
- FR-009a: "`debaser push` MUST refuse to run while a run is running or stopped, as `debaser publish` does (exit 1)"
- FR-012: "An own branch with agent fix commits whose fixes are not accepted MUST NOT be pushed by any push of a build or `rebase` run (...) or by a plain `debaser push`."
- FR-012a: "A later run that rebases such a branch again MUST NOT lose its unaccepted fixes: it stays held back until they are accepted."
- FR-015: "debaser MUST NOT keep a "rejected" state"
- FR-019: "Output that is not a terminal MUST contain no escape codes, as today"
- FR-022: "`--json` output, `result.json` and `status --json` MUST keep their structure; anything new is optional."
- FR-023: "every other scenario keeps its output byte for byte."
- SC-003: "No agent fix reaches its own branch on origin without being accepted (by naming, a yes, or `--accept-fixes`), in every recorded test, also when the push happens in a later run."

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

`.specify/memory/constitution.md` is the unfilled template, so there are no ratified principles to check. The plan follows the project's working rules, as specs 007 to 011 did:

- **Parity with recorded behavior**: the changes on purpose are the finished live card, the `push:`/`retry:` commands, two status hints and Markdown links in `report.md`; they get a tag `ending`, a mask and v2 pins, an always-on Markdown-link mask for 0.1.x comparisons, and added usage lines in `ADDED_USAGE_LINES`, with the reason in the parity notes (research R13). Every other scenario keeps its bytes. Pass by design.
- **Test world over mocks**: every behavior is covered by integration tests that run the binary against bare repositories, a refusing `pre-receive` hook, the stand-in harness and a pty for terminal runs. Pass.
- **Boundary lint** (`cargo xtask lint`): `ending.rs`, `fix_block.rs`, `fixes.rs` and `names.rs` return data or lines; printing stays in `cli/output.rs` and `live/view.rs`; the new question goes through `ask/`. Pass, to be confirmed by the lint.
- **Frozen inventories**: `docs/test-inventory.md` and `docs/behavior-contract.md` are not touched; carried tests keep their names (tests whose asserted text changes on purpose keep their names and change their assertions). Pass.

Post-design re-check: unchanged; the design adds no exception. The one new persistent file (`fixes.json`) follows the existing records (`published.json`, `builds/`), and the one new ref follows `refs/debaser/last_build`.

## Project Structure

### Documentation (this feature)

```text
specs/013-clear-build-ending/
├── plan.md              # This file
├── research.md          # Phase 0: decisions R1-R15
├── data-model.md        # Phase 1: run.json fields, fixes.json, refs, Ending, Names, transitions
├── quickstart.md        # Phase 1: validation scenarios
├── contracts/
│   ├── cli.md           # short ending, details, push, status, help, links, exit codes
│   └── json.md          # optional keys in result.json and status --json
├── checklists/requirements.md
└── tasks.md             # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
crates/debaser/src/
├── core/runstate.rs          # R6/R7/R8: accept_fixes, branch_push (BranchPush), RebaseResult.review (Review), PushOutcome::Held
├── core/paths.rs             # R7: Paths::fixes()
├── git/refs.rs               # R6: unpushed_build()
├── rebase/fixes.rs           # NEW R7: fixes.json load/save/accept/forget, carry after a rebase, attach to pending results, reject command
├── rebase/fix_block.rs       # NEW R5: the "agent fixes to review" block (terminal, status, Markdown)
├── rebase/mod.rs             # pub mod fixes, fix_block
├── rebase/rebase.rs          # R7: finish() carries recorded fixes, sets review, rebased/<b> = base, writes the record
├── rebase/push.rs            # R3/R5/R6/R7/R9/R11: refusal_line, push() drops the record and never pushes unaccepted fixes, push_build, build_waiting, waiting (shared by push and status), retry: debaser push, fix wording, Names; attention() removed
├── rebase/own_block.rs       # R11: names and origin commits linked
├── run/ending.rs             # NEW R2-R4: Ending, Need, NeedLine, Severity; of_run()
├── run/mod.rs                # pub mod ending
├── run/rebase_phase.rs       # R5/R8: offer_push holds and accepts, Pushed.held, push: debaser push, ending in rebase_loop, ended_lines
├── run/finish.rs             # R2/R5/R6: build push log, BranchPush, unpushed_build, details without move lines, ending; attention() removed
├── run/build.rs              # R8: run.accept_fixes from BuildOptions
├── run/live.rs               # R11: tones; fork_path replaced by Names' origin
├── report/report.rs          # R5/R11/R12: Pushes and Agent fixes sections, Markdown links, fixes keys, prune push- dirs
├── cli/args.rs               # R9/R10: Opt::AcceptFixes, push verb, status accepts Verbose
├── cli/usage.rs              # R14: added usage lines
├── cli/agent-help.md         # R14: push step
├── cli/outcome.rs            # R2: ending replaces brief
├── cli/commands/mod.rs       # R1/R2/R9: dispatch push, end_view drops the ending with --verbose, warned() items
├── cli/commands/push.rs      # NEW R9: debaser push
├── cli/commands/build.rs, cli/commands/rebase.rs   # R8: pass accept_fixes
├── cli/commands/status.rs    # R10/R12: attach reviews, unpushed build, short flag, JSON keys
├── ask/mod.rs                # R9: Question::AcceptFixes
├── views/names.rs            # NEW R11: Names (Plain, Terminal, Markdown)
├── views/list.rs             # R11: kind_tone public
├── views/status.rs           # R10/R11: short and verbose hints, cell, PATCH tone, linked hints and Conflicts
├── views/mod.rs              # pub mod names
├── live/events.rs            # R2/R11: End.ending, Begin.tones, Stage.tones
├── live/state.rs             # R2/R11: Ended.ending replaces Ended.brief; tones merged like links
└── live/render.rs            # R2/R11: ending drawing, styled(), no undone list or flaky ↻ with an ending, row tones

crates/debaser/tests/
├── integration/push.rs              # NEW: debaser push, held fixes, prompt, reject, re-rebase
├── integration/rebase.rs, build.rs, status.rs, live.rs, origin_copy.rs   # changed assertions and new tests (R15)
├── integration/common.rs            # refusing pre-receive hook helper
├── support/mask.rs, support/scenario.rs   # R13: tag ending, cut_push_commands, Markdown-link mask, ADDED_USAGE_LINES
└── parity/expected-v2/...                 # R13: new and re-recorded pins

xtask/src/parity.rs                  # R13: tag list and shapes
docs/guide/content/modules/ROOT/pages/user/own-branches.adoc, user/first-build.adoc, user/status.adoc, user/headless.adoc,
    recipe-author/harness-verification.adoc, reference/commands.adoc, reference/files-and-codes.adoc,
    overview/how-it-works.adoc       # FR-024
specs/006-rust-port/parity-notes.md, specs/006-rust-port/contracts/parity.md   # R13
specs/013-clear-build-ending/spec.md # research R1: the assumption that defines "terminal"
```

**Structure Decision**: single crate. Four new modules keep each new concern in one place: `run/ending.rs` (what the short ending says), `rebase/fixes.rs` (the fix record and its rules), `rebase/fix_block.rs` (the copyable fix block, like spec 011's `own_block.rs`) and `views/names.rs` (links and colors for every name); `cli/commands/push.rs` is the new command.

## Phases of work (for /speckit-tasks)

1. **Run state, records, refs** (foundation): the optional `run.json` fields and `PushOutcome::Held`; `Paths::fixes()`; `refs::unpushed_build()`; `rebase/fixes.rs` with unit tests (round trip, unreadable file, carry by subject and author time, accepted kept or cleared, base and `newest`, reject commands); serde test that a 0.2.x `run.json` loads.
2. **Fixes across runs** (US3 prerequisite, FR-012a): `rebase.rs` `finish` carries and records fixes and sets `rebased/<b>` to the base; `fixes::attach` after `select` in `before_build`, `rebase_command`, `status`; integration tests: a re-rebase keeps unaccepted fixes, both reject commands leave the branch waiting.
3. **Holding and accepting in runs** (US3, US4): `--accept-fixes` (args, usage lines, `BuildOptions`, `rebase_command`, `RunState`, `continue`), `offer_push` holds and accepts, progress lines, exit 0 when only held (FR-022); integration tests for `build --push`, `rebase --push`, a yes on a pty, `--accept-fixes` across `continue`, SC-003.
4. **Build branch record and `debaser push`** (US2, US3): `finish` writes the push log, `BranchPush` and `unpushed_build`; `cli/commands/push.rs`, `Question::AcceptFixes`, `push-` report directories and pruning; integration tests (all, named, nothing, unknown name, stopped run, refusal, the build branch, the prompt, the note without a terminal).
5. **Names, links and colors** (US5): `views/names.rs`, `kind_tone` public, status PATCH tone and linked hints and Conflicts, `styled()` in the card, live tones and own-branch links, Markdown links in `report.md`; unit tests per mode, a pty test that names carry links and a plain test that nothing carries escapes (SC-004).
6. **Details** (FR-008, FR-015): push lines with `debaser push <b>`, the build branch's line, no move lines, `fix_block.rs`, `report.md` sections, `result.json` keys; unit tests and integration tests that paste every printed command into a shell in the test world (SC-002).
7. **Short ending** (US1): `run/ending.rs`, `Outcome.ending` and `End.ending`, `warned()` items, the card's drawing, `--verbose` switch; unit tests (grouping, order, counts, the corgi situation in at most 10 lines, commands unwrapped at 60, 100 and 160 columns) and a live integration test with refused pushes, a held fix and a move.
8. **Status** (US6, FR-021a): `--verbose`, short and verbose hints, the fix block in hints, the cell, `status --json` keys; tests.
9. **Parity and docs**: tag `ending` (combined with a scenario's existing tag, research R13), masks, `ADDED_USAGE_LINES`, v2 pins, parity notes and the stale tag lists; guide pages, help, agent help.
10. **Checkpoint**: full `cargo test-all` (niced), clippy, fmt, lint, inventory check.

## Complexity Tracking

No constitution violations to justify.
