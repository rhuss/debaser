---
runbook_version: 1
feature: 011-older-copy-worktrees
status: drafted
mode: light
steps_total: 10
step_results: pending,pending,pending,pending,pending,pending,pending,pending,pending,pending
drafted_at: 426302f
drafted_fingerprint: d5a2edeaa232fd8050c700375277373ea6a6a9b2e7640a74da6e81cc748e32c9
tested_at:
tested_fingerprint:
updated: 2026-12-13
---

# Try it: Older copies in worktrees, and notes that say what to do

<!-- runbook-status -->
> **Status:** drafted · 0 of 10 steps · Mode: light · Drafted at 426302f · 2026-12-13
<!-- /runbook-status -->

## What you're testing

Own branches that another machine rebased and force-pushed leave older copies behind. Spec 008 taught debaser to take origin's copy, but a copy checked out in a worktree is never moved, and its note was a long sentence with an absolute path and a 40-character commit id that the live view cut off. This feature makes those notes short and clear about severity, collects every command that is still needed in one block at the end of a run (and in `report.md` and `debaser status`), recognizes a branch rebased past changed surroundings as an older copy, and lets `--in-worktree` move a clean worktree that holds an older copy.

The journey:

1. build debaser from this branch and set up a throwaway world: `upstream` and `fork` repositories, machine A (`a`, where debaser runs) with three own branches, and machine B (`b`) that rebases two of them and pushes a different commit to the third;
2. read `debaser status`: dim older copies, an amber divergence, and the block with commands;
3. build, and read the short warning and the end block; check `report.md`;
4. watch the rows in the live view;
5. paste a printed command and see it work;
6. let `--in-worktree` move the worktree, then see it refuse a worktree with uncommitted changes;
7. take origin's copy of the diverged branch with its printed command.

Run every command from the root of this worktree (the directory that holds `Cargo.toml`). Each command runs in a subshell, so your shell stays where it is. The commands set `NO_COLOR=1` so debaser prints its plain output instead of the live view, and read standard input from `/dev/null` so it never stops to ask.

## Test environment

No fixtures. Step 2 creates the world in a fresh temporary directory (`mktemp -d` under `$TMPDIR`) and writes its path to `specs/011-older-copy-worktrees/.walkthrough/world-dir` (the scratch folder ignores itself). The world holds `bin/debaser`, a link to the binary Step 1 builds into `/private/tmp/claude-501/s/089367156551/scratchpad/tgt-011/release/debaser`. git must have `user.name` and `user.email` configured, and `jq` and `rg` must be installed.

Remove the world afterwards with `rm -rf "$(cat specs/011-older-copy-worktrees/.walkthrough/world-dir)" specs/011-older-copy-worktrees/.walkthrough/world-dir`.

## Steps

### Step 1 of 10: Build debaser from this branch

**Why this step:** every later step runs the debaser binary built from this worktree, not an installed one.

**Run:**

```
CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-011 nice -n 15 cargo build --release && /private/tmp/claude-501/s/089367156551/scratchpad/tgt-011/release/debaser --version && git rev-parse --short=7 HEAD
```

**What you should see:** cargo ends with `Finished` for the `release` profile, then `debaser 0.2.2-dev+` followed by a seven-character commit id, and that same id on the last line.

**If you see something else:** a compile error means the branch does not build here; stop. A `.dirty` suffix means the worktree has uncommitted source changes.

**Result:**

### Step 2 of 10: Machine A: three own branches, one checked out in a worktree

**Why this step:** it creates the world. `seed` plays upstream's maintainers; `a` has `upstream` and `origin` (the fork) as remotes and three own branches pushed to the fork and carried as patches: `fix-one` (a new file), `fix-two` (changes line 5 of `notes.txt`) and `fix-three` (a new file). `fix-one` is checked out in the worktree `wt/fix-one` inside `a`, like an agent's worktree under `.claude/worktrees/`.

**Needs:** Step 1.

**Run:**

