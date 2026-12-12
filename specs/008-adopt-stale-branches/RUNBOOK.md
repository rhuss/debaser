---
runbook_version: 1
feature: 008-adopt-stale-branches
status: drafted
mode: light
steps_total: 16
step_results: pending,pending,pending,pending,pending,pending,pending,pending,pending,pending,pending,pending,pending,pending,pending,pending
drafted_at: ce62c44
drafted_fingerprint: 5c73265860b2cb3ce8bd0fd691261c49b5e352beeadcbeaccddafd24b580a3ce
tested_at:
tested_fingerprint:
updated: 2026-12-12
---

# Try it: Adopt stale own branches from origin

<!-- runbook-status -->
> **Status:** drafted · 0 of 16 steps · Mode: light · Drafted at ce62c44 · 2026-12-12
<!-- /runbook-status -->

## What you're testing

When the same own branches are worked on from two machines, one machine rebases them and force-pushes them to `origin`, and the other keeps its older local copies. debaser used to leave such a branch alone as "diverged" and then build from the stale local copy. Now it recognizes a local branch whose every commit is already on `origin` (an older copy), takes origin's copy, says so in one line with an undo command, and builds origin's version. A branch checked out in a worktree is never moved: the build merges origin's commit and the note prints the `git -C <worktree> reset --keep` command that updates it. A real divergence (local commits origin does not have) is still left alone, but the note now lists the local-only commits and two copyable ways out. `debaser status` shows an older copy as `stale` before any run.

The journey follows the two-machine story:

1. build debaser from this branch and set up a throwaway world: an `upstream` and a `fork` repository, machine A (`a`, where debaser runs) with two own branches `fix-one` and `fix-two`, and machine B (`b`) that rebases both and force-pushes them;
2. ask `debaser status` what the next run will do;
3. build, and see both branches replaced by origin's copies;
4. undo a move with the printed command, and see that `debaser rollback` leaves a move in place;
5. check out an older copy in a worktree and see that it is never moved, then run the printed command that updates it;
6. build with rebasing off, once successfully and once with a fetch that fails;
7. make `fix-two` really diverge, read the note in `rebase` and `build`, overflow it with more than five local-only commits, and follow each of the two printed ways out.

Run every command from the root of this worktree (the directory that holds `Cargo.toml`). Each command runs in a subshell, so your shell stays where it is. The commands set `NO_COLOR=1` so debaser prints its plain output instead of the live view, and read standard input from `/dev/null` so it never stops to ask a question.

## Test environment

No fixtures. Step 2 creates the world in a fresh temporary directory (`mktemp -d` under `$TMPDIR`), never inside one of your repositories, and writes its path to `specs/008-adopt-stale-branches/.walkthrough/world-dir` (the scratch folder ignores itself). The world holds `bin/debaser`, a link to the binary that Step 1 builds into `/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008/release/debaser`. git must have `user.name` and `user.email` configured, and `jq` must be installed.

Remove the world afterwards with `rm -rf "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)" specs/008-adopt-stale-branches/.walkthrough/world-dir`.

## Steps

### Step 1 of 16: Build debaser from this branch

**Why this step:** every later step runs the debaser binary built from this worktree, not an installed one.

**Run:**

```
CARGO_TARGET_DIR=/private/tmp/claude-501/s/823575964022/scratchpad/tgt-008 nice -n 15 cargo build --release && /private/tmp/claude-501/s/823575964022/scratchpad/tgt-008/release/debaser --version && git rev-parse --short=7 HEAD
```

