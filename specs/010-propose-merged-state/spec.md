# Feature Specification: Merged-upstream detection in `move --propose` without `--fetch`

**Feature Branch**: `010-propose-merged-state`

**Created**: 2026-12-12

**Status**: Draft

**Input**: User description: brainstorm `brainstorm/05-propose-merged-state.md`. Without `--fetch`, `move --propose` looks up PR states with `gh` and applies `build`'s merged rule against the last fetched upstream, so it skips the same patches as `move --propose --fetch` on the same fetched state. When a lookup is not possible (gh missing, not logged in, offline, or a single PR that cannot be read), it falls back to the newest build report plus ancestry and says so in a one-line note. Only `move --propose` without `--fetch` changes.

## Context

`move --propose` (spec 003) leaves out patches that are already part of upstream: they keep their place and take no part in the merge tests. With `--fetch` it decides this the way `build` does: a PR on the upstream repository is merged when GitHub reports it merged and its merge commit is contained in the fetched upstream, and any patch whose commit is contained in upstream is contained. Without `--fetch` it uses only containment plus the "merged" marks of the newest build report.

A PR that was squash-merged or rebase-merged upstream is not detected by containment. Between builds, `move --propose --fetch` skips such a PR while a following plain `move --propose` on the same fetched state test-merges it. Spec 003's FR-020 promises the opposite: both use "the last fetch".

`status` already asks `gh` for PR states on every run, with no fetch. `build` always fetches. Neither changes.

This feature was specified before as spec 004 and implemented against the pre-Rust-port codebase; that work is obsolete. This spec redo carries the same requirements into the Rust codebase (spec 006 ported the tool). Only the branch and numbering change; the substance is unchanged.

## Clarifications

### Session 2026-11-26 (carried over from the spec 004 run)

- Q: Which lookup failures count as "gh cannot be used at all" (stop asking) and which as a single PR failing? → A: A failure that names the PR as not found or not accessible is a single-PR failure; every other failure (gh missing, not logged in, network error, timeout) means gh is unavailable for the rest of the run.
- Q: How long may one PR lookup take inside `move --propose`? → A: 15 seconds; `gh` normally answers in well under a second, and other commands keep their own limit.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Plain proposal agrees with the fetching one (Priority: P1)

A user's patch list contains a PR that was squash-merged upstream since the last build. They run `debaser move --propose --fetch`, which skips the PR as merged upstream. Later they run `debaser move --propose` again without fetching. It also skips the PR, so both runs show the same proposal.

**Why this priority**: This is the inconsistency the feature removes.

**Independent Test**: In a fixture where a PR's merge commit is in the fetched upstream but its head commit is not contained, and with a `gh` stub reporting the PR merged with that merge commit, run `move --propose --fetch` and then `move --propose`; both list the PR as skipped and propose the same order.

**Acceptance Scenarios**:

1. **Given** a PR on the upstream repository that `gh` reports merged, whose merge commit is in the last fetched upstream and whose head is not, and no build report marking it, **When** the user runs `move --propose` without `--fetch`, **Then** the PR is listed as skipped (merged upstream), keeps its place, and takes no part in the merge tests.
2. **Given** the same state, **When** the user runs `move --propose --fetch` and then `move --propose`, **Then** both skip the same patches and propose the same order.
3. **Given** a PR that `gh` reports merged but whose merge commit is not in the last fetched upstream (merged after the last fetch), **When** the user runs `move --propose`, **Then** the PR takes part as a normal patch, as `move --propose --fetch` would treat it before the next fetch.
4. **Given** a PR that `gh` reports open or closed, **When** the user runs `move --propose`, **Then** it is treated as today (skipped only when its commit is contained in upstream).
5. **Given** a pinned PR, **When** the user runs `move --propose`, **Then** it is skipped only when upstream contains the pinned commit, whatever `gh` reports.

---

### User Story 2 - A sensible fallback when GitHub cannot be asked (Priority: P1)

A user runs `debaser move --propose` on a machine where `gh` is not installed, not logged in, or offline. The proposal still runs, using the newest build report and containment as before, and prints one note saying PR states were not available and what that may mean.

**Why this priority**: The plain command must never fail or hang because of GitHub; the user asked for a decent fallback.

**Independent Test**: Run `move --propose` with no `gh` on the path, and with a `gh` stub that exits non-zero; the proposal is printed, the exit code is 0, and one note names the reason.

**Acceptance Scenarios**:

1. **Given** no `gh` on the path, **When** the user runs `move --propose`, **Then** it proposes using the newest build report's merge marks plus containment, exits 0, and prints one note: PR states unavailable, with the reason, and that a PR squash-merged since the last build may be test-merged.
2. **Given** `gh` that fails for every PR (not logged in, offline), **When** the user runs `move --propose`, **Then** the same fallback and one note apply, `gh` is asked only once, and the run waits on GitHub for at most the time one lookup is allowed (15 seconds).
3. **Given** `gh` that answers for some PRs and fails for one (for example a PR on a repository the user cannot read), **When** the user runs `move --propose`, **Then** the answered PRs use the merged rule, the failed PR uses the fallback, and one note names the PRs whose state was unavailable.
4. **Given** a patch list with no PRs on the upstream repository, **When** the user runs `move --propose`, **Then** no `gh` lookup happens and no note is printed.

