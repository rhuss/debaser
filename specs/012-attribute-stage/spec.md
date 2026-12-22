# Feature Specification: Attribute Stage in the Live View

**Feature Branch**: `012-attribute-stage`

**Created**: 2026-12-13

**Status**: Draft

**Input**: User description: "Add an `attribute` stage to the live view after a finished build when report generation attributes agent fixes. Show attribution progress, a short outcome, and accurate estimate and timing data without changing attribution behavior or the failure-stop path."

## Purpose

After a successful build, report generation may spend several minutes attributing agent fixes to merged patches. The live view currently marks all planned work complete during that time. This feature makes that remaining work visible and keeps estimates and timings accurate without changing attribution itself.

## User Scenarios & Testing

### User Story 1 - See attribution as active work (Priority: P1)

As a user watching a build, I can see attribution as its own live stage while the run is still working, so a completed-looking progress bar does not imply the process is about to exit.

**Why this priority**: Attribution can take several minutes after the existing last stage. A truthful live view is the feature's primary value.

**Independent Test**: Run a finished build with at least one unattributed agent fix and observe the live view from the end of push or publish through report generation.

**Acceptance Scenarios**:

1. **Given** a finished build has an agent fix without attribution, **When** report generation begins attribution, **Then** an `attribute` row is appended after the final planned stage and shown as running.
2. **Given** attribution is running, **When** it discovers candidates or reruns patches, **Then** the row identifies the current fix step and, once candidates are known, the current fix's patch position and total plus the patch being tested alone.
3. **Given** a run has no agent fix needing attribution, **When** report generation completes, **Then** the live view has no `attribute` row and matches the existing stage list.

### User Story 2 - Understand the result and elapsed time (Priority: P2)

As a user reviewing a completed run, I can see a concise attribution result and have its work reflected in estimates and recorded timings.

**Why this priority**: The stage needs to explain both why the process continued and what attribution concluded, while preserving the accuracy of timing history.

**Independent Test**: Complete attribution with drift, clash, and not-attributed outcomes and compare the live row, estimate, and recorded stage timings with the report.

**Acceptance Scenarios**:

1. **Given** attribution completes, **When** the live view updates, **Then** the row shows a concise result consistent with the report, such as a drift issue number, a clash patch count, or `not attributed`.
2. **Given** attribution reruns patches, **When** the stage estimate is updated, **Then** it includes the estimated time for the remaining implicated patches using the last plain-upstream rerun duration when available. **SUPERSEDED by spec 016 (FR-013)** for where the time per run comes from; the estimate still covers the remaining runs.
3. **Given** the stage completes, **When** run timing history is written, **Then** attribution time is recorded as a distinct stage timing and push or publish timing remains attributable to that stage alone.

### User Story 3 - Keep existing run behavior intact (Priority: P3)

**SUPERSEDED by spec 016** where it describes candidates, rerun order and progress text. The stop path (scenario 2) stays in force.

As a user relying on build reports and handoffs, I can continue to use the same attribution decisions and plain output while the live view gains progress details.

**Why this priority**: The live view change must not alter what is installed, pushed, attributed, or handed off.

**Independent Test**: Compare attribution candidates, rerun order, report contents, handoffs, and plain progress output before and after the change for the same fixture.

**Acceptance Scenarios**:

1. **Given** attribution is executed, **When** candidates and reruns are selected, **Then** the existing selection, rerun order, report, and handoff behavior is preserved.
2. **Given** a build stops on a failing step, **When** stop-path attribution runs, **Then** the verify row remains running and no completed-looking `attribute` stage is added.
3. **Given** plain output is requested, **When** attribution runs, **Then** its existing progress lines are unchanged.

### Error Handling

- If an attribution rerun fails to complete, the existing run error handling remains authoritative; the attribute row MUST NOT be marked successful, and the run MUST report the failure through its existing error path.

### Edge Cases