```
(cd "$(mktemp -d "${TMPDIR:-/tmp}/debaser-011.XXXXXX")" && pwd -P) > specs/011-older-copy-worktrees/.walkthrough/world-dir && (cd "$(cat specs/011-older-copy-worktrees/.walkthrough/world-dir)" && mkdir bin gh && ln -s /private/tmp/claude-501/s/089367156551/scratchpad/tgt-011/release/debaser bin/debaser && git init -q --bare -b main gh/upstream.git && git init -q --bare -b main gh/fork.git && git clone -q gh/upstream.git seed && (cd seed && printf 'l1\nl2\nl3\nl4\nl5\nl6\n' > notes.txt && git add notes.txt && git commit -qm base && git push -q origin main) && git clone -q -o upstream gh/upstream.git a && cd a && git remote add origin "$(cd .. && pwd -P)/gh/fork.git" && git push -q origin main && git switch -qc fix-one main && echo one > fix-one.txt && git add fix-one.txt && git commit -qm "fix-one: change" && git push -q origin fix-one && git switch -qc fix-two main && sed -i.bak 's/^l5$/l5 fixed/' notes.txt && rm notes.txt.bak && git commit -qam "fix-two: change" && git push -q origin fix-two && git switch -qc fix-three main && echo three > fix-three.txt && git add fix-three.txt && git commit -qm "fix-three: change" && git push -q origin fix-three && git switch -q main && mkdir -p .git/debaser && printf 'version = 2\nreplace_steps = true\n\n[[steps]]\nname = "check"\nrun = ["true"]\n' > .git/debaser/recipe.toml && NO_COLOR=1 ../bin/debaser add fix-one "carry: fix one" < /dev/null && NO_COLOR=1 ../bin/debaser add fix-two "carry: fix two" < /dev/null && NO_COLOR=1 ../bin/debaser add fix-three "carry: fix three" < /dev/null && git worktree add -q wt/fix-one fix-one && git worktree list)
```

**What you should see:** three `added fix-…: carry: fix …` lines, then `git worktree list` with two entries: `a` on `[main]` and `a/wt/fix-one` on `[fix-one]`.

**If you see something else:** `No such file or directory` for `bin/debaser` means Step 1 did not produce the binary; a git error about the author identity means `user.name` or `user.email` is not set.

**Result:**

### Step 3 of 10: Machine B rebases two branches; both machines change the third

**Why this step:** it creates the three situations. Upstream changes line 3 of `notes.txt`, which sits in `fix-two`'s context lines but does not conflict with it. Machine B rebases `fix-one` and `fix-two` onto it and force-pushes them, so A's copies are older copies; `fix-two`'s rebased commit adds and removes the same lines but shows a different context line (US2). B also pushes a new commit to `fix-three`, and A makes a different local commit on `fix-three`: a real divergence.

**Needs:** Step 2.

**Run:**

```
(cd "$(cat specs/011-older-copy-worktrees/.walkthrough/world-dir)" && (cd seed && sed -i.bak 's/^l3$/l3 upstream/' notes.txt && rm notes.txt.bak && git commit -qam "upstream changes l3" && git push -q origin main) && git clone -q -o upstream gh/upstream.git b && cd b && git remote add origin "$(cd .. && pwd -P)/gh/fork.git" && git fetch -q origin && git switch -qc fix-one origin/fix-one && git rebase -q upstream/main && git push -q -f origin fix-one && git switch -qc fix-two origin/fix-two && git rebase -q upstream/main && git push -q -f origin fix-two && git switch -qc fix-three origin/fix-three && echo origin-side > origin-side.txt && git add origin-side.txt && git commit -qm "fix-three: origin side" && git push -q origin fix-three && cd ../a && git switch -q fix-three && echo local > local.txt && git add local.txt && git commit -qm "fix-three: local work" && git switch -q main && git fetch -q origin && git fetch -q upstream && git show -U3 origin/fix-two | rg '^[ +-]l[0-9]')
```

**What you should see:** the lines of origin's `fix-two` commit around its change: context lines ` l2`, ` l3 upstream`, ` l4`, then `-l5`, `+l5 fixed`, then ` l6`. The context line ` l3 upstream` is what used to make debaser call this branch diverged.

**If you see something else:** a rebase conflict means the upstream change touched line 5; ` l3` without `upstream` means the rebase did not pick up the upstream change.

**Result:**

### Step 4 of 10: Status: dim older copies, an amber divergence, and the commands (US1, US2)

**Why this step:** `debaser status` reads what git recorded of `origin` and tells you what the next build does. Older copies are not a warning; the divergence is; the block lists the commands, with the worktree path relative to where you ran it (FR-015, FR-017).

**Needs:** Step 3.

**Run:**

```
(cd "$(cat specs/011-older-copy-worktrees/.walkthrough/world-dir)/a" && NO_COLOR=1 ../bin/debaser status < /dev/null; ../bin/debaser status --json < /dev/null | jq -c '.patches[] | {display, rebase}')
```

**What you should see:**
- In the OWN BRANCH column: `older copy, checked out` for `fix-one` and `older copy of origin` for `fix-two`, both without a `!`, and `! diverged from origin` for `fix-three`.
- The hint `Older copies of origin: the next build or rebase takes origin's copy.`
- The block `own branches:` with:
  - `fix-one: older copy, the next build uses origin's copy`, then `update the worktree, or build with --in-worktree once it has no uncommitted changes:`, then on its own line `git -C wt/fix-one reset --keep` and a short commit id;
  - `fix-three: diverged, the next build uses your local copy`, `local only:` with a short id and `fix-three: local work`, `take origin's copy (drops the local-only commits):` with `git branch -f fix-three` and a short id, `keep the local commits (replaces origin's):` with a `git push --force-with-lease=…` line;
  - no entry for `fix-two` (the next build moves it by itself).