**What you should see:** cargo ends with `Finished` for the `release` profile, then `debaser 0.2.1-dev+` followed by a seven-character commit id, and that same id on the last line (this worktree's HEAD).

**If you see something else:** a compile error means the branch does not build on this machine; stop here. A `.dirty` suffix on the version means the worktree has uncommitted changes to the sources, so the binary is not exactly this commit.

**Result:**

### Step 2 of 16: Machine A: two own branches carried as patches

**Why this step:** it creates the world: bare repositories `gh/upstream.git` and `gh/fork.git`, a `seed` clone that plays upstream's maintainers, and machine A's clone `a` with `upstream` and `origin` (the fork) as remotes, two own branches pushed to the fork, both carried as patches, and a one-step stand-in recipe. It saves the two branches' commits in `old-commits` for later comparisons.

**Needs:** Step 1.

**Run:**

```
(cd "$(mktemp -d "${TMPDIR:-/tmp}/debaser-008.XXXXXX")" && pwd -P) > specs/008-adopt-stale-branches/.walkthrough/world-dir && (cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)" && mkdir bin gh && ln -s /private/tmp/claude-501/s/823575964022/scratchpad/tgt-008/release/debaser bin/debaser && git init -q --bare -b main gh/upstream.git && git init -q --bare -b main gh/fork.git && git clone -q gh/upstream.git seed && (cd seed && echo one > a.txt && git add a.txt && git commit -qm base && git push -q origin main) && git clone -q -o upstream gh/upstream.git a && cd a && git remote add origin "$(cd .. && pwd -P)/gh/fork.git" && git push -q origin main && git switch -qc fix-one main && echo one > fix-one.txt && git add fix-one.txt && git commit -qm "fix-one: change" && git push -q origin fix-one && git switch -qc fix-two main && echo two > fix-two.txt && git add fix-two.txt && git commit -qm "fix-two: change" && git push -q origin fix-two && git switch -q main && mkdir -p .git/debaser && printf 'version = 2\nreplace_steps = true\n\n[[steps]]\nname = "check"\nrun = ["true"]\n' > .git/debaser/recipe.toml && NO_COLOR=1 ../bin/debaser add fix-one "carry: fix one" < /dev/null && NO_COLOR=1 ../bin/debaser add fix-two "carry: fix two" < /dev/null && git rev-parse fix-one fix-two > ../old-commits && pwd && cat ../old-commits)
```

**What you should see:** `added fix-one: carry: fix one` and `added fix-two: carry: fix two`, then the path of `a` (a directory named `debaser-008.` plus six random characters, ending in `/a`), then two full commit ids: the old commits of `fix-one` and `fix-two`.

**If you see something else:** `debaser: No such file or directory` (or `not found`) means Step 1 did not produce the binary; a git error about the author identity means `user.name` or `user.email` is not set; `there is no upstream remote` means the clone did not name its remote `upstream`.

**Result:**

### Step 3 of 16: Machine B rebases both branches and force-pushes them

**Why this step:** this is the situation the feature is for. Upstream moves on, the other machine rebases `fix-one` and `fix-two` onto it and force-pushes them, and machine A still has the old copies. Every commit on A's branches now exists on the fork in rebased form.

**Needs:** Step 2.

**Run:**

```
(cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)" && (cd seed && echo up > up.txt && git add up.txt && git commit -qm "upstream moves on" && git push -q origin main) && git clone -q -o upstream gh/upstream.git b && cd b && git remote add origin "$(cd .. && pwd -P)/gh/fork.git" && git fetch -q origin && git switch -qc fix-one origin/fix-one && git rebase -q upstream/main && git push -q -f origin fix-one && git switch -qc fix-two origin/fix-two && git rebase -q upstream/main && git push -q -f origin fix-two && cd ../a && echo "A has: $(git rev-parse --short=7 fix-one fix-two | tr '\n' ' ')" && echo "fork has: $(git ls-remote origin refs/heads/fix-one refs/heads/fix-two | cut -c1-7 | tr '\n' ' ')")
```

**What you should see:** two lines, `A has:` and `fork has:`, each with two short ids (`fix-one`, then `fix-two`). The ids on the two lines differ: the fork holds the rebased commits.

**If you see something else:** a rejected push means the fork's branches were not pushed in Step 2; the same ids on both lines mean the rebase did nothing (upstream did not move).

**Result:**

### Step 4 of 16: Status names the older copies before any run (US3)

**Why this step:** `debaser status` tells you ahead of time what the next run will do, and moves nothing (FR-009). It reads what git recorded of `origin` and never fetches, so the step fetches first.

**Needs:** Step 3.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; git fetch -q origin && git fetch -q upstream && ../bin/debaser status < /dev/null; ../bin/debaser status --json < /dev/null | jq -c '.patches[] | {display, rebase, rebaseDetail}'; git rev-parse fix-one fix-two | diff - ../old-commits && echo "nothing moved")
```

**What you should see:**
- A table whose `fix-one` and `fix-two` rows show `! older copy of origin` in the OWN BRANCH column (not `! diverged from origin`).
- Below the table, the hint `Older copies of origin: the next build or rebase takes origin's copy.`
- Two JSON lines: `{"display":"fix-one","rebase":"stale","rebaseDetail":{"kind":"stale"}}` and the same for `fix-two`.
- `nothing moved` on the last line.

