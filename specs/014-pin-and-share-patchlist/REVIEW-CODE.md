# Code Review: Pin the upstream, and share a patch list to rebuild from

**Spec:** specs/014-pin-and-share-patchlist/spec.md (with contracts/cli.md, contracts/shared-json.md and data-model.md)
**Date:** 2026-12-17
**Reviewer:** Claude (speckit.spex-gates.review-code)

## Compliance Summary

**Overall Score: 97%** at the first pass (35 of 36 checks; FR-015 partial), 97% after the fix loop (the FR-015 gap is a spec question, see below)

- Functional Requirements: 24/25 (FR-001 to FR-023 with FR-004a and FR-016a; FR-015 partial)
- Edge Cases: 10/10
- Success Criteria: 6/6 (SC-003 and SC-004 by the end-to-end share test)

## Detailed Review

### Functional Requirements

| ID | Implementation | Status | Notes |
|----|----------------|--------|-------|
| FR-001 | core/patchlist.rs `UpstreamPin`, `skip_serializing_if`; runstate, manifest, report add fields only when pinned | Compliant | unpinned bytes kept (unit tests) |
| FR-002 | cli/commands/pin.rs `resolve` | Compliant | fixed in review: a local full commit on an untagged upstream branch is accepted; a refused pin keeps the pin in force; the id must be a commit object |
| FR-003 | pin.rs `--clear` | Compliant | |
| FR-004 | rebase/cut.rs `cut_point`, rebase/rebase.rs `Env::cut`, `start_rebase`, rebase/select.rs `on_upstream` | Compliant | fixed in review: `finish` no longer takes an aborted rebase on a newer upstream as rebased |
| FR-004a | run/fetch.rs, run/rebase_phase.rs `warn_newer_own`, run/base.rs `newer_than_pin` | Compliant | |
| FR-005 | run/base.rs `fetch_base_in`, `cannot_provide` | Compliant | fixed in review: the pin's tag is tried before stopping |
| FR-006 | run/base.rs moved-tag warning | Compliant | fixed in review: checked even when the tracked branch fetch fails |
| FR-007 | cli/commands/status.rs, views/status.rs `PinView`, report/manifest.rs, report/report.rs, publish/message.rs | Compliant | `status --json` `pin` also carries `newerCommits` and `onBranch`, as data-model.md documents |
| FR-008 | run/propose.rs (`known_base`, `fetch_base`), status.rs `merged_after_pin`, fetch.rs | Compliant | fixed in review: a build on a newer base no longer tells `move --propose` what the pin contains |
| FR-009 | cli/commands/export.rs | Compliant | |
| FR-010 | share/format.rs `SharedList`, schemas/shared-1.json | Compliant | |
| FR-011 | share/export.rs `export`, `local_recipe` | Compliant | |
| FR-012 | export.rs own branch to `ForkBranch` of the fork | Compliant | |
| FR-013 | share/urls.rs `upstream_url`, `public_fork` | Compliant | |
| FR-014 | format.rs (no such fields, `deny_unknown_fields`) | Compliant | a credential typed into a recipe command travels verbatim (see ambiguous findings) |
| FR-015 | export.rs own-branch checks | Partial | "a patch pin on a commit that exists only locally MUST stop the export" is checked for own branches only; PR and fork-branch pins are not checked |
| FR-016 | share/format.rs `parse`, `check`; import.rs `read_file` | Compliant | fixed in review: the resulting patch list passes the patch list's own validation before anything changes |
| FR-016a | import.rs `read_file` | Compliant | |
| FR-017 | import.rs `target` | Compliant | fixed in review: an existing `--into` directory is never emptied when the clone fails |
| FR-018 | share/urls.rs `remote_for` | Compliant | |
| FR-019 | import.rs `refusals` | Compliant | fixed in review: an existing local recipe or prompt file is refused too, and nothing is half-written |
| FR-020 | import.rs `patch_list`, `write_list` | Compliant | fixed in review: prompt files can no longer overwrite the list, the recipe or trust.json |
| FR-021 | import.rs `commands`, ask/mod.rs `ImportCommands` | Compliant | fixed in review: inline prompts and prompt file text are listed, arguments escaped and quoted |
| FR-022 | import.rs `next_commands` | Compliant | fixed in review: `--dir` travels with the next commands; the clone never asks for credentials |
| FR-023 | import writes an ordinary list, no import state | Compliant | |

### Acceptance Scenarios

US1 (6), US2 (7) and US3 (8) are covered by crates/debaser/tests/integration/pin.rs and share.rs. The review strengthened US1-3 (no drift since the build), the `move --propose` half of the pin edge case, and added tests for refused prompt paths, symlinked prompts, local-path forks, refused replacement pins, untagged release-branch commits, an existing `--into` directory and `--dir`.

### Edge Cases

