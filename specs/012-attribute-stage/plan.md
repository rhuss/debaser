# Implementation Plan: Attribute Stage in the Live View

**Branch**: `012-attribute-stage` | **Date**: 2026-12-13 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/012-attribute-stage/spec.md`

## Summary

Add a live-only `attribute` stage when a finished build begins report attribution. Keep attribution decisions and plain progress messages unchanged. Emit live events for stage start, per-fix candidate progress, and the final outcome; record a distinct timing item so estimates and history remain accurate.

## Technical Context

**Language/Version**: Rust 2024, minimum Rust 1.93 (workspace `Cargo.toml`)

**Primary Dependencies**: Existing workspace dependencies; no new dependencies expected.

**Storage**: Existing run state and `timings.json` history.

**Testing**: Rust unit and integration tests in the `debaser` crate; run `cargo test -p debaser` and the workspace checks required by existing CI.

**Target Platform**: Platforms supported by the existing debaser CLI.

**Project Type**: Rust CLI application/library crate.

**Performance Goals**: Live progress and stage updates are emitted without delaying attribution work; no additional isolated reruns.

**Constraints**: Preserve attribution candidate selection, rerun sequence, reports, handoffs, installed artifacts, push/publish order, stop-path behavior, and plain output. Keep the stage absent for runs with no pending agent fix.

**Scale/Scope**: One optional stage per finished run, with zero or more sequential fix-level attribution operations and candidate patch reruns.

## Constitution Check

The checked-in constitution contains only unfilled template placeholders, so it defines no enforceable principles or gates. This feature follows the existing event-driven live view and timing-history architecture and adds no dependency or public CLI contract. No constitution violation identified.

## Project Structure

### Documentation (this feature)

```text
specs/012-attribute-stage/
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
└── tasks.md
```

### Source Code (repository root)

```text
crates/debaser/src/
├── live/events.rs       # Stage enum and live event data
├── live/event_log.rs    # Structured test-event serialization
├── live/state.rs        # Planned stages, timing keys, live estimates
├── live/render.rs       # Stage display and results
├── live/term.rs         # Stage color
├── run/live.rs          # Estimate/event helpers
├── report/report.rs     # Agent-fix attribution during report writing
├── steps/attribute.rs   # Candidate selection and isolated reruns
├── run/verifyloop.rs    # Timed plain-upstream reruns used for live estimates
└── timings/mod.rs       # Timing history and estimate calculation
```

Tests remain colocated in the relevant Rust modules. No new crate or external contract is needed.

**Structure Decision**: Extend the existing event, live state/rendering, report attribution, and timing modules in `crates/debaser`; add regression tests beside those modules.

## Design Interfaces

- Add `Stage::Attribute` in `crates/debaser/src/live/events.rs`. Lifecycle uses the existing `RunEvent::Stage` payload with `stage: Stage::Attribute` and `Start` / `Done` state; the `Done` summary is the report-derived short outcome. `live/event_log.rs` records the progress payload for the existing test hook.
- Add `RunEvent::AttributeProgress { step: String, patch: Option<String>, index: Option<usize>, total: Option<usize> }`. Candidate index is one-based; candidate fields are absent while candidates are being discovered or when there are none. `live/state.rs` stores the current detail in the existing `StageView.summary` for rendering.
- Record the complete attribution duration as the single `attribute` stage item. Record per-patch reruns separately under `attribute-rerun:<sequence>:<fix-index>:<step>:<patch>` only for estimates; exclude these detail items from stage totals and ahead/behind comparisons. Estimate remaining candidates from the latest plain-upstream rerun in the current run; when absent, use the latest recorded per-patch attribution rerun, and otherwise add no guessed duration. Existing history comparison by matching keys naturally excludes the stage for older runs that lack it.
- `report/report.rs` starts and completes the row only when called for a finished build that has an unattributed agent fix. Stop attribution in `run/stop.rs` does not use this lifecycle.

## Design Notes

- The normal `Begin` event must not plan the optional stage. A live `Stage::Start` event at report attribution time appends it after push or publish.
- Keep stop-path attribution in `run/stop.rs` under its existing active verify stage; do not emit the new stage there.
- Use one live attribute row per completed run. Within it, identify the current fix step and show a per-fix patch counter only after that fix's implicated candidates are known.
- Record the complete attribution duration as the single `attribute` stage item. Record per-patch reruns separately under `attribute-rerun:<sequence>:<fix-index>:<step>:<patch>` only for estimates; exclude these detail items from stage totals and ahead/behind comparisons.
- Time ordinary verify-loop upstream reruns under `step:<step>:upstream:<sequence>` keys. These stay within the verify stage's timing group and expose the current run's latest rerun duration to the later attribute estimate.
- End the row with a summary derived from the attribution result stored in the run/report. Do not recalculate or alter attribution.
- Preserve `ctx.progress` text; new live events are additional structured output only.

## Review Focus

- Verify candidate discovery with zero candidates, one candidate, and multiple candidates for one fix; the counter is absent for zero and one-based for reruns.
- Verify multiple pending fixes share one stage row while the per-fix counter resets and the current fix step changes.
- Verify an error returned by an isolated rerun never emits a successful stage completion.
- Verify an interrupted/stop-path attribution never appends the optional stage.
- Verify a history with no attribute keys contributes no fabricated attribute duration, while matching attribute keys contribute to estimates and ahead/behind totals.

## Complexity Tracking

No constitution violations or new architectural layers require justification.
