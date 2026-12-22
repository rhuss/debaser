# Implementation Plan: Precise and Cheaper Attribution

**Branch**: `016-attribution-precision` | **Date**: 2026-12-22 | **Spec**: [spec.md](spec.md)

## Summary

`steps/attribute.rs` changes from "run every implicated patch alone" to four phases: reproduce the failure (narrowed if possible), find the merge that brought it in, run that patch alone on upstream, and look for the other side in pairs. `steps/isolated.rs` gets a second entry point that takes a test selection, does not stop at a failing earlier step, and returns the log.

## Technical Context

**Language/Version**: Rust 1.93 (pinned in `rust-toolchain.toml`)

**Primary Dependencies**: none new. git through `git::git`, steps through `steps::run`.

**Storage**: run state (`state.json`), one optional field added. `result.json` unchanged.

**Testing**: `cargo test` (fast tier), `cargo test-all` (plus integration, parity, signals). Parity recordings through `cargo xtask parity record --v2`.

**Target Platform**: macOS and Linux

**Project Type**: CLI, workspace crates `debaser` and `xtask`

**Performance Goals**: a narrowed attribution runs the failing files only, at most once per merge, once per found patch and once per candidate of each found patch, after one reproduction (two when the narrowed one does not show the failure). The full step runs at most ceil(log2(n + 1)) times for the search.

**Constraints**: plain-upstream rerun, flaky retry, handoff kinds and `result.json` unchanged. No em or en dashes in new prose.

**Scale/Scope**: about 11 merged patches per run, 1 to 3 failing tests.

## Constitution Check

The constitution is an unfilled template, so there are no gates. The project rules in effect are the CI ones: `fmt`, `clippy -D warnings`, `xtask lint`, `xtask inventory check`, `xtask schema --check`.

## Project Structure

```text
specs/016-attribution-precision/
├── plan.md, research.md, data-model.md, quickstart.md
├── contracts/progress.md     # plain lines, live row, report texts
└── tasks.md

crates/debaser/src/
├── steps/attribute.rs        # the four phases, result type
├── steps/attribute/search.rs # pure walk and bisect over a run closure
├── steps/isolated.rs         # run_selected next to run_isolated
├── plugins/parsers/          # failures with file and name
├── core/runstate.rs          # Unattributed on Fix and StopFailure
├── run/harness_fix.rs, run/resume.rs # new field
├── run/stop.rs               # cause() names every result, reason in the prompt
├── run/live.rs, live/        # phase in AttributeProgress, estimate
├── report/handoff.rs         # one excerpt for equal problems
├── report/report.rs          # reasons, summary, tree before the fix
└── timings/mod.rs            # history fallback removed

xtask/src/parity.rs           # the attribution tag in v2 recording
crates/debaser/tests/         # integration handoffs, parity tag and recordings
docs/guide, docs/behavior-contract.md, docs/test-inventory.md, specs/001, specs/012
```

**Structure Decision**: the search is a separate module of pure functions over a closure, so the walk and the bisection are tested without git or processes.

## Order of Work

1. Building blocks: parser failures, `run_selected`, run state field.
2. Search functions with unit tests.
3. The four phases in `attribute.rs`, both callers.
4. Texts: progress, live row, estimate, stop cause, report.
5. Parity, contract, guide, superseded marks, end-to-end timing.

## Complexity Tracking

None.
