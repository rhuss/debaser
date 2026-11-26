# Data Model: Merged-upstream detection in `move --propose`

No stored data changes. In-memory types (exact TypeScript in plan.md "Interfaces"):

## PrLookup (src/github/gh.ts)

| Variant | Fields | Meaning |
|---|---|---|
| `answered` | `info: PrInfo` | `gh` returned a valid PR (state OPEN, CLOSED or MERGED) |
| `missing` | none | this PR cannot be read (not found, no access, invalid answer); `gh` stays available |
| `unavailable` | `reason: string` | `gh` cannot be used for the rest of the run (not installed, not logged in, timed out, rate limited, other error); `reason` is the text shown in the note, e.g. `gh: not logged in` |

## PatchInput (src/run/merged-state.ts)

| Field | Type | Notes |
|---|---|---|
| display | string | `display(p.source)`, e.g. `acme/widget#12`; used in notes |
| upstreamPr | boolean | unpinned PR on `upstream.repo` (case-insensitive): the patches that are looked up |
| pinned | boolean | the patch has a pin |
| contained | boolean | commit (pin for pinned) is an ancestor of the last fetched upstream |
| reportMerged | boolean | newest build report marked it `skipped-merged` |
| lookup | PrLookup \| "skipped" \| null | null when not looked up by design (not `upstreamPr`); "skipped" when not asked because gh became unavailable |
| mergeCommitContained | boolean | answered, MERGED, merge commit set and an ancestor of the last fetched upstream (false when the object is missing locally) |

## Decision

`decideSkip(p)`: `contained` → true; else if `lookup` is `answered` → `mergeCommitContained`; else `!pinned && reportMerged` (today's plain rule).

`noteFor(inputs, unavailableReason)`: a PR fell back when `upstreamPr` and its lookup is not `answered`. With `unavailableReason` set and a fallen-back PR → the unavailable note; else with `missing` lookups → the per-PR note naming them in list order; else null. Wording in contracts/cli.md.
