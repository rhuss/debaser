# Implementation Runbook: Port debaser to Rust

How to work through [tasks.md](./tasks.md) in separate implementation runs, each started with a fresh context. A run covers a contiguous task range, ends at a hard checkpoint, and leaves everything the next run needs in the repository: ticked tasks, a commit, and notes in `parity-notes.md`. Nothing depends on chat history.

## Before run 1

1. The findings C1 to C6 of `/speckit-analyze` (2026-12-01) are resolved in the spec, plan, contracts and tasks. C7 to C12 are low and stay open as notes.
2. Check the toolchain: `rustc --version` must print 1.93.x, `bun --version` 1.4.4, and `git --version` 2.38 or newer.
3. The working tree must be clean on `006-rust-port`.

## How every run works

**Start:** in the Claude Code session for this worktree, clear the context and start the run:

```text
/clear
/speckit-implement <range from the table> -- <scope note from the table>
```

The argument is passed to the implement command as user input. Each run's row below gives the exact text.

**During the run:**

- Read before coding:
  - `spec.md`, `plan.md` and `research.md`
  - `data-model.md` and the contracts the tasks name
  - in `tasks.md`: "Porting rules", "Global Constraints" and "Interfaces"
- Work only on the run's task range, in ID order. `[P]` tasks may go to subagents.
- Tick each task (`- [x]`) as soon as it is done.
- Record anything the next run must know in `specs/006-rust-port/parity-notes.md`, under a heading `## Run <n>`:
  - genuine 0.1.2 bugs that were ported as they are
  - surprises in the TypeScript code
  - deviations from a task's wording, with the reason

**End:**

1. Run the exit check from the table. It must pass. If it doesn't, the run is not finished.
2. Commit with `feat(rust): run <n> <title> (T<from>-T<to>)`, ending with the `Assisted-By: 🤖 Claude Code` line. Don't push.
3. The implement hooks run automatically:
   - `review-code` checks spec compliance. Until the last run it reports requirements whose tasks come later. Only findings inside the run's range are actionable.
   - `deep-review` (optional) is worth running after runs 8, 10, 11, 13 and 17.

**If the context gets tight mid-run:**

1. Finish the current task and tick it.
2. Commit with `wip(rust): run <n> stopped after T<id>`.
3. Note in `parity-notes.md` where it stopped.
4. Start a new context with the same run, beginning at the first unticked task.

## Runs

The task ranges refer to tasks.md as of commit `b3a9f1c` (133 tasks). If tasks.md is renumbered, update this table first.