All ten edge cases are implemented: moved tag, unknown ref, pin off the tracked branch, pin and `move --propose`, unreachable fork on import, existing integration branch, newer file version, unknown fields, different upstream, project recipe needing `debaser trust`.

### Extra Features (Not in Spec)

- `status --json` `upstream.pin.newerCommits` and `onBranch`, and `patches[].mergedAfterPin`: documented in data-model.md; helpful.
- `import` refuses an existing local recipe override or prompt file (added in review, in the spirit of FR-019 and SC-005).

### Spec-Declared Constants

The spec has no `## Constants` section; the check does not apply.

## Conclusion

The implementation matched the spec at 97% on the first pass; the one gap is FR-015's rule for PR and fork-branch patch pins, which needs a decision (narrow the spec to own branches, or check those pins against the fetched patch refs). The deep review found one Critical issue (a shared file could overwrite debaser's own state through a prompt file name) and a set of Important ones on import safety, pin resolution and test strength. All Critical and Important findings are fixed in three commits. Details: [review-findings.md](review-findings.md).

## Deep Review Report

**Gate: PASS** (after fix round 3; no Critical or Important findings remain)

| Agent | Found | Fixed | Remaining | Status |
|-------|-------|-------|-----------|--------|
| Correctness | 11 | 8 | 1 Minor, 2 Notable | completed |
| Architecture & Idioms | 8 | 2 | 4 Minor, 2 Notable | completed |
| Security | 4 | 3 | 1 Notable | completed |
| Production Readiness | 7 | 4 | 2 Minor, 1 Notable | completed |
| Test Quality | 9 | 5 | 3 Minor, 1 Notable | completed |
| Goal Alignment | - | - | - | skipped (no PR; the branch lands locally) |
| Re-review agents (rounds 2, 3) | 11 | 8 | 3 Minor | completed |
| CodeRabbit (external) | 5 confirmed + 12 unverified checked | 4 | 1 Minor (credentials in recipe text) | completed (round 1 rerun with `--committed --base main`; round 2 `--base-commit`) |
| Codex (external) | 30 over 3 rounds | 25 | 5 Minor | completed |
| Copilot (external) | - | - | - | skipped (disabled in config) |
| Test Suite (regression) | 0 | - | 0 | passed in every round |

Counts per source include duplicates; after deduplication: 66 findings (1 Critical, 27 Important, 30 Minor, 8 Notable), 43 fixed, 15 Minor and 8 Notable left.

MVP: Correctness (11 findings in round 1); the most consequential: Security (the Critical prompt-path overwrite of debaser's own state).

Key fixes applied:
1. Prompt files from a shared recipe can never name debaser's own files or go through a symbolic link, on import and export (Critical, security, correctness, Codex, CodeRabbit).
2. The import confirmation lists inline prompts and prompt file text and shows acceptance arguments escaped and quoted (Important, security, Codex).
3. An imported list passes the patch list's own validation before anything changes; export never writes a file import refuses (Important, architecture, correctness, Codex).
4. Import writes the patch list last, removes what it wrote on failure, refuses an existing recipe or prompt file, never empties a directory it did not clone into, and clones without credential prompts (Important, several sources).
5. Import honours `--dir` and `DEBASER_DIR`, checks and locks that directory, and names it in the next commands (Important, CodeRabbit, Codex).
6. `debaser pin` keeps the pin in force on a refusal, records only commit objects, accepts untagged upstream release-branch commits, and lets no deleted branch or tag vouch (Important, correctness, Codex).
7. Under a pin, an aborted rebase on a newer upstream is no rebase, the pin's tag is tried when the commit fetch is refused, and `move --propose` trusts only builds on bases the pin contains (Important, correctness, Codex).
8. Tests that could not fail now can: the propose half of the pin edge case (checked by removing the fix), status without drift, local-path forks, refused prompt paths, refused pins (Important, test quality, re-reviews).

Remaining (Minor): space-joined recipe step arguments in the confirmation; helper and JSON-shape duplication; an extra fetch and process here and there; a few untested paths (tag fallback, aborted rebase under a pin, clone failure into an existing `--into`). Ambiguous, for a human decision: FR-015 for PR and fork-branch patch pins; credentials typed into recipe commands travel with the inlined recipe (FR-011 against FR-014); a private fork passes export because it is checked through the authenticated push URL. Notable observations are in review-findings.md.

Post-fix spec coverage: 25/25 requirements still implemented ✓ (FR-015 partial as before)

Test results: fast `cargo test` baseline passed (783 unit tests); after each fix round the fast tier and the touched integration modules passed: pin (22), share (21), rebase (49), propose_merged (12), status (13), recipes (14); `cargo clippy --all-targets` and `cargo fmt --check` clean. The full slow tier (`cargo test-all`) was not run in this stage.
