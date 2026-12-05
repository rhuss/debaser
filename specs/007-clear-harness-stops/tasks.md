# Tasks: Clearer harness failure stops

**Input**: Design documents from `specs/007-clear-harness-stops/`

**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/stop-layout.md, quickstart.md

**Tests**: Included. The project tests every module beside its code and pins all output with the parity suite (spec 006), and the spec's independent tests name stub harnesses, terminal widths and parity recordings.

**Organization**: Tasks are grouped by user story. Paths are relative to the repository root.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: US1 (cause and fix), US2 (copyable paths and commands), US3 (tidy block)

## Path Conventions

- Crate: `crates/debaser/src/`, tests in `crates/debaser/tests/`
- Parity: `crates/debaser/tests/parity.rs`, scenarios in `crates/debaser/tests/parity/scenarios/`, recordings in `crates/debaser/tests/parity/expected/` (0.1.2) and `crates/debaser/tests/parity/expected-v2/` (new)
- Helpers: `xtask/src/`

---

## Phase 1: Setup (parity suite ready for deliberate output changes)

**Purpose**: Let the parity suite hold a second recording for scenarios whose stop output changes on purpose, before any output changes (research R5).

- [X] T001 Add `Strictness::StopLayout` to `crates/debaser/tests/parity.rs`: for scenarios tagged `stop-layout`, compare with `expected/<id>/` (0.1.2) after cutting the stop block out of both standard output and standard error (from the line starting `debaser stopped:` to the end of that stream; with `--json` the block is on standard error and the JSON on standard output), with exit codes, `report.md`, handoff and prompt files compared in full and frames not compared; and compare every recorded artifact (frames included) with `expected-v2/<id>/` byte for byte. Unit tests: a plain stop run, a `--json` stop run (JSON on standard output must still match 0.1.2), and a run without a stop (compared in full). Keep `recipe-format` handling as it is. Add unit tests for the strictness selection beside the existing ones.
- [X] T002 [P] Extend `cargo xtask parity record --v2` in `xtask/src/parity.rs` to record `stop-layout` scenarios into `expected-v2/<id>/` as it does for `recipe-format`; update the module doc and `USAGE`, and add a test like `record_v2_runs_the_rust_binary_into_expected_v2`.
- [X] T003 Tag every scenario whose recordings contain a stop with `stop-layout` in `crates/debaser/tests/parity/scenarios/<id>.toml`: the ids whose `expected/` files contain `debaser stopped:` or `stopped after` (today: build-after-install, build-json-retired, build-json-stopped, harness-fails-to-start, harness-handoff-continue, harness-not-executable, harness-reject-commit, harness-reject-extra-edit, harness-reject-markers, harness-reject-timeout, harness-rerere-replay, live-continue-conflict, live-continue-rebase, live-continue-step, live-long-run, live-narrow, live-plain-terminal, live-rollback, live-unicode-names, patches-while-stopped, rebase-conflict-rollback, rebase-continue-skip-branch, rebase-skip-branch, status-stopped, stop-acceptance-continue, stop-acceptance-rollback, stop-conflict-continue, stop-conflict-rollback, stop-harness-exhausted-continue, stop-harness-exhausted-rollback, stop-step-clash-continue, stop-step-continue, stop-step-rollback, stop-upstream-broken-continue, stop-upstream-broken-rollback). Record `expected-v2/` for all of them with `cargo xtask parity record --v2 --filter <id>` (identical to `expected/` at this point) and confirm `cargo test --test parity` is green.

**Checkpoint**: The suite passes with the tag in place; nothing in debaser's output has changed yet.

---

## Phase 2: Foundational (one stop model, rendered twice)

**Purpose**: `StopView` exists, every stop site builds one, plain output and the end card render it. Blocks every user story.

