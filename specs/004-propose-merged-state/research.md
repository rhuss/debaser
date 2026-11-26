# Research: Merged-upstream detection in `move --propose`

## R1: Telling "this PR" failures from "gh" failures

- **Decision**: classify by `gh`'s exit and stderr. Not found or not accessible messages (`Could not resolve to a PullRequest`, `not found`, `HTTP 404`, `HTTP 403`, `Resource not accessible`) are single-PR failures; missing binary, auth messages (`gh auth login`, `not logged`), timeouts and everything else make `gh` unavailable for the run.
- **Rationale**: matches FR-007's split; unknown errors are treated as unavailable so a broken `gh` costs at most one lookup.
- **Alternatives considered**: `gh auth status` before the first lookup (an extra call even when everything works, and it does not detect network errors); counting consecutive failures (slower to give up).

## R2: Timeout

- **Decision**: `lookupPr` takes `timeoutMs`; `move --propose` passes 15 000; `prInfo` keeps 60 000.
- **Rationale**: FR-007 and SC-003 bound the proposal; other commands keep their behavior (FR-009).

## R3: Rule source

- **Decision**: the merged-by-state check is the same as `fetchPatch`'s: upstream repository match (case-insensitive), `MERGED`, merge commit contained in upstream; pinned PRs excluded.
- **Rationale**: FR-002 and FR-010 require both paths to agree on the same fetched state.
- **Alternatives considered**: calling `fetchPatch` without fetching (it fetches by design).

## R4: Where the note goes

- **Decision**: `computeProposal` returns `notes: string[]`; `move.ts` prints them before the rendered proposal on stdout. The "merged but not in the last fetch" notice goes through `ctx.progress` (stderr), as in `--fetch`.
- **Rationale**: the spec places the fallback note on stdout with the proposal (visible when piped); the per-PR notice matches the existing `--fetch` output.

## R5: Test doubles

- **Decision**: extend `stubGh` so unknown PRs fail like real `gh` (`GraphQL: Could not resolve to a PullRequest with the number of N.` on stderr, exit 1) and add helpers for a `gh` that reports `gh auth login` and one that sleeps past the timeout (with the timeout made small through an environment variable read only in tests, `DEBASER_GH_TIMEOUT_MS`).
- **Rationale**: integration tests cover every failure class without network.
