# Research: Merged-upstream detection in `move --propose`

This redo of spec 004 keeps its reviewed decisions (R1, R3, R4 unchanged; R2, R5 adjusted to the Rust codebase, where the port removed the need for a test-only environment knob).

## R1: Telling "this PR" failures from "gh" failures

- **Decision**: classify by `gh`'s `ProcOutput` (code, stderr, `timed_out`). Not found or not accessible messages (`Could not resolve to a PullRequest`, `not found`, `HTTP 404`, `HTTP 403`, `Resource not accessible`) are single-PR failures, unless the message mentions `rate limit` (GitHub answers a rate limit with `HTTP 403`, but it names no PR and affects every lookup); missing binary (`which_in` miss, what `GhMode::Missing` tests today), auth messages (`gh auth login`, `not logged`), timeouts (`ProcOutput::timed_out`, produced by the `Cmd::timeout` watchdog kill in `proc::run`), rate limits and everything else make `gh` unavailable for the run.
- **Rationale**: matches FR-007's split; unknown errors are treated as unavailable so a broken `gh` costs the run at most one lookup (SC-003).
- **Alternatives considered**: `gh auth status` before the first lookup (an extra call even when everything works, and it does not detect network errors); counting consecutive failures (slower to give up).

## R2: Timeout

- **Decision**: `lookup_pr` takes a `timeout: Duration`; `move --propose` passes 15 s (`LOOKUP_TIMEOUT` in propose.rs); `pr_info` keeps 60 s (today's hardcoded `Cmd::timeout` in `ask_gh`, gh.rs:111). Unit tests pass milliseconds directly.
- **Rationale**: FR-007 and SC-003 bound the proposal; other commands keep their behavior (FR-009). Unlike the TypeScript plan, no `DEBASER_GH_TIMEOUT_MS` environment knob is needed: the parameter is testable in-process, so the feature adds no hidden setting.
- **Alternatives considered**: a test-only environment variable (the TS plan's R5) — rejected as an extra mechanism for a test-only need.

## R3: Rule source

- **Decision**: the merged-by-state check is the same as `Fetcher::one`'s in `fetch.rs` (lines 279-286): upstream repository match (`eq_ignore_ascii_case`), `PrState::Merged`, merge commit `is_ancestor` of the last fetched upstream; pinned PRs excluded.
- **Rationale**: FR-002 and FR-010 require both paths to agree on the same fetched state.
- **Alternatives considered**: calling `fetch_patch` without fetching (it fetches by design).

## R4: Where the note goes

- **Decision**: `compute_proposal` returns a third element `notes: Vec<String>` (zero or one line); `proposed()` in `move_cmd.rs` prepends them to the rendered proposal lines, so they lead stdout in every outcome, including the interactive prompt path that prints the proposal before asking. The "merged but not in the last fetch" notice goes through `ctx.progress` (stderr, printed as `debaser: note: ...`), the same shape as the plain path's existing progress notes (propose.rs:99-102).
- **Rationale**: the spec places the fallback note on stdout with the proposal (visible when piped); the per-PR notice matches the existing `--fetch` output (fetch.rs:297, exact string verified).
- **Structure note**: extending the `(Proposal, Vec<String>)` tuple rather than a new struct keeps `proposed`'s injectable-`compute` test seam (move_cmd.rs:131-176, 205-265) with a one-line change to its test injectors.

## R5: Test doubles

- **Decision**: build on the existing `GhMode` machinery in `tests/support/world.rs`. The stub script (world.rs:1135) answers keyed `<repo>#<n>` files; unknown keys must now fail like real `gh` (`GraphQL: Could not resolve to a PullRequest with the number of <n>.` on stderr, exit 1) so `Missing` classification is integration-testable. Add `GhMode::NotLoggedIn` (exit 1, `gh auth login` on stderr). `GhMode::None` (exit 1, empty stderr → `gh failed`) and `GhMode::Missing` (no binary → `gh: not installed`) already exist. The timeout path is unit-tested in `gh.rs` with the existing stub-script-in-tempdir pattern (gh.rs:193-346) and a `sleep`-past-a-millisecond-timeout stub.
- **Rationale**: integration tests cover every failure class without network and without a 15-second wait in the suite; unit tests keep the timeout logic fast.
