# Data Model: Merged-upstream detection in `move --propose`

No stored data changes. In-memory types:

## PrLookup (src/github/gh.ts)

| Variant | Fields | Meaning |
|---|---|---|
| `answered` | `info: PrInfo` | `gh` returned a valid PR (state OPEN, CLOSED or MERGED) |
| `missing` | none | this PR cannot be read (not found, no access, invalid answer); `gh` stays available |
| `unavailable` | `reason: string` | `gh` cannot be used for the rest of the run (not installed, not logged in, timed out, other error) |

## PatchInput (src/run/merged-state.ts)

| Field | Type | Notes |
|---|---|---|
| display | string | for notes |
| upstreamPr | boolean | unpinned PR on `upstream.repo` |
| contained | boolean | commit (pin for pinned) is an ancestor of the last fetched upstream |
| reportMerged | boolean | newest build report marked it `skipped-merged` |
| lookup | PrLookup \| "skipped" \| null | null when not an upstream PR; "skipped" when not asked because gh became unavailable |
| mergeCommitContained | boolean | answered, MERGED, merge commit set and contained |

## Decision

`decideSkip(p)`: `contained` → true; else if `lookup.kind === "answered"` → `mergeCommitContained`; else if `upstreamPr` → `reportMerged`; else false.

`noteFor(inputs, unavailableReason)`: the single stdout note per FR-006, or null.
