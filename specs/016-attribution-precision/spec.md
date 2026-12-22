# Feature Specification: Precise and Cheaper Attribution

**Feature Branch**: `016-attribution-precision`

**Created**: 2026-12-22

**Status**: Draft

**Input**: `brainstorm/15-attribution-precision.md` (decided 2026-12-22), [issue #2](https://github.com/rhuss/debaser/issues/2)

## Purpose

When an agent fixed a failing step, or a run stops at one, debaser works out which merged patches the failure belongs to and writes a handoff for each. Today it names too many patches (a clash names every candidate), sometimes the wrong ones (an unrelated failing test counts), and takes 3 to 9 minutes, because each candidate runs the whole step.

This feature finds the merge that brought the failure in, using only the failing tests where possible, and then confirms who is on the other side.

## Clarifications

### Session 2026-12-22

- Q: Where does a run say that a failure did not reproduce, when the `result.json` format must not change? → A: In plain output and in `report.md`. The run state keeps the reason next to the attribution in an optional field; `result.json` shows an empty attribution, as for a failure no patch is named for.
- Q: What does a stop say when one failure gives both a drift and a clash? → A: Both, drift first. Today the clash is dropped as soon as there is a drift.
- Q: When does the pair check stop if the found patch brought in several failing tests? → A: When each of those tests has failed with some pair. A test whose pairs all pass or conflict counts as not confirmed, and FR-008 applies to it.
- Q: What if bisection ends on the tree after the last merge, because an earlier fix caused the failure? → A: No merge shows the failure, so the fallback for that edge case applies.
- Q: What does "the same way" mean for a patch that does not merge cleanly alone onto upstream? → A: Nothing ran, so it is not drift. The pair check is skipped as well, because no pair with that patch can merge, and FR-008 applies.

## User Scenarios & Testing

### User Story 1 - Handoffs name only the patches that cause the failure (Priority: P1)

As the maintainer of a patch list, I get a handoff for the patches that really cause a failure, so I do not send people to look at patches that have nothing to do with it.

**Why this priority**: A wrong or too wide handoff costs the time of everyone who gets it.

**Independent Test**: Merge several patches of which exactly two break a test together, all of them touching the failing test's file, and check that only those two are named.

**Acceptance Scenarios**:

1. **Given** patches A, B, C and D touch the failing test's file and only A and B together break the test, **When** attribution runs, **Then** A and B each get a `build-clash` handoff naming the other, and C and D get none.
2. **Given** a patch fails the test alone on upstream, **When** attribution runs, **Then** it gets `build-drift` and no other patch is named for that test.
3. **Given** a patch makes an unrelated test fail when it runs alone, **When** attribution runs for another test, **Then** the unrelated failure does not make the patch `build-drift`.
4. **Given** one fix answered two failing tests that came in with different merges, **When** attribution runs, **Then** each test is attributed on its own and the results are combined, with each patch pair named once.
5. **Given** the pair cannot be merged cleanly onto upstream, or no pair fails, **When** attribution ends, **Then** the found patch and the earlier merged patches that touch a file the failure names are handed off as one clash.

### User Story 2 - Attribution takes seconds per run instead of the whole step (Priority: P1)

As someone waiting for a build to end, I do not wait minutes for the full test suite to run once per candidate.

**Why this priority**: Reruns are nearly all of today's attribution time.

**Independent Test**: Count the commands a recorded step runs during attribution and check that every run after a successful reproduction is limited to the failing files.

**Acceptance Scenarios**:

1. **Given** the step can be limited to test files and the parser names the failing ones, **When** those files alone reproduce the failure, **Then** every later run in this attribution uses only those files.
2. **Given** the narrowed run does not reproduce the failure, **When** the full step does, **Then** attribution uses the full step.
3. **Given** the full step is used with 11 merged patches, **When** the merge is searched, **Then** the search takes at most 4 runs of the step.
4. **Given** neither run reproduces the failure, **When** attribution ends, **Then** nothing is handed off and the report says that the failure did not reproduce.

### User Story 3 - See what attribution is doing (Priority: P2)

As a user watching a build, I see which merge is being tried and when attribution moves on to confirming, in the live view and in plain output.

**Why this priority**: It explains the remaining wait. The result does not depend on it.

**Independent Test**: Record plain output and live events of an attribution that walks and confirms, and compare them with the expected lines.

**Acceptance Scenarios**:

1. **Given** attribution is reproducing, searching or confirming, **When** a run starts, **Then** a plain line and the `attribute` row name the phase and the patch or pair, with a position and total where a total is known.
2. **Given** attribution runs at a stop, **When** it reports progress, **Then** the plain lines are the same and no `attribute` row appears (spec 012, FR-008).

### Edge Cases

- **An earlier step fails at a merge** (for example the typecheck, which a later fix repaired): the failing step still runs there. Only its own outcome counts.
- **The test file does not load at a merge**: none of the original tests is reported as failing there, so the merge does not count, and the walk goes on.
- **No merge shows the failure**, or bisection ends after the last merge (the tests could never load where it came in, or an earlier fix caused it): the patches that touch a file the failure names are handed off as one clash, without further runs. With none, nothing is handed off.
- **The found patch does not merge cleanly alone onto upstream**: it cannot be shown to be drift, so it is handled as a clash that no pair confirms (FR-008), without a pair check.
- **No earlier patch touches a file the failure names**: the found patch gets a clash handoff naming all patches merged before it.
- **The first merge fails, but its patch alone passes**: there is no earlier patch to clash with, so the result is not reproducible and nothing is handed off.
- **Some of the originally failing tests do not reproduce**: only those that do are attributed.
- **A patch is drift for one test and in a clash for another**: both results are kept.
- **The log is missing or the step is no longer in the recipe**: attribution hands off nothing for a missing step. With a missing log it uses the full step.
- **Interrupt during attribution**: the throwaway worktree is removed, as today.

## Requirements

### Functional Requirements

- **FR-001**: Attribution MUST first reproduce the failure on the tree it happened on: the commit before the fix after an agent fix, the current commit at a stop.
- **FR-002**: When the step takes a list of tests and the parser names the failing files, the reproduction MUST run only those files. If none of the original tests fails in that run, it MUST run the full step. If that passes too, nothing MUST be handed off, and plain output and `report.md` MUST say that the failure did not reproduce.
- **FR-003**: After a narrowed reproduction, only tests that failed originally and again in the reproduction MUST count, in every later run. After a full reproduction, the step's exit code counts.
- **FR-004**: With a narrowed step, attribution MUST run the failing files at the run's merge commits in merge order, starting with the first, until each counting test has failed once. The merge where a test first fails is that test's found patch.
- **FR-005**: With the full step, attribution MUST find the merge by bisection over the merge commits, with upstream as passing and the reproduced tree as failing. It MUST use at most ceil(log2(n + 1)) runs for n merges.
- **FR-006**: Attribution MUST run each found patch alone on upstream. A test that fails there makes it `build-drift`, with no other patch named for that test.
- **FR-007**: For the tests that pass there, the candidates for the other side MUST be the patches merged before the found patch that touch a file the failure names (from the parser, or named in the log outside lines that hold nothing but a path). Each candidate MUST be merged with the found patch onto upstream, where that merges cleanly, and the tests run there. The first pair a test fails with MUST be handed off as `build-clash`, each side naming the other. The check MUST go on only while a counting test has no pair yet.
- **FR-008**: When no pair is confirmed, the found patch and all candidates MUST be handed off as one `build-clash`. With no candidate, the found patch MUST be handed off, naming the patches merged before it.
- **FR-017**: A stop MUST name both the drift and the clash when a failure gives both.
- **FR-009**: Files changed by the fix MUST NOT make a patch a candidate.
- **FR-010**: In attribution runs, a failure of an earlier step MUST NOT decide the outcome. The plain-upstream rerun of the verify loop MUST keep its current behavior.
- **FR-011**: The behavior MUST be the same after an agent fix and at a stop.
- **FR-012**: The flaky retry of the verify loop MUST keep its current, stricter narrowing.
- **FR-013**: Plain output and the `attribute` row MUST name the phase (reproducing, searching, alone on upstream, pair on upstream) and what is being tried. The remaining time MUST be estimated from the runs still possible in the current phase.
- **FR-014**: The handoff kinds, the `result.json` format, when attribution runs, and the `attribute` stage's place in the live view MUST NOT change.
- **FR-015**: This specification replaces FR-058 of spec 001. That requirement MUST be marked as superseded.
- **FR-016**: The user guide, the behavior contract and the parity recordings MUST describe the new behavior.

### Key Entities

- **Found patch**: the patch whose merge commit is the first where a failing test fails.
- **Counting test**: a test, identified by file and name, that failed originally and again in the reproduction.
- **Candidate**: a patch merged before the found patch that touches a file the failure names.

## Success Criteria

### Measurable Outcomes

- **SC-001**: In a fixture where two of four patches touching the failing file clash, exactly those two get a handoff.
- **SC-002**: In a fixture where a patch has an unrelated failing test, no patch is reported as drift because of it.
- **SC-003**: After a narrowed reproduction, no run of the step in the attribution covers more than the failing files.
- **SC-004**: With 11 merged patches and a step that cannot be narrowed, the search takes at most 4 runs of the step.
- **SC-005**: A complete attribution (reproduce, search, drift check, pair check) is timed end to end on a fixture, and the time is recorded with the feature.
- **SC-006**: On the real corgi runs from the evidence, attribution takes at most 2 minutes with warm caches. This is checked by the maintainer, because the commits are on another machine.

## Assumptions

- The merge commits of the run still exist when attribution runs, as they do today.
- Upstream passes the step: the verify loop checked it before a failure gets here.
- The merge order decides which side is found first. Both sides get a handoff, so the order does not matter to the reader.
- Failures of the full step are taken as monotonic over the merges. A step that fails, passes and fails again can lead bisection to a later merge.
- Running reruns in parallel is out of scope.
- A merge that changes native sources can need a cold native build. That cost stays.
