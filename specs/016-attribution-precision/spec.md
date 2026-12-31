# Feature Specification: Precise and Cheaper Attribution

**Feature Branch**: `016-attribution-precision`

**Created**: 2026-12-22

**Status**: Draft

**Input**: `brainstorm/15-attribution-precision.md` (decided 2026-12-22, in the main checkout, not committed yet), [issue #2](https://github.com/rhuss/debaser/issues/2)

## Purpose

When an agent fixed a failing step, or a run stops at one, debaser works out which merged patches the failure belongs to and writes a handoff for each. Today it names too many patches (a clash names every candidate), sometimes the wrong ones (an unrelated failing test counts), and takes 3 to 9 minutes, because each candidate runs the whole step.

This feature finds the merge that brought the failure in, using only the failing tests where possible, and then confirms who is on the other side.

## Clarifications

### Session 2026-12-22

- Q: Where does a run say that a failure did not reproduce, when the `result.json` format must not change? → A: In plain output and in `report.md`. The run state keeps the reason next to the attribution in an optional field; `result.json` marks no patch as failing and names no handoff for it.
- Q: What does a stop say when one failure gives both a drift and a clash? → A: Both, drift first. Today the clash is dropped as soon as there is a drift.
- Q: When does the pair check stop if the found patch brought in several failing tests? → A: When each of those tests has failed with some pair. A test whose pairs all pass or conflict counts as not confirmed, and FR-008 applies to it.
- Q: What if bisection ends on the tree after the last merge, because an earlier fix caused the failure? → A: No merge shows the failure, so the fallback for that edge case applies.
- Q: What does "the same way" mean for a patch that does not merge cleanly alone onto upstream? → A: Nothing ran, so it is not drift. The pair check is skipped as well, because no pair with that patch can merge, and FR-008 applies. The first merged patch is the exception: its merge commit holds only upstream and that patch, so it is drift.

### Session 2026-12-25

- Q: Two steps often fail in one build for the same reason ([issue #29](https://github.com/rhuss/debaser/issues/29)). Is the second failure searched from scratch? → A: No. The patches an earlier attribution of the run named are tried first, and only runs of the new failure decide whether they apply (FR-020). The result is the one the search gives, except for a test that failed at an earlier merge, passed again and then came back: the search names the first merge, the earlier result the last one.

## User Scenarios & Testing

### User Story 1 - Handoffs name only the patches that cause the failure (Priority: P1)

As the maintainer of a patch list, I get a handoff for the patches that really cause a failure, so I do not send people to look at patches that have nothing to do with it.

**Why this priority**: A wrong or too wide handoff costs the time of everyone who gets it.

**Independent Test**: Merge several patches of which exactly two break a test together, all of them touching the failing test's file, and check that only those two are named.

**Acceptance Scenarios**:

1. **Given** patches A, B, C and D touch the failing test's file and only A and B together break the test, **When** attribution runs, **Then** A and B each get a `build-clash` handoff naming the other, and C and D get none.
2. **Given** a patch fails the test alone on upstream, **When** attribution runs, **Then** it gets `build-drift` and no other patch is named for that test.
3. **Given** a narrowed reproduction and a patch that makes an unrelated test fail when it runs alone, **When** attribution runs for another test, **Then** the unrelated failure does not make the patch `build-drift`.
4. **Given** one fix answered two failing tests that came in with different merges, **When** attribution runs, **Then** each test is attributed on its own and the results are combined, with each patch pair named once. A patch in two pairs gets one clash entry per pair.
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

5. **Given** an earlier attribution of the run found that A and B clash, **When** a second step fails for the same reason, **Then** both are named again without a search over the merges.
6. **Given** the same earlier result, **When** the second failure has another cause, also one that shares a patch with it, **Then** the result is the one the search gives, and no run is repeated.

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
- **No merge shows the failure**, or bisection ends after the last merge (the tests could never load where it came in, or an earlier fix caused it): FR-018 applies.
- **The found patch does not merge cleanly alone onto upstream**: it cannot be shown to be drift, so it is handled as a clash that no pair confirms (FR-008), without a pair check. If it is the first merged patch, it is drift.
- **No earlier patch touches a file the failure names**: the found patch gets a clash handoff naming all patches merged before it.
- **The first merge fails, but its patch alone passes**: there is no earlier patch to clash with, so the result is not reproducible and nothing is handed off for that test.
- **The log also reports an error outside the tests**: once the narrowed run reproduces a failing test, only the tests are attributed. If the log names no failing test, the full step is used.
- **Some of the originally failing tests do not reproduce**: only those that do are attributed.
- **A patch is drift for one test and in a clash for another**: both results are kept.
- **The log is missing or the step is no longer in the recipe**: attribution hands off nothing for a missing step. With a missing log it uses the full step.
- **Interrupt during attribution**: the throwaway worktree is removed, as today.

## Requirements

### Functional Requirements

- **FR-001**: Attribution MUST first reproduce the failure on the tree it happened on: the commit before the fix after an agent fix, the current commit at a stop.
- **FR-002**: When the step takes a list of tests and the parser names the failing files, the reproduction MUST run only those files. If none of the original tests fails in that run, it MUST run the full step. If that passes too, nothing MUST be handed off, and plain output and `report.md` MUST say that the failure did not reproduce.
- **FR-003**: After a narrowed reproduction, only tests that failed originally and again in the reproduction MUST count, in every later run. In a narrowed run, a non-zero exit without a counting test reported as failing does not count. After a full reproduction, the step itself is the one counting test: it fails where the step exits non-zero.
- **FR-004**: With a narrowed step, attribution MUST run the failing files at the run's merge commits in merge order, starting with the first, until each counting test has failed once. The merge where a test first fails is that test's found patch.
- **FR-005**: With the full step, attribution MUST find the merge by bisection over the merge commits, with upstream as passing and the reproduced tree as failing. It MUST use at most ceil(log2(n + 1)) runs for n merges.
- **FR-006**: Attribution MUST run each found patch alone on upstream. A test that fails there makes it `build-drift`, with no other patch named for that test.
- **FR-007**: For the tests that pass there, the candidates for the other side MUST be the patches merged before the found patch that touch a file the failure names (from the parser, or named in the log outside lines that hold nothing but a path). Each candidate MUST be merged with the found patch onto upstream, where that merges cleanly, in merge order, and the tests run there. The first pair a test fails with MUST be handed off as `build-clash`, each side naming the other. The check MUST go on only while a counting test has no pair yet.
- **FR-008**: For each counting test that no pair confirms, the found patch of that test and all its candidates MUST be handed off as one `build-clash`. With no candidate, the found patch MUST be handed off, naming the patches merged before it. This does not apply when the found patch is the first merged one: if it passes alone, nothing is handed off for that test; if it does not merge cleanly alone, it is `build-drift`.
- **FR-009**: Files changed by the fix MUST NOT make a patch a candidate.
- **FR-010**: In attribution runs, a failure of an earlier step MUST NOT decide the outcome. The plain-upstream rerun of the verify loop MUST keep its current behavior.
- **FR-011**: The behavior MUST be the same after an agent fix and at a stop.
- **FR-012**: The flaky retries of the verify loop and of `rebase` MUST keep their current, stricter narrowing.
- **FR-013**: Plain output and the `attribute` row MUST name the phase (reproducing, searching, alone on upstream, pair on upstream) and what is being tried. The remaining time MUST be estimated from the runs still possible in the current phase. The time per run MUST come from the latest run of the same kind (narrowed or full) in this attribution. Before the first one, a full run uses the latest plain-upstream rerun, and a narrowed run adds no guess.
- **FR-014**: The handoff kinds, the `result.json` format, when attribution runs, and the `attribute` stage's place in the live view MUST NOT change.
- **FR-015**: This specification replaces FR-058 of spec 001. It also replaces FR-003, FR-005, FR-009, US2 (scenario 2), US3, SC-005, the first and third edge case and the assumption about the per-patch estimate of spec 012 where they describe candidates, rerun order, progress text and the estimate. These MUST be marked as superseded. The rest of spec 012 stays in force.
- **FR-016**: The user guide, the behavior contract and the parity recordings MUST describe the new behavior.
- **FR-017**: A stop MUST name every result: first the drift, then each clash on its own, for example `#1 fails alone on upstream; #2 and #3 only together`. The `attribute` row's result MUST count separate pairs as separate clashes.
- **FR-018**: When a counting test fails at no merge, or bisection ends after the last merge, the merged patches that touch a file the failure names MUST be handed off for that test as one `build-clash`, without further runs. If there is only one, it MUST name the other merged patches. If there is none, or only one patch was merged, nothing MUST be handed off.
- **FR-019**: When nothing is handed off, `report.md` and the agent prompt of a stop MUST give the actual reason: the failure did not reproduce, or no merged patch touches a file it names.

- **FR-020**: After the reproduction and before the search of FR-004 or FR-005, attribution MUST try each group of patches that an earlier attribution of the same run found: one patch that is drift, or the members of a clash. For each counting test, the last merged patch of the group is the found patch when the test fails with the group on upstream and at the merge of that patch, and the step passes at the merge before it. The group is run as one patch alone (FR-006) or as a pair (FR-007); with more members, only the two merges are run. A clash is skipped when one of its other members is no candidate for this failure. A merge before that fails in any way, or a group that does not merge cleanly, decides nothing. Every counting test this leaves open MUST be searched for as without an earlier result, and FR-006 to FR-008 apply to every found patch either way.
- **FR-021**: One attribution MUST NOT run the step twice on the same patches: the search and the checks after it use what the runs of FR-020 showed. These runs are not announced again, and the remaining time leaves them out.

### Key Entities

- **Found patch**: the patch whose merge commit is the first where a failing test fails.
- **Counting test**: a test, identified by file and name, that failed originally and again in the reproduction.
- **Candidate**: a patch merged before the found patch that touches a file the failure names.

## Success Criteria

### Measurable Outcomes

- **SC-001**: In a fixture where two of four patches touching the failing file clash, exactly those two get a handoff.
- **SC-002**: In a fixture with a step that can be narrowed, where a patch has an unrelated failing test, no patch is reported as drift because of it.
- **SC-003**: After a narrowed reproduction, no run of the step in the attribution covers more than the failing files.
- **SC-004**: With 11 merged patches and a step that cannot be narrowed, the search takes at most 4 runs of the step.
- **SC-005**: A complete attribution (reproduce, search, drift check, pair check) is timed end to end on a fixture, and the time is recorded with the feature.
- **SC-006**: On the real corgi runs from the evidence, attribution takes at most 2 minutes with warm caches. This is checked by the maintainer, because the commits are on another machine.

- **SC-007**: A second failure with the same cause takes at most two runs of the step to find its merge, whatever the number of merged patches, instead of the search: with the reproduction and the checks of FR-006 and FR-007, four runs for a drift and five for a clash, and one more for each candidate merged before the other side of the clash.

## Assumptions

- The merge commits of the run still exist when attribution runs, as they do today.
- Upstream passes the step: the verify loop checked it before a failure gets here.
- The merge order decides which side is found first. Both sides get a handoff, so the order does not matter to the reader.
- Failures of the full step are taken as monotonic over the merges. A step that fails, passes and fails again can lead bisection to a later merge.
- For FR-020, a test that passes at the merge before the found patch is taken as passing at every earlier merge too, with a narrowed step as well.
- With the full step, an unrelated failure cannot be told apart from the original one, and a clash can take as long as today or longer. The time goal applies to narrowed steps.
- The files a failure names are taken from the whole log, so an unconfirmed clash can include patches that touch only another failing test's file.
- The steps before the failing one still run each time. They are cheap with warm caches; a recipe with a slow earlier step can take longer than before.
- Running reruns in parallel is out of scope.
- A merge that changes native sources can need a cold native build. That cost stays.
