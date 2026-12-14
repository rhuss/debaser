# Implementation Plan: Older copies in worktrees, and notes that say what to do

**Branch**: `011-older-copy-worktrees` | **Date**: 2026-12-12 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/011-older-copy-worktrees/spec.md`

## Summary

Three changes to spec 008's handling of own branches:

1. **Comparison** (`git/cherry.rs`): commits are compared by message plus their change without context lines (`git show -U0 --inter-hunk-context=0`), found through one `git log --left-right` listing with merges excluded by their parents (research R1).
2. **`--in-worktree`** (`rebase/select.rs`, `rebase/origin_copy.rs`): an older copy checked out in a clean worktree is planned as a move with `Replaced.worktree`, and `take` moves it with `git -C <w> reset --keep <origin>` before the first save; the existing in-worktree rebase then runs unchanged (research R2).
3. **Output**: structured `Held` and `Divergence` data in the run state (research R3), short dim or amber live rows (R5), and one end block built by a new `rebase/own_block.rs` with relative paths and short ids, printed before `report:`, in `report.md` and in `status`, replacing the long notes and inline commands (R4, R6). Public JSON stays as it is (R7); one parity scenario is re-pinned (R8).

## Technical Context

**Language/Version**: Rust 1.93.0 (pinned in `rust-toolchain.toml`), edition as in `crates/debaser/Cargo.toml`

**Primary Dependencies**: existing crates only. git 2.38 or newer at run time; every git feature used is older (`log --left-right`, `%P`, `show -U0 --inter-hunk-context=0 --binary`, `reset --keep`, `log --no-walk=unsorted --format=%h`).

**Storage**: `run.json` gains optional fields (`Replaced.worktree`, `RebaseResult.held`, `PlannedPatch.held`, `PlannedPatch.divergence`, `Divergence.origin`), all serde-default and skipped when empty, so `run.json` v2 stays readable both ways. No new refs.

**Testing**: fast tier `nice -n 15 rtk proxy cargo test -p debaser` after each task; slow tier per touched module (`--features slow-tests --test integration origin_copy::`, `rebase::`, `build::`, `status::`, and `--test parity`); full `nice -n 15 rtk proxy cargo test-all` only at checkpoints. Also `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, `cargo xtask lint`, `cargo xtask inventory check`.

**Target Platform**: macOS and Linux, amd64 and arm64.

**Project Type**: CLI (crate `crates/debaser` plus `xtask`).

**Performance Goals**: no extra git process for an own branch that has not diverged; a diverged branch costs one or two processes per comparison (today one or three); one `git log --no-walk=unsorted --format=%H%x20%h` per run or `status` call that prints a non-empty block (`rev-parse --short` takes a single revision only); an in-worktree move costs one `status --porcelain`, one `rev-parse`, one `symbolic-ref` and one `reset --keep`.

**Constraints**: no local-only work is ever moved (SC-004); no worktree's files change without `--in-worktree` (FR-008); no command line is wrapped or cut by debaser (FR-013); every parity scenario without an older copy or divergence keeps its output byte for byte (SC-006); public JSON unchanged (FR-019); exit codes unchanged.

