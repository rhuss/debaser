# Deep Review Findings

**Date:** 2026-11-26
**Branch:** 004-propose-merged-state
**Rounds:** 3 (initial review, 2 fix rounds, plus a follow-up for 2 Minor items)
**Gate Outcome:** PASS
**Invocation:** quality-gate (ship pipeline, oversight "never")

## Summary

| Severity | Found | Fixed | Remaining |
|----------|-------|-------|-----------|
| Critical | 0 | 0 | 0 |
| Important | 4 | 4 | 0 |
| Minor | 17 | 16 | 1 |
| Notable | 3 | - | 3 |
| **Total** | **24** | **20** | **4** |

Counts are after deduplication: 30 raw findings (23 in the first review, Codex included and CodeRabbit with none, then 5 and 2 in the two re-reviews) merge into 24.

**Agents completed:** 5/5 internal (Goal Alignment skipped: no PR) + 2 external tools (CodeRabbit, Codex). Copilot disabled in config.
**Agents failed:** none. The first CodeRabbit call failed (`--files` is not an option of the installed CLI); it was rerun with `--base main --committed` and completed.

## Findings

### FINDING-1
- **Severity:** Important
- **Confidence:** 85
- **File:** tests/integration/propose-merged.test.ts
- **Category:** test-quality
- **Source:** test-quality-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** No test covered PRs on other repositories (never looked up, never merged upstream by state) or the case-insensitive match against `upstream.repo`. Removing the repository filter in `plainSkips` would have passed every test.

**Why this matters:** That filter keeps a PR merged into a fork from being skipped as merged upstream (FR-001, FR-008, edge case 1).

**How it was resolved:** Added "a PR on another repository is not looked up and not merged upstream by state" (fork PR answered MERGED with a merge commit upstream contains; asserts no lookup, no skip, no note, no progress line) and "the upstream repository is matched case-insensitively" (`upstream.repo` = `Acme/Widget`).

### FINDING-2
- **Severity:** Important
- **Confidence:** 80
- **File:** tests/integration/propose-merged.test.ts
- **Category:** test-quality
- **Source:** test-quality-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** The US2.3 test checked only the note and the calls, not that the unreadable PR falls back to the build report while the answered PRs ignore it.

**Why this matters:** A regression that dropped the report fallback for `missing` lookups would have passed.

**How it was resolved:** The test now writes a report marking #21 and #22 and asserts only #22 is skipped (#21 is answered open, so its mark is ignored).

### FINDING-3
- **Severity:** Important
- **Confidence:** 75
- **File:** src/run/propose.ts:33
- **Category:** external
- **Source:** codex (also reported by: correctness-agent [Notable], production-readiness-agent [Minor], architecture-agent [Minor])
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** `Number(ctx.env.DEBASER_GH_TIMEOUT_MS) || 15_000` had no upper bound, so the test hook could lift the 15 s limit FR-007 and SC-003 require. Negative or fractional values made `Bun.spawnSync` throw, which was reported as "gh failed" for every run. The hook was undocumented and both limits were magic numbers.

**Why this matters:** A stray environment variable could break the stall bound or silently switch off every lookup with a misleading note.

**How it was resolved:** `PR_INFO_TIMEOUT_MS` and `PROPOSE_LOOKUP_TIMEOUT_MS` are named constants in `gh.ts`. `proposeLookupTimeout` accepts only a positive integer and clamps it to 15 s. The variable has a row in the guide's environment table. Unit tests assert the 15 s default and the clamp.

**External tool analysis (Codex):**
> [P2] Clamp the configurable timeout to 15 seconds. If the production environment sets `DEBASER_GH_TIMEOUT_MS` above 15000, a stalled `gh` can block for longer than the required 15 seconds per lookup; this test hook is read from the normal process environment and has no upper bound. Clamp the value or make the shorter timeout injectable only in tests.

### FINDING-4
- **Severity:** Important
- **Confidence:** 88
- **File:** tests/integration/propose-merged.test.ts
- **Category:** test-quality
- **Source:** re-review (round 1 fixes)
- **Round found:** 2
- **Resolution:** fixed (round 2)

**What is wrong:** The new "gh fails partway" test also marked #21 in the build report, so #21 was skipped whether or not it kept its answer.

**Why this matters:** The test could not detect the regression it is named after (edge case: answers given before gh became unavailable are kept).

**How it was resolved:** The report marks only #23, so #21 is skipped only through its kept MERGED answer.

### FINDING-5
- **Severity:** Minor
- **File:** src/github/gh.ts (classification of lookup failures)
- **Category:** correctness
- **Source:** correctness-agent (also reported by: architecture-agent, re-review round 1)
- **Round found:** 1, refined in 2 and 3
- **Resolution:** fixed (rounds 1 to 3)

