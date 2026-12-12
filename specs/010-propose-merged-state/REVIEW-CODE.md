# Code Review: Merged-upstream detection in `move --propose` without `--fetch`

**Spec:** specs/010-propose-merged-state/spec.md
**Date:** 2026-12-12
**Reviewer:** Claude (speckit.spex-gates.review-code)

## Compliance Summary

**Overall Score: 100%**

- Functional Requirements: 10/10 (100%)
- Acceptance Scenarios: 9/9 (100%)
- Edge Cases: 9/9 (100%)
- Success Criteria: 4/4 (100%)

## Detailed Review

### Functional Requirements

| ID | Implementation | Status | Notes |
|----|----------------|--------|-------|
| FR-001 | crates/debaser/src/run/propose.rs `commits()` lookup loop + `upstream_pr()` | Compliant | Looks up each unpinned `Source::Pr` whose repo equals `upstream.repo` case-insensitively (`eq_ignore_ascii_case`, as fetch.rs does), once per distinct `(repo, number)` (dedup via `asked`), in list order, before the skip decision. |
| FR-002 | crates/debaser/src/run/merged_state.rs `decide_skip`; propose.rs `Asked.merge_commit_contained` | Compliant | Answered PR: skipped iff MERGED and its merge commit is an ancestor of the last fetched upstream tip (`is_ancestor(&ctx.repo, m, &upstream)`, false when the object is missing); report mark ignored (unit-tested). Same rule as `Fetcher::one` (fetch.rs:279-286). |
| FR-003 | `decide_skip` first arm | Compliant | Containment of the resolved commit (pin for pinned) always skips. |
| FR-004 | `upstream_pr()` requires `pin.is_none()`; `decide_skip` `!pinned &&` | Compliant | Pinned PRs not looked up (integration: absent from `gh_calls`), report mark not used, only containment of the pin decides. |
| FR-005 | `decide_skip` fallback arm; `lookup_pr` returns `PrLookup` (no error path) | Compliant | Missing / unavailable / skipped lookups use the newest build report mark plus containment; a failing `gh` never fails the command (2.1 exit 0 with no gh at all). |
| FR-006 | `note_for`; crates/debaser/src/cli/commands/move_cmd.rs `proposed()` | Compliant | Exactly one line; the unavailable form wins over earlier single-PR failures; the readable form names the PRs in list order. Prepended to the rendered proposal on stdout in every outcome (unit-tested over kept, kept with `--yes`, already best, off-terminal, declined, applied). |
| FR-007 | crates/debaser/src/github/gh.rs `classify`/`lookup_pr`; propose.rs `LOOKUP_TIMEOUT` (15 s) and stop-after-`unavailable` | Compliant | Not-found / 403 / 404 / not accessible (unless rate-limited) = single-PR failure; everything else (missing gh, auth, network, timeout via `ProcOutput::timed_out`, rate limit) marks gh unavailable for the run; the rest are not asked (integration: exactly one call). The 15 s limit is unit-tested at `lookup_pr`'s `Duration` parameter. |
| FR-008 | `upstream_pr()` predicate; `note_for` returns `None` | Compliant | No unpinned upstream PR: no call, no note (integration 2.4). |
| FR-009 | `pr_info`/`pr_info_with` keep signatures, 60 s timeout, `ANSWERS` cache and `Option<PrInfo>` contract; ask_ahead, fetch path, status untouched | Compliant | The `--fetch` path of `commits()` is unchanged; order/status/build regression modules and the full slow tier stay green. |
| FR-010 | propose_merged integration: `plain.out == fetched.out` on the same fetched state | Compliant | Both paths skip the same patches and print the same proposal. |

### Acceptance Scenarios

US1.1 to US1.5 and US2.1 to US2.4 each have an integration test in crates/debaser/tests/integration/propose_merged.rs (squash-merged skip without a report, plain and fetching runs printing identical output, merged-after-last-fetch with the same stderr note as `--fetch`, open/closed answers participating, pinned PR never looked up, no gh at all falling back to the report with one note also with `--yes`, not-logged-in gh asked exactly once, a single unreadable PR named in the note while answered PRs keep the merged rule, branch-only list without a call or note). Note placement across every outcome is unit-tested in move_cmd.rs. Status: Compliant.

### Edge Cases

