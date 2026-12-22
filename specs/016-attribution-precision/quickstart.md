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

Filled in by the implementation.

## On the real corgi runs (SC-006, maintainer)

Needs the corgi checkout, bun and warm caches, so it runs on the Mac. Build with a patch list that reproduces run 20261213-115508. Expected: a clash between #93 and #170 only, and attribution under 2 minutes.