### Edge Cases

- PRs on other repositories (`owner/repo#N` with a different repository) are never "merged upstream" by state, as in `build`; they are not looked up.
- Own branches and other forks' branches are decided by containment only, as today.
- A PR whose state lookup succeeds but returns no merge commit while reporting merged is treated as not merged by state (containment still applies; the build report's mark is not used, as for every answered PR).
- A PR whose merge commit is not present in the local repository (the last fetch predates the merge) counts as not contained in the last fetch, so it takes part as a normal patch.
- A PR that `gh` reports merged but whose merge commit is not in the last fetch gets the same progress note `--fetch` prints for it (`the PR is merged, but not into the fetched <branch>; merging it`, on stderr), so both paths explain the test-merge the same way.
- When `gh` becomes unavailable partway through a run (FR-007), the PRs answered before keep their answers; only the remaining PRs fall back.
- `--fetch` runs are unchanged.
- The note is part of the proposal output: one line on stdout, printed once per run, before the proposal, on every outcome (proposal shown, current order kept, or order applied with `--yes`).

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Without `--fetch`, `move --propose` MUST look up the state of every live, unpinned PR on the upstream repository (the patch list's `upstream.repo`) with `gh`, once per PR per run.
- **FR-002**: A PR whose lookup succeeded MUST be skipped as merged upstream by state exactly when `gh` reports it merged and its merge commit is contained in the upstream commit of the last fetch (the same rule `build` applies to the commit it fetched). For such a PR the newest build report's merged mark MUST NOT be used; only this rule and containment (FR-003) decide. A PR merged on GitHub whose merge commit is not in the last fetch, and whose own commit is not contained, MUST take part as a normal patch.
- **FR-003**: Containment MUST still skip any patch whose commit (pinned commit for a pinned patch) is contained in the last fetched upstream, regardless of `gh`.
- **FR-004**: Pinned PRs MUST NOT be looked up; they are skipped only by containment of the pinned commit.
- **FR-005**: For a PR whose lookup fails, or when `gh` is unavailable, `move --propose` MUST fall back to the newest build report's merged mark for that PR plus containment (today's behavior) and MUST NOT fail.
- **FR-006**: When at least one PR fell back, the proposal MUST print exactly one note line. When `gh` is unavailable (missing, or marked unavailable by FR-007), the note MUST say PR states were unavailable, give the reason when known, and say that a PR squash-merged since the last build may be test-merged. When `gh` stayed available and only single-PR failures occurred (even if every lookup failed that way), the note MUST name those PRs and say their state was unavailable. Example wordings: `note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged` and `note: PR state unavailable for owner/repo#12, owner/repo#15; using the last build report`.
- **FR-007**: A lookup inside `move --propose` MUST be limited to 15 seconds. A failure that names the PR as not found or not accessible is a single-PR failure (FR-005, FR-006); any other failure (gh missing, not logged in, network error, timeout) MUST mark `gh` unavailable for the rest of the run, so the remaining lookups are skipped and fall back. As a result, an unreachable or stalled GitHub costs the run at most one timed-out lookup (15 seconds) beyond the lookups that were answered.
- **FR-008**: When the patch list holds no unpinned PR on the upstream repository, `move --propose` MUST NOT call `gh` and MUST NOT print the note.
- **FR-009**: `move --propose --fetch`, `build`, `status`, and every other command MUST behave as before.
- **FR-010**: Spec 003's FR-020 wording about "patches that the last fetch found merged upstream" MUST be satisfied by both proposal paths: on the same fetched state with `gh` answering, `move --propose` and `move --propose --fetch` MUST skip the same patches.

### Key Entities

- **PR state lookup**: for one PR, whether `gh` answered (or failed for this PR only, or was unavailable), the reported state, and the merge commit.
- **Fallback note**: one line naming why PR states were unavailable, or which PRs fell back.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: On the same fetched state with `gh` answering, two consecutive runs (`--fetch`, then plain) report the same skipped patches and the same proposed order in 100% of tested fixtures.
- **SC-002**: With `gh` missing, not logged in, or offline, `move --propose` exits 0 and prints the proposal plus one note line.
- **SC-003**: With GitHub unreachable or stalled from the start, the extra time `move --propose` spends on lookups is at most one lookup's allowed time (15 seconds), whatever the number of PRs.
- **SC-004**: For 15 upstream PRs with `gh` answering, the lookups add less than 15 seconds to the proposal, keeping spec 003's 30-second budget for the whole run.

## Assumptions

- `gh` is the same tool `status` and `build` already use for PR states; no new dependency.
- "Upstream repository" is `upstream.repo` in the patch list, compared case-insensitively as `build` does.
- The note goes to standard output with the proposal, so it is visible in both terminal and piped use.
- The reason in the note may be generic ("gh failed") when the tool does not tell missing login from a network error.