All listed edge cases are handled: PRs on other repositories are excluded by the `upstream_pr` repository compare and never looked up; own and fork branches are decided by containment alone (build reports mark only PRs `skipped-merged`); an answered MERGED PR without a merge commit is not merged by state (`merge_commit.as_deref().is_some_and`); a merge commit absent from the local repository makes `git merge-base --is-ancestor` fail, so it counts as not contained (integration-tested with a foreign sha); the `--fetch` progress note is reproduced on stderr (integration-tested); lookups answered before gh becomes unavailable keep their answers (`asked` entries are never dropped); `--fetch` runs are unchanged; the note is one line on stdout before the proposal on every outcome.

### Extra Features (Not in Spec)

- Parity tag `propose-note`, `Strictness::ProposeNote` and `mask::cut_propose_note` in the test support, plus `expected-v2/` pins for the two `move --propose` scenarios: test-harness adaptation for the intentional divergence from the 0.1.x reference (the TypeScript spec-004 branch never landed). Assessment: necessary, precedented by spec 007's `stop-layout`. Recommendation: keep.
- `GhMode::NotLoggedIn` and the stub `gh`'s call log in tests/support/world.rs: test double, no production behavior. Assessment: keep.

### Spec-Declared Constants

Spec has no `## Constants` section; check skipped.

## Conclusion

Code matches the spec (100%), assisted by the deep review: it caught that the first classify draft used spec 004's pre-review wording instead of its final PR-naming rule (FR-007), and that the untrusted-note sanitization the 004 review had added was missing from the port. Both are fixed. Deep review findings in detail: [review-findings.md](review-findings.md).

## Deep Review Report

**Gate: PASS** (after fix round 1 plus one narrowed re-review round; no Critical or Important findings remain)

| Agent | Found | Fixed | Remaining | Status |
|-------|-------|-------|-----------|--------|
| Correctness | 1 | 1 | 0 | completed |
| Architecture & Idioms | 6 | 6 | 0 | completed |
| Security | 2 | 2 | 0 | completed |
| Production Readiness | 4 | 0 | 4 (2 Minor, 2 Notable) | completed |
| Test Quality | 10 | 8 | 2 Minor | completed |
| Goal Alignment | - | - | - | skipped (no PR; lands locally) |
| CodeRabbit (external) | 2 | 2 | 0 | completed |
| Re-review (round 2) | 6 | 3 | 3 Notable, accepted | completed |
| Test Suite (regression) | 0 | - | 0 | passed in all rounds |
| **Total** | **31 raw / 29 merged** | **22 raw / 20 merged** | **9 (4 Minor, 5 Notable)** | |

Four Important findings, all fixed in round 1:

1. **Unsanitized note reason** (security): gh stderr reached the stdout note raw; now every dynamic reason passes `reason_of` (escape stripping, C1+bidi removal, URL-credential masking, 120-char clamp). The 004 review had added the same class of fix to the TS implementation.
2. **Un-shared merged rule** (architecture): the plain path hand-copied build's merged rule and note text; both paths now call `merged_on_upstream`/`merge_commit_in`/`merged_not_into` from merged_state.rs, byte-identical in fetch.rs.
3. **Overbroad gh-failure classification** (FR-007, from CodeRabbit's unverified probe): bare `HTTP 403/404` messages classified as per-PR failures; now only PR-naming errors do (004's final rule, ported exactly), rate limits and proxy errors latch unavailability.
4. **Test gaps on FR-001/FR-007 edges** (test-quality): foreign-repository PRs never looked up, and answers kept when gh goes away partway, now both pinned by integration tests (with a new `GhMode::GoneAfterFirst` double). Duplicate-PR asked-once, MERGED-without-merge-commit, contained-open skip, and both-paths stderr equality were added in the same pass.

Round 2 (narrowed re-review of the fixes): all five round-1 fixes verified correct (the fetch refactor byte-identical, every note reason sanitized, the latch and dedup airtight); three Minor hardenings applied (PR-name 404 boundaries, LRM/RLM/ALM filtered, mask limitation documented), three Notables accepted as-is.

Remaining, knowingly unfixed (Minor/Notable; details in review-findings.md): no progress line while lookups run, gh lookups not in a registered process group (consistent with every existing call), rate-limit reason e2e-out-of-suite, SC-003 wall-clock not timed in-suite, aggregate lookup budget and the memo-cache asymmetry (both captured to the idea inbox).

**Suites at gate:** fast tier 631/0; integration modules incl. the 12 propose_merged scenarios 179/0; parity 116/0 (the two new `propose-note` pins); full slow tier `cargo test-all` 1568/0; `cargo fmt --check` and `cargo clippy --all-targets` clean.