- Three JSON lines: `fix-one` and `fix-two` with `"rebase":"stale"`, `fix-three` with `"rebase":"diverged"`.

**If you see something else:** `fix-two` as `! diverged from origin` means the comparison still counts context lines (US2); an absolute path in the `git -C` line means the relative form is not used; a 40-character id means short ids are not resolved.

**Result:**

### Step 5 of 10: Build: one short warning, one end block (US1, US2)

**Why this step:** the build takes origin's copy of `fix-two` by itself, merges origin's copy for the held `fix-one`, merges the local `fix-three`, and prints every command that is still needed once, in one block right before `report:` (FR-013, FR-013a).

**Needs:** Step 4.

**Run:**

```
(cd "$(cat specs/011-older-copy-worktrees/.walkthrough/world-dir)/a" && NO_COLOR=1 ../bin/debaser build < /dev/null > ../build-1.txt 2>&1; echo "exit $?"; cat ../build-1.txt; echo "update command lines: $(rg -c 'git -C wt/fix-one reset --keep' ../build-1.txt)"; [ "$(git rev-parse fix-two)" = "$(git rev-parse origin/fix-two)" ] && echo "fix-two is origin's copy")
```

**What you should see:**
- `exit 0`.
- A progress line `debaser: taking origin's copy of fix-two (` with two short ids.
- One warning line `warning: fix-three: diverged from origin/fix-three; using the local copy (1 local-only commit)` without commands under it.
- Right before `report:`, the block `own branches:` with `fix-one: older copy, the build used origin's copy` and its update command, `fix-two: took origin's copy (… to …)` with `undo:` and `git branch -f fix-two` plus a short id, and `fix-three: diverged, the build used your local copy` with the local-only commit and both ways out.
- `update command lines: 1` (each command appears once).
- `fix-two is origin's copy`.

**If you see something else:** a second copy of a command (count 2) means the old notes are still printed next to the block; `; undo:` after the progress line means the inline undo was not removed.

**Result:**

### Step 6 of 10: report.md has the block with absolute paths (US1)

**Why this step:** `report.md` is read later and from anywhere, so its commands name the worktree by its absolute path (FR-014, FR-015).

**Needs:** Step 5.

**Run:**

```
(cd "$(cat specs/011-older-copy-worktrees/.walkthrough/world-dir)/a" && sed -n '/^## Own branches/,/^## [A-NP-Z]/p' .git/debaser/reports/latest/report.md)
```

**What you should see:** a `## Own branches` section with the same three entries as the terminal block; the `fix-one` command reads `git -C ` followed by the absolute path of `a/wt/fix-one` (starting with `/`), and commands sit in code lines.

**If you see something else:** no section means the report does not get the block; `wt/fix-one` without a leading `/` means the report uses the terminal's relative form.

**Result:**

### Step 7 of 10: The rows in the live view (US1)

**Why this step:** the live view shows one short row per branch, without a path or command: dim for an older copy, amber for the divergence (FR-009 to FR-012, SC-002, SC-005).

**Needs:** Step 6.

**Do:**

1. Open a terminal window about 100 columns wide.
2. `cd` into the world's `a` directory (`cd "$(cat specs/011-older-copy-worktrees/.walkthrough/world-dir)/a"` from this worktree's root).
3. Run `../bin/debaser build --rebase all` and watch the rebase stage while it runs, then read the end card.

**What you should see:** in the rebase stage, `fix-one` reads `older copy, building origin's` in a dim color and `fix-three` reads `diverged, building your local copy (1 local-only commit)` in amber, each on a single line with nothing cut off by `…`. The stage summary counts `1 older copy` and `1 diverged` apart. The end card shows the block with each command on a line of its own, whole.

**If you see something else:** a row that wraps onto a second line or ends in `…` means a path or command still reaches the row; both rows in the same color means the severity is not shown.

**Result:**

### Step 8 of 10: Paste the printed update command (US1)

**Why this step:** a printed command must run as it is, from the directory debaser ran in, and do what its label says (SC-003).

**Needs:** Step 5.

**Run:**

```
(cd "$(cat specs/011-older-copy-worktrees/.walkthrough/world-dir)/a" && NO_COLOR=1 ../bin/debaser status < /dev/null | rg -m1 -o 'git -C wt/fix-one reset --keep \S+' > ../paste-1.txt && cat ../paste-1.txt && sh ../paste-1.txt && [ "$(git -C wt/fix-one rev-parse HEAD)" = "$(git rev-parse origin/fix-one)" ] && echo "wt/fix-one is at origin's copy" && NO_COLOR=1 ../bin/debaser status < /dev/null | rg -c 'fix-one: older copy' || echo "no older-copy entry for fix-one")
```