**What is wrong:** The single-PR regex matched bare `not found`, `HTTP 403`, `Resource not accessible`, so SSO, token-scope and host errors (which fail every PR) were treated as single-PR failures. Its comment also claimed a rate-limit exclusion that lived elsewhere. The first fix narrowed it past the spec (dropping "not accessible" on the PR field).

**How it was resolved:** `namesThePr` accepts "Could not resolve to a PullRequest", a "not found" or "not accessible" GraphQL error on `repository.pullRequest`, and a REST 404 on the PR's own `/pulls/<n>` URL. Everything else makes gh unavailable, as FR-007 and its clarification say. Unit tests cover SAML 403, repository-level errors, GHE GraphQL 404, and a 404 on another PR's URL.

### FINDING-6
- **Severity:** Minor
- **File:** src/run/propose.ts (`plainSkips`)
- **Category:** correctness
- **Source:** correctness-agent
- **Resolution:** fixed (round 1)

**What is wrong:** A hand-edited list naming the same PR twice was looked up twice and named twice in the note (FR-001 says once per PR per run).

**How it was resolved:** Lookups are memoized by `sourceKey`; `noteFor` names each PR once (unit tested).

### FINDING-7
- **Severity:** Minor
- **File:** src/run/propose.ts, src/run/fetch.ts
- **Category:** architecture
- **Source:** architecture-agent
- **Resolution:** fixed (round 1)

**What is wrong:** `build`'s merged rule and its "merged, but not into the fetched" notice were copied by hand into the plain proposal.

**How it was resolved:** `mergedState` and `mergedNotInto` in `merged-state.ts` are used by both `fetchPatch` and `plainSkips` (FR-010 parity). `build` behavior is unchanged (verified by the re-review and `build.test.ts`).

### FINDING-8
- **Severity:** Minor
- **File:** src/run/merged-state.ts
- **Category:** architecture
- **Source:** architecture-agent
- **Resolution:** fixed (round 1)

**What is wrong:** `PatchInput.lookup` mixed a tagged union with `"skipped"`/`null` sentinels plus a redundant `upstreamPr` flag and a separate reason argument, which forced a four-part guard in four places.

**How it was resolved:** `"skipped"` and `upstreamPr` are gone; PRs after gh became unavailable carry that same `unavailable` lookup, and `noteFor` derives the reason from the inputs.

### FINDING-9
- **Severity:** Minor
- **File:** README.md
- **Category:** architecture
- **Source:** architecture-agent
- **Resolution:** fixed (round 1)

**What is wrong / fix:** One line of the new paragraph exceeded the file's 80-column wrap; rewrapped.

### FINDING-10
- **Severity:** Minor
- **File:** src/github/gh.ts (`parsePr`)
- **Category:** security
- **Source:** security-agent
- **Resolution:** fixed (round 1)

**What is wrong:** Any string from gh's `mergeCommit.oid` reached `git merge-base --is-ancestor`; `--help` there exits 0 and would read as "contained", silently skipping the PR.

**How it was resolved:** Only a 40 or 64 hex-digit object id is kept; anything else becomes `null` (unit tested with `--help`, `abc123`, `main`).

### FINDING-11
- **Severity:** Minor
- **File:** src/github/gh.ts (`reasonOf`)
- **Category:** security
- **Source:** security-agent (refined by re-reviews in rounds 2 and 3)
- **Resolution:** fixed (rounds 1 to 3)

**What is wrong:** gh's first stderr line went into the stdout note unfiltered: escape sequences, C1 controls, bidi controls and proxy credentials could reach the terminal or a log.

**How it was resolved:** The reason drops ANSI/OSC sequences, C0 and C1 controls and every `Bidi_Control` character, masks `//user:pass@`, and is cut to 120 code points (unit tested).

### FINDING-12
- **Severity:** Minor
- **File:** src/run/propose.ts
- **Category:** production-readiness
- **Source:** production-readiness-agent
- **Resolution:** fixed (round 1)

**What is wrong / fix:** The plain path was silent while gh was asked (up to 15 s on a stall). It now prints `asking gh for the state of N PRs` on stderr when N > 0, and nothing when no PR is looked up (asserted in tests).

### FINDING-13
- **Severity:** Minor
- **Confidence:** 75
- **File:** src/run/propose.ts (`plainSkips`)
- **Category:** production-readiness
- **Source:** production-readiness-agent
- **Round found:** 1
- **Resolution:** remaining (spec evolution candidate)

**What is wrong:** The 15 s limit is per lookup; a slow but answering GitHub (5 to 14 s per call) adds up across PRs with no note.

**Why this matters:** SC-004 holds only while each lookup is fast.

**Why it was not auto-fixed:** A whole-run budget would mark a still-answering gh unavailable and drop answers, which FR-002 and FR-007 do not allow (only a failure or a timed-out lookup stops lookups). This needs a spec change; captured in brainstorm/idea-inbox.md (`propose-lookup-latency-budget`).

