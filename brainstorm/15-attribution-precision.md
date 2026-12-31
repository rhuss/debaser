# Brainstorm: Precise and cheaper attribution

**Date:** 2026-12-22
**Status:** decided
**Issue:** [#2](https://github.com/rhuss/debaser/issues/2), inbox entry `attribution-cost`

## Problem Framing

When an agent fixed a failing step, or a run stops at one, debaser works out which patches the failure belongs to (`steps/attribute.rs`). Every merged patch that touches a file the fix changed or the failure names is a candidate. Each candidate is merged alone onto upstream, and the whole step runs there. Those that fail are `build-drift`. If none fails, all candidates are handed off as one `build-clash`.

Three things are wrong with that:

1. **It names too many patches.** "None fails alone" says nothing about which candidates clash, so all of them get a handoff.
2. **It names wrong patches.** Only the exit code counts. An unrelated test that fails in the rerun turns a patch into drift.
3. **It is slow.** Each rerun is the full step.

Success: a handoff goes to the patches that really cause the failure, and attribution takes a minute or two where it takes 3 to 9 minutes today.

Non-goals: when attribution runs, the `attribute` stage (spec 012), the handoff kinds and the `result.json` format.

## Evidence

From the 10 reports kept in the corgi checkout (2026-12-06 to 2026-12-18), 9 of which attributed fixes. The strategies were replayed on the real commits in a scratch clone.

**Cost today.** Test reruns alone took 3 to 9 minutes per run (2 to 5 candidates, 90 to 141 s each). Install, typecheck and native took a few seconds per candidate when their caches were warm.

**The failing files alone take 0.1 to 3 s** instead of the full step's 90 to 141 s.

**One clash, checked completely.** The test "an unset workspace tint draws today's sidebar in every layout" passes on upstream with `#93` alone and with `#170` alone, and fails with both. Checked on the upstream commits of two runs. What debaser reported for that test:

| Run | Handed off | Actual |
|---|---|---|
| 20261213-115508 | clash between #93, #170, #198, #212 | #93 and #170 |
| 20261214-153754 | drift of #198 | #93 and #170, neither was told |

The drift verdict in the second run came from two other tests that failed in the rerun of `#198`.

**Fresh pairs often do not merge.** 19 of the 41 candidate pairs in the 9 runs conflict when merged onto upstream. In the real build an agent or a replay had resolved those conflicts.

**The integration branch has every merge, already resolved.** Running only the failing test files on its first-parent merges, in order, gives one point per failing test:

| Run | Failing tests | First failing merge |
|---|---|---|
| 20261212-193534 | 3 | #93 for one, #170 for the other two (8 patches handed off) |
| 20261213-115508 | 1 | #170 |
| 20261214-153754 | 1 | #170 |
| 20261218-150549 | 1 | #170 |

In all four runs the test file stops loading from `#74` on, because of the separate typecheck failure, and loads again after the typecheck fix. So "does this test fail here" is not monotonic over the merges. A walk from the start finds the first failing merge anyway. A bisect on the test's name would not.

**The parser narrows too rarely.** `narrowed_args` is empty when bun reports an unhandled error. That is right for the flaky retry, but it affects the logs of 4 of the 9 runs. In the two that were tried, the failing files alone failed before the fix and passed after it and on upstream.

## Strategies

### Narrow the candidates (prefer files the failure names over files the fix changed)
- Cheap, no extra runs.
- Not enough alone. In 20261213-115508 all four candidates touch the failing test file, so nothing is narrowed.

### Rerun only the failing tests
- The largest saving by far, and it fixes the wrong drift verdict, because only the original failure can fail.
- Does not say who clashes with whom. Needed with any of the others.
- Only for steps with a `{tests}` slot and a parser that names files (`bun-test` today). `cargo-test` names no files to narrow to, and a typecheck has nothing to narrow.

### Run the reruns in parallel
- Saves wall time, not work, and adds load to a machine that is already busy.
- Timing-sensitive tests fail more often under load, which produces wrong verdicts. It also needs changes to output, timing and interrupt handling.
- Not needed once a rerun takes seconds.

### Confirm pairwise on upstream
- Gives the exact answer when the pair merges.
- Almost half of the real pairs do not merge, so it cannot be the main method. It is useful as a last step.

### Walk the integration branch (chosen)
- Run the failing tests on each first-parent merge, from the first one, until each failing test has failed once. The merge where a test first fails brought in one side of the clash.
- Uses the merges as they were really resolved, so there are no new conflicts.
- `run_isolated` can already do it: the merge commit as the base and no refs to merge.
- When the step cannot be narrowed, bisect on the exit code instead: at most 4 runs of the step for 11 patches, about what is spent today.

## Decision

Agreed by Roland on 2026-12-22 (relayed by the coordinating session). Walk the integration branch with only the failing tests, then confirm the other side:

1. **Reproduce.** Run the step on the tree before the fix, narrowed to the failing files if possible. If the narrowed run passes there, use the full step. If that passes too, there is no handoff, and the report says that the failure did not reproduce.
2. **Find the merge.** Walk when narrowed, bisect on the exit code when not. A test counts only when it is one of the originally failing ones.
3. **Drift or clash.** Run that patch alone on upstream. If it fails the same way, it is `build-drift` and no other patch is named. Otherwise it is a `build-clash`.
4. **Find the other side.** Candidates are the patches merged earlier that touch a file the failure names. Merge each with the found patch onto upstream where that is clean, and run the tests. If a pair fails, only that pair is handed off. If none is confirmed, the found patch and those earlier patches are handed off.

## Key Requirements

- Same behavior for both callers: after an agent fix, and at a stop.
- Files changed by the fix no longer make a patch a candidate.
- The flaky retry in the verify loop keeps its strict narrowing. Attribution gets its own, because step 1 checks it.
- Progress lines and the `attribute` row say what is running: the merge being tried, then the confirmation. Plain output, the parity recordings and the user guide change with it.
- This replaces FR-058 of spec 001, which requires each candidate to run alone and rules out bisection for v1. The new spec marks it as superseded.

## Known Limits

- A failure that is first visible in a merge where the tests cannot load is found late or not at all. Such a failure falls back to the patches that touch a file it names.
- A merge that changes native sources can need a cold native build, 40 to 110 s in the replay with other sessions running. A walk can hit that once or twice. The total time of a complete attribution has not been measured.
- The merge order decides which side is found first. Both sides get a handoff, so the order does not matter to the reader.

## Open Questions

None that block the spec.
