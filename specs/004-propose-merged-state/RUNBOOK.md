---
runbook_version: 1
feature: 004-propose-merged-state
status: drafted
mode: light
steps_total: 6
step_results: pending,pending,pending,pending,pending,pending
drafted_at: 62a53e0
drafted_fingerprint: c3ada89bd4e4ecb8382953d713f5021a3b9725c2e7c09c47d221b4c70b5f5605
tested_at:
tested_fingerprint:
updated: 2026-11-26
---

# Try it: Merged-upstream detection in `move --propose` without `--fetch`

<!-- runbook-status -->
> **Status:** drafted · 0 of 6 steps · Mode: light · Drafted at 62a53e0 · 2026-11-26
<!-- /runbook-status -->

## What you're testing

A PR that was squash-merged upstream is not an ancestor of upstream, so before this change a plain `move --propose` test-merged it. Now the plain proposal asks `gh`, applies `build`'s merged rule against the last fetch, and falls back with one note when `gh` cannot answer. The journey:

1. build the binary and a sandbox project whose upstream contains a squash-merged PR #5, with the PR's head already "fetched" into debaser's private ref,
2. run the proposal with a `gh` that reports #5 merged: #5 is skipped, no note,
3. run it with no `gh` at all: the proposal still works and prints the "not installed" note,
4. run it with a `gh` that is not logged in: the note names that reason,
5. run the feature's automated tests for the cases that need a stalling `gh` or a partly answering one.

The `gh` used in steps 3 and 5 is a small script in the sandbox, so no GitHub account or network is needed.

## Test environment

No fixtures. Step 2 creates the sandbox repositories and two stand-in `gh` scripts under `specs/004-propose-merged-state/.walkthrough/sandbox`; deleting that directory removes them.

## Steps

### Step 1 of 6: Build the debaser binary (US1)

**Why this step:** every later step runs the freshly built binary from this branch.

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state && bun install && bun run build && ./dist/debaser --version
```

**What you should see:** the build finishes without errors and the last line is `debaser 0.1.0`.

**If you see something else:** a compile error means the branch does not build.

**Result:**

### Step 2 of 6: Create the sandbox with a squash-merged PR (US1)

**Why this step:** upstream `acme/widget` gets a squash commit of PR #5's change; the PR's head commit is a separate commit with the same change and is stored where a fetch would put it (`refs/debaser/acme/widget/pull/5`). Two stand-in `gh` scripts answer "merged with the squash commit" and "not logged in".

**Needs:** Step 1.

**Run:**

```
rm -rf /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/specs/004-propose-merged-state/.walkthrough/sandbox && mkdir -p /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/specs/004-propose-merged-state/.walkthrough/sandbox/acme /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/specs/004-propose-merged-state/.walkthrough/sandbox/gh-ok /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/specs/004-propose-merged-state/.walkthrough/sandbox/gh-auth && cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/specs/004-propose-merged-state/.walkthrough/sandbox && git init -q -b main up && printf 'a\nb\nc\n' > up/app.txt && git -C up add . && git -C up -c user.name=t -c user.email=t@t commit -qm base && git -C up switch -q -c pr5 && printf 'a\nB5\nc\n' > up/app.txt && git -C up -c user.name=t -c user.email=t@t commit -qam 'pr 5 change' && git -C up switch -q main && printf 'a\nB5\nc\n' > up/app.txt && git -C up -c user.name=t -c user.email=t@t commit -qam 'Squash of #5' && git clone -q --bare up acme/widget.git && git clone -q acme/widget.git clone && cd clone && git remote rename origin upstream && git fetch -q upstream && git fetch -q ../up pr5 && git update-ref refs/debaser/acme/widget/pull/5 FETCH_HEAD && git config user.name t && git config user.email t@t && git switch -q -c mine main && echo mine > mine.txt && git add . && git commit -qm mine && git switch -q main && printf '#!/bin/sh\nprintf %s "{\\"state\\":\\"MERGED\\",\\"title\\":\\"PR five\\",\\"body\\":\\"\\",\\"url\\":\\"https://github.com/acme/widget/pull/5\\",\\"mergeCommit\\":{\\"oid\\":\\"%s\\"}}"\n' "$(git rev-parse upstream/main)" > ../gh-ok/gh && printf '#!/bin/sh\necho "To get started with GitHub CLI, please run:  gh auth login" >&2\nexit 4\n' > ../gh-auth/gh && chmod +x ../gh-ok/gh ../gh-auth/gh && D=/Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/dist/debaser && $D add mine "Mine" && $D add 5 "PR five" && git merge-base --is-ancestor refs/debaser/acme/widget/pull/5 upstream/main; echo "pr head contained: $?"
```

**What you should see:** `added mine: Mine`, `added #5: PR five` (or the PR's display form), then `pr head contained: 1` (the PR head is not an ancestor of upstream, which is the squash-merge case).