### FINDING-14 to FINDING-18 (test-quality, Minor, all fixed in round 1)
- **14:** gh failing partway through a run had no test. Added "when gh fails partway, the PRs answered before keep their answers" (made effective by FINDING-4).
- **15:** MERGED answer without a merge commit had no test. Added an integration test: not skipped, report mark ignored, stderr notice shown.
- **16:** The 15 s default was never asserted. Unit test on `PROPOSE_LOOKUP_TIMEOUT_MS` and `proposeLookupTimeout`.
- **17:** The stall timing (500 ms timeout, 2 s slack) could not tell one timeout from three. Now 2 s timeout with 3.5 s slack (three timeouts would be 6 s); the call count stays the main guard.
- **18:** `--fetch` and plain skips were compared in one fixture only. Now also in the open/closed and pinned fixtures, and a `--fetch` run with no answers is asserted to print no fallback note (FR-009).

### FINDING-19 to FINDING-21 (Minor, fixed in rounds 2 and 3)
- **19 (architecture):** one doc comment covered both timeout constants and read as if 60 s applied to `move --propose`. Split per constant.
- **20 (comment):** the `namesThePr` comment described any `repository.pullRequest` error as single-PR; narrowed to "not found" / "not accessible".
- **21 (security):** U+061C was missing from the bidi set; the class now uses `\p{Bidi_Control}`.

## Notable Observations

### NOTABLE-1
- **File:** src/github/gh.ts (spawnSync timeout)
- **Category:** production-readiness
- **Source:** production-readiness-agent
- **Description:** SIGKILL on timeout reaches only the direct child; a non-`exec` gh wrapper leaves an orphaned grandchild. Verified that spawnSync still returns at the deadline, so SC-003 holds.
- **Rationale:** Killing a process group would leave nothing behind.

### NOTABLE-2
- **File:** tests/integration/order-perf.test.ts
- **Category:** test-quality
- **Source:** test-quality-agent
- **Description:** SC-004's lookup share is not measured: the opt-in perf test uses an instant stub and checks only the total.
- **Rationale:** Real gh latency (about 0.45 s per call measured) is not modeled.

### NOTABLE-3
- **File:** src/github/gh.ts, src/run/propose.ts, src/run/merged-state.test.ts
- **Category:** architecture
- **Source:** re-review (round 1 fixes)
- **Description:** The 15 s limit, its clamp, and its test live in three files.
- **Rationale:** Harder to find; not a bug.

## Post-Fix Spec Coverage

The fix rounds removed and moved code (the `"skipped"` sentinel, the inline merged rule), so coverage was rechecked:

| Requirement | Implementation | Status |
|-------------|---------------|--------|
| FR-001 lookup each unpinned upstream PR once | propose.ts `plainSkips` (`asked`, `lookups` memo) | ✓ |
| FR-002 merged rule against the last fetch, report ignored when answered | merged-state.ts `mergedState`, `decideSkip` | ✓ |
| FR-003 containment always skips | `decideSkip` | ✓ |
| FR-004 pinned PRs not looked up | `asked` (`!p.pin`), `decideSkip` | ✓ |
| FR-005 fallback to report plus containment, never fails | `decideSkip`, `lookupPr` (no throw) | ✓ |
| FR-006 one note line, two forms | `noteFor`, move.ts `proposed` | ✓ |
| FR-007 15 s limit, single-PR vs unavailable, latch | gh.ts `namesThePr`, `PROPOSE_LOOKUP_TIMEOUT_MS`, `plainSkips` latch | ✓ |
| FR-008 no PR, no call, no note | `count`/`asked`, `noteFor` | ✓ |
| FR-009 other commands unchanged | `prInfo` contract, fetch.ts uses the same rule | ✓ |
| FR-010 same skips on both paths | shared `mergedState`; parity tests | ✓ |

All spec requirements verified after the fix loop.

## Test Suite Results

| Round | Test Command | Result |
|-------|-------------|--------|
| 1 | `bun test` on gh, merged-state, move, world, propose-merged, order, status, build | 86 pass, 1 fail (new test fixture used a one-patch list, which returns "nothing to reorder"); fixed, then 13/13 propose-merged |
| 2 | `bun test` on gh, merged-state, propose-merged | 15/15 unit, 13/13 integration |
| 3 | `bun test src/github/gh.test.ts` | 8/8 |
| final | `bun test` (full suite, HEAD 852f01a) | 469 pass, 1 skip (opt-in perf test), 0 fail, 470 tests in 47 files (1170 s) |

`bun run typecheck` is clean after every round.

## Remaining Findings

- FINDING-13 (Minor, production-readiness): no whole-run lookup budget. Needs a spec change (FR-002/FR-007); not a gate blocker.
