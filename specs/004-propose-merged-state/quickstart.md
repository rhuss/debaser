# Quickstart: validating merged-upstream detection

Automated: `bun test src/github/gh.test.ts src/run/merged-state.test.ts tests/integration/propose-merged.test.ts`.

Manual, in a clone with an authenticated `gh`, a patch list holding an upstream PR that was squash-merged after the last build:

1. `debaser move --propose --fetch </dev/null` lists the PR as skipped.
2. `debaser move --propose </dev/null` lists the same PR as skipped and the same order; no note.
3. `PATH=/usr/bin:/bin debaser move --propose </dev/null` (no `gh`): the proposal still prints, exit 0, with `note: PR states unavailable (gh not installed); ...`.
4. `GH_TOKEN=invalid debaser move --propose </dev/null`: one note with the failure reason; the run returns within about 15 seconds of extra time.
