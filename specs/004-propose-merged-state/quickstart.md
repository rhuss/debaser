# Quickstart: validating merged-upstream detection

Automated: `bun test src/github/gh.test.ts src/run/merged-state.test.ts src/cli/commands/move.test.ts tests/integration/propose-merged.test.ts`; the opt-in SC-004 budget with `DEBASER_PERF=1 bun test tests/integration/order-perf.test.ts`.

Manual, in a clone with an authenticated `gh`, a patch list holding an upstream PR that was squash-merged after the last build:

1. `debaser move --propose --fetch </dev/null` lists the PR as skipped.
2. `debaser move --propose </dev/null` lists the same PR as skipped and the same order; no note.
3. With a `PATH` that holds `debaser` and `git` but no `gh` (check with `command -v gh`), `debaser move --propose </dev/null`: the proposal still prints, exit 0, with `note: PR states unavailable (gh: not installed); ...` first.
4. `GH_TOKEN=invalid debaser move --propose </dev/null`: one note with the failure reason; the run returns within about 15 seconds of extra time.
5. SC-004: with 15 upstream PRs in the list, compare `time debaser move --propose </dev/null` with the same run under step 3's `PATH`; the difference (the lookups) is under 15 seconds.
