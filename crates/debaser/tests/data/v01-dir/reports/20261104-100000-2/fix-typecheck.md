# Fix a failing step in a patched widget build

debaser rebuilt this checkout (the current directory) from upstream plus a
list of patches, and a check now fails on it. The same check passes on plain
upstream, so the failure comes from the patches or from how they combine. All
merges are committed.

- Step: typecheck
- Command: `sh -c ! grep -rqs BROKEN --include=*.txt .`
- What fails: see the output below
- Cause: not worked out: no merged patch touches the files the failure names
- Attempt: by hand, after the run stopped
- Build directory: /private/tmp/dbw-23359-1-xxxxxxxxxxxxxxxxxxx/clone-debaser

Patches merged in this run:

- feature-a: the first feature
- feature-b: feature-b

The end of the step's output (the full log is /private/tmp/dbw-23359-1-xxxxxxxxxxxxxxxxxxx/clone/.git/debaser/reports/20261104-100000-2/steps/typecheck-failed-1.log):

```text
$ sh -c ! grep -rqs BROKEN --include=*.txt .

```

## What to do

Find why the step fails and change only what is needed to make it pass. Run
the command above to check your fix. Prefer the smallest change that keeps
every patch's intent; this fix applies to this build only, and the patches'
authors get handoffs for the lasting fix.

## Rules

- Leave your changes in the working tree. Do not commit, amend or rebase.
- Do not edit any patch branch.
- You are working in the build directory /private/tmp/dbw-23359-1-xxxxxxxxxxxxxxxxxxx/clone-debaser. Do not run debaser yourself. When the command passes, stop and say briefly what was wrong and what you changed; the user then runs `debaser continue`, which commits the fix and verifies the build again.
