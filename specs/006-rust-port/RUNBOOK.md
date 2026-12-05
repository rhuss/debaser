---
runbook_version: 1
feature: 006-rust-port
status: passed
mode: light
steps_total: 11
step_results: passed,passed,passed,passed,passed,passed,passed,passed,passed,passed,passed
drafted_at: c4c7bd6
drafted_fingerprint: 85a0aa2101241b6ceb20750a47124e23b6189c511a6e6af012f5a38a57e2401c
tested_at: c4c7bd6
tested_fingerprint: 85a0aa2101241b6ceb20750a47124e23b6189c511a6e6af012f5a38a57e2401c
updated: 2026-12-05
---

# Try it: Port debaser to Rust

<!-- runbook-status -->
> **Status:** passed · 11 of 11 steps (11 passed) · Mode: light · Tested at c4c7bd6 · 2026-12-05
<!-- /runbook-status -->












## What you're testing

debaser 0.2.0 is the Rust port of the 0.1.x TypeScript tool. The commands and their output are meant to stay as they were, while the binary gets small and fast, fetches in parallel, refuses 0.1.x state with clear instructions, and gains a published recipe schema.

The journey, in the order a user meets it:

1. build the release binary and check its size
2. look at `--version` and the usage text
3. set up a small demo repository with two feature branches
4. add both branches as patches and list them
5. print the recipe schema and write a local recipe
6. see a recipe typo explained
7. build with plain output (piped)
8. build again on a terminal and watch the live view
9. check `status`
10. measure the parallel fetch
11. point the new binary at 0.1.x state and see it refuse

Every command uses absolute paths, so it works from any directory. The demo lives in the self-ignoring scratch folder `specs/006-rust-port/.walkthrough/`.

## Test environment

No fixtures. The journey needs:

- the Rust toolchain from `rust-toolchain.toml` (step 1 builds the binary)
- git 2.38 or newer
- debaser 0.1.x installed as `~/.local/bin/debaser` (here 0.1.1), used only in step 11 to write 0.1.x state

Teardown: `rm -rf /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo`

## Steps

### Step 1 of 11: Build the release binary and check its size (US1)

**Why this step:** the port's first promise is a single small binary. FR-023 caps it at 10 MB; 0.1.x shipped about 60 MB.

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port && cargo build --release --locked && cargo xtask size-check target/release/debaser
```

**What you should see:** cargo finishes the `release` profile, then one line like `target/release/debaser: 2.39 MB (limit 10 MB)`.

**If you see something else:** a `--locked` error means `Cargo.lock` is out of date; a size above the limit fails with exit 1 and names the binary.

**Result:** passed (agent). Expected vs actual: ✔ release profile finished (`Finished release profile in 6.91s`) ✔ `target/release/debaser: 2.39 MB (limit 10 MB)`.

### Step 2 of 11: Version and usage text (US1, US6)

**Why this step:** the usage text must equal 0.1.2's except for one added line, `recipe schema` (FR-002a). The version is 0.2.0.

**Needs:** step 1

**Run:**

```
/Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser --version && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser --help | grep -n -A1 'recipe \[--json\]'
```

**What you should see:** `debaser 0.2.0`, then the `recipe [--json]` line directly followed by `recipe schema         print the JSON Schema of recipe files`.

**If you see something else:** a missing or misplaced `recipe schema` line means the usage text drifted from the contract.

**Result:** passed (agent). ✔ `debaser 0.2.0` ✔ line 38 `recipe [--json] ...` followed by line 39 `recipe schema         print the JSON Schema of recipe files`.

### Step 3 of 11: Create a demo repository with two feature branches (US1)

**Why this step:** debaser maintains a patched build on top of an upstream. This creates an upstream repository with `main` and two branches, and a clone with an `upstream` remote, the layout debaser expects.

**Run:**

```
rm -rf /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo && mkdir -p /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo && cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo && git init -q -b main up && cd up && echo base > base.txt && git add base.txt && git -c user.name=demo -c user.email=demo@example.com -c commit.gpgsign=false commit -q -m base && git checkout -q -b feature-a && echo a > a.txt && git add a.txt && git -c user.name=demo -c user.email=demo@example.com -c commit.gpgsign=false commit -q -m "add a" && git checkout -q -b feature-b main && echo b > b.txt && git add b.txt && git -c user.name=demo -c user.email=demo@example.com -c commit.gpgsign=false commit -q -m "add b" && git checkout -q main && cd .. && git clone -q up clone && cd clone && git remote add upstream ../up && git fetch -q upstream && git branch -a
```

**What you should see:** the clone's branches: `* main`, plus `remotes/origin/feature-a`, `remotes/origin/feature-b`, `remotes/origin/main` and the same three under `remotes/upstream/`.

**If you see something else:** a commit error means git refused the commit (the `-c` options should make identity and signing irrelevant).

**Result:** passed (agent). ✔ `* main`, `remotes/origin/{feature-a,feature-b,main}`, `remotes/upstream/{feature-a,feature-b,main}`; git also lists the `HEAD ->` aliases, which the expectation did not mention.

### Step 4 of 11: Add both branches as patches and list them (US1)

**Why this step:** `add` and `list` are the everyday commands; their output must be 0.1.2's byte for byte.

**Needs:** step 3

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo/clone && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser add feature-a --description "adds a.txt" && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser add feature-b --description "adds b.txt" && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser list && grep '"version"' .git/debaser/patches.json
```