- [X] T004 Create `crates/debaser/src/run/stop_view.rs` with `StopView { headline, cause: Option, quote: Option, fix: Vec<Command>, by_hand: Option<ByHand>, undo, details: Vec<Detail> }`, `Command { run, why: Option }`, `ByHand { text, commands }`, `Detail { label, value, count: Option }` (data-model.md), and register it in `crates/debaser/src/run/mod.rs`. Details keep this order when present: Conflicts or Step, Failing, Caused by, Command, Log, Build dir, Report, Handoffs, Harness log.
- [X] T005 Implement `StopView::plain_lines()` in `crates/debaser/src/run/stop_view.rs` per contracts/stop-layout.md "Order" and "Plain output": `debaser stopped: <headline>`, the cause line, blocks separated by one empty line, commands indented four spaces with explanations aligned two spaces after the longest command, details labels indented two spaces and padded to the longest label plus two spaces, alignment by display width (`live/width.rs`). Unit tests with the contract's four plain examples as golden strings, written first, plus a test over every contract example that `plain_lines()` never prints the same non-empty text (cause, quote, headline detail) twice (SC-001 for every stop).
- [X] T006 Change `stop()` in `crates/debaser/src/run/stop.rs` to the signature `pub fn stop(ctx: &Context, run: &mut RunState, code: Exit, view: StopView, report_reason: &[String], failure: Option<&StepFailure>) -> Result<Outcome>`. `report_reason` is today's `what` text (for example `the harness failed to run on the conflict in X: it exited 1: …`), which keeps feeding `write_report` together with the `failing:` and `caused by:` lines exactly as now, so `report.md` is byte for byte unchanged (FR-012); `view` is what is printed. `stop()` fills the Build dir, Report, Handoffs (folder and count from the returned handoff paths), Failing and Caused by details, appends `debaser continue` unless the code is `Exit::Upstream`, and sets `undo`. Add a unit test that pins `report.md` for a conflict stop and a step stop.
- [X] T007 Carry the `StopView` from `Outcome` (`crates/debaser/src/cli/outcome.rs`) to `RunEvent::End` (`crates/debaser/src/live/events.rs`, new field `stop: Option<StopView>`, filled by `end_from_outcome`); `Outcome.lines` for a stop are `stop.plain_lines()`. Outcomes that are not stops keep `lines` as today.
- [X] T008 Render `RunEvent::End.stop` in `card()` (`crates/debaser/src/live/render.rs`): after the headline and the failed item and try rows, print the `StopView` lines from the cause onward with the plain layout's blocks and alignment, labels dim, paths as hyperlinks as today. When `stop` is absent, keep today's rendering of `lines`. Unit test: the card's text without styling equals `plain_lines()` from line 2 onward for each contract example.
- [X] T009 Convert the harness stop sites to call the T006 `stop()` signature, passing today's `what` lines unchanged as `report_reason` and a `StopView` with today's wording mapped onto it (headline, by-hand text, details): `crates/debaser/src/run/harness_merge.rs`, `crates/debaser/src/run/harness_fix.rs`, `crates/debaser/src/run/accept.rs` (three `stop` calls), `crates/debaser/src/run/harness_resume.rs` (two calls). Update their unit tests' expected lines to the new layout.
- [X] T010 [P] Convert the remaining stop sites the same way (T006 signature, today's `what` as `report_reason`): `crates/debaser/src/run/mergeloop.rs` (merge conflict), `crates/debaser/src/run/verifyloop.rs` (step failed, upstream broken), and the two that build their own outcome, `crates/debaser/src/run/rebase_phase.rs` and `crates/debaser/src/run/resume.rs`, which now build a `StopView` and go through `plain_lines()`. Update their unit tests.
- [X] T011 Re-record `expected-v2/` for every `stop-layout` scenario (`cargo xtask parity record --v2 --filter <id>`), review the diffs against `expected/` (only the stop block and frames may change), update the integration tests that assert stop lines (`crates/debaser/tests/integration/stops.rs`, `handoffs.rs`, `harness.rs`, `acceptance.rs`, `rebase.rs`, `live.rs`), and run `cargo test --workspace`.

**Checkpoint**: Every stop prints in the new block layout from one model; `report.md`, exit codes, `--json` and standard error still match 0.1.2.

---

## Phase 3: User Story 1 - The stop says what is wrong with the harness and how to fix it (Priority: P1) 🎯 MVP

**Goal**: A harness that cannot work produces a stop that names the cause once, quotes the harness, and lists the fix commands.

**Independent Test**: Stub harnesses that print a login error, exit 127, or sleep past their timeout; each stop names the cause once and lists the matching fix commands (spec US1).

### Tests for User Story 1

- [X] T012 [P] [US1] Unit tests for `HarnessFailure::classify` in `crates/debaser/src/harness/failure.rs`, written first: each login pattern ("Not logged in", "Please run /login", "Invalid API key", "OAuth session expired", "Failed to authenticate", "401", "unauthorized", case-insensitive), exit 127, "command not found" with a non-zero exit, debaser's "it timed out after 900s", an empty tail ("printed nothing"), the matching order login, command not found, timeout, and a stream failure (`Call.failed`) as the text.
- [X] T013 [P] [US1] Integration tests in `crates/debaser/tests/integration/stop_layout.rs` (add `mod stop_layout;` to `crates/debaser/tests/integration/main.rs`) with stub harnesses: login error at a merge conflict (exit 5), exit 127 at a failing step, every try timing out (exit 5, `timeout_seconds` low), an unrecognized failure. Each asserts the cause line appears once in standard output, the fix block lists the commands of contracts/stop-layout.md, and, after replacing the stub with a working one, `debaser continue` goes on (SC-003).

### Implementation for User Story 1

- [X] T014 [US1] Create `crates/debaser/src/harness/failure.rs` with `HarnessFailure { NotLoggedIn, CommandNotFound, TimedOut { seconds }, Unrecognized }` plus exit code and quote, and `classify(code, tail, failed, timed_out)` per research R3 (matching only the harness call's tail and stream failure, never step logs); register it in `crates/debaser/src/harness/mod.rs`.
- [X] T015 [US1] Add `fix_commands(failure, kind, command, patch_list_path, ready_to_run)` to `crates/debaser/src/harness/failure.rs` per research R4: for `NotLoggedIn` with kind `claude`, `<cmd> auth status` / `<cmd>` then `/login`; for other kinds and for `CommandNotFound` and `Unrecognized`, the ready-to-run harness command; for `TimedOut`, `harness.timeout_seconds in <patch list path>`; always ending with `debaser continue`. `<cmd>` is the first word of the configured `harness.command`.
- [X] T016 [US1] Use them in the harness stop sites, still passing today's `what` text as `report_reason` to `stop()` (T006) so `report.md` does not change (`crates/debaser/src/run/harness_merge.rs`, `crates/debaser/src/run/harness_fix.rs`, `crates/debaser/src/run/accept.rs`): the headline loses the harness's words (contracts/stop-layout.md "Headlines"), the cause line follows "Cause lines", `quote` holds the last non-empty line in full, `fix` holds `fix_commands`, and `by_hand` keeps resolving by hand (FR-005). For an exhausted stop whose every try timed out, classify as `TimedOut`.
- [X] T017 [US1] Re-record the harness scenarios (`harness-*`, `stop-harness-exhausted-*`, `stop-acceptance-*`) with `cargo xtask parity record --v2 --filter <id>` and check that `harness-fails-to-start/3.stdout` in `expected-v2/` quotes "Failed to authenticate: OAuth session expired" exactly once.

**Checkpoint**: The corgi case would now print "claude-private is not logged in" with `claude-private auth status` as the first fix.

---

## Phase 4: User Story 2 - Paths and commands in a stop can be copied (Priority: P1)

**Goal**: No line break inside a path or command, in plain output or the end card; handoffs as one folder line with a count.

**Independent Test**: Stops recorded at 60, 100 and 200 columns and in plain output contain no debaser-inserted break inside a path or command (spec US2).

### Tests for User Story 2

- [X] T018 [P] [US2] Unit tests in `crates/debaser/src/live/render.rs` (beside the card tests), written first: a conflict stop's card at 60, 100 and 200 columns; for every `Command.run` and every path `Detail.value`, the value appears unbroken within one drawn line (it may exceed the width). Prose lines (headline, cause) still wrap at spaces and never after `/`. A 300-character harness quote appears complete, without `…`, in `plain_lines()` and in the card (spec edge case).
- [X] T019 [P] [US2] A test in `crates/debaser/src/run/stop_view.rs` that a stop with four handoff files has one `Handoffs` detail whose value is the handoffs folder and whose rendered line ends with `(4 files)` (SC-004).

### Implementation for User Story 2

- [X] T020 [US2] In `crates/debaser/src/live/render.rs`, draw `StopView` command and path lines without `wrap()` (one drawn line each, soft-wrapped by the terminal; `Screen::finish` does no height accounting after the card, research R2), and stop prose lines from breaking after `/`.
- [X] T021 [US2] Make sure no stop line in plain output is ever wrapped by debaser (`StopView::plain_lines` emits each command and path on one line) and add a narrow-terminal `live-*` stop scenario at 60 columns to `crates/debaser/tests/parity/scenarios/` with the `stop-layout` tag; record it with `cargo xtask parity record --v2 --filter <id>`.

**Checkpoint**: Copying any path or command from a stop works at any width.

---

## Phase 5: User Story 3 - The stop reads as one tidy block (Priority: P2)

**Goal**: The cause appears exactly once in every stop, the details are aligned, `--json` is unchanged.

**Independent Test**: Every `stop-layout` scenario's recording shows the cause once and aligned details; `--json` matches 0.1.2 (spec US3).

### Tests for User Story 3

- [X] T022 [P] [US3] Unit tests in `crates/debaser/src/live/render.rs`, written first: in the end card, a try whose reason equals the stop's cause shows the short name (`not logged in`, `command not found`, `timed out`, `failed`); a try with a different reason (for example "conflict markers remain in a.txt") keeps it; the failed item row shows no detail text that repeats the cause.
- [X] T023 [P] [US3] A test in `crates/debaser/tests/integration/stop_layout.rs` that runs a conflict stop, a step stop and a harness stop with `--json` and compares the JSON with the same runs' 0.1.2 shape (keys and values unchanged), and that wide characters in a patch name keep the details aligned by display width.

### Implementation for User Story 3

- [X] T024 [US3] Shorten try reasons that repeat the stop's cause and drop a repeating item detail in `card()` (`crates/debaser/src/live/render.rs`); the short names come from `HarnessFailure` (`crates/debaser/src/harness/failure.rs`).
- [X] T025 [US3] Check every stop site against contracts/stop-layout.md (headline wording, by-hand text, details order and labels), fix deviations in `crates/debaser/src/run/*.rs`, and re-record all `stop-layout` scenarios with `cargo xtask parity record --v2`.

**Checkpoint**: All three stories hold; the full parity suite is green.

---

## Phase 6: Polish & Cross-Cutting Concerns

- [X] T026 [P] Document the `stop-layout` tag and its strictness in `specs/006-rust-port/contracts/parity.md` (allowed differences) and add a "007" entry to `specs/006-rust-port/parity-notes.md` listing the re-recorded scenarios and the reason (FR-013).
- [X] T027 [P] Update every stop example in `README.md` to the new layout; leave `docs/guide` to the planned guide regeneration and note it there.
- [X] T028 Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, `cargo xtask inventory check`, `cargo xtask lint` on macOS and in a Linux container (`rust:1.93`), and the steps of `specs/007-clear-harness-stops/quickstart.md`.

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: none. T003 needs T001 and T002.
- **Foundational (Phase 2)**: needs Phase 1. T005 needs T004; T006 needs T005; T007 needs T004; T008 needs T007; T009 and T010 need T006 and T007; T011 needs T008 to T010.
- **US1 (Phase 3)**: needs Phase 2. T014 before T015 before T016; T017 after T016.
- **US2 (Phase 4)**: needs Phase 2; independent of US1.
- **US3 (Phase 5)**: needs Phase 2; T024 uses the short names of T014, so it comes after US1.
- **Polish (Phase 6)**: after the stories.

### Parallel Opportunities

- T002 beside T001.
- T009 and T010 touch different files (T010 is marked [P]).
- Test tasks T012 and T013, T018 and T019, T022 and T023 are each pairwise parallel.
- US1 and US2 can run in parallel after Phase 2 (different files: `harness/failure.rs` and the harness stop sites versus `live/render.rs` and `stop_view.rs`).

## Parallel Example: User Story 1

```text
Task: "T012 Unit tests for HarnessFailure::classify in crates/debaser/src/harness/failure.rs"
Task: "T013 Integration tests with stub harnesses in crates/debaser/tests/integration/stop_layout.rs"
```

## Implementation Strategy

### MVP First (User Story 1)

1. Phase 1 and Phase 2: the parity suite can hold the change, and every stop uses `StopView`.
2. Phase 3: harness failures name the cause and the fix.
3. Stop and validate with quickstart step 2; this alone fixes the corgi case.

### Incremental Delivery

1. Setup and Foundational: same information, new block layout.
2. US1: cause and fix for harness failures.
3. US2: copyable paths and commands.
4. US3: cause exactly once, short try reasons.
5. Polish: notes, README, both platforms.