**If you see something else:** `! diverged from origin` means status does not recognize the older copy; no OWN BRANCH state at all means status did not see the fork (check `git remote -v` in `a`); a `diff` output before the last line means status moved a branch, which would be a bug.

**Result:**

### Step 5 of 16: A build takes origin's copy (US1)

**Why this step:** the core promise (US1 scenario 1, SC-001): one `debaser build` replaces both stale branches with origin's copies and builds them, with no command typed by hand before it, and reports each move with its undo (FR-004).

**Needs:** Step 4.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; ../bin/debaser build < /dev/null; echo "exit=$?"; for b in fix-one fix-two; do echo "$b: local $(git rev-parse $b), fork $(git ls-remote origin refs/heads/$b | cut -f1)"; done; git reflog -2 fix-one; jq -c '.result.patches[] | {display, replacedLocal}' .git/debaser/reports/latest/result.json; cat ../old-commits)
```

**What you should see:**
- Progress lines `debaser: taking origin's copy of fix-one (<old> to <new>)` and the same for `fix-two`, with the short ids from Step 3's `A has:` and `fork has:` lines.
- A summary starting `debaser: built debaser on upstream ... with 2 patches`, then `  took origin's copy of fix-one (<old> to <new>); undo: git branch -f fix-one <old full id>` and the same for `fix-two`, then `  merged fix-one <new> carry: fix one` and `  merged fix-two <new> carry: fix two` with the fork's short ids, and a `report:` line.
- The word `diverged` nowhere, and `exit=0`.
- For each branch, the `local` and `fork` ids are the same.
- The reflog's top entry is `fix-one@{0}: debaser: took origin's copy of fix-one`; the entry below it is the old commit (`commit: fix-one: change`). debaser keeps no ref of its own for the old commit.
- Two JSON lines whose `replacedLocal` values are the two ids in `old-commits` (printed last).

**If you see something else:** `skipped: the local branch and origin/fix-one have diverged` means the older copy was not recognized (the binary may not be this branch's); `exit=1` with a recipe error means the recipe from Step 2 is missing; `merged fix-one` with the old short id means the build used the stale copy.

**Result:**

### Step 6 of 16: Undo a move with the printed command; rollback leaves the move (US1)

**Why this step:** each move prints its own undo, which must put the branch back (US1 scenario 3, SC-004). `debaser rollback` does not undo a move, as it does not undo a rebase (FR-005).

**Needs:** Step 5.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; sed -n "s/.*took origin's copy of fix-one .*; undo: //p" .git/debaser/reports/latest/report.md | head -1 > ../undo-fix-one && cat ../undo-fix-one && sh -c "$(cat ../undo-fix-one)" && echo "after undo: $(git rev-parse fix-one)" && ../bin/debaser status < /dev/null | grep '^fix-one' && ../bin/debaser build < /dev/null 2>/dev/null | grep "took origin's copy"; ../bin/debaser rollback < /dev/null; echo "exit=$?"; echo "after rollback: $(git rev-parse fix-one), fork $(git ls-remote origin refs/heads/fix-one | cut -f1)")
```

