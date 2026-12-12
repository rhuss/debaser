# Deep Review Findings

**Date:** 2026-12-12
**Branch:** 010-propose-merged-state (uncommitted working tree)
**Rounds:** 2 (fix round 1, then one narrowed re-review of the fixes)
**Gate Outcome:** PASS
**Invocation:** quality-gate (ship pipeline, stage 7/8)

## Summary

| Severity | Found | Fixed | Remaining |
|----------|-------|-------|-----------|
| Critical | 0 | 0 | 0 |
| Important | 6 | 6 | 0 |
| Minor | 18 | 14 | 4 |
| Notable | 5 | - | 5 |
| **Total** | **29** | **20** | **9** |

**Agents completed:** 5/5 internal (Goal Alignment skipped: no PR; the ship pipeline lands locally) + 1 external tool (CodeRabbit). Copilot disabled in config; Codex enabled in config but the deep-review skill's concrete dispatch covers CodeRabbit only, so the external pass ran CodeRabbit + the local review agents.
**Agents failed:** none. CodeRabbit ran locally on `--uncommitted --include-untracked` and completed with 1 finding + 1 unverified finding (the unverified one was confirmed real and important; see FINDING-6).

## Findings

### FINDING-1 (Important, security)
- **File:** crates/debaser/src/github/gh.rs (`classify`/`gh_reason`), crates/debaser/src/run/merged_state.rs (`note_for`), crates/debaser/src/cli/commands/move_cmd.rs (`proposed`)
- **Source:** security-agent (also reported by: CodeRabbit's unverified probe landed here)
- **Round found:** 1
- **Resolution:** fixed (round 1); re-verified in round 2

**What was wrong:** `gh`'s stderr was echoed verbatim into the user-visible note reason: no escape-sequence, control-character or bidi sanitization, and no length bound. The project's own bar (`core::text::visible` for commit subjects from someone else) was not applied to gh's error text, which relays server, proxy and network messages (and, via a hand-edited `patches.json`, attacker-chosen bytes) into a line printed right before the "apply?" question. The TS spec-004 implementation had fixed this exact class ("strip every bidi control", "a clamped limit"); the port had not carried it over.

**Why it matters:** an ESC/OSC sequence in the reason could redraw the proposal or fake a link, bidi overrides could reverse the displayed wording of the note that tells the user whether the skips were verified against GitHub or merely fell back to a stale report, and a broken gh could print one endless line.

**How it was resolved:** `reason_of` now builds every dynamic reason: `text::clean` (the project's escape stripper, controls to spaces), then `without_bidi` (C1 plus every bidi control: LRM/RLM, ALM, embedding/overrides, isolates), then `mask_credentials` (`https://token@host` becomes `https://***@host`), first non-empty line, clamped to 120 chars at a char boundary. Verified by the `a_note_reason_is_inert_and_short` unit test; round 2 traced every reason reaching the note to a constant or `reason_of`.

### FINDING-2 (Important, architecture)
- **File:** crates/debaser/src/run/propose.rs, crates/debaser/src/run/fetch.rs
- **Source:** architecture-agent
- **Round found:** 1
- **Resolution:** fixed (round 1); re-verified byte-identical in round 2

**What was wrong:** the plain path hand-copied `build`'s merged-by-state rule (repo match case-insensitive, MERGED, merge commit contained) and the note text ("the PR is merged, but not into the fetched ...; merging it") as private duplicates in propose.rs, next to `Fetcher::one`'s originals in fetch.rs.

**Why it matters:** FR-010 and SC-001 are exactly the promise that both paths stay identical; two copies of the rule and the string can drift silently and reintroduce the inconsistency the feature removes. The TS 004 review had landed the same fix as "a shared merged rule".

**How it was resolved:** `run/merged_state.rs` now exports `merged_on_upstream(state, repo, upstream_repo)`, `merge_commit_in(repo, merge_commit, tip)` and `merged_not_into(branch)` (field-based so both `PrInfo` and `FetchedPr` callers share them), used by both paths. The pinned-variant note remains fetch's own (the plain path never looks pinned PRs up). Round 2 verified fetch.rs's expansion is byte-identical to the pre-refactor logic.

### FINDING-3 (Important, architecture)
- **File:** crates/debaser/tests/support/mask.rs (`cut_propose_note`), crates/debaser/tests/parity.rs (`expected_v2`)
- **Source:** architecture-agent
- **Round found:** 1
- **Resolution:** fixed (round 1); limitation documented (round 2)

**What was wrong:** the new `propose-note` parity mask cut only the gh-unavailable note form, while its doc comment and tag name read as covering everything spec 010 adds; the per-PR note and the merged-away stderr note would break a future tagged scenario.

**How it was resolved:** the mask now cuts all three spec-010 note lines (prefix+suffix+contains anchored so `--fetch`'s pinned variant and unrelated lines stay), `expected_v2`'s missing-pin condition uses `matches!(sc.strictness(), ...)` instead of raw tag strings, and its doc comment names `propose-note`. Round 2 noted the mask applies to a scenario's every run, including `--fetch` runs whose merged-away note predates spec 010; that limitation is now documented on the mask (expected-v2 pins the unmasked output).

### FINDING-4 (Important, test-quality)
- **File:** crates/debaser/tests/integration/propose_merged.rs
- **Source:** test-quality-agent
- **Round found:** 1 (the compliance pass had flagged it; the agent confirmed it as untested branching code)
- **Resolution:** fixed (round 1): `a_pr_on_another_repository_is_never_looked_up`

**What/Why/How:** the spec's first edge case (a PR on another repository is never looked up, never state-skipped) had no test; a regression there would pass the suite. The new test plants a tempting MERGED answer with a contained merge commit for `other/tool#5` and asserts it is never asked (`gh_calls` names only the upstream PR), never skipped, and produces no note.

### FINDING-5 (Important, test-quality)
- **File:** crates/debaser/tests/integration/propose_merged.rs, crates/debaser/tests/support/world.rs
- **Source:** test-quality-agent
- **Round found:** 1
- **Resolution:** fixed (round 1): `a_gh_that_goes_away_partway_keeps_the_answer_it_gave`

**What/Why/How:** "the PRs answered before gh becomes unavailable keep their answers; only the remaining fall back" (FR-007's edge case, the reason the 15-second budget exists) was only covered by hand-built unit tables; no world gh mode could express it. Adds `GhMode::GoneAfterFirst` (answers the first lookup from the stub files, then fails with the auth message) and an integration test asserting: the answered PR still skips by the merged rule, the tail falls back and takes part, exactly one note with the reason, and `gh_calls` is exactly `[first, second]` (the latch stops the third).

### FINDING-6 (Important, correctness of FR-007; from CodeRabbit's unverified probe)
- **File:** crates/debaser/src/github/gh.rs (`classify`)
- **Source:** coderabbit (unverified finding, confirmed by porting spec 004's reviewed fix)
- **Round found:** 1
- **Resolution:** fixed (round 1); boundary behavior re-verified in round 2

**What was wrong:** the first classify draft matched bare `HTTP 404`/`HTTP 403`/`Resource not accessible` substrings as this-PR failures, so a global `HTTP 403: proxy access denied` classified as `Missing`: every PR retried, one per-PR note instead of the unavailable note, violating FR-007's "a failure that names the PR" split. The TS spec-004 review had already narrowed this to PR-naming errors only; the port had used the pre-review wording.

**How it was resolved:** `names_the_pr` ports 004's final rule: GraphQL's "Could not resolve to a PullRequest"; a line with both "(repository.pullRequest)" and "not found"/"not accessible"; or `HTTP 404` (word-bounded both sides) with the PR's own `/pulls/<n>` URL (boundary-checked against longer numbers). Rate limits and every other message fall through to `Unavailable` with the sanitized reason. The classify table test pins all fourteen rows, including a 404 naming a different PR.

### Fixed in round 1/2 (Minor)
- **S2** (security, reasoning clamped above): folded into FINDING-1.
- **A3** (architecture): `expected_v2` stale comment + tag string outside `scenario.rs`.
- **A4** (architecture): `upstream_pr` evaluated three times; `PatchInput.upstream_pr` derived from the wrong expression. Now bound once.
- **A5** (architecture): the ~125-line plain branch extracted `ask_upstream_prs` with an `Asked::answered`/`not_answered` pair.
- **C1** (correctness): lookup dedup keyed by raw repo string; case-variant spellings of one PR were asked twice. Keyed by lowercase now, matching `source_key` and the memo cache.
- **T7** (test-quality): a contained OPEN PR now asserted skipped in 1.4.
- **T8** (test-quality): both paths' identical merged-away stderr note asserted in 1.3.
- **T9** (test-quality): leftover temp-dir removal in the memo test (`remove_dir_all` first).
- **T10** (test-quality): `report_marks_merged`'s comment now cites the real reader.
- **CR1** (coderabbit, minor): tasks.md T011's multi-filter `cargo test` command split into per-module commands.
- **R2-2** (re-review): `names_the_pr` left word boundary on "http 404" and whole-line needle search.
- **R2-3** (re-review): LRM/RLM (U+200E/F) and ALM (U+061C) added to the bidi filter.
- **R2-1** (re-review): the mask's `--fetch` limitation documented on the mask.

## Remaining Findings (all Minor or Notable; none block)

- **P2** (production-readiness, Minor): the lookup phase prints no progress while it asks `gh` (up to 15 s of silence in the SC-003 worst case). Not fixed: the spec's contract defines the note and nothing else; a progress line is a spec-silent output change with parity-pin cost, better raised for a follow-up if wanted.
- **P3** (production-readiness, Minor): lookups run via `run` (no process group registered for SIGTERM cleanup of an in-flight gh). Not fixed: consistent with every existing gh call (including `status`), and widening it is a behavior change beyond spec 010; machinery (`run_in_group`) is one call away if wanted.
- **T5** (test-quality, Minor): the rate-limit reason is unit-tested but never flows through a full proposal. The composition is shared with the three e2e-tested reasons.
- **T6** (test-quality, Minor): SC-003's wall-clock bound is verified structurally (one timed-out lookup by construction, unit-tested at the `Duration` parameter) but no test measures an elapsed 15 s; such a test would be too slow for the suite.

## Notable Observations

### NOTABLE-1 (captured to brainstorm/idea-inbox.md)
- **File:** crates/debaser/src/run/propose.rs
- **Source:** production-readiness-agent
- **Description:** lookups have a per-call cap but no aggregate budget; a degraded-but-answering GitHub (10-14 s per PR, under the 15 s limit) can hold a plain proposal for N x ~15 s with no deadline. SC-003 covers the unreachable case and SC-004 the healthy one; the degraded middle ground is unbudgeted.

### NOTABLE-2 (captured to brainstorm/idea-inbox.md)
- **File:** crates/debaser/src/github/gh.rs
- **Source:** production-readiness-agent
- **Description:** `lookup_pr` bypasses the `ANSWERS` memo cache. Today nothing in one plain `move --propose` run re-asks (verified: no `pr_info` call sites on the plain path), but the answers the plain path pays for are discarded; a future in-run `pr_info` caller for the same PR would re-ask and quietly break FR-001's "once per PR per run".

### NOTABLE-3 to 5 (accepted as-is; not brainstorming themes)
- **R2-4**: `cut_propose_note` round-trips lines through lossy UTF-8 (unrelated invalid bytes would become U+FFFD; symmetric on both sides, so parity-safe).
- **R2-5**: the world's generated gh scripts interpolate paths unquoted; a world root with spaces would break them (temp roots have none; consistent with the pre-existing stub).
- **R2-6**: `pr_info_with` no longer memoizes a cancelled lookup (the old code cached `None`). Intentional and documented on the function: the only consumer (the fetch pool) is shutting down when that happens, so nothing observable changes; confirmed in round 2.

## Post-Fix Spec Coverage

| Requirement | Implementation | Status |
|-------------|---------------|--------|
| FR-001 lookup every unpinned upstream PR once | propose.rs `ask_upstream_prs` (dedup by `key_of`); tests: twice-spelled, partway, foreign-repo | ✓ |
| FR-002 merged rule, report ignored when answered | merged_state.rs `merged_on_upstream`/`merge_commit_in`; tests: 1.1-1.3, merged-without-commit | ✓ |
| FR-003 containment always skips | `decide_skip` first arm; test: contained-open in 1.4 | ✓ |
| FR-004 pinned PRs never looked up | `upstream_pr` requires `pin.is_none()`; test 1.5 (`gh_calls` empty) | ✓ |
| FR-005 fallback, never fail | `decide_skip` fallback arm; tests 2.1, 2.3, partway | ✓ |
| FR-006 one note, two wordings | `note_for`; wordings pinned by tests and expected-v2 | ✓ |
| FR-007 15 s, PR-naming split, stop asking | `names_the_pr`, `LOOKUP_TIMEOUT`, the `asked` latch; tests: classify table, stall, 2.2, partway | ✓ |
| FR-008 no PR, no call, no note | `upstream_pr` predicate; test 2.4 | ✓ |
| FR-009 others unchanged | `pr_info`/`pr_info_with` contracts kept; order/status/build + full slow tier green | ✓ |
| FR-010 both paths agree | shared rule (`merged_on_upstream` et al.); test 1.2 output equality | ✓ |

No spec requirement was dropped by the fix loop; the spec coverage above was re-read against the code after round 2.

## Test Suite Results

| Round | Command | Result |
|-------|---------|--------|
| Pre-review checkpoint | `cargo test-all` (slow tier, niced) | all binaries green (1568 passed, 0 failed) |
| Fix round 1 | `cargo fmt --check`, `cargo clippy --all-targets`, `cargo test --lib` (631), integration modules (179), `--test parity` (116) | all green |
| Hardening post-round-2 | `cargo fmt --check`, `cargo clippy --all-targets`, `cargo test --lib` (631), propose_merged (12) | all green |

No test failures occurred in any fix round, so no regression findings were raised.