**Scale/Scope**: patch lists of tens of patches; a handful of own branches older or diverged at a time (seven in the user's run).

## Global Constraints

Copied from the spec; every task inherits them.

- FR-001: "Unchanged context lines and line numbers MUST NOT count; everything else in the change counts as it does since spec 008."
- FR-005: "A worktree with uncommitted changes to tracked files, or one that is rebasing or bisecting the branch, MUST NOT be touched."
- FR-008: "Without `--in-worktree`, or with rebasing off, debaser MUST NOT change any worktree's files for this feature"
- FR-012: "A live row for these cases MUST NOT contain a path, a full commit id or a command"
- FR-013: "debaser MUST NOT wrap, cut or shorten a command line in any view at any width"
- FR-013a: "each command appears once in the run's human output"
- FR-019: "The structure of `--json` output, `result.json` and `status --json`, and every exit code, MUST stay as they are."
- SC-004: "No local-only work is lost"
- SC-006: "Every parity scenario without an older copy or divergence keeps its recorded output byte for byte."

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

`.specify/memory/constitution.md` is the unfilled template, so there are no ratified principles to check. The plan follows the project's working rules, as specs 007 to 010 did:

- **Parity with recorded behavior**: new text appears only for older copies, moves and divergences; the one scenario with a divergence (`status-own-branches`) gets a mask tag and a v2 pin, with the reason in the parity notes (research R8). Pass by design.
- **Test world over mocks**: every behavior is covered by integration tests that run the binary against bare repositories with a second clone as the other machine. Pass.
- **Boundary lint** (`cargo xtask lint`): `own_block.rs` returns lines; printing stays in the existing output sites. Pass, to be confirmed by the lint.
- **Frozen inventories**: `docs/test-inventory.md` and `docs/behavior-contract.md` are not touched; carried tests keep their names. Pass.

Post-design re-check: unchanged; the design adds no exception.

## Project Structure

### Documentation (this feature)

```text
specs/011-older-copy-worktrees/
├── plan.md              # This file
├── research.md          # Phase 0: decisions R1-R9
├── data-model.md        # Phase 1: comparison, Replaced.worktree, Held, Divergence.origin, block entries, outcomes
├── quickstart.md        # Phase 1: validation scenarios
├── contracts/
│   └── cli.md           # rows, progress lines, end block, status, stops
├── checklists/requirements.md
└── tasks.md             # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
crates/debaser/src/
├── git/cherry.rs            # R1: one --left-right listing, merges by %P, message candidates, show -U0
├── git/git.rs               # R4: short_ids() via one git log --no-walk=unsorted --format=%H%x20%h
├── core/runstate.rs         # R2/R3: Replaced.worktree, Held/HeldWhy, RebaseResult.held, PlannedPatch.held/.divergence, Divergence.origin
├── core/context.rs          # R4: Context.cwd
├── cli/main.rs              # R4: pass Io.cwd into Context
├── rebase/select.rs         # R2: plan the in-worktree move; set held for held older copies
├── rebase/origin_copy.rs    # R2: take() with a worktree, undo_command; held/divergence data instead of command texts
├── rebase/own_block.rs      # NEW R6: the end block builder (entries, PathStyle, wording per run kind)
├── rebase/mod.rs            # pub mod own_block
├── rebase/push.rs           # R6: lines()/attention() without inline undo and divergence block; line_of() without a held reason's command
├── plugins/sources/branch.rs# R3/R6: FetchedPatch.divergence; one-line merge warning
├── run/fetch.rs             # R3: carry the fetch's divergence into the plan
├── run/rebase_phase.rs      # R3/R6: plan_own_branches held data; block in rebase_loop, brief, rollback_rebase
├── run/finish.rs            # R6: block before report:, in attention(); drop planned_moves' undo and spread duplicates
├── report/report.rs         # R6: "Own branches" section, absolute paths; drop duplicates in notes_items/unfinished_moves
├── live/state.rs            # R5: rebase_item outcomes, rebase_summary counts, fetch-row replay
├── live/render.rs           # R5/R6: outcome arms, BRANCH_OUTCOMES, problems(), card prints command lines unwrapped
├── cli/commands/status.rs   # R6: own_state keeps Held and Divergence
└── views/status.rs          # R6: cell styles, hint block

crates/debaser/tests/
├── integration/origin_copy.rs   # changed and new tests (R9)
├── integration/common.rs        # upstream_changes_next_to() for changed surroundings (T019)
├── support/mask.rs, support/scenario.rs  # R8: own-block tag and mask
└── parity/expected-v2/status-own-branches/  # R8: re-pinned

docs/guide/content/modules/ROOT/pages/user/own-branches.adoc  # FR-021
docs/guide/content/modules/ROOT/pages/user/status.adoc        # FR-021
specs/006-rust-port/parity-notes.md                            # R8
```

**Structure Decision**: single crate; one new module (`rebase/own_block.rs`) so the block's wording and formatting live in one place and every output site calls it.

## Phases of work (for /speckit-tasks)

1. **Comparison** (US2): `cherry.rs` rewrite with unit tests (context changed → equivalent; amended added line, merge on either side, rename → not). Independent of everything else.
2. **Run state and context**: the new optional fields and `Context.cwd`; serde round-trip test with a 0.2.1 `run.json`.
3. **In-worktree move** (US3): `select.rs` planning, `take()` with a worktree, undo command; unit and integration tests (clean, dirty, busy, untracked file in the way, branch switched since the plan, no rebase needed, `continue` after a stop, without `--in-worktree` nothing moves).
4. **Held and divergence data** (US1 prerequisite): fill `held`/`divergence` in select, `take_selected`, `take_planned`, `plan_own_branches`, the fetch.
5. **End block** (US1): `own_block.rs` with unit tests, `short_ids`, call sites in finish, rebase_phase, report, status; remove the duplicates (FR-013a).
6. **Live rows and counts** (US1): outcomes, `rebase_summary`, `BRANCH_OUTCOMES`, `problems()`, card printing commands unwrapped; render tests at 80, 100 and 160 columns.
7. **Parity and docs**: `own-block` tag and mask, re-pin `status-own-branches`, parity notes, guide pages.
8. **Checkpoint**: full `cargo test-all` (niced), clippy, fmt, lint, inventory check.

## Complexity Tracking

No constitution violations to justify.
