# Data Model: Merged-upstream detection in `move --propose`

No stored data changes. In-memory types (exact Rust in plan.md "Interfaces"):

## PrLookup (crates/debaser/src/github/gh.rs)

| Variant | Fields | Meaning |
|---|---|---|
| `Answered` | `info: PrInfo` | `gh` returned a valid PR (state OPEN, CLOSED or MERGED) |
| `Missing` | none | this PR cannot be read (not found, no access, invalid answer); `gh` stays available |
| `Unavailable` | `reason: String` | `gh` cannot be used for the rest of the run (not installed, not logged in, timed out, rate limited, other error); `reason` is the text shown in the note, e.g. `gh: not logged in` |

## Lookup / PatchInput (crates/debaser/src/run/merged_state.rs)

| Field | Type | Notes |
|---|---|---|
| `display` | `String` | `display(&p.source)`, e.g. `acme/widget#12`; used in notes |
| `upstream_pr` | `bool` | unpinned `Source::Pr` on `upstream.repo` (case-insensitive): the patches that are looked up |
| `pinned` | `bool` | the patch has a `pin` |
| `contained` | `bool` | commit (pin for pinned) is an ancestor of the last fetched upstream |
| `report_merged` | `bool` | newest build report marked it `skipped-merged` |
| `lookup` | `Lookup` | `NotAsked` when not looked up by design; `Skipped` when not asked because gh became unavailable |
| `merge_commit_contained` | `bool` | answered, MERGED, merge commit set and an ancestor of the last fetched upstream (false when the object is missing locally) |

## Decision

`decide_skip(p)`: `contained` → true; else `Lookup::Answered` → `merge_commit_contained`; else `!pinned && report_merged` (today's plain rule).

`note_for(inputs)`: a PR fell back when `upstream_pr` and its `lookup` is not `Answered`. Any `Unavailable` with a fallen-back PR → the unavailable note; else `Missing` lookups → the per-PR note naming them in list order; else `None`. Wording in contracts/cli.md.
