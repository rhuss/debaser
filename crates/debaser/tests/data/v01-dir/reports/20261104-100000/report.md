# debaser report, 2026-11-04T10:00:00.000Z

Result: built dist/widget-custom with 1 patch.

## Upstream

Reset to 41b811c.

## Rebased branches

- rebased feature-a: 26c0cd5 to 42eeb46 (clean); undo: git branch -f feature-a refs/debaser/rebase-backup/feature-a

## Merged patches

- feature-a 42eeb46 the first feature

## Skipped

none

## Warnings and notes

none

## Agent-resolved merges

none

## Fix commits

none

## Verification

- install: passed
- typecheck: passed
- test: passed
- build: passed

## Needs a rebase onto upstream

none

## Clashes between patches

none

## Handoffs

none

## Rollback

`debaser rollback` returns to the previous build (`<branch>-prev` and the installed artifact's `.prev` copy).
