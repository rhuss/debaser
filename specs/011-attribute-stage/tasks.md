# Tasks: Attribute Stage in the Live View

**Input**: Design documents from `specs/011-attribute-stage/`

**Prerequisites**: `plan.md`, `spec.md`, `research.md`, `data-model.md`, `quickstart.md`

**Tests**: Add focused Rust regression tests for the specified live behavior, then run them with the crate suite.

## Shared Interfaces

- `Stage::Attribute` uses existing `RunEvent::Stage` start/done events.
- `RunEvent::AttributeProgress { step: String, patch: Option<String>, index: Option<usize>, total: Option<usize> }` carries current fix and per-fix candidate detail. `index` is one-based; patch/index/total are absent during candidate discovery or when no candidate exists.
- `attribute` records the full stage duration. `attribute-rerun:<sequence>:<fix-index>:<step>:<patch>` records candidate durations for estimates and is excluded from stage totals and ahead/behind comparisons.
- Plain-upstream verification reruns use `step:<step>:upstream:<sequence>` timing keys, which remain part of the verify stage and provide the current run's latest rerun estimate.

## Phase 1: Setup

No project setup or dependency changes are required.

---

## Phase 2: Foundational

**Purpose**: Add the live event vocabulary used by the story implementation.

- [x] T001 Add `Stage::Attribute` and `RunEvent::AttributeProgress` with the fields and optional-value semantics in Shared Interfaces to `crates/debaser/src/live/events.rs`, and serialize progress fields in `crates/debaser/src/live/event_log.rs`.

---

## Phase 3: User Story 1 - See attribution as active work (Priority: P1) 🎯 MVP

**Goal**: Show attribution as a live stage only when finished-build report generation begins pending attribution.

**Independent Test**: Exercise live stage reduction/rendering with a pending attribution, no pending fix, and a no-candidate fix; the row appears only for pending attribution and stays active through the work.

### Tests for User Story 1

- [x] T002 [P] [US1] Test that an `Attribute` stage event appends after the current last stage, shows `not attributed` for zero candidates, and is omitted when no fix is pending in `crates/debaser/src/live/state.rs`.
- [x] T003 [P] [US1] Test rendering the current fix, per-fix candidate index/total, and discovery state with no candidate in `crates/debaser/src/live/render.rs`.

### Implementation for User Story 1

- [x] T004 [US1] Reduce `AttributeProgress` into the existing stage summary and render it while the stage is running in `crates/debaser/src/live/state.rs` and `crates/debaser/src/live/render.rs`; assign the new stage a color in `crates/debaser/src/live/term.rs`.
- [x] T005 [US1] Start and complete the optional stage around finished-build report attribution, emitting `AttributeProgress` for each fix and candidate in `crates/debaser/src/report/report.rs` and `crates/debaser/src/steps/attribute.rs`; keep `crates/debaser/src/run/stop.rs` outside this lifecycle.

**Checkpoint**: A pending finished-build attribution remains visibly active; runs without pending fixes retain their current stage list.

---

## Phase 4: User Story 2 - Understand the result and elapsed time (Priority: P2)

**Goal**: Show the report-consistent result and record a distinct attribution duration used by estimates and history comparisons.

**Independent Test**: Drive drift, clash, and not-attributed results through the live event path and verify displayed summaries, remaining estimates, and timing history.

### Tests for User Story 2

- [x] T006 [P] [US2] Test timing estimates with current-run and historical attribute reruns, no-history fallback, dynamic timing-key inclusion, and comparisons against older runs without an attribute key in `crates/debaser/src/timings/mod.rs` and `crates/debaser/src/live/state.rs`.
- [x] T007 [P] [US2] Test drift, clash, and not-attributed summaries and estimate growth as candidate reruns start and finish in `crates/debaser/src/live/state.rs` and `crates/debaser/src/live/render.rs`.

### Implementation for User Story 2

- [x] T008 [US2] Time plain-upstream verification reruns, isolated attribution candidates, and no-candidate decisions using the Shared Interfaces keys in `crates/debaser/src/run/verifyloop.rs` and `crates/debaser/src/steps/attribute.rs`; assert a successful harness-fix run retains the upstream rerun timing.
- [x] T009 [US2] Add remaining-candidate duration to live estimates from comparable timing history and map attribute keys into stage timing comparisons in `crates/debaser/src/run/live.rs`, `crates/debaser/src/live/state.rs`, `crates/debaser/src/live/render.rs`, and `crates/debaser/src/timings/mod.rs`.
- [x] T010 [US2] Derive the completed live-stage summary from stored report attribution outcomes and render drift, clash, and not-attributed results in `crates/debaser/src/report/report.rs` and `crates/debaser/src/live/render.rs`.

**Checkpoint**: The attribute row's result agrees with the report and its duration is recorded separately from push or publish.

---

## Phase 5: User Story 3 - Keep existing run behavior intact (Priority: P3)

**Goal**: Preserve attribution decisions, plain output, reports, handoffs, and stop-path display.

**Independent Test**: Compare candidate order and report outcomes for existing fixtures; exercise stop-path attribution and plain output.

### Tests for User Story 3

- [x] T011 [P] [US3] Test unchanged candidate selection/order, report result and handoff outcome, and plain progress messages in `crates/debaser/src/steps/attribute.rs` and `crates/debaser/src/report/report.rs`.
- [x] T012 [P] [US3] Test that an isolated-rerun error does not complete the attribute stage and that stop-path attribution leaves verify active without an `Attribute` row in `crates/debaser/src/report/report.rs`, `crates/debaser/src/run/stop.rs`, and `crates/debaser/src/live/state.rs`.

---

## Phase 6: Polish & Cross-Cutting Concerns

- [x] T013 Run the validation scenarios in `specs/011-attribute-stage/quickstart.md` and the complete `cargo test -p debaser` suite.

---

## Dependencies & Execution Order

### Phase Dependencies

- Setup has no work.
- Foundational event types (T001) block the live stage, progress, and rendering work.
- User Story 1 establishes the visible lifecycle and is the MVP.
- User Story 2 depends on User Story 1's event lifecycle.
- User Story 3 checks compatibility after event integration.
- Polish depends on all implementation stories.

### User Story Dependencies

- **US1 (P1)**: Depends on T001; independently proves the stage appears and remains active.
- **US2 (P2)**: Depends on US1's lifecycle and progress events.
- **US3 (P3)**: Depends on event integration; protects existing behavior.

### Parallel Opportunities

- T002 and T003 can be developed in parallel after T001 because they cover separate modules.
- T006 and T007 can be developed in parallel after US1 event shapes settle.
- T011 and T012 can be developed in parallel because they exercise report attribution and stop behavior.

## Implementation Strategy

### MVP First

1. Complete T001.
2. Complete US1 tests and implementation (T002-T005).
3. Validate dynamic stage lifecycle, absence without pending work, and per-fix progress.
4. Add result and timing behavior (US2), then compatibility coverage (US3).
5. Run quickstart scenarios and the crate suite.

## Notes

- Every task includes its target file path and story label where required.
- No external contract, dependency, or data migration is introduced.