| Run | Tasks | Title | Exit check |
|---|---|---|---|
| 1 | T001 to T012 | Workspace, TypeScript test hooks, corpora, inventory | `cargo build`; `bun test` and `bun run typecheck` green; `cargo xtask inventory check --allow-pending` passes; `cargo xtask size-check target/debug/debaser` runs; CI shows Bun and Rust jobs |
| 2 | T013 to T024 | Rust core: errors, clock, JSON, paths, text, processes, signals, git, gh, lock | `cargo test -p debaser --lib` and `cargo test --test signals` green; `cargo clippy --workspace --all-targets -- -D warnings` clean |
| 3 | T025 to T034 | State v2, recipe types, events and output, questions, plugins, glob | `cargo test -p debaser --lib` green, including the glob corpus test and the ported plugin and timings tests |
| 4 | T035 to T041 | Recipe validation and resolution, built-in recipes, trust, CLI entry, order and tree, lint | `target/debug/debaser --help` and `--version` work; recipe validation tests (one per error row) green; `cargo xtask lint` passes |
| 5 | T042 to T046 | Parity harness and self-check | `bun run build`, then `DEBASER_PARITY_ALL=1 DEBASER_PARITY_REFERENCE=dist/debaser` self-check passes twice in a row; CI compare step green with an empty `enabled.txt` |
| 6 | T047 to T059 | US1 scenarios; list, add, remove, move, trust, status | all scenarios recorded with `cargo xtask parity record`; ids of `cli-*`, `patches-*`, `status-*` and the non-build `precondition-*` scenarios added to `enabled.txt` and passing in compare mode |
| 7 | T060 to T066 | Build engine core: run plumbing, fetch, merge, steps, harness, verify loop, acceptance | unit tests of the ported modules green; `cargo build` clean |
| 8 | T067 to T073 | Manifest, reports, handoffs, stops, rollback, rebase, build commands | ids of `build-*`, `stop-*`, `harness-*`, `rebase-*` and the remaining `precondition-*` scenarios added to `enabled.txt` and passing in compare mode |
| 9 | T074 to T078 | Integration test ports, full US1 parity (**MVP**) | `cargo test --workspace` green; every US1 scenario in `enabled.txt` passes on macOS (and on Linux in CI) |
| 10 | T079 to T086 | Live view part 1: terminal scenarios, cadence and signal tests, term, width, render, state, screen | ported render (28), screen (25), state (20) and term tests green; width corpus test green; live scenarios recorded |
| 11 | T087 to T092 | Live view part 2: drawing thread, live, task view, wiring, live questions | all `live-*` scenarios in `enabled.txt` pass; `live_cadence` and `signals` tests green |
| 12 | T093 to T101 | US3: parallel fetch, batched git queries | `fetch_timing` (under 3 s), `git_process_count` (at most half of 0.1.2), `fetch_failures`, `fetch_stress`, `live_parallel_fetch` green; full parity suite still green |
| 13 | T102 to T106 | US4: upgrade break | `cargo test --test upgrade` green; README section and `docs/release-notes/0.2.0.md` draft present |
| 14 | T107 to T117 | US6: recipe schema, `recipe schema`, `recipe` output, guide pages | `cargo test --test recipe_schema` green; `cargo xtask schema --check` and `cargo xtask schema check-guide` pass; `recipe-*` scenarios pass against `expected-v2/` |
| 15 | T118 to T124 | US5: release pipeline | `cargo test --test smoke` green; `cargo test -p xtask` green (release helpers); release dry run (quickstart step 9) passes with per-target build times recorded in `docs/release.md` |
| 16 | T125 to T130 | Polish: startup measurement, behavior contract, inventory, remaining tests, guide build pages, guide citations | `cargo xtask inventory check` (without `--allow-pending`) passes; `uv run tools/guide/drift.py --check` in `docs/guide` reports no drift; `measurements.md` written |
| 17 | T131 to T133 | Final recording, TypeScript removal, full validation | `DEBASER_PARITY_ALL=1` equals the default run before removal; after removal `cargo test --workspace` and the parity suite in check mode are green; every quickstart step passes on macOS and Linux |

Run 16 holds T130 (968 guide citations), which may need a run of its own. If run 16 gets tight, stop after T129 and start run 16b for T130.

## Kickoff texts

Copy the line for the run after `/clear`.

```text
Run 1:  /speckit-implement T001-T012 -- Run 1 of specs/006-rust-port/implementation-runbook.md. Only T001 to T012. TypeScript changes are limited to the test hooks of T007 and T008.
Run 2:  /speckit-implement T013-T024 -- Run 2 of the runbook. Only T013 to T024. Follow the Interfaces table exactly.
Run 3:  /speckit-implement T025-T034 -- Run 3 of the runbook. Only T025 to T034.
Run 4:  /speckit-implement T035-T041 -- Run 4 of the runbook. Only T035 to T041. Usage text must match src/cli/usage.ts byte for byte plus the recipe schema line.
Run 5:  /speckit-implement T042-T046 -- Run 5 of the runbook. Only T042 to T046. The self-check must be stable before anything else.
Run 6:  /speckit-implement T047-T059 -- Run 6 of the runbook. Only T047 to T059. Record expected results from the TypeScript binary; enable only the scenarios whose commands exist.
Run 7:  /speckit-implement T060-T066 -- Run 7 of the runbook. Only T060 to T066. Fetch concurrency stays 1 (T100 adds the pool).
Run 8:  /speckit-implement T067-T073 -- Run 8 of the runbook. Only T067 to T073. Plain output only; the live branch of start_view stays stubbed.
Run 9:  /speckit-implement T074-T078 -- Run 9 of the runbook. Only T074 to T078. This is the MVP checkpoint.
Run 10: /speckit-implement T079-T086 -- Run 10 of the runbook. Only T079 to T086.
Run 11: /speckit-implement T087-T092 -- Run 11 of the runbook. Only T087 to T092.
Run 12: /speckit-implement T093-T101 -- Run 12 of the runbook. Only T093 to T101. Parity runs keep DEBASER_TEST_FETCH_JOBS=1.
Run 13: /speckit-implement T102-T106 -- Run 13 of the runbook. Only T102 to T106.
Run 14: /speckit-implement T107-T117 -- Run 14 of the runbook. Only T107 to T117.
Run 15: /speckit-implement T118-T124 -- Run 15 of the runbook. Only T118 to T124. Do not push tags; the dry run uses workflow_dispatch.
Run 16: /speckit-implement T125-T130 -- Run 16 of the runbook. Only T125 to T130.
Run 17: /speckit-implement T131-T133 -- Run 17 of the runbook. Only T131 to T133. T132 removes TypeScript; confirm with me before deleting.
```

