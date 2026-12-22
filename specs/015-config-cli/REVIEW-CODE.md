# Code Review: Config CLI and harness profiles

**Spec:** specs/015-config-cli/spec.md
**Date:** 2026-12-18
**Reviewer:** Claude (speckit.spex-gates.review-code)

## Compliance Summary

**Overall Score: 97% (63/65)** after the deep review fixes (95%, 62/65, after the Stage 1 fixes; 91%, 59/65, before them)

- Functional Requirements: 24/25 (96%)
- Acceptance Scenarios: 22/23 (96%)
- Edge Cases: 11/11 (100%)
- Success Criteria: 6/6 (100%)

The two remaining items are design questions where the spec and the plan's contract disagree; they are listed under Spec Evolution Candidates and left for the maintainer.

## Detailed Review

### Functional Requirements

| ID | Implementation | Status | Notes |
|----|----------------|--------|-------|
| FR-001 | crates/debaser/src/views/settings.rs `lines`; core/settings.rs `SETTINGS`, `is_set` | Compliant | Every setting with its effective value and a `default`/`set` marker; patch entries are not shown. Also shows an `upstream` row (read-only context, as contracts/cli.md draws it). |
| FR-002 | cli/commands/config.rs `show`; settings.rs `prefix_exists` | Compliant (fixed) | Unknown prefix refused with known prefixes and key paths. `debaser config harness.command` without an agent printed nothing; it now prints a `none` row (85ae15d). |
| FR-003 | views/settings.rs harness block; settings.rs `value` | Compliant | Command expanded from the kind; every task with its own entry listed with its effective call. |
| FR-004 | settings.rs `SETTINGS` keys | Compliant | Keys equal the `patches.json` paths; no aliases. |
| FR-005 | config.rs `set`, `parse_value`; core/shellwords.rs `split` | Compliant | Shell split with both quote kinds, unterminated quote and empty line refused; validation before write; old and new value printed. |
| FR-006 | config.rs `unset`; settings.rs `unset`/`remove` | Compliant | Never-set value reported as already the default, exit 0; clearing the kind with a command left warns about `plain`. |
| FR-007 | config.rs `known_setting`; settings.rs `owner` | Compliant (fixed) | Unknown and command-owned keys refused with known keys or the owner. `branch` warned on `set` only; `unset branch` also changes the integration branch and now warns too (85ae15d). |
| FR-008 | config.rs `set`/`unset` `lock::acquire` | Compliant | Integration-tested with a held lock. |
| FR-009 | patchlist.rs `harness_command`; profiles.rs `is_known` | Compliant | |
| FR-010 | harness/select.rs `configured` | Compliant | Kind alone expands to `profiles::builtin`. |
| FR-011 | select.rs `configured` | Compliant | Command wins, kind keeps the adapter. |
| FR-012 | patchlist.rs `harness_command` (`kind plain` without command); select.rs | Compliant | |
| FR-013 | settings.rs `profile`; config.rs kind-change warning | Compliant | |
| FR-014 | harness/profiles.rs `builtin` | Compliant | Exact argv per agent, unit-tested; per-kind adapters untouched. |
| FR-015 | patchlist.rs task validation; select.rs task arm | Compliant | Same rules for task entries. |
| FR-016 | core/duration.rs `parse`/`render`; config.rs `parse_value` | Compliant (fixed) | `s`/`m`/`h`, combined, bare number as seconds, default 15m. The command-line path accepted `+5` (Rust's `u64::from_str` takes a leading `+`) for timeout and attempts although `duration::parse` refuses it; now digits only (85ae15d). |
| FR-017 | patchlist.rs `harness` | Compliant | `harness.timeout_seconds is now harness.timeout`. |
| FR-018 | patchlist.rs task-key check; select.rs | Compliant | |
| FR-019 | config.rs `profile_list` | Compliant | |
| FR-020 | config.rs `set` PATH warning | Compliant | |
| FR-021 | config.rs `settings_json` | Deviation (minor) | `base_recipe` and `tree` report `null` although the spec's settings table gives them effective defaults (`auto`, `../<checkout>-debaser`) and FR-021 reserves `null` for "no effective value". contracts/json.md and a unit test pin `null` on purpose, so this is a spec/contract conflict, not a slip. |
| FR-022 | schemas/patches-2.json; docs/harness.md; guide pages | Compliant | |
| FR-023 | views/settings.rs `row`; config.rs `warning_line` | Compliant | |
| FR-024 | settings.rs `set`/`unset` | Compliant (fixed) | `unset publish.branch` dropped an explicit `publish.remote`; now refused until the remote is unset (3ed8f26). |
| FR-025 | settings.rs `check`, `prune_task`, `prune_harness` | Compliant | |

### Acceptance Scenarios

US1.1 to US1.5, US2.1 to US2.5, US3.1, US3.2, US3.4 to US3.9, US4.1 to US4.3 and US5.1 are covered by crates/debaser/tests/integration/config.rs and harness.rs plus unit tests in settings.rs, duration.rs, profiles.rs and select.rs. Status: Compliant.

US3.3 (Deviation, minor): `config unset branch` restores `debaser` and prints `(default)`, but the display then marks `branch` as `set`, because `branch` is always serialized and provenance is presence-based. The contract's display shows `branch debaser set` for a fresh list, so the marker is deliberate for the bootstrap value; the unset message and the display disagree.

### Edge Cases

Compliant: per-task kind without command, per-task `plain` without command, command without `{prompt_file}`, bad durations, clearing a never-set value, clearing the command while `plain`, newer format version, `branch` warning, task-level limits refused, unterminated quote or empty argv.

Fixed in the deep review: "Unsetting the last value of a group removes the group". `config unset publish.branch` while `publish.remote` was set removed the whole publish target, dropping `publish.remote` too (FR-024). It is now refused with "unset publish.remote first"; once the remote is gone, unsetting the branch removes the group.

### Extra Features (Not in Spec)

- `upstream` row in the display: read-only context, drawn in contracts/cli.md. Keep.
- `HarnessTasks::is_empty`, `configured_command`: helpers. Keep.

### Spec-Declared Constants

Spec has no `## Constants` section; check skipped.

## Recommendations

### Spec Evolution Candidates
- [ ] FR-021: decide whether `base_recipe`/`tree` report `null` (contract) or their effective defaults (spec table).
- [ ] US3.3: decide whether `branch` at `debaser` reads `default` or `set`.

### Optional Improvements
- Contract exit codes say 2 for usage errors (unknown key, bad value); the command exits 1. Not a spec requirement.
- The not-on-PATH warning names the kind even when a custom command replaces its executable.

## Conclusion

Stage 1 found three clear-cut deviations (FR-002, FR-007, FR-016) and fixed them in 85ae15d with regression tests. Compliance reached the 95% threshold, so the deep review ran; its fix rounds also closed the publish-group deviation. The remaining two items are design questions for the maintainer. Deep review findings in detail: [review-findings.md](review-findings.md).

## Deep Review Report

**Gate: PASS** (after fix round 1 and a narrowed round 2; no Critical or Important findings remain)

| Agent | Found | Fixed | Remaining | Status |
|-------|-------|-------|-----------|--------|
| Correctness | 6 | 6 | 0 | completed |
| Architecture & Idioms | 13 | 7 (2 partly) | 6 Minor, 2 Notable | completed |
| Security | 3 | 2 | 1 Notable | completed |
| Production Readiness | 5 | 4 | 1 Notable | completed |
| Test Quality | 8 | 5 | 3 Minor | completed |
| Goal Alignment | - | - | - | skipped (no PR found) |
| CodeRabbit (external) | 2 (+3 unverified, refuted) | 2 | 0 | completed (rerun without the removed `--files` flag) |
| Copilot (external) | - | - | - | skipped (disabled in config) |
| Codex (external) | 12 | 11 | 1 Notable | completed |
| Re-review (round 2) | 2 | 1 | 1 Minor, 1 Notable (hint added) | completed |
| Test Suite (regression) | 0 | - | 0 | passed in every round |
| **Total** | **51 raw / 47 merged** | **29 merged** | **10 Minor, 6 Notable** | |

MVP: Architecture & Idioms (13 findings); Codex found the only P1 (branch change under a stopped run).

Key fixes applied:

1. `branch` no longer changes while a run is stopped (Codex).
2. Publish targets checked after a write by the preflight's remote-aware rule instead of by name; `set branch` onto a publish branch refused; `unset publish.branch` keeps an explicit remote (Correctness, Codex, Stage 1).
3. A task leaf shows its own value and source; an absent task answers `(none)` (Codex, CodeRabbit, Correctness).
4. Shell splitting keeps backslashes inside double quotes as a shell does; quoted empty arguments after the program survive, in `config set` and the loader alike; displayed commands quote brace, `=` and `!` arguments safely (Codex, Correctness, Security).
5. Non-object `harness` refused; timeouts and attempts capped at u32 instead of saturating into "no limit" or wrapping to 0 attempts; `Timeout::Seconds` is now a whole `u64` and the schema has `minItems` on commands and `minimum: 1` on seconds again (Codex, Production, Architecture).
6. Control characters from the patch list stripped before they reach the terminal (Security).
7. Tests for the PATH warning and availability list with an isolated PATH, set/default markers on the command row, untouched keys around a write, and every new refusal (Test Quality, CodeRabbit).

Remaining (Minor and Notable, details in review-findings.md): formatting helpers and key re-parsing in the command module, the `origin` default and kind resolution still written twice, a few spec-stated behaviors without a dedicated assertion, and six Notables captured to brainstorm/idea-inbox.md (enum-keyed registry, typed validator, built-in agents reading project-level agent configuration, timeout hints naming `config set`, save rewriting `$schema`, publish targets on another remote needing a placeholder).

Post-fix spec coverage: 25/25 FRs still implemented (no requirement code removed).

## Decisions after review (2026-12-19)

- `config --json` shows the effective defaults for `base_recipe` (`"auto"`) and `tree` (the build directory beside the checkout), as the display does, instead of `null`.
- `branch` reads `default` when it equals `debaser`: the file always holds it, so presence cannot tell. Every other key stays presence-based.
- Exit codes: refusals exit 1, as every other debaser command does for usage and precondition errors; exit 2 stays reserved for a stop at a merge conflict. The CLI contract was corrected to say so.
- The built-in agents reading configuration from the build directory is left for a follow-up (idea inbox).