**What you should see:**
- The undo command from the report, `git branch -f fix-one ` plus the first id of `old-commits`.
- `after undo:` with that same old id.
- The status row of `fix-one` showing `! older copy of origin` again.
- The rebuild's line `  took origin's copy of fix-one (...)` (only `fix-one`; `fix-two` is already origin's).
- `debaser: rolled back to debaser-prev (...)` and `exit=0`.
- `after rollback:` with the fork's id twice: the rollback restored the previous build and left `fix-one` where the build moved it.

**If you see something else:** an empty first line means the report has no move line for `fix-one` (look in `.git/debaser/reports/latest/report.md`); `after rollback:` with the old id means rollback undid the move, which the spec rules out.

**Result:**

### Step 7 of 16: An older copy checked out in a worktree is never moved (US1, US3)

**Why this step:** debaser never moves a branch a worktree has checked out and never touches another worktree's files (FR-003). The build still merges origin's commit, and the note gives the command that updates the branch and the worktree. Status says the same before the run (FR-009).

**Needs:** Step 6.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; git branch -f fix-one "$(head -1 ../old-commits)" && git worktree add -q ../a-fix-one fix-one && ../bin/debaser build < /dev/null; echo "exit=$?"; echo "fork fix-one: $(git ls-remote origin refs/heads/fix-one | cut -f1)"; echo "branch $(git rev-parse fix-one), worktree $(git -C ../a-fix-one rev-parse HEAD)"; ../bin/debaser status < /dev/null)
```

**What you should see:**
- No `taking origin's copy of fix-one` progress line and no `took origin's copy of fix-one` summary line.
- In the summary, `  fix-one: skipped: the local branch is an older copy of origin/fix-one; a build merges origin's copy and leaves the branch and its worktree as they are: it is checked out in <world>/a-fix-one; update both with: git -C <world>/a-fix-one reset --keep <fork's fix-one id>`, where `<world>` is the path in `world-dir`.
- `  merged fix-one <fork's short id> carry: fix one` (origin's commit, not the old one), and `exit=0`.
- `branch` and `worktree` both show the old id (the first line of `old-commits`).
- In the status table, `fix-one` shows `! older copy, checked out`, and below it the hint `fix-one: the local branch is an older copy of origin/fix-one; a build merges origin's copy and leaves the branch and its worktree as they are: it is checked out in ...; update both with: git -C ... reset --keep ...`.

**If you see something else:** a `took origin's copy of fix-one` line, or `branch` showing the fork's id, means a checked-out branch was moved (a bug); `merged fix-one` with the old short id means the build merged the stale copy.

**Result:**

### Step 8 of 16: The printed command updates the branch and its worktree (US1)

**Why this step:** the note's command is meant to be copied and run as printed. It moves the branch and the worktree's files together, and refuses to overwrite uncommitted changes (`reset --keep`).

**Needs:** Step 7.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; ../bin/debaser status < /dev/null | sed -n 's/.*update both with: //p' | head -1 > ../update-fix-one && cat ../update-fix-one && sh -c "$(cat ../update-fix-one)" && echo "branch $(git rev-parse fix-one), worktree $(git -C ../a-fix-one rev-parse HEAD), fork $(git ls-remote origin refs/heads/fix-one | cut -f1)" && echo "worktree changes: [$(git -C ../a-fix-one status --short)]" && echo "older copy lines in the next build: $(../bin/debaser build < /dev/null 2>&1 | grep -c 'older copy')")
```

**What you should see:** the command `git -C <world>/a-fix-one reset --keep <fork's fix-one id>`, then `branch`, `worktree` and `fork` all with the same id, `worktree changes: []`, and `older copy lines in the next build: 0`.

