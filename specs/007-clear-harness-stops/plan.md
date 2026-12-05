# Implementation Plan: Clearer harness failure stops

**Branch**: `007-clear-harness-stops` | **Date**: 2026-12-05 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/007-clear-harness-stops/spec.md`

## Summary

Every stop is built once as a structured `StopView` and rendered twice, as plain lines and as the live view's end card, so both show the same blocks in the same order: headline, cause with the harness's words quoted once, `To fix it:` commands, the by-hand alternative, undo, and an aligned details block with the handoffs folder and a file count. A `HarnessFailure` classifier turns the stop's last failed try into one of not logged in, command not found, timed out, or unrecognized, and picks the fix commands. The card stops breaking paths and commands. The parity suite gets a `stop-layout` tag: those scenarios are checked byte for byte against new `expected-v2/` recordings and against the 0.1.2 recordings for everything a stop must not change.

## Technical Context

**Language/Version**: Rust 1.93 (`rust-toolchain.toml`), edition 2024

**Primary Dependencies**: none new (`unicode-width` and `unicode-segmentation` for alignment, as today)

**Storage**: none changed (FR-012: `run.json`, `report.md`, handoff files unchanged)

**Testing**: `cargo test --workspace` (unit tests beside the modules, `tests/integration`, `tests/parity.rs`), `cargo xtask parity record --v2`

**Target Platform**: macOS and Linux terminals, plain output when piped

**Project Type**: CLI (single crate `crates/debaser` plus `xtask`)

**Performance Goals**: n/a (a stop is printed once)

**Constraints**: plain output and the end card carry the same information in the same order; no line break inside a path or command; `--json`, exit codes and on-disk files unchanged

**Scale/Scope**: 13 stop sites (11 through `run/stop.rs::stop`, plus `rebase_phase.rs` and `resume.rs`), about 35 parity scenarios re-recorded

## Global Constraints

Every task inherits these values from the spec:

- `--json` output, exit codes (0 to 6, 129, 130, 143), `report.md`, handoff files and prompt files do not change (FR-012, SC-005).
- Standard error progress lines do not change; only the stop block does.
- debaser inserts no line break inside a path or a command, in plain output or the end card (FR-007).
- The harness's text appears once per stop, in the quote (FR-006, SC-001); a quote is never cut with `…`.
- Plain output and the end card render the same `StopView` in the same order (FR-010).

## Constitution Check

`.specify/memory/constitution.md` is the unfilled template, so there are no project principles to check. The spec 006 conventions apply instead and hold: the event stream stays the only input of the views (FR-021 of 006: the stop reaches the card as part of `RunEvent::End`), and the parity suite stays the guard for all output that is not deliberately changed (R5).

## Project Structure

### Documentation (this feature)

```text
specs/007-clear-harness-stops/
├── spec.md
├── plan.md              # this file
├── research.md          # R1 to R6
├── data-model.md        # StopView, Command, ByHand, Detail, HarnessFailure
├── quickstart.md
├── contracts/
│   └── stop-layout.md   # exact plain and card layouts, headlines, cause lines
└── checklists/requirements.md
```

### Source Code (repository root)

```text
crates/debaser/src/
├── run/
│   ├── stop_view.rs     # NEW: StopView, Command, ByHand, Detail; plain_lines()
│   ├── stop.rs          # builds a StopView instead of strings; report input unchanged
│   ├── harness_merge.rs # broken/exhausted conflict stops: headline + HarnessFailure
│   ├── harness_fix.rs   # broken/exhausted step stops
│   ├── accept.rs        # acceptance stops
│   ├── harness_resume.rs, verifyloop.rs, mergeloop.rs   # their stop() calls
│   ├── rebase_phase.rs, resume.rs                       # build a StopView too
├── harness/
│   └── failure.rs       # NEW: HarnessFailure::classify(code, tail, failed, timed_out)
├── live/
│   ├── events.rs        # RunEvent::End gains stop: Option<StopView>
│   └── render.rs        # card(): renders StopView; unbroken command/path lines; short try reasons
└── cli/outcome.rs       # Outcome carries the StopView to end_from_outcome

crates/debaser/tests/
├── parity.rs            # Strictness::StopLayout for the `stop-layout` tag
├── parity/scenarios/*.toml       # tag stop-layout on the changed scenarios
├── parity/expected-v2/<id>/      # new recordings
└── integration/stop_layout.rs    # NEW: stub harness per HarnessFailure, narrow terminals
xtask/src/parity.rs      # record --v2 also records stop-layout scenarios
```

**Structure Decision**: Single crate as today. The new `StopView` lives in `run/` next to `stop.rs`, because the run builds it; `live/` only renders it, keeping the views free of run logic.

## Design

1. **`HarnessFailure`** (`harness/failure.rs`, R3): a pure function over the last failed try's exit code, tail, stream failure and timeout flag. Unit tests: one per pattern, the matching order, an empty tail, wrappers (`claude-private`).
2. **`StopView`** (`run/stop_view.rs`, data model): built by each stop site; `plain_lines()` renders the contract's plain layout, with alignment by display width. Unit tests with the contract's examples as golden strings.
3. **`stop()`**: takes the headline, optional cause and quote, fix commands, by-hand block and details instead of `what`/`next` strings. It keeps passing today's `reason` lines to `write_report`, so `report.md` stays the same (FR-012); a test pins `report.md` for a conflict and a step stop.
4. **Fix commands** (R4): a function from `HarnessFailure`, harness kind and command, and the patch list path to `Vec<Command>`.
5. **End card**: `RunEvent::End.stop` carries the `StopView`; `card()` renders the item and try rows as today but shortens a try reason equal to the stop's cause to the failure's short name, then renders the `StopView` blocks. Command and path lines use a no-wrap draw; prose wraps at spaces only.
6. **Handoffs**: `write_report` already returns the handoff paths; the details row shows their folder and count.
7. **Parity** (R5): `Strictness::StopLayout` compares with `expected/` after cutting the stop block (from `debaser stopped:` to the end of the stream) out of standard output and standard error, with exit codes and files in full, and compares everything with `expected-v2/`. Tag the scenarios whose standard output or frames contain a stop; record `expected-v2/` with `cargo xtask parity record --v2`; list the tag in the parity notes and `contracts/parity.md`.
8. **Docs**: README and guide pages that quote a stop get the new layout (the guide is regenerated later, so only the README now).

## Phases

1. HarnessFailure and fix commands (pure, unit-tested).
2. StopView and plain rendering; convert `stop()` and its 11 callers, then `rebase_phase.rs` and `resume.rs`; plain parity scenarios re-recorded.
3. End card rendering from StopView; `live-*` stop scenarios re-recorded; narrow-terminal tests.
4. Parity strictness, notes, README; full suite on macOS and Linux.

## Risks

- **Card and plain drift apart**: both render one `StopView`; a test renders every contract example both ways and compares the text without styling.
- **Hidden report change**: `report.md` is checked against the 0.1.2 recordings for every `stop-layout` scenario.
- **Classifier false positives** (for example a test log line containing `401`): matching runs only on the harness call's tail and stream failure, never on step logs.

## Complexity Tracking

No constitution violations to justify.
