# Handoff: feature-b

- Kind: rebase-checks
- Patch: feature-b (branch feature-b)
- Upstream: 41b811c recipe
- Build directory: /private/tmp/dbw-23359-1-xxxxxxxxxxxxxxxxxxx/clone-debaser

## Problem

Rebased onto upstream main, `sh -c ! grep -rqs BROKEN --include=*.txt .` (typecheck) fails on feature-b alone:

```text
$ sh -c ! grep -rqs BROKEN --include=*.txt .
```

## Cause

upstream main moved on

## Fix applied in the patched build

none; feature-b kept its old tip 7cd5899

## Prompt

Run this in the checkout of branch feature-b:

> Rebase this branch onto the latest upstream main and make `sh -c ! grep -rqs BROKEN --include=*.txt .` pass, keeping the change's intent. Check that the project's checks pass.
>
> Changes go into this patch's branch, never into the integration branch,
> which is regenerated on every build. Commit the fix on branch feature-b and
> push it so the PR picks it up.
