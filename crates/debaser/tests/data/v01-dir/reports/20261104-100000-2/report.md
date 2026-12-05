# debaser report, 2026-11-04T10:00:00.000Z

Result: stopped (exit 3): typecheck failed; command: sh -c ! grep -rqs BROKEN --include=*.txt .; log: /private/tmp/dbw-23359-1-xxxxxxxxxxxxxxxxxxx/clone/.git/debaser/reports/20261104-100000-2/steps/typecheck.log

## Upstream

Reset to 41b811c; 0 new upstream commits since the last build.

## Rebased branches

- feature-a: rebased earlier, push pending; undo: git branch -f feature-a refs/debaser/rebase-backup/feature-a
- feature-b: not rebased: typecheck fails on the rebased branch

## Merged patches

- feature-a 42eeb46 the first feature
- feature-b 7cd5899 feature-b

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
- typecheck: failed
- test: not run
- build: not run

## Needs a rebase onto upstream

none

## Clashes between patches

none

## Handoffs

- handoffs/feature-b.md

## Rollback

`debaser rollback` returns to the branch and artifact this run started from.
