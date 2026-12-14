# Data Model: Attribute Stage in the Live View

## Live Stage

A run-view stage shown in order with a lifecycle and optional display details.

- **name**: `attribute`
- **lifecycle**: starts when finished-build report attribution starts; completes after all pending agent fixes have attribution results
- **position**: after the last finished-build stage (push or publish when present)
- **progress**: current fix step; while candidates are rerun, current candidate, per-fix index, and per-fix total
- **result**: short summary derived from stored attribution results
- **timing**: one distinct stage timing key plus candidate rerun timings

The stage is absent when there is no pending agent fix. Stop-path attribution remains part of verify.

## Attribution Progress

Transient view data for one currently processed agent fix.

- **fix step**: the existing named verification step whose fix is being attributed
- **candidate index**: one-based position among candidates implicated for this fix
- **candidate total**: number of implicated patches for this fix
- **candidate patch**: existing patch display name being tested alone on upstream
- **state**: discovering candidates, testing a candidate, or complete

The counter resets for each fix. A no-candidate result completes without a candidate index or rerun.

## Attribution Outcome

The existing result saved on the run's fix and represented in the report.

- **drift**: one or more implicated patches fail when run alone on upstream
- **clash**: implicated patches pass alone and fail in combination
- **not attributed**: no merged patch is implicated

The stage summary is presentation of this result and is not a new attribution decision.

## Stage Timing History

The existing per-run timing collection used for progress estimates and ahead/behind comparisons.

- **attribute rerun timing**: elapsed duration of one candidate patch tested alone
- **attribute stage timing**: total elapsed duration from stage start through all pending fix attribution decisions
- **candidate rerun timing**: elapsed duration for one patch tested alone, stored separately for future estimates
- **estimate source**: latest plain-upstream rerun for the current fix in this run; otherwise the latest comparable recorded per-patch attribution rerun duration
- **legacy runs**: runs without the attribute key remain comparable through other shared keys; missing attribute time is omitted
