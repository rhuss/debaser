# Code Review: Merged-upstream detection in `move --propose` without `--fetch`

**Spec:** specs/004-propose-merged-state/spec.md
**Date:** 2026-11-26
**Reviewer:** Claude (speckit.spex-gates.review-code)

## Compliance Summary

**Overall Score: 100%**

- Functional Requirements: 10/10 (100%)
- Acceptance Scenarios: 9/9 (100%)
- Edge Cases: 8/8 (100%)
- Success Criteria: 4/4 (100%)

## Detailed Review

### Functional Requirements

| ID | Implementation | Status | Notes |
|----|----------------|--------|-------|
| FR-001 | src/run/propose.ts `plainSkips` | Compliant | Looks up each unpinned PR whose repo equals `upstream.repo` (case-insensitive), one `lookupPr` call per patch. |
| FR-002 | src/run/merged-state.ts `decideSkip`; propose.ts `mergeCommitContained` | Compliant | Answered PR: skipped iff MERGED and merge commit is an ancestor of the last fetched upstream; report mark ignored. Same rule as `fetchPatch` (src/run/fetch.ts:70-73). |
| FR-003 | `decideSkip` first branch | Compliant | Containment of the resolved commit (pin for pinned) always skips. |
| FR-004 | `plainSkips` (`!p.pin`), `decideSkip` (`!p.pinned`) | Compliant | Pinned PRs not looked up, report mark not used. |
| FR-005 | `decideSkip` fallback branch | Compliant | Missing / unavailable / skipped lookups use the report mark plus containment; never throws. |
| FR-006 | `noteFor`, src/cli/commands/move.ts `proposed` | Compliant | One line; unavailable form wins; missing form names PRs. Printed first on stdout on every outcome. |
| FR-007 | src/github/gh.ts `lookupPr`; propose.ts `timeoutMs` = 15 000 | Compliant | Not found / 403 / 404 / not accessible = single-PR; everything else (missing gh, auth, network, timeout, rate limit) marks gh unavailable for the rest of the run. |
| FR-008 | `plainSkips` / `noteFor` | Compliant | No upstream unpinned PR: no call, `noteFor` returns null. |
| FR-009 | `prInfo` keeps 60 s timeout, cache and null contract | Compliant | `--fetch`, `build`, `status` paths unchanged in behavior. |
| FR-010 | tests/integration/propose-merged.test.ts | Compliant | Same skipped set and order for `--fetch` then plain on the same fetched state. |

### Acceptance Scenarios

US1.1-US1.5 and US2.1-US2.4 each have an integration test in tests/integration/propose-merged.test.ts (squash-merged skip, merged-after-fetch with progress note, open/closed, pinned, no gh, not logged in / stall, single PR unreadable, no upstream PRs, note placement across outcomes). Status: Compliant.

### Edge Cases

All listed edge cases are handled: other-repo PRs are not looked up; branches decided by containment; MERGED without merge commit is not merged by state; a merge commit absent locally makes `git merge-base --is-ancestor` fail, so it counts as not contained; the `--fetch` progress note is reproduced on stderr; answers before gh becomes unavailable are kept; `--fetch` unchanged; note printed once before the proposal.

### Extra Features (Not in Spec)

- `DEBASER_GH_TIMEOUT_MS` env override (src/run/propose.ts): test hook to shorten the 15 s limit. Assessment: helpful test seam, no user-facing behavior change. Recommendation: keep.

### Spec-Declared Constants

Spec has no `## Constants` section; check skipped.

## Conclusion

Code matches the spec (100%). Deep review ran next; see below.

## Deep Review Report

**Gate: PASS** (after fix round 2, plus a follow-up commit for two Minor items)

| Agent | Found | Fixed | Remaining | Status |
|-------|-------|-------|-----------|--------|
| Correctness | 3 | 2 (+1 merged into FINDING-3) | 0 | completed |
| Architecture & Idioms | 5 | 5 | 0 | completed |
| Security | 2 | 2 | 0 | completed |
| Production Readiness | 4 | 2 (+1 merged into FINDING-3) | 1 Minor, 1 Notable | completed |
| Test Quality | 8 | 7 | 1 Notable | completed |
| Goal Alignment | - | - | - | skipped (no PR) |
| CodeRabbit (external) | 0 | 0 | 0 | completed |
| Copilot (external) | - | - | - | skipped (disabled in config) |
| Codex (external) | 1 | 1 | 0 | completed |
| Re-review round 1 | 5 | 4 | 1 Notable | completed |
| Re-review round 2 | 2 | 2 | 0 | completed |
| Test Suite (regression) | 1 | 1 | 0 | one new test fixture fixed in round 1 |

After deduplication: 0 Critical, 4 Important (all fixed), 17 Minor (16 fixed), 3 Notable (captured to brainstorm/idea-inbox.md).

MVP: Test Quality (8 findings)

Key fixes:
1. Lookup failures are classified exactly as FR-007 says: only errors naming the PR (not found, or not accessible on `repository.pullRequest`, or a 404 on its URL) are single-PR; SSO, permission, rate limit and host errors make gh unavailable.
2. `DEBASER_GH_TIMEOUT_MS` can only shorten the 15 s limit; bad values keep 15 s; documented in the guide's environment table (Codex).
3. One lookup per PR even when listed twice; the note names each PR once.
4. `build`'s merged rule and notice are shared by fetch.ts and the plain proposal (FR-010).
5. The merge commit id is validated before it reaches git; the note reason is stripped of control and bidi characters and URL credentials.
6. A progress line while gh is asked.
7. New integration tests: other-repository PRs, case-insensitive upstream, gh failing partway, MERGED without merge commit, report fallback for an unreadable PR, `--fetch` parity in more fixtures.

Remaining: 1 Minor (no whole-run lookup budget for a slow but answering GitHub; needs a change to FR-002/FR-007, recorded as a spec evolution candidate).

Post-fix spec coverage: 10/10 functional requirements verified.

Final checks on HEAD 852f01a: `bun run typecheck` clean; `bun test` 469 pass, 1 skip (opt-in perf), 0 fail.

Details: specs/004-propose-merged-state/review-findings.md