**If you see something else:** an empty first line means status printed no update command (compare with Step 7's status output); `error: Entry ... would be overwritten` means the worktree had changes, which `reset --keep` protects.

**Result:**

### Step 9 of 16: With rebasing off, the build takes origin's copy too (US1)

**Why this step:** with `--rebase off` there is no rebase phase, so the merge phase must not merge the stale copy either (US1 scenario 4, FR-006). The move happens after every patch was fetched and before the integration branch is reset, and `result.json` records it without a `rebase` key (FR-010).

**Needs:** Step 8.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; git worktree remove ../a-fix-one && git branch -f fix-one "$(head -1 ../old-commits)" && ../bin/debaser build --rebase off < /dev/null 2> ../err.txt; echo "exit=$?"; grep -n -e "taking origin's copy" -e "resetting" ../err.txt; jq -c '.result.patches[] | {display, replacedLocal, rebaseKey: has("rebase")}' .git/debaser/reports/latest/result.json)
```

**What you should see:**
- The summary's first line `debaser: built debaser on upstream ... with 2 patches`, and right after it `  took origin's copy of fix-one (<old> to <new>); undo: git branch -f fix-one <old full id>`; `exit=0`.
- Two numbered lines from the progress log: `debaser: taking origin's copy of fix-one (...)` with a smaller line number than `debaser: resetting debaser to upstream/main`.
- `{"display":"fix-one","replacedLocal":"<old full id>","rebaseKey":false}` and `{"display":"fix-two","replacedLocal":null,"rebaseKey":false}`.

**If you see something else:** `fatal: ... contains modified or untracked files` from `worktree remove` means Step 8 left changes in the worktree; a `resetting` line before the `taking` line means the move happens too late; no move line means `--rebase off` merged the stale copy.

**Result:**

### Step 10 of 16: A build whose fetch fails moves nothing (US1)

**Why this step:** with rebasing off, the move waits until every patch was fetched, so a build that fails while fetching leaves every branch as it was (FR-006).

**Needs:** Step 9.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; ../bin/debaser add no-such-branch "missing" < /dev/null && git branch -f fix-one "$(head -1 ../old-commits)" && ../bin/debaser build --rebase off < /dev/null; echo "exit=$?"; echo "fix-one: $(git rev-parse fix-one)"; head -1 ../old-commits; ../bin/debaser remove no-such-branch --reason "walkthrough" < /dev/null)
```

**What you should see:** `added no-such-branch: missing`; the build fails on fetching `no-such-branch`, with no `taking origin's copy` line and no `resetting` line, and `exit=1`; the `fix-one:` id equals the old id printed below it; the last line confirms that `no-such-branch` was removed.

**If you see something else:** `exit=0` means the missing branch did not fail the fetch; a `taking origin's copy of fix-one` line, or a `fix-one:` id that differs from the old one, means the failed build moved a branch.

**Result:**

### Step 11 of 16: A real divergence: rebase names the local-only commit and two ways out (US2)

**Why this step:** when the local branch has a commit origin does not have, only you can decide which side wins. debaser still leaves the branch alone, but the note now lists the local-only commits and two commands to copy (US2 scenario 1, FR-007, FR-008). `fix-one` is still the old copy from Step 10, so this `rebase` also takes origin's copy of it.

**Needs:** Step 10.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)" || exit 1; (cd a && git switch -q fix-two && echo local >> fix-two.txt && git commit -qam "fix-two: local" && git switch -q main) && (cd b && git switch -q fix-two && echo remote >> fix-two.txt && git commit -qam "fix-two: remote" && git push -q origin fix-two) && cd a && git rev-parse fix-two > ../fix-two-before && ../bin/debaser rebase < /dev/null; echo "exit=$?"; echo "fork fix-two: $(git ls-remote origin refs/heads/fix-two | cut -f1)"; echo "local fix-two: $(git rev-parse --short=7 fix-two), unchanged: $(git rev-parse fix-two | cmp -s - ../fix-two-before && echo yes || echo no)")
```

**What you should see:**
- `  took origin's copy of fix-one (...)` for `fix-one`.
- For `fix-two`, four lines:
  - `  fix-two: skipped: the local branch and origin/fix-two have diverged`
  - `    local only: <local short id> fix-two: local`
  - `    take origin's copy (drops the local-only commits): git branch -f fix-two <fork's fix-two id>`
  - `    keep the local commits (replaces origin's): git push --force-with-lease=refs/heads/fix-two:<fork's fix-two id> origin fix-two:refs/heads/fix-two`