## Reordering options

- **Runs 13 (US4) and 14 (US6)** depend only on the foundation (runs 1 to 5), so they can run right after run 5. The only exceptions are T109 and T112 in run 14, which need T073 (run 8). Moving them earlier gives the recipe and upgrade decisions an earlier test against real code.
- **Run 15 (US5)**: T119 and T120 (release helpers) can run any time after run 1. The rest needs a working binary (run 9).
- Don't reorder runs 1 to 5 or runs 6 to 11. Each depends on the one before.

## Things that need the TypeScript binary

These must happen before run 17 removes it:

- the corpora (T009)
- inventory init (T010)
- the self-check (T046)
- the 0.1.2 process counts (T094)
- the 0.1.x fixture (T102)
- the final recording (T131)
- all compare-mode runs

`bun run build` produces it at `dist/debaser`.

## Progress log

| Run | Date | Commit | Notes |
|---|---|---|---|
| 1 | 2026-12-01 | `feat(rust): run 1` | exit check green locally; CI jobs not yet seen (branch not pushed); see parity-notes.md Run 1 |
| 2 | 2026-12-01 | `feat(rust): run 2` | exit check green locally (53 lib tests, 5 signal tests, clippy clean); see parity-notes.md Run 2 |
| 3 | 2026-12-01 | `feat(rust): run 3` | exit check green locally (135 lib tests incl. glob corpus, timings, harness and parser ports; clippy clean with and without `schema`); see parity-notes.md Run 3 |
| 4 | 2026-12-02 | `feat(rust): run 4` | exit check green locally (226 lib tests with `schema`, 222 without, recipe validation one test per error row, `--help`/`--version`, `cargo xtask lint`); clippy clean with and without `schema`; see parity-notes.md Run 4 |
| 5 | 2026-12-03 | `feat(rust): run 5` | exit check green locally: `selfcheck` TypeScript against TypeScript passed five runs in a row and in check mode against its recording; CI compare step passes locally with an empty `enabled.txt` (not yet seen in CI, branch not pushed); 36 support tests green on macOS and in a Linux container; see parity-notes.md Run 5 |
| 6 | 2026-12-03 | `feat(rust): run 6` | 91 scenarios recorded (47 US1 command scenarios plus 43 build, stop, harness and rebase ones, and the self-check); 40 in `enabled.txt` pass compare mode twice and check mode on macOS; 6 `status-*`/`patches-*`/`precondition-*` scenarios that need `build` and `trust-no` (terminal error card) stay disabled until runs 8 and 11; see parity-notes.md Run 6 |
| 7 | 2026-12-03 | `feat(rust): run 7` | exit check green locally: 318 lib tests (322 with `schema`), `cargo build` and clippy clean with and without `schema`, lint and inventory pass, the 40 enabled parity scenarios still pass; `stop`/`end` (T070) and the manifest (T067) pulled forward, `write_report` (T068) only makes the report directory; see parity-notes.md Run 7 |
| 8 | 2026-12-04 | `feat(rust): run 8` | exit check green locally: `cargo build`, fmt and clippy clean, 329 lib tests, lint and inventory pass; 87 scenarios in `enabled.txt` (47 new: all `build-*`, `stop-*`, `harness-*`, the remaining `precondition-*`, `status-stopped`, `status-locked`, `patches-while-stopped`, every `rebase-*` but `rebase-push-yes` and `rebase-push-no`, which run on a terminal and need the live view, T090) pass in compare mode and in check mode on macOS; see parity-notes.md Run 8 |
| 9 | 2026-12-04 | `feat(rust): run 9` | exit check green locally: `cargo build`, fmt and clippy clean; `cargo test --workspace` green, run as its targets in sequence because the whole takes about 10 minutes here (337 lib, 27 xtask, 7 signals, 257 integration plus 1 ignored, 90 parity in check mode); 248 inventory rows filled (241 carried, 4 dropped, 3 pending for runs 11 and 14); 90 scenarios in `enabled.txt` (every US1 id but `rebase-push-yes`, `rebase-push-no` and `trust-no`, which need the live view, T090) pass in compare mode on macOS, including the new `build-json-stopped`, `build-json-retired` and `rebase-json` (review finding 8); Linux not verified (branch not pushed); see parity-notes.md Run 9 |
| 10 | 2026-12-04 | `feat(rust): run 10` | exit check green locally: `cargo build`, fmt and clippy clean (with and without `schema`), lint and inventory pass; `cargo test --workspace` green (415 lib incl. render 28, screen 25, state 20, term and the width corpus, plus byte-for-byte golden checks of render (1048 cases) and screen (160 runs) against 0.1.x; 258 integration; 90 parity in check mode; signals 48 and live_cadence 36, with 7 live-view tests ignored until run 11); 14 `live-*` scenarios recorded from `dist/debaser` and stable TypeScript against TypeScript, not yet enabled; Linux not verified; see parity-notes.md Run 10 |
| 11 | 2026-12-04 | `feat(rust): run 11` | exit check green locally: every `live-*` scenario is in `enabled.txt` (now all 108 scenario files) and passes; the 18 new ids pass in compare mode against `dist/debaser`, all 108 in check mode on macOS; `live_cadence` (38) and `signals` (53) green with the run 10 live tests un-ignored; 444 lib, 267 integration (1 ignored), 27 xtask; fmt, clippy (with and without `schema`), lint and inventory pass (444 carried, 87 pending: release scripts, smoke, `recipe`, 12 sink-only live tests for run 16); `rebase-push-yes`/`-no` re-recorded with `answer_after`; Linux not verified; see parity-notes.md Run 11. Deep review of runs 9 to 11 (base `40aa00b`): gate PASS after 2 fix rounds, 26 of 32 findings fixed, new scenario `live-usage-error` (109 in `enabled.txt`); see review-findings.md |
| 12 | 2026-12-04 | `feat(rust): run 12` | exit check green locally: `fetch_timing` (eight one-second fetches in 1.3 s), `git_process_count` (`list` 11 to 5, `status` 94 to 34, 38 with git 2.38; the 0.1.3 counts checked against `dist/debaser`), `integration::fetch_failures`, `integration::fetch_stress`, `integration::live_parallel_fetch` green; all 109 parity scenarios pass in compare mode against `dist/debaser` and in check mode on macOS (parity runs keep `DEBASER_TEST_FETCH_JOBS=1`); 466 lib, 272 integration (1 ignored), signals 57 (new: SIGTERM to debaser alone while a fetch hangs, run 10's open point), live_cadence 38, xtask 27; fmt, clippy (with and without `schema`), lint and inventory pass; own branches are not grouped into shared fetches; Linux not verified; see parity-notes.md Run 12 |
| 13 | 2026-12-04 | `feat(rust): run 13` | exit check green locally: `cargo test --test upgrade` (14 tests, 2 ignored: the fixture generator and `recipe schema`, which waits for T111); 0.1.x fixture made with `dist/debaser` (0.1.3) under `crates/debaser/tests/data/v01-dir/`; README upgrade section and `docs/release-notes/0.2.0.md` draft present; `cargo test --workspace` green (480 lib, 272 integration with 1 ignored, 109 parity in check mode, signals 58, live_cadence 38, xtask 27); fmt, clippy (with and without `schema`), lint and inventory pass; quickstart step 4 checked by hand against 0.1.3 state; Linux not verified; see parity-notes.md Run 13. Deep review of runs 12 and 13 (base `93ff899`): gate PASS after 2 fix rounds, 15 Important findings fixed (fetch and snapshot code of run 12), 18 Minor left open; fetches now run in a session of their own, so ssh can no longer prompt on the terminal (confirmed by the maintainer, FR-002a f); see review-findings.md |
| 14 | 2026-12-04 | `feat(rust): run 14` | exit check green locally: `cargo test --test recipe_schema` (8 tests: `recipe schema` from an empty directory, descriptions and examples in both schemas, 5 valid and 31 invalid corpus files against `jsonschema` and the loader, built-in recipes, 6 guide examples); `cargo xtask schema --check` and `cargo xtask schema check-guide` pass (both added to the CI `rust` job); the six `recipe-*` scenarios pass in compare mode against `dist/debaser` and in check mode against `expected/` plus `expected-v2/` (new: `cargo xtask parity record --v2`, scenario key `compare`); `cargo test --workspace` green (503 lib, 277 integration with 1 ignored, 115 parity in check mode, signals 58, live_cadence 38, upgrade with `recipe_schema_skips_the_check` un-ignored, xtask 32); fmt, clippy (with and without `schema`), lint and inventory pass (446 carried, 85 pending); T113 was already done in run 4 and gets its scenario; schemas on the guide site not seen on GitHub (runs on `main`); Linux not verified; see parity-notes.md Run 14 |
| 15 | 2026-12-04 | `feat(rust): run 15` | exit check green: `cargo test --test smoke` (debug binary and the release build with `DEBASER_BINARY`), `cargo test -p xtask` (102: 66 ported release-helper tests plus 4 new, 32 earlier); `cargo test --workspace` green (503 lib, 277 integration with 1 ignored, 115 parity in check mode, signals 58, live_cadence 38, smoke 42, upgrade, xtask 102); fmt, clippy, lint and inventory pass (71 more rows carried, 14 pending); release dry run [47390588682](https://github.com/rhuss/debaser/actions/runs/47390588682) from the pushed branch with `tag=v0.2.0`: success in 10 min 47 s, build times 51 s / 68 s / 112 s / 316 s (linux-amd64, linux-arm64, darwin-arm64, darwin-amd64), recorded in `docs/release.md`; new read-only `assemble` job and dry-run guard warnings (deviations); see parity-notes.md Run 15 |
| 16 | 2026-12-04 | `wip(rust): run 16 stopped after T129` | T126 to T129 done: `cargo xtask inventory check` passes without `--allow-pending` (537 inventory rows, 530 carried, 7 dropped; contract 139 carried, 2 dropped), CI step updated; the 12 sink-only live tests ported with the new `DEBASER_TEST_EVENTS` hook; README and guide build pages on Cargo. T125: `scripts/measure-startup.sh` run by the maintainer, `measurements.md` written (warm 4.4 ms, cold 8.7 ms; 0.1.3: 18.1 and 134.1 ms). T130 (guide citations, drift) moves to run 16b; see parity-notes.md Run 16 |
| 16b | 2026-12-04 | `docs(rust-port): defer T130` | T130 (guide citations, drift) deferred by the maintainer, who will redo the guide later; nothing in `docs/guide` changed; what the guide run needs is in parity-notes.md Run 16b |
| 17 | 2026-12-05 | `feat(rust): run 17` | exit check green: `enabled.txt` lists all 115 scenarios, so `DEBASER_PARITY_ALL=1` equals the default run (115 of 115 in check mode); the final `cargo xtask parity record` against `dist/debaser` (0.1.3) left `expected/` unchanged; CI runs parity in check mode inside `cargo test --workspace`, with no Bun. TypeScript removed after the maintainer confirmed the list (178 files plus `scripts/gen-render-golden.ts`, `inventory init` and the TypeScript inventory rules). After removal `cargo test --workspace`, fmt, clippy, inventory, lint, schema checks and quickstart steps 1 to 7 pass on macOS and, verified for the first time, on Linux (rust:1.93 container, aarch64; step 4 by hand with the 0.1.3 release binaries); binary 2.39 MB (macOS arm64) and 2.57 MB (Linux aarch64). Fixes found on the way: clippy on Linux (`openpty` pointer), masking step 5 for macOS's extra `\r` in four live recordings, `recipe schema` prints the file as it is (maintainer's choice), a flaky 300 ms proc test. Steps 8 and 9 skipped by the maintainer (runs 16 and 15 stand). T130 stays deferred; see parity-notes.md Run 17. Deep review of run 17 (base `4a26da8`): gate PASS after 1 fix round, 4 Important and 10 Minor fixed (inventory pinned at 537 rows without `--allow-pending`, prompt templates pinned by hash, usage-line test, `--locked` in CI); see review-findings.md |