**What you should see:** `added feature-a: adds a.txt` and `added feature-b: adds b.txt`, a numbered list with both patches in that order, and `"version": 2` in `patches.json`.

**If you see something else:** a message about a missing upstream remote means step 3 did not add `upstream`.

**Result:** passed (agent). ✔ `added feature-a: adds a.txt`, `added feature-b: adds b.txt` ✔ `debaser · 2 patches, merged in this order onto upstream/main` with `1 feature-a` and `2 feature-b` ✔ `"version": 2,`. The list also prints the data, config and build paths above the table.

### Step 5 of 11: Print the recipe schema and write a local recipe (US6)

**Why this step:** `recipe schema` prints the published JSON Schema byte for byte (FR-029, SC-010), and `recipe` shows each effective value with the layer that set it.

**Needs:** step 4

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo/clone && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser recipe schema | cmp - /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/schemas/recipe-2.json && echo same && printf '#:schema https://ro14nd.de/debaser/schemas/recipe-2.json\nversion = 2\n\n[[steps]]\nname = "check"\nrun = ["sh", "-c", "sleep 1"]\n\n[[steps]]\nname = "test"\nrun = ["sh", "-c", "sleep 2"]\n' > .git/debaser/recipe.toml && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser recipe
```

**What you should see:** `same`, then the effective recipe: rows for the project and the steps `check` and `test`, each attributed to the local layer.

**If you see something else:** a `cmp` difference means the printed schema is not the published file.

**Result:** passed (agent). ✔ `same` ✔ steps `check` (`sh -c sleep 1`) and `test` (`sh -c sleep 2`), layer `local`; the `project` row (`up`) comes from the `default` layer, since the recipe does not set it.

### Step 6 of 11: A recipe typo is explained (US6)

**Why this step:** recipe errors name the file, line and key, and suggest the closest valid key, so people and agents can fix recipes quickly.

**Needs:** step 5

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo/clone && cp .git/debaser/recipe.toml ../recipe.good && printf '[[steps]]\nname = "lint"\nrun = ["true"]\nparsr = "tsc"\n' >> .git/debaser/recipe.toml && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser recipe; echo "exit $?"; cp ../recipe.good .git/debaser/recipe.toml
```

**What you should see:** `debaser: <path>/recipe.toml:<line>:1: unknown key steps[2].parsr`, then `did you mean steps[2].parser?` and `see debaser recipe schema`, then `exit 1`. The good recipe is restored afterwards.

**If you see something else:** a generic TOML error without the key path means the validation messages regressed.

**Result:** passed (agent). ✔ `debaser: <path>/recipe.toml:14:1: unknown key steps[2].parsr` ✔ `did you mean steps[2].parser?` ✔ `see debaser recipe schema` ✔ `exit 1`; the good recipe was restored.

### Step 7 of 11: Build with plain output (US1)

**Why this step:** when output is not a terminal, debaser prints plain lines, the same as 0.1.2: fetch, rebase check, merge of both patches, then the recipe steps.

**Needs:** steps 4 and 5

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo/clone && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser build > ../build.log 2>&1; echo "exit $?"; cat ../build.log
```

**What you should see:** plain progress lines (fetching upstream, merging `feature-a` and `feature-b`, running `check` and `test`), a closing line that the build succeeded with 2 patches, a report directory, and `exit 0`. No escape sequences or redrawn frames.

**If you see something else:** exit 2 means a merge conflict (should not happen, the branches touch different files); exit 3 means a step failed.

**Result:** passed (agent, second try). The first run's output matched (plain lines: fetching upstream main, feature-a, feature-b; merging both; running check and test; `built debaser on upstream d7e01df with 2 patches`; report path), but `echo "exit ${PIPESTATUS[0]}"` printed nothing: `PIPESTATUS` is bash-only and the shell was zsh. Runbook corrected (FR-026) to redirect into `../build.log` and print `$?`; the rerun printed ✔ `exit 0` and the same plain lines, no escape sequences.

### Step 8 of 11: Build again on a terminal and watch the live view (US2)

**Why this step:** on a terminal, debaser draws the live view: a header, a timeline per stage, a spinner on the running step, and a final card. It must look and behave as in 0.1.x.

**Needs:** step 7

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo/clone && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser build
```

**What you should see:** in a real terminal, a live view that redraws in place for about three seconds (fetch, rebase, merge, then `check` and `test` with a spinner), ending in a card that reports the build with 2 patches and the report path. The cursor comes back and the terminal is usable afterwards. Pressing Ctrl-C during the run would stop it with exit 130 and roll back cleanly.

