# Code Review: Clearer harness failure stops

**Spec:** specs/007-clear-harness-stops/spec.md
**Date:** 2026-12-05
**Reviewer:** Claude (speckit.spex-gates.review-code)

## Compliance Summary

**Overall Score: 100%** (27 of 27)

- Functional requirements: 13/13
- Edge cases: 9/9
- Success criteria: 5/5

Verified on macOS and in a `rust:1.93` Linux container: `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` (parity 116/116, integration 299, lib 526), `cargo xtask inventory check`, `cargo xtask lint`.

## Functional Requirements

| FR | Implementation | Evidence | Status |
|---|---|---|---|
| FR-001 cause once, last line in full | `run/harness_common.rs::harness_cause`, `harness/failure.rs::with_full_quote` | `failure::tests::a_cut_quote_is_read_whole_from_the_log`, `stop_view::tests::a_long_quote_is_printed_whole_on_one_line` | Compliant |
| FR-002 recognize login, command not found, timeout; same patterns for every kind | `harness/failure.rs::classify`, `from_reason` | `failure::tests::*` (6 tests) | Compliant |
| FR-003 fix commands, `<cmd> auth status` for claude, end with continue | `harness/failure.rs::fix_commands` | `stop_layout::a_harness_that_is_not_logged_in_names_the_login_fix_once` | Compliant |
| FR-004 unrecognized: ready-to-run harness command | `stop.rs::run_it`/`run_it_in`, sites pass it to `harness_cause` | `stop_layout::an_unrecognized_failure_shows_the_harness_command_to_run_by_hand` | Compliant (a rebase runs it in its worktree, where the harness ran) |
| FR-005 by-hand route and undo | every site sets `by_hand`; `StopView::new` sets undo | unit and integration tests per site | Compliant |
| FR-006 cause once; card shows short status | `StopView` fields; `live/render.rs::card` (`tried`, `repeats_stop`) | `render::tests::a_try_that_failed_as_the_cause_says_shows_its_short_name`, `the_failed_item_does_not_repeat_the_stop` | Compliant |
| FR-007 no breaks in paths or commands | `plain_lines` one line per row; `stop_card_lines` draws unbroken; `wrap_prose` | `render::tests::commands_and_paths_are_never_broken_in_the_card` (60/100/200), parity `live-stop-narrow` | Compliant |
| FR-008 handoffs folder with count | `stop.rs::add_places` | `stop_view::tests::handoffs_are_one_folder_line_with_a_count`, `expected-v2/harness-fails-to-start/3.stdout` | Compliant |
| FR-009 aligned details | `StopView::rows` (label column) | `the_details_line_up_by_display_width`, `stop_layout` `assert_aligned` | Compliant |
| FR-010 plain and card same order | both render `StopView::rows` | `render::tests::the_card_shows_the_stop_as_plain_output_does` | Compliant |
| FR-011 every stop | mergeloop, verifyloop (step, upstream), accept (3), harness_merge, harness_fix (2), harness_resume (2), rebase_phase (2), resume | 35 re-recorded parity scenarios | Compliant |
| FR-012 JSON, exit codes, report, handoffs unchanged | `stop()` keeps `report_reason`; `Strictness::StopLayout` | parity check against 0.1.2 with the stop cut, 35/35; report pins in unit tests | Compliant |
| FR-013 re-recorded and noted | `expected-v2/`, `parity-notes.md` "007", `contracts/parity.md` | parity 116/116 | Compliant |

## Edge Cases

Prints nothing, long last line, several matches (order), wrapper command, `plain` kind login, not executable (unchanged; `harness-not-executable` matches 0.1.2 outside the stop block), rejected results (cause is the rejection reason), Unicode and wide characters: all covered by unit or integration tests. Compliant.

## Extra Behavior (Not in Spec), Recorded in the Contract

- A command wider than 48 columns sets no explanation column (keeps long ready-to-run commands from pushing every explanation right).
- Prose in the card never breaks inside a word or in its leading indentation; a long word runs on for the terminal to soft-wrap.
- `rejected` short name for a rejected try the cause quotes; `Worktree` and `Checks` detail labels; a rebase problem's lines joined into one.
- `compare = "none"` allowed with `stop-layout` for a scenario added after the port (no 0.1.x binary left to record it).

Assessment: helpful clarifications of the contract, each documented in `contracts/stop-layout.md`, `contracts/parity.md` of spec 006, or `data-model.md`.

## Deviations from the Plan (not the spec)

- `HarnessFailure` is a struct with a `FailureKind` enum, plus `from_reason` to classify recorded try reasons (needed for rebases, which keep only the reason).
- `stop()` does not append `debaser continue`; each site builds its own blocks. `StopView` gained `alternatives` and `tried`. `data-model.md` updated.
- The contract's command gap is four spaces and the label column fixed by `Harness log` (the contract's examples, which the text contradicted); the text is corrected.
- The `continue` and rebase "still has unmerged files" outputs became stops (`debaser stopped: …`); the parity cut knows 0.1.2's form.

## Conclusion

100% compliant with the live spec. Ready for deep review and verification.