**If you see something else:** `pr head contained: 0` means the fixture is not a squash merge; an error from `add` naming GitHub means it tried to look up a title despite the description.

**Result:**

### Step 3 of 6: `gh` reports the PR merged: it is skipped (US1)

**Why this step:** with `gh` answering MERGED and the merge commit in the last fetched upstream, the plain proposal leaves #5 out, as `--fetch` would.

**Needs:** Step 2.

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/specs/004-propose-merged-state/.walkthrough/sandbox/clone && PATH=/Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/specs/004-propose-merged-state/.walkthrough/sandbox/gh-ok:/usr/bin:/bin /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/dist/debaser move --propose </dev/null; echo "exit $?"
```

**What you should see:** no `note:` line; the proposal lists #5 as skipped (merged or contained upstream) and tests only `mine`; with nothing to reorder it reports the current order as the best found; `exit 0`.

**If you see something else:** a `note: PR states unavailable` line means the stand-in `gh` was not used; #5 among the tested patches means the merged rule did not apply.

**Result:**

### Step 4 of 6: No `gh` at all: fallback with a note (US2)

**Why this step:** without `gh` the proposal must still work, fall back to the build report plus containment, and say so in one line.

**Needs:** Step 2.

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/specs/004-propose-merged-state/.walkthrough/sandbox/clone && PATH=/usr/bin:/bin /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/dist/debaser move --propose </dev/null; echo "exit $?"
```

**What you should see:** the first stdout line `note: PR states unavailable (gh: not installed); a PR squash-merged since the last build may be test-merged`, then a proposal in which #5 takes part (no build report marks it), and `exit 0`.

**If you see something else:** an error instead of a proposal means the fallback is missing; no note means the lookup failure went unreported.

**Result:**

### Step 5 of 6: `gh` not logged in: the note names the reason (US2)

**Why this step:** a `gh` that is installed but not logged in is asked once, then treated as unavailable.

**Needs:** Step 2.

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/specs/004-propose-merged-state/.walkthrough/sandbox/clone && PATH=/Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/specs/004-propose-merged-state/.walkthrough/sandbox/gh-auth:/usr/bin:/bin /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state/dist/debaser move --propose </dev/null; echo "exit $?"
```

**What you should see:** the first stdout line `note: PR states unavailable (gh: not logged in); a PR squash-merged since the last build may be test-merged`, the proposal with #5 taking part, and `exit 0`.

**If you see something else:** a different reason in the parentheses means the failure was classified differently.

**Result:**

### Step 6 of 6: Run the feature's automated tests (US2)

**Why this step:** a stalling `gh` (timeout), a `gh` that cannot read one PR, and the agreement between `--fetch` and plain runs need PR fetches and timing that the integration tests set up on throwaway repositories.

**Needs:** Step 1.

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/004-propose-merged-state && bun test src/github/gh.test.ts src/run/merged-state.test.ts src/cli/commands/move.test.ts tests/integration/propose-merged.test.ts
```

**What you should see:** every test passes (`0 fail`).

**If you see something else:** a failing test names the behavior that broke.

**Result:**

## Not covered here

- A stalled `gh` (timeout), a single unreadable PR among answered ones, and `--fetch` agreeing with the plain run are exercised only through the automated tests in step 6, since they need a slow stand-in `gh` and real PR fetches.
- Lookups against the real GitHub need an authenticated `gh` and a real squash-merged PR; quickstart.md step 2 describes that manual check.

## Coverage

- US1 (plain proposal agrees with `--fetch`): steps 2 and 3 (agreement itself in step 6).
- US2 (fallback when GitHub cannot be asked): steps 4, 5 and 6.

## Results