**If you see something else:** garbled lines, a frozen spinner, or a hidden cursor after the run point at the live-view port.

**Result:** passed (user, in their own terminal). The live view redrew in place, ended in the card, and the cursor came back. (The command reached the remote user's clipboard by OSC 52 written to Claude Code's tty, since `pbcopy` filled the wrong machine's clipboard.)

### Step 9 of 11: Check status (US1, US3)

**Why this step:** `status` shows each patch's state and how far upstream moved; the port computes it with far fewer git processes (34 instead of 94 for ten patches).

**Needs:** step 7

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo/clone && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser status
```

**What you should see:** both patches listed as part of the last build on upstream `main`, with upstream not moved since the build.

**If you see something else:** a lock message means another build is still running in this clone.

**Result:** passed (agent). ✔ `debaser · no run in progress · upstream upstream/main @ d7e01df`, `0 upstream commits since the last build` ✔ `feature-a` and `feature-b`: `✓ clean`, `✓ up to date`, behind 0, checks `pass`.

### Step 10 of 11: Parallel fetch (US3)

**Why this step:** 0.1.x fetched one remote after another; the port fetches up to eight at once. The test fetches eight patches from eight remotes that each take one second.

**Needs:** step 1

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port && cargo test --locked --test fetch_timing -- --nocapture 2>&1 | grep -E 'fetch phase took|test result'
```

**What you should see:** `the fetch phase took 1.xs` (well under the 3 s limit; sequential would take about 8 s), then `test result: ok`.

**If you see something else:** a time near 8 s means the fetches ran one after another.

**Result:** passed (agent). ✔ `the fetch phase took 1.35181625s` (limit 3 s) ✔ `test result: ok. 38 passed`.

### Step 11 of 11: Refuse 0.1.x state (US4)

**Why this step:** 0.2.0 does not read 0.1.x files. It must refuse, print the exact `mv` to start afresh, and change nothing.

**Needs:** steps 1 and 3; debaser 0.1.x at `~/.local/bin/debaser`

**Run:**

```
cd /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/specs/006-rust-port/.walkthrough/demo && rm -rf old && git clone -q up old && cd old && git remote add upstream ../up && git fetch -q upstream && ~/.local/bin/debaser --version && ~/.local/bin/debaser add feature-a && find .git/debaser -type f -exec shasum {} + > ../before.txt && /Users/rhuss/Development/context-engineering/debaser/.claude/worktrees/006-rust-port/target/release/debaser list; echo "exit $?"; find .git/debaser -type f -exec shasum {} + | diff ../before.txt - && echo unchanged
```

**What you should see:** `debaser 0.1.1` and its `added feature-a` line, then the refusal: `<path>/.git/debaser holds state from debaser 0.1.x (patches.json has version 1), which this version does not read`, the advice to finish stopped runs, the exact `mv <dir> <dir>.0.1` command and `debaser add <source>`; then `exit 1` and `unchanged`.

**If you see something else:** exit 0 or a changed file means the new binary read or rewrote 0.1.x state.

**Result:** passed (agent). ✔ `debaser 0.1.1`, `added feature-a: feature-a` ✔ `<path>/.git/debaser holds state from debaser 0.1.x (patches.json has version 1), which this version does not read`, the advice line, `mv <path>/.git/debaser <path>/.git/debaser.0.1` and `debaser add <source>` ✔ `exit 1` ✔ `unchanged`.

## Not covered here

- **Release pipeline (US5).** A real release needs a tag and publishes assets; the dry run (quickstart step 9) passed in run 15 (GitHub Actions run 47390588682) and was skipped for this run by the maintainer.
- **Startup time (SC-005).** Needs `sudo purge` in a plain terminal for cold starts; measured in run 16 (`measurements.md`: warm 4.4 ms, cold 8.7 ms).
- **Harness, conflicts, stops and rollback.** They need a coding-agent harness or scripted conflicts; the 115 parity scenarios cover them against 0.1.x recordings.

## Coverage

- US1 (same tool, small download): steps 1, 2, 3, 4, 7, 9
- US2 (live view): step 8
- US3 (faster builds): steps 9 and 10
- US4 (upgrade break): step 11
- US5 (release channels): not covered here, see above
- US6 (recipes): steps 2, 5, 6

## Results

11 steps: 11 passed, 0 failed, 0 skipped (2026-12-05, macOS, release binary from `c4c7bd6`).

The port works as a user meets it: a 2.39 MB binary with 0.1.x's commands and usage plus the `recipe schema` line; `add`, `list`, plain and live builds, and `status` on a demo repository with two patches; the recipe schema printed byte for byte and a typo explained with file, line and the closest key; eight one-second fetches in 1.35 s; and 0.1.x state refused with the exact `mv` and left untouched. One runbook command was wrong (a bash-only exit capture in step 7) and was corrected. The release pipeline, the startup measurement and the harness paths are covered elsewhere (see "Not covered here").
