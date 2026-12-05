---
runbook_version: 1
feature: 007-clear-harness-stops
status: passed
mode: light
steps_total: 8
step_results: passed,passed,passed,passed,passed,passed,skipped,passed
drafted_at: 31a964c
drafted_fingerprint: a7aa03ddfc910ab7e01c106f81f8b97e154f675381d88244c6cc576e38e4a418
tested_at: 31a964c
tested_fingerprint: a7aa03ddfc910ab7e01c106f81f8b97e154f675381d88244c6cc576e38e4a418
updated: 2026-12-05
---

# Try it: Clearer harness failure stops

<!-- runbook-status -->
> **Status:** passed · 8 of 8 steps (7 passed, 1 skipped) · Mode: light · Tested at 31a964c · 2026-12-05
<!-- /runbook-status -->









## What you're testing

When the harness (the coding agent debaser asks to resolve a conflict) cannot run, the stop now says once what is wrong, quotes the harness, lists the commands that fix it, and puts the details in an aligned block. Paths and commands are never broken across lines, so you can copy them.

The journey: build debaser, set up a throwaway repository with two branches that conflict and a stub harness that says it is not logged in, run a build and read the stop, copy and run the first fix command, "log in" (replace the stub with a working one), and continue. Then look at the same stop in a narrow terminal's live view, and check that `--json` still prints the JSON it always did.

All commands run from the root of this worktree (`.claude/worktrees/007-clear-harness-stops`).

## Test environment

No fixtures. Step 2 writes a throwaway world into `specs/007-clear-harness-stops/.walkthrough/world/` (local bare repositories, a clone and a stub harness). The folder ignores itself; delete it with `rm -rf specs/007-clear-harness-stops/.walkthrough/world` when done.

## Steps

### Step 1 of 8: Build debaser from this branch

**Why this step:** the stub world runs the debaser built from this branch, not an installed one.

**Run:**

```
cargo build -q -p debaser && target/debug/debaser --version
```

**What you should see:** `debaser 0.2.0`.

**If you see something else:** a compile error means the branch does not build; stop here.

**Result:** passed (run by the agent). Expected `debaser 0.2.0`; got `debaser 0.2.0`.

### Step 2 of 8: Set up the throwaway world

**Why this step:** a repository with an upstream, two own branches (`left`, `right`) that change the same line of `base.txt`, a patch list with both, a one-step local recipe, and a claude-kind stub harness that prints `Not logged in · Please run /login` and exits 1, the corgi case.

**Needs:** Step 1.

**Run:**

```
sh specs/007-clear-harness-stops/.walkthrough/setup.sh
```

**What you should see:** one line, `world ready: <path>/specs/007-clear-harness-stops/.walkthrough/world/clone`.

**If you see something else:** `jq: command not found` means jq is missing; any git error means the scratch folder is not writable.

**Result:** passed (run by the agent). Printed `world ready: …/specs/007-clear-harness-stops/.walkthrough/world/clone`.

### Step 3 of 8: Build and read the stop (US1, US3)

**Why this step:** the harness fails at the conflict in `right`; this is the stop the feature changes.

**Needs:** Step 2.

**Run:**

```
(cd specs/007-clear-harness-stops/.walkthrough/world/clone && ../bin/debaser build; echo "exit $?")
```

**What you should see:**
- `exit 5` at the end.
- The headline `debaser stopped: the harness could not resolve the conflict in right`, without the harness's words.
- Next line: `<…>/world/harness is not logged in. It said: Not logged in · Please run /login`. The harness's words appear only there in the stop block (the progress lines above it on standard error echo it as before).
- A `To fix it:` block: `<…>/harness auth status` (check the login), `<…>/harness` (then /login), `debaser continue` (ask the harness again), each with a short explanation.
- `Or resolve the conflicts yourself in the build directory, git add the files, then:` with `debaser continue`, and `Undo the run: debaser rollback`.
- An aligned details block: `Conflicts    right: base.txt`, `Build dir`, `Report`, `Harness log`, all values starting in the same column. Every path is on one line.

**If you see something else:** `exit 2` and `merge conflict in right` means the harness was not configured (check `.git/debaser/patches.json` in the clone); **If you see something else:** `exit 2` and `merge conflict in right` means the harness was not configured (check `.git/debaser/patches.json` in the clone); the old `the harness failed to run on the conflict in right: it exited 1: …` headline means the binary is not this branch's.