- An unattributed fix has no implicated patch and returns `not attributed` without rerunning a patch; it still gets a brief `attribute` row because attribution work was requested. **SUPERSEDED by spec 016** where it says that nothing is rerun: a failure that names no file is searched for too. The row itself stays.
- Multiple unattributed fixes in one run share one row; the patch counter restarts for each fix and the row identifies the current fix step.
- If no plain-upstream rerun duration exists in the current run, estimate each patch using the most recent recorded per-patch attribution rerun duration; if no prior per-patch attribution duration exists, add no guessed duration and show only the known estimate. **SUPERSEDED by spec 016 (FR-013)**: recorded rerun durations of earlier runs are no longer used.
- When comparing with historical runs that predate the attribute stage, omit the missing attribute timing from ahead/behind comparison rather than treating it as zero; once an attribute timing exists, compare it normally.
- A result with multiple outcomes uses a concise combined summary that fits the existing stage-result display.

## Requirements

### Functional Requirements

- **FR-001**: The live view MUST add an `attribute` stage after the last stage only when a finished build has an agent fix awaiting attribution.
- **FR-002**: Runs without an agent fix awaiting attribution MUST retain their existing stage list and presentation.
- **FR-003**: While attribution runs, the stage MUST identify the current fix step; during patch reruns, it MUST also show the current fix's patch index and total implicated patches, and the patch currently being tested alone. **SUPERSEDED by spec 016 (FR-013)** where it describes the progress text; the row still identifies the fix step.
- **FR-004**: The completed stage MUST show a concise result that agrees with the report outcome, including drift, clash, or not-attributed outcomes.
- **FR-005**: The remaining-time estimate MUST grow to account for implicated patch reruns using the latest available comparable rerun duration, following the fallback rules in Edge Cases. **SUPERSEDED by spec 016 (FR-013)**, the fallback to recorded rerun durations included.
- **FR-006**: The system MUST record attribution duration separately from push or publish duration and include it in stage timing history.
- **FR-007**: Ahead/behind comparisons MUST handle historical runs without an attribute timing without reporting that missing timing as zero work.
- **FR-008**: Stop-path attribution MUST continue to run under the active verify row and MUST NOT add a completed-build `attribute` row.
- **FR-009**: Attribution candidate selection, rerun order, report and handoff content, install behavior, push behavior, and existing plain progress output MUST remain unchanged. **SUPERSEDED by spec 016** for candidates, rerun order, handoff content and progress output; install and push behavior stay unchanged.

### Key Entities

- **Live stage**: A row in the active run view with a name, running or completed state, progress detail, estimate, duration, and optional result.
- **Attribution progress**: The current fix step plus that fix's position and total of implicated patch reruns.
- **Attribution outcome**: The drift, clash, or not-attributed result already represented in the run report.
- **Stage timing history**: Per-stage elapsed time used for future estimates and ahead/behind comparisons.

## Success Criteria

### Measurable Outcomes

- **SC-001**: In all finished-build runs with pending attribution, the live view shows an active attribute row as attribution starts and keeps the overall run visibly active until it finishes.
- **SC-002**: In all runs without pending attribution, the live view's rows and completion estimate are unchanged.
- **SC-003**: For each completed attribution run, the live result matches the report's outcome and a distinct attribution duration is present in run timing history.
- **SC-004**: In stop-path runs, the verify row remains active during attribution and no attribute stage is reported as completed.
- **SC-005**: Existing attribution output and decisions are identical for equivalent inputs. **SUPERSEDED by spec 016**

## Assumptions

- A single attribute row represents all pending fixes in one completed run; its patch counter resets for each fix and is shown with that fix step.
- A fix without implicated patches still creates a visible stage because report generation performed an attribution decision.
- The per-patch estimate fallback is the most recent recorded per-patch attribution rerun duration; when no such history exists, estimates use only known durations. **SUPERSEDED by spec 016 (FR-013)**
- Historical ahead/behind comparisons use matching stage timing keys, so a run without an attribute timing contributes no attribute duration.
- The stage affects only progress display, estimates, and timing history; it does not change installed artifacts or remote operations.