- `exit=0`; the `fork fix-two:` id is the one both commands name; the `local only:` short id equals `local fix-two:`, and `unchanged: yes`.

**If you see something else:** `taking origin's copy of fix-two` means a branch with local-only work was moved (SC-002 broken, a serious bug); the old one-line `left alone` note without the block means the binary is not this branch's.

**Result:**

### Step 12 of 16: The build warns the same way and merges the local branch (US2)

**Why this step:** in the merge phase a real divergence still merges the local branch, as before, and its warning carries the same two commands (US2 scenario 2).

**Needs:** Step 11.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; ../bin/debaser build < /dev/null; echo "exit=$?"; echo "local fix-two: $(git rev-parse --short=7 fix-two)")
```

**What you should see:** the rebase-phase block from Step 11 for `fix-two`, and a second block under `  warning: fix-two: local branch and origin/fix-two have diverged; using the local branch` with the same `local only:` line and the same two commands; `  merged fix-two <local short id> carry: fix two`, where the id equals the `local fix-two:` line; `exit=0`.

**If you see something else:** `merged fix-two` with the fork's id means the build dropped the local commit; a warning without the block means the merge phase does not pass the commands on.

**Result:**

### Step 13 of 16: More than five local-only commits (US2)

**Why this step:** the note stays short: at most five local-only commits, newest first, then a count of the rest (US2 scenario 3).

**Needs:** Step 12.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; git switch -q fix-two && for i in 1 2 3 4 5 6; do echo "more $i" >> fix-two.txt && git commit -qam "fix-two: local $i"; done && git switch -q main && ../bin/debaser rebase < /dev/null > ../rebase-out.txt; echo "exit=$?"; grep -A8 'fix-two: skipped' ../rebase-out.txt)
```

**What you should see:** `exit=0`, then the `fix-two: skipped: ... have diverged` line followed by five `    local only:` lines for `fix-two: local 6`, `5`, `4`, `3` and `2` (in that order), then `    and 2 more local-only commits`, then the two commands as in Step 11.

**If you see something else:** seven `local only:` lines means the list is not capped; `and 2 more local-only commit` (singular) or a different count means the remainder is miscounted (there are seven local-only commits in all).

**Result:**

### Step 14 of 16: Way out one: keep the local commits (US2)

**Why this step:** following one of the printed commands must end the divergence: the next build handles `fix-two` like any own branch, with no divergence note (SC-003). The push uses the origin commit the run saw as its lease, so it cannot overwrite a newer push.

**Needs:** Step 13.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; sed -n "s/^ *keep the local commits (replaces origin's): //p" ../rebase-out.txt > ../keep-command && cat ../keep-command && sh -c "$(cat ../keep-command)" && echo "fork $(git ls-remote origin refs/heads/fix-two | cut -f1), local $(git rev-parse fix-two)" && ../bin/debaser build < /dev/null > ../build-out.txt 2>&1; echo "exit=$?"; echo "divergence lines: $(grep -c -e diverged -e 'local only:' ../build-out.txt)"; grep 'merged fix-two' ../build-out.txt; git rev-parse --short=7 fix-two)
```

**What you should see:** the command `git push --force-with-lease=refs/heads/fix-two:<id> origin fix-two:refs/heads/fix-two`, git's push report ending in `(forced update)`, a `fork` id equal to the `local` id, `exit=0`, `divergence lines: 0`, and `  merged fix-two <short id> carry: fix two` with the short id printed on the last line.

**If you see something else:** `! [rejected] ... (stale info)` means the fork moved after Step 13 (the lease protected it; rerun Step 13); `divergence lines:` above 0 means the build still sees a divergence.

**Result:**

### Step 15 of 16: Diverge again (US2)

**Why this step:** sets up the second way out. Machine B adds a commit on top of what A just pushed, and A adds a different local commit, so `fix-two` diverges again with one local-only commit.

**Needs:** Step 14.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)" || exit 1; (cd b && git fetch -q origin && git reset -q --hard origin/fix-two && echo again >> fix-two.txt && git commit -qam "fix-two: remote again" && git push -q origin fix-two) && cd a && git switch -q fix-two && echo again-local >> fix-two.txt && git commit -qam "fix-two: local again" && git switch -q main && ../bin/debaser rebase < /dev/null > ../rebase-out.txt; echo "exit=$?"; grep -A3 'fix-two: skipped' ../rebase-out.txt)
```