**Result:** passed (run by the agent).
- ✔ `exit 5`
- ✔ headline `debaser stopped: the harness could not resolve the conflict in right`
- ✔ `…/world/harness is not logged in. It said: Not logged in · Please run /login`, the only occurrence in the stop block
- ✔ `To fix it:` with `…/harness auth status`, `…/harness`, `debaser continue`, each with its explanation (four spaces after the command: the stub's absolute path is wider than 48 columns, so the explanations are not lined up in one column)
- ✔ by-hand route and `Undo the run: debaser rollback`
- ✔ `Conflicts    right: base.txt`, `Build dir`, `Report`, `Harness log`, values in column 15, each path on one line

### Step 4 of 8: Copy and run the first fix command (US2)

**Why this step:** the commands are there to be copied. The first one, pasted as printed, must run.

**Needs:** Step 3.

**Run:**

```
specs/007-clear-harness-stops/.walkthrough/world/harness auth status; echo "exit $?"
```

(This is the absolute path the stop printed, written relative to the worktree root; copying the line from the stop itself works the same.)

**What you should see:** `Not logged in · Please run /login` and `exit 1`: the stub ignores `auth status` and still is not logged in, just as a real expired login would report.

**If you see something else:** `no such file or directory` means the printed path is wrong or broken; that would be a bug.

**Result:** passed (run by the agent, with the absolute path exactly as the stop printed it). Got `Not logged in · Please run /login` and `exit 1`.

### Step 5 of 8: "Log in": make the harness work

**Why this step:** stands for running `/login`: the stub now resolves the conflict by taking the incoming side.

**Needs:** Step 4.

**Run:**

```
printf '#!/bin/sh\ngit checkout --theirs base.txt\necho resolved\n' > specs/007-clear-harness-stops/.walkthrough/world/harness && chmod +x specs/007-clear-harness-stops/.walkthrough/world/harness
```

**What you should see:** no output.

**If you see something else:** a permission error means the scratch folder is not writable.

**Result:** passed (run by the agent). No output.

### Step 6 of 8: Continue, as the stop said (US1)

**Why this step:** following only the printed commands gets the run going again (SC-003): `debaser continue` asks the harness again.

**Needs:** Step 5.

**Run:**

```
(cd specs/007-clear-harness-stops/.walkthrough/world/clone && ../bin/debaser continue; echo "exit $?"; git show -s --format=%B HEAD | head -3; cat base.txt)
```

**What you should see:** `debaser: asking the harness to resolve right (attempt 1 of 2)`, `resolved`, the run finishing with `exit 0`, the merge commit `Merge right: about right` with a `Resolved-By: harness` trailer, and `base.txt` with `RIGHT` in the middle.

**If you see something else:** `exit 5` again means the harness was not replaced (repeat Step 5).

**Result:** passed (run by the agent). `asking the harness to resolve right (attempt 1 of 2)`, `resolved`, `built debaser on upstream … with 2 patches`, `agent resolved the conflict in right`, `exit 0`; HEAD is `Merge right: about right` / `Resolved-By: harness`; `base.txt` is `one`, `RIGHT`, `three`. (Git's own `Updated 1 path from the index` comes from the stub's `git checkout --theirs`.)

### Step 7 of 8: The same stop in a narrow terminal's live view (US2, US3)

**Why this step:** in the live view the end card shows the stop; paths and commands must not be broken by debaser, and the try row shows the short reason instead of the harness's text.

**Needs:** Step 1. Resets the world.

**Do:**
1. Run `sh specs/007-clear-harness-stops/.walkthrough/setup.sh` again.
2. Make a terminal window about 60 columns wide and `cd` into `specs/007-clear-harness-stops/.walkthrough/world/clone` in it.
3. Run `../bin/debaser build` there (on the terminal, not piped).
4. Look at the end card.

**What you should see:** `✗ stopped after … at merge 2/2: the harness could not resolve the conflict in right` (wrapped at spaces), ` right  base.txt · 1 try`, `   try 1 ✗ not logged in` (no harness text in the try row), then the same blocks as Step 3. The long command and path lines run past the edge and the terminal wraps them; selecting one and pasting it gives the whole line without a break in it. `Not logged in · Please run /login` appears once in the card.

**If you see something else:** a path split with a hard line break after a `/`, or the harness's text in the try row, is a bug.

**Result:** skipped by the user. It needs an interactive terminal resized to about 60 columns. The parity scenario `live-stop-narrow` pins this card at 60 columns (`expected-v2/live-stop-narrow/3.pty`).

### Step 8 of 8: `--json` keeps its output (US3)

**Why this step:** FR-012: the JSON on standard output and the exit code do not change; the stop goes to standard error.

**Needs:** Step 1. Resets the world.

**Run:**

```
sh specs/007-clear-harness-stops/.walkthrough/setup.sh >/dev/null && (cd specs/007-clear-harness-stops/.walkthrough/world/clone && ../bin/debaser build --json > ../out.json 2> ../err.txt; echo "exit $?"; jq -c '{outcome, exitCode}' ../out.json; grep -c 'debaser stopped' ../out.json; grep -A1 '^debaser stopped' ../err.txt)
```

**What you should see:** `exit 5`, `{"outcome":"stopped","exitCode":5}`, `0` (no stop text in the JSON), and on standard error the headline plus the `… is not logged in. It said: …` line.

**If you see something else:** a jq parse error means standard output is no longer pure JSON.

**Result:** passed (run by the agent). `exit 5`, `{"outcome":"stopped","exitCode":5}`, `0`, and on standard error `debaser stopped: the harness could not resolve the conflict in right` followed by `…/world/harness is not logged in. It said: Not logged in · Please run /login`.

## Not covered here

- A timeout, a missing command and an unrecognized failure: same layout with other causes and fix commands; covered by `tests/integration/stop_layout.rs` (a real timeout takes as long as the configured limit).
- Rebase stops and acceptance-check stops: they need a fork and an acceptance check; covered by `tests/integration/rebase.rs` and `tests/integration/acceptance.rs`.
- Byte-for-byte equality of `report.md`, exit codes and `--json` with 0.1.2: checked by the parity suite (`cargo test --test parity`), not by eye.

## Coverage

- US1 (cause and fix): Steps 3, 4 and 6, for the not-logged-in case.
- US2 (copyable paths and commands): Steps 4 and 7.
- US3 (one tidy block, `--json` unchanged): Steps 3, 7 and 8.

## Results

8 steps: 7 passed, 0 failed, 1 skipped (Step 7, the live card in a narrow terminal, needs an interactive terminal; the `live-stop-narrow` parity scenario pins it).

A harness that is not logged in now stops the build with a headline that names what stopped, one cause line quoting the harness, and fix commands that can be pasted as printed. After the harness works again, `debaser continue` asks it again and the build finishes. `--json` still prints the same JSON with the stop on standard error. With a harness configured by an absolute path, the explanations in the fix block follow each command by four spaces instead of lining up, because commands wider than 48 columns set no column.