**What you should see:** the command line (`git -C wt/fix-one reset --keep` and a short id), then `wt/fix-one is at origin's copy`, then `0` and `no older-copy entry for fix-one`.

**If you see something else:** `fatal: ambiguous argument` means the short id does not resolve; `error: Entry … would be overwritten` means the worktree had changes.

**Result:**

### Step 9 of 10: `--in-worktree` moves a clean worktree (US3)

**Why this step:** with `--in-worktree`, debaser itself moves a worktree that holds an older copy and has no uncommitted changes, and the block then lists only the undo command (FR-004, FR-007, FR-016).

**Needs:** Step 8.

**Run:**

```
(cd "$(cat specs/011-older-copy-worktrees/.walkthrough/world-dir)" && (cd seed && echo up2 > up2.txt && git add up2.txt && git commit -qm "upstream moves on" && git push -q origin main) && (cd b && git fetch -q upstream && git switch -q fix-one && git rebase -q upstream/main && git push -q -f origin fix-one) && cd a && git -C wt/fix-one rev-parse --short=7 HEAD > ../before-move.txt && NO_COLOR=1 ../bin/debaser build --in-worktree --rebase all < /dev/null > ../build-2.txt 2>&1; echo "exit $?"; rg 'fix-one' ../build-2.txt; echo "worktree was at $(cat ../before-move.txt), now at $(git -C wt/fix-one rev-parse --short=7 HEAD), fork has $(git rev-parse --short=7 origin/fix-one)")
```

**What you should see:**
- `exit 0`.
- A progress line `debaser: taking origin's copy of fix-one in wt/fix-one (` with two short ids.
- In the block: `fix-one: took origin's copy (… to …)`, `undo:`, and `git -C wt/fix-one reset --keep` with the old short id; no `update the worktree` line for `fix-one`.
- The last line shows the worktree's new id equal to the fork's id, and different from where it was.

**If you see something else:** `older copy, the build used origin's copy` for `fix-one` means `--in-worktree` did not move it; a changed worktree id that differs from the fork's means the worktree was rebased onto something else.

**Result:**

### Step 10 of 10: A worktree with uncommitted changes is left alone; take origin's copy of the divergence (US3, US1)

**Why this step:** `--in-worktree` never touches a worktree with uncommitted changes to tracked files; the block tells you to stash first (FR-005). Then the divergence's first way out, pasted from the status block, makes `fix-three` origin's copy (SC-003).

**Needs:** Step 9.

**Run:**

```
(cd "$(cat specs/011-older-copy-worktrees/.walkthrough/world-dir)" && (cd seed && echo up3 > up3.txt && git add up3.txt && git commit -qm "upstream moves again" && git push -q origin main) && (cd b && git fetch -q upstream && git rebase -q upstream/main && git push -q -f origin fix-one) && cd a && echo edited >> wt/fix-one/fix-one.txt && NO_COLOR=1 ../bin/debaser build --in-worktree --rebase all < /dev/null > ../build-3.txt 2>&1; echo "exit $?"; rg -A2 'fix-one: older copy' ../build-3.txt; git -C wt/fix-one status --short; git -C wt/fix-one checkout -q -- fix-one.txt && NO_COLOR=1 ../bin/debaser status < /dev/null | rg -m1 -o 'git branch -f fix-three \S+' > ../paste-2.txt && cat ../paste-2.txt && sh ../paste-2.txt && [ "$(git rev-parse fix-three)" = "$(git rev-parse origin/fix-three)" ] && echo "fix-three is origin's copy")
```

**What you should see:**
- `exit 0`.
- `fix-one: older copy, the build used origin's copy; uncommitted changes in the worktree`, then `stash the changes, then update the worktree:`, then the `git -C wt/fix-one reset --keep` line.
- ` M fix-one.txt` (the edit is still there).
- The `git branch -f fix-three` command with a short id, then `fix-three is origin's copy`.

**If you see something else:** a missing ` M fix-one.txt` means debaser touched a worktree with uncommitted changes, which must never happen; `commit or stash` in the label means the old advice is still printed.

**Result:**

## Not covered here

- **A worktree rebasing or bisecting the branch, a failed move, and a stopped run's block in `report.md`:** they need a rebase or bisect left in progress or a git failure at the right moment; the integration tests in `crates/debaser/tests/integration/origin_copy.rs` cover them.
- **Rebasing off (`--rebase off`):** the same block appears, built from the fetch's data; covered by the integration tests.

## Coverage

- **US1** (rows and the end block): Steps 4, 5, 6, 7, 8 and 10.
- **US2** (rebased past changed surroundings): Steps 3, 4 and 5 (`fix-two`).
- **US3** (`--in-worktree`): Steps 9 and 10.

## Results
