# Quickstart: Validate the Feature

```bash
cargo test -p debaser --lib steps::attribute
cargo test -p debaser --features slow-tests --test integration handoffs
cargo test -p debaser --features slow-tests --test parity -- harness-handoff-clash
cargo test-all
```

| Check | Expected |
|---|---|
| Four patches touch the failing file, two clash | two handoffs, each naming the other (SC-001) |
| A patch with an unrelated failing test | not drift (SC-002) |
| Commands after a narrowed reproduction | only the failing files (SC-003) |
| 11 merges, step without `{tests}` | at most 4 search runs (SC-004) |
| The typecheck fails from the third merge on | the merge of the failing test is still found |
| End-to-end timing | see "Measured" below (SC-005) |

## Measured

Measured on 2026-12-22 in the Linux sandbox the feature was written in (Linux 6.18 on aarch64, 10 CPUs, 19 GB of memory), with a debug build of debaser. Each time is one run, from the line `working out which patches` to the stop block.

The fixture has 11 merged patches, all of which touch the failing test file. The patches `m4` and `m9` fail one test only together. The test step is a shell stub that sleeps 1 second per test file: 1 second with only the failing file, 10 seconds in full. The step before it sleeps 0.5 seconds and runs again in every worktree.

| Attribution | Runs | Time | Result |
|---|---|---|---|
| Narrowed (the step takes `{tests}`) | 15: 1 to reproduce, 9 merges, 1 alone, 4 pairs | 24.7 s | `m4 and m9 only together` |
| Bisected (full step) | 9: 1 to reproduce, 3 merges, 1 alone, 4 pairs | 99.3 s | `m4 and m9 only together` |

Everything except the sleeps (worktrees, merges, starting processes) costs about 0.15 seconds per run in the narrowed case and 0.5 seconds in the bisected one. These are not corgi times: a real step costs what it costs in that project, and the dependency step runs in every worktree too. The corgi times are the check below.

## On the real corgi runs (SC-006, maintainer)

Needs the corgi checkout, bun and warm caches, so it runs on the Mac. Build with a patch list that reproduces run 20261213-115508. Expected: a clash between #93 and #170 only, and attribution under 2 minutes.