**What you should see:** `exit=0`, then the divergence block with exactly one local-only commit, `    local only: <short id> fix-two: local again`, and the two commands naming the fork's new `fix-two` commit.

**If you see something else:** no `fix-two: skipped` line means the branches did not diverge (check that B's push went through); more than one `local only:` line means Step 14's push did not reach the fork.

**Result:**

### Step 16 of 16: Way out two: take origin's copy (US2)

**Why this step:** the other printed command makes the local branch origin's, dropping the local-only commit on purpose. The next build again shows no divergence (SC-003).

**Needs:** Step 15.

**Run:**

```
(export NO_COLOR=1 && cd "$(cat specs/008-adopt-stale-branches/.walkthrough/world-dir)/a" || exit 1; sed -n "s/^ *take origin's copy (drops the local-only commits): //p" ../rebase-out.txt > ../take-command && cat ../take-command && sh -c "$(cat ../take-command)" && echo "local $(git rev-parse fix-two), fork $(git ls-remote origin refs/heads/fix-two | cut -f1)" && ../bin/debaser build < /dev/null > ../build-out.txt 2>&1; echo "exit=$?"; echo "divergence lines: $(grep -c -e diverged -e 'local only:' ../build-out.txt)"; echo "local-only commit still on fix-two: $(git log --format=%s fix-two | grep -c 'fix-two: local again')")
```

**What you should see:** the command `git branch -f fix-two <fork's fix-two id>`, `local` and `fork` with the same id, `exit=0`, `divergence lines: 0`, and `local-only commit still on fix-two: 0`.

**If you see something else:** `fatal: cannot force update the branch 'fix-two' used by worktree` means `fix-two` is checked out somewhere (the command for that case is `git -C <worktree> reset --keep`); a count above 0 on the last line means the local-only commit survived.

**Result:**

## Not covered here

- The live view (the move on the branch's row in the rebase stage, or on the fetch row with `--rebase off`, and the card's summary): it needs an interactive terminal with colors. The integration test `origin_copy::the_live_view_shows_each_move_on_its_row_and_continue_replays_it` drives it on a pseudo-terminal.
- A worktree with uncommitted changes, or one rebasing or bisecting the branch, the main checkout holding the branch, `rebase --in-worktree`, and a move git refuses (a locked ref): the same "never moved, merge origin's commit" outcome with other reasons in the note. Covered by the `origin_copy::` integration tests (`cargo test -p debaser --features slow-tests --test integration origin_copy::`).
- Merge commits and reworded or differently resolved commits counting as local-only, pinned and published own branches, and `continue` or `rollback` of a stopped run that moved a branch: covered by the same tests.
- `build --json` carrying `replacedLocal` on standard output: the same document as `result.json` (Steps 5 and 9), asserted by `origin_copy::build_json_and_an_own_pr_opened_from_a_moved_branch_carry_replaced_local_too`.
- Byte-for-byte equality of every parity scenario without an own-branch divergence (SC-005): checked by `cargo test -p debaser --features slow-tests --test parity`, not by eye.

## Coverage

- US1 (an older copy is replaced by origin's): Steps 5 and 6 (move, report, undo, rollback), 7 and 8 (a checked-out older copy is never moved, and the printed update command), 9 and 10 (rebasing off, and a failed fetch that moves nothing). Steps 2 and 3 build the two-machine world it needs.
- US2 (a real divergence says what to do): Steps 11 and 12 (the note in `rebase` and the build's warning), 13 (more than five commits), 14 to 16 (both ways out end the divergence).
- US3 (status shows an older copy before the run): Step 4 (free older copies, `stale` in `--json`) and Step 7 (an older copy checked out in a worktree).

## Results
