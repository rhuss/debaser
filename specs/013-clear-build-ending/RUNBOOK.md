---
runbook_version: 1
feature: 013-clear-build-ending
status: drafted
mode: light
steps_total: 12
step_results: pending,pending,pending,pending,pending,pending,pending,pending,pending,pending,pending,pending
drafted_at: 5d3a37d
drafted_fingerprint: c948ca3c55ced0bd991e12348bbb82166e9b0341b1d0df733040321eef069947
tested_at:
tested_fingerprint:
updated: 2026-12-13
---

# Try it: A clear end of a build, `debaser push`, reviewed agent fixes, and clickable links

<!-- runbook-status -->
> **Status:** drafted · 0 of 12 steps · Mode: light · Drafted at 5d3a37d · 2026-12-13
<!-- /runbook-status -->

## What you're testing

The maintainer's corgi build ended with about 70 lines: nine refused pushes with nine raw `git push` retry commands, the one reason at the bottom, agent fixes on two branches that `--push` pushed anyway, and routine moves listed twice. This feature ends a run in a terminal with a short "needs you" and "done for you" ending, keeps the full details for plain output, `--verbose` and `report.md`, adds `debaser push` to push everything that waits, holds back own branches with agent fixes until you accept them (by naming the branch, a yes, or `--accept-fixes`), gives `status` the same short and verbose forms, and makes PR and branch names clickable and colored in a terminal.

The journey:

1. build debaser from this branch and check its help;
2. set up a throwaway world: `upstream` and `fork` repositories, machine A (`a`, where debaser runs) with three own branches `one`, `two` and `three`, a recipe check `test` that fails on `two` once it is rebased, a stand-in harness that fixes it, and machine B (`b`) that rebases `one`; then make the fork refuse every push;
3. build with `--push` without a terminal and read the details: the refusals, the held fix, the move once;
4. read `report.md`, `fixes.json` and `debaser status` (plain, `--verbose`, `--json`, and a terminal through `script`);
5. let the fork take pushes again and run `debaser push`; say no to its question in a terminal, then accept the fix with `debaser push two`;
6. let upstream move and build with `--accept-fixes`;
7. let upstream move, rebase without a push, and reject the new fix with the printed command;
8. watch the live view's short ending and the colored, clickable names in a real terminal.

Run every command from the root of this worktree (the directory that holds `Cargo.toml`). Each command runs in a subshell, so your shell stays where it is. The commands set `NO_COLOR=1` so debaser prints its plain output (the details) instead of the live view, and read standard input from `/dev/null` so it never stops to ask. Steps 6 and 8 run debaser under `script -q /dev/null` instead, which gives it a pseudo-terminal, and strip the escape codes from its output with `perl`.

## Test environment

No fixtures. Step 2 creates the world in a fresh temporary directory (`mktemp -d` under `$TMPDIR`) and writes its path to `specs/013-clear-build-ending/.walkthrough/world-dir` (the scratch folder ignores itself). The world holds `bin/debaser`, a link to the binary Step 1 builds into `/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013/release/debaser`, and `bin/harness`, the stand-in harness: a shell script that writes the task it got to `bin/harness-calls` and copies `up.txt` over `two.txt`, as `stub_harness` in `crates/debaser/tests/integration/common.rs` does with its fix. git must have `user.name` and `user.email` configured, and `jq`, `rg`, `perl` and macOS `script` must be available.

Remove the world afterwards with `rm -rf "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)" specs/013-clear-build-ending/.walkthrough/world-dir`.

## Steps

### Step 1 of 12: Build debaser from this branch (US2, US4, US6)

**Why this step:** every later step runs the debaser binary built from this worktree, not an installed one. Its help must list `push`, `--accept-fixes` and `status --verbose` (FR-024).

**Run:**

```
CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 cargo build --release -p debaser && /private/tmp/claude-501/s/089367156551/scratchpad/tgt-013/release/debaser --version && git rev-parse --short=7 HEAD && /private/tmp/claude-501/s/089367156551/scratchpad/tgt-013/release/debaser --help 2>&1 | rg 'accept-fixes|status --verbose|prints the details'
```

**What you should see:** cargo ends with `Finished` for the `release` profile, then `debaser 0.2.2-dev+` followed by a seven-character commit id, and that same id on the next line. Then six help lines: `  build --accept-fixes  with a push, also push own branches whose checks the`, `  rebase --accept-fixes`, `  push [--accept-fixes] [<branch>...]`, `                        agent fixes, --accept-fixes accepts them all`, `  status --verbose      show the hints for each branch`, and `At the end, the live view says what needs you; --verbose prints the details.`

**If you see something else:** a compile error means the branch does not build here; stop. A `.dirty` suffix means the worktree has uncommitted source changes. Missing help lines mean the usage text of spec 013 is not in this build.

**Result:**

### Step 2 of 12: Machine A: three own branches, a check, and the stand-in harness

**Why this step:** it creates the world. `seed` plays upstream's maintainers; `a` has `upstream` and `origin` (the fork) as remotes and three own branches pushed to the fork and carried as patches, each adding one file (`one.txt`, `two.txt` reading `two`, `three.txt`). The local recipe has one step, `test`, which fails when a tree has both `two.txt` and `up.txt` and they differ; the patch list's harness is `bin/harness`, which makes them equal.

**Needs:** Step 1.

**Run:**

```
(cd "$(mktemp -d "${TMPDIR:-/tmp}/debaser-013.XXXXXX")" && pwd -P) > specs/013-clear-build-ending/.walkthrough/world-dir && (cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)" && mkdir bin gh && ln -s /private/tmp/claude-501/s/089367156551/scratchpad/tgt-013/release/debaser bin/debaser && printf '#!/bin/sh\necho "$DEBASER_TASK" >> "$(dirname "$0")/harness-calls"\ncp up.txt two.txt\n' > bin/harness && chmod +x bin/harness && git init -q --bare -b main gh/upstream.git && git init -q --bare -b main gh/fork.git && git clone -q gh/upstream.git seed && (cd seed && echo base > README && git add README && git commit -qm base && git push -q origin main) && git clone -q -o upstream gh/upstream.git a && cd a && git remote add origin "$(cd .. && pwd -P)/gh/fork.git" && git push -q origin main && git switch -qc one main && echo one > one.txt && git add one.txt && git commit -qm "one: change" && git push -q origin one && git switch -qc two main && echo two > two.txt && git add two.txt && git commit -qm "two: change" && git push -q origin two && git switch -qc three main && echo three > three.txt && git add three.txt && git commit -qm "three: change" && git push -q origin three && git switch -q main && mkdir -p .git/debaser && printf 'version = 2\nreplace_steps = true\n\n[[steps]]\nname = "test"\nrun = ["sh", "-c", "test ! -f two.txt || test ! -f up.txt || cmp -s two.txt up.txt"]\n' > .git/debaser/recipe.toml && NO_COLOR=1 ../bin/debaser add one "carry: one" < /dev/null && NO_COLOR=1 ../bin/debaser add two "carry: two" < /dev/null && NO_COLOR=1 ../bin/debaser add three "carry: three" < /dev/null && jq --arg h "$(cd .. && pwd -P)/bin/harness" '.harness = {command: [$h, "{prompt_file}"]}' .git/debaser/patches.json > ../patches.json && mv ../patches.json .git/debaser/patches.json && jq -c .harness .git/debaser/patches.json)
```

**What you should see:** three `added …: carry: …` lines (for `one`, `two`, `three`), then one JSON line `{"command":["…/bin/harness","{prompt_file}"]}` whose path is absolute and ends in `/bin/harness`.

**If you see something else:** `No such file or directory` for `bin/debaser` means Step 1 did not produce the binary; a git error about the author identity means `user.name` or `user.email` is not set; a `harness.command must be …` message means the `jq` edit wrote a wrong patch list.

**Result:**

### Step 3 of 12: Upstream moves, machine B rebases `one`, and the fork refuses pushes

**Why this step:** it creates the corgi situation in small. Upstream adds `up.txt`, so all three branches need a rebase and the check fails on `two`. Machine B rebases `one` and force-pushes it, so A's `one` is an older copy that the build moves to origin's copy (spec 011). A `pre-receive` hook in the fork then refuses every push with one reason, as the SSH agent did in the corgi run.

**Needs:** Step 2.

**Run:**

```
(cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)" && (cd seed && echo 'up 1' > up.txt && git add up.txt && git commit -qm "upstream: up 1" && git push -q origin main) && git clone -q -o upstream gh/upstream.git b && cd b && git remote add origin "$(cd .. && pwd -P)/gh/fork.git" && git fetch -q origin && git switch -qc one origin/one && git rebase -q upstream/main && git push -q -f origin one && cd .. && mkdir -p gh/fork.git/hooks && printf '#!/bin/sh\necho "refused for the test" >&2\nexit 1\n' > gh/fork.git/hooks/pre-receive && chmod +x gh/fork.git/hooks/pre-receive && cd a && git fetch -q origin && echo "a has one at $(git rev-parse --short=7 one), origin at $(git rev-parse --short=7 origin/one)" && git push origin main:refs/heads/hook-test; echo "test push exit $?")
```

**What you should see:** `a has one at` and `origin at` with two different short ids. Then git's refusal of the test push: `remote: refused for the test`, `! [remote rejected] main -> hook-test (pre-receive hook declined)`, `error: failed to push some refs to '…/gh/fork.git'`, and `test push exit 1`.

**If you see something else:** the same id twice means B's rebase changed nothing (upstream did not move); a test push that succeeds means the hook is not executable or not in `gh/fork.git/hooks`.

**Result:**

### Step 4 of 12: Build with `--push` without a terminal: the details (US1, US3)

**Why this step:** without a terminal a run prints the details: each refused push once with its reason, its log and `debaser push <branch>`, the build branch's failure the same way, the branch with an agent fix held back with every command in one block, and the move to origin's copy only in the `own branches:` block (FR-008, FR-012, FR-013, FR-015). No raw `git push` command is left.

**Needs:** Step 3.

**Run:**

```
(cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)/a" && NO_COLOR=1 ../bin/debaser build --rebase all --push < /dev/null > ../build-1.out 2> ../build-1.err; echo "exit $?"; cat ../build-1.out; echo "--- progress lines ---"; rg 'taking origin|holding back|pushing' ../build-1.err; echo "--- checks ---"; echo "retry lines: $(rg -c '^  retry: debaser push ' ../build-1.out)"; echo "took-origin lines: $(rg -c "took origin's copy of" ../build-1.out || echo 0)"; echo "raw git push commands: $(rg -c 'git push --force-with-lease' ../build-1.out || echo 0)"; echo "two: fork $(git ls-remote ../gh/fork.git refs/heads/two | cut -c1-7), local $(git rev-parse --short=7 two)"; echo "harness calls: $(cat ../bin/harness-calls)")
```

**What you should see:**
- `exit 1` (a push was refused).
- The headline `debaser: built debaser on upstream` with a short id and `with 3 patches`.
- `rebased two: … (clean); the agent fixed its checks in` a short id `, held for your review; undo: …`, and `rebased three: … (clean); undo: …; push refused`.
- `  push of three refused: ! [remote rejected]` with a 40-character id `-> three (pre-receive hook declined)` and the absolute path of `rebase/three-push.log` in parentheses, then `  retry: debaser push three`.
- `push of debaser to origin failed: ! [remote rejected] debaser -> debaser (pre-receive hook declined)` with the path of `push.log`, then `  retry: debaser push debaser`.
- The block `  agent fixes to review:` with `    two: not pushed until you accept the agent's fixes`, `look at them:` and `git show` with a short id, `accept them and push:` and `debaser push two`, `reject them and keep the rebase:` and `git branch -f two` with a short id, each command alone on its line.
- The block `  own branches:` with `one: took origin's copy (… to …)`, `undo:` and `git branch -f one` with a short id, then `report:` and the path of `report.md`.
- Progress lines: `debaser: taking origin's copy of one (… to …)`, `debaser: holding back two: the agent fixed its checks in …; review them first (git show …)`, `debaser: pushing three to origin` and `debaser: pushing debaser to origin`; no `pushing` line names `two`.
- `retry lines: 2`, `took-origin lines: 0`, `raw git push commands: 0`.
- `two: fork` and `local` with two different ids (the fork still has the commit of Step 2; the fix never reached it).
- `harness calls: rebase-check`.

**If you see something else:** `two` pushed (same id twice) means unaccepted fixes are not held back (SC-003); a `retry: git push --force-with-lease=…` line means the old retry commands are still printed; `took-origin lines: 1` means the move is listed twice; `two: not rebased` with no harness call means the harness is not configured (check `.git/debaser/patches.json`); `harness calls: check` means the check failed on the build branch instead of on the rebased `two`.

**Result:**

### Step 5 of 12: `report.md` and `fixes.json` keep the facts (US1, US3)

**Why this step:** `report.md` always holds the details, with a `## Pushes` and an `## Agent fixes to review` section (FR-008, FR-015). `fixes.json` in the data directory records the held fix until the branch is pushed, so later runs, `status` and `debaser push` know about it (FR-012a).

**Needs:** Step 4.

**Run:**

```
(cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)/a" && sed -n '/^## Pushes/,/^## Own branches/p' .git/debaser/reports/latest/report.md; jq -c '.branches | to_entries[] | {branch: .key, accepted: .value.accepted, base: .value.base[0:7], fixes: [.value.fixes[] | {commit: .commit[0:7], subject}]}' .git/debaser/fixes.json; echo "two is at $(git rev-parse --short=7 two), the commit before it is $(git rev-parse --short=7 two~1)")
```

**What you should see:**
- `## Pushes` with `- push of three refused: ! [remote rejected] …` ending in `(log: three-push.log); retry:` and `debaser push three` in backticks, `- two is held for review of its agent fixes (see "Agent fixes to review")`, and the build branch's `- push of debaser to origin failed: …` line.
- `## Agent fixes to review` with `- two: not pushed until you accept the agent's fixes` and the same three commands as the terminal block, each in a code span.
- The `## Own branches` heading as the last line.
- One JSON line: `"branch":"two"`, `"accepted":false`, a `base` id and one fix whose `commit` id and `"subject":"fix: pass test on upstream …"`.
- The last line names the same two ids: `two is at` the fix's id, `the commit before it is` the base id.

**If you see something else:** no `## Agent fixes to review` section means the report does not get the block; `No such file` for `fixes.json` means the held fix was not recorded and a later run could push it.

**Result:**

### Step 6 of 12: `status`: per-branch hints without a terminal or with `--verbose`, one line per kind in a terminal (US6, US3)

**Why this step:** `status` follows the same rule as the end of a run (FR-002, FR-021, FR-021a). Plain output is not a terminal, so it gives the details: one `debaser push <branch>` hint per branch and the fix block with its reject command, exactly as `--verbose` does. The short form needs a terminal: the last part runs `status` under `script`, which gives it one.

**Needs:** Step 5.

**Run:**

```
(cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)/a" && NO_COLOR=1 ../bin/debaser status < /dev/null > ../status-plain.txt; NO_COLOR=1 ../bin/debaser status --verbose < /dev/null > ../status-verbose.txt; cat ../status-plain.txt; diff ../status-plain.txt ../status-verbose.txt && echo "--verbose prints the same"; ../bin/debaser status --json < /dev/null | jq -c '{waiting: [.patches[] | select(.rebaseDetail.kind == "pending") | {display, fixes: ((.rebaseDetail.fixes // []) | map(.[0:7])), fixesAccepted: .rebaseDetail.fixesAccepted}], unpushedBuild: .unpushedBuild.branch}'; echo "--- in a terminal ---"; env -u NO_COLOR TERM=xterm-256color script -q /dev/null ../bin/debaser status < /dev/null | perl -pe 's{\e\][^\a\e]*(?:\a|\e\\)}{}g; s{\e\[[0-9;?]*[ -/]*[@-~]}{}g; s{\r}{}g')
```

**What you should see:**
- Plain: the table with `! rebased, fixes to review` for `two`, `! rebased, push pending` for `three`, and `one` up to date; the hints `three was rebased earlier; push it with: debaser push three` and `the build branch debaser was not pushed by the last build; push it with: debaser push debaser`; then the `  agent fixes to review:` block for `two` with `git show`, `debaser push two` and `git branch -f two` (indentation 2, 4, 6, 8). No `git push` command anywhere.
- `--verbose prints the same`.
- One JSON line: `waiting` lists `two` with one short id in `fixes` and `"fixesAccepted":false`, and `three` with `"fixes":[]` and `"fixesAccepted":null`; `"unpushedBuild":"debaser"`.
- In a terminal: the same table, then `1 rebased branch and the build branch wait for a push: debaser push`, `1 rebased branch has agent fixes to review before it is pushed:`, `  two: git show` with the short id, `  accept and push: debaser push two`, `  status --verbose shows how to reject them`; no `was rebased earlier` line and no `reject them and keep the rebase`.

**If you see something else:** a `diff` output means plain output and `--verbose` disagree (FR-002); a `git push --force-with-lease` hint means `status` still prints raw push commands (FR-021); the per-branch hints under `--- in a terminal ---` mean debaser did not see a terminal: `script` gave it none, or `NO_COLOR` or `TERM=dumb` reached it.

**Result:**

### Step 7 of 12: The fork takes pushes again: `debaser push` pushes what waits (US2, US3)

**Why this step:** one command pushes every own branch that waits and the build branch whose push failed, with the leases of today's pushes; without a terminal it does not ask, so the branch with an unaccepted fix is skipped with a note (FR-009 to FR-011, FR-014). A second run has nothing left but the note; an unknown name is a usage error that pushes nothing (FR-009a).

**Needs:** Step 6.

**Run:**

```
(cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)" && rm gh/fork.git/hooks/pre-receive && cd a && NO_COLOR=1 ../bin/debaser push < /dev/null; echo "exit $?"; echo "three: fork $(git ls-remote ../gh/fork.git refs/heads/three | cut -c1-7), local $(git rev-parse --short=7 three)"; echo "debaser: fork $(git ls-remote ../gh/fork.git refs/heads/debaser | cut -c1-7), local $(git rev-parse --short=7 debaser)"; git rev-parse -q --verify refs/debaser/unpushed_build || echo "refs/debaser/unpushed_build is gone"; NO_COLOR=1 ../bin/debaser push < /dev/null; echo "exit $?"; NO_COLOR=1 ../bin/debaser push ghost < /dev/null; echo "exit $?")
```

**What you should see:**
- The progress line `debaser: pushing three, debaser to origin` (it does not name `two`).
- `debaser: pushed 2 of 3 branches waiting for a push`, then in patch-list order: `  not pushed two: the agent's fixes wait for your review`, `    git show` with the fix's short id, `    accept them and push: debaser push two`, `  pushed three to origin`, `  pushed debaser to origin`; `exit 0`.
- `three: fork` and `local` with the same id; `debaser: fork` and `local` with the same id.
- `refs/debaser/unpushed_build is gone`.
- The second run: `debaser: pushed 0 of 1 branch waiting for a push` and the same note for `two`; `exit 0`.
- `debaser: ghost is neither an own branch of the patch list nor the build branch`; `exit 1`.

**If you see something else:** `pushed two to origin` means a plain push without a terminal pushed an unaccepted fix (SC-003); `debaser: nothing waits for a push` on the first run means the refused pushes were not kept waiting; a `push of … refused` line means the hook is still there.

**Result:**

### Step 8 of 12: Say no in a terminal, then accept the fix by naming the branch (US3)

**Why this step:** in a terminal, a plain `debaser push` asks once per held branch, naming its fix commits, and pushes it only on yes (FR-014). Naming the branch accepts its fixes without a question and pushes it; once pushed, its record in `fixes.json` goes (FR-016). The first command sends `n` to the question through `script`.

**Needs:** Step 7.

**Run:**

```
(cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)/a" && printf 'n\n' | env -u NO_COLOR TERM=xterm-256color script -q /dev/null ../bin/debaser push | perl -pe 's{\e\][^\a\e]*(?:\a|\e\\)}{}g; s{\e\[[0-9;?]*[ -/]*[@-~]}{}g; s{\r}{}g'; echo "after the no, two: fork $(git ls-remote ../gh/fork.git refs/heads/two | cut -c1-7), local $(git rev-parse --short=7 two)"; NO_COLOR=1 ../bin/debaser push two < /dev/null; echo "exit $?"; echo "two: fork $(git ls-remote ../gh/fork.git refs/heads/two | cut -c1-7), local $(git rev-parse --short=7 two), subject: $(git log -1 --format=%s two)"; test -e .git/debaser/fixes.json && echo "fixes.json is still there" || echo "fixes.json is gone")
```

**What you should see:**
- `two has fixes the agent made after its rebase:`, `  ` plus the fix's short id and `fix: pass test on upstream …`, then `Accept them and push two? [y/N]` (the `n` may appear before or after it, since the terminal echoes it as soon as it arrives), then `debaser: pushed 0 of 1 branch waiting for a push` with the note for `two`.
- `after the no, two: fork` and `local` with different ids.
- `debaser: pushing two to origin`, `debaser: pushed 1 branch to origin`, `  pushed two to origin with the agent's fixes (` the fix's short id `)`; `exit 0`.
- `two: fork` and `local` with the same id, `subject: fix: pass test on upstream …`.
- `fixes.json is gone`.

**If you see something else:** no question and only the note means debaser did not see a terminal on its standard input (`script` gave it none); `two` on the fork after the no means a no still pushed; a question during `debaser push two` means naming the branch did not accept its fixes.

**Result:**

### Step 9 of 12: Upstream moves; `--accept-fixes` pushes the new fix without asking (US4)

**Why this step:** upstream changes `up.txt`, so the check fails on the rebased `two` again and the stand-in harness makes a second fix. With `--accept-fixes`, the build pushes `two` like any other branch and says so (FR-017); its details mark the fix as accepted, and nothing is held.

**Needs:** Step 8.

**Run:**

```
(cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)" && (cd seed && echo 'up 2' > up.txt && git commit -qam "upstream: up 2" && git push -q origin main) && cd a && NO_COLOR=1 ../bin/debaser build --rebase all --push --accept-fixes < /dev/null > ../build-2.out 2> ../build-2.err; echo "exit $?"; rg 'accept-fixes|holding back' ../build-2.err; rg 'rebased two:|pushed |agent fixes to review' ../build-2.out; echo "two: fork $(git ls-remote ../gh/fork.git refs/heads/two | cut -c1-7), local $(git rev-parse --short=7 two), subject: $(git log -1 --format=%s two)"; test -e .git/debaser/fixes.json && echo "fixes.json is still there" || echo "fixes.json is gone"; echo "harness calls: $(cat ../bin/harness-calls | tr '\n' ' ')")
```

**What you should see:**
- `exit 0`.
- `debaser: pushing two with the agent's fixes in` a short id `(--accept-fixes)`; no `holding back` line.
- `rebased two: … the agent fixed its checks in` the same id `(accepted)`, and `pushed` lines for `one`, `two`, `three` and `debaser`; no `agent fixes to review` block.
- `two: fork` and `local` with the same id, `subject: fix: pass test on upstream …`.
- `fixes.json is gone`.
- `harness calls: rebase-check rebase-check`.

**If you see something else:** a `holding back two` line means `--accept-fixes` was ignored; `harness calls: rebase-check` only once means the check passed on `two` without a fix, so `up.txt` did not change upstream.

**Result:**

### Step 10 of 12: Upstream moves again; reject the new fix with the printed command (US3, US2)

**Why this step:** a `rebase` run without `--push` and without a terminal leaves its branches waiting with `push: debaser push <branch>` lines, and the branch with a new fix in the fix block instead (FR-008). The printed reject command drops the fix and keeps the rebase; afterwards the branch still waits, has no fixes left to accept, and `debaser push` pushes it without asking (FR-015).

**Needs:** Step 9.

**Run:**

```
(cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)" && (cd seed && echo 'up 3' > up.txt && git commit -qam "upstream: up 3" && git push -q origin main) && cd a && NO_COLOR=1 ../bin/debaser rebase < /dev/null > ../rebase-1.out 2>&1; echo "exit $?"; rg '^  push: ' ../rebase-1.out; sed -n '/^  agent fixes to review:/,/^  [a-z]/p' ../rebase-1.out; rg -A1 'reject them and keep the rebase' ../rebase-1.out | tail -n 1 | sed 's/^ *//' > ../reject.txt; echo "pasting: $(cat ../reject.txt)"; sh ../reject.txt && echo "two.txt on two now reads: $(git show two:two.txt)"; NO_COLOR=1 ../bin/debaser status --verbose < /dev/null | rg 'was rebased earlier|agent fixes to review'; NO_COLOR=1 ../bin/debaser push < /dev/null; echo "exit $?"; echo "two: fork $(git ls-remote ../gh/fork.git refs/heads/two | cut -c1-7), local $(git rev-parse --short=7 two)")
```

**What you should see:**
- `exit 0`.
- `  push: debaser push one` and `  push: debaser push three`, and no such line for `two`.
- The `  agent fixes to review:` block for `two` with `git show`, `debaser push two` and `git branch -f two` with a short id, followed by the next block's first line.
- `pasting: git branch -f two` and a short id, then `two.txt on two now reads: up 2` (the new fix would have written `up 3`).
- `one was rebased earlier; push it with: debaser push one`, the same for `two` and `three`; no `agent fixes to review`.
- `debaser: pushing one, two, three to origin`, `debaser: pushed 3 branches to origin`, `  pushed one to origin`, `  pushed two to origin`, `  pushed three to origin`, with no `with the agent's fixes` and no note; `exit 0`.
- `two: fork` and `local` with the same id.

**If you see something else:** `pasting:` with an empty command means the block has no reject line; `fatal: ambiguous argument` means the short id does not resolve; `not pushed two` after the reject means the record still counts fixes that are no longer on the branch.

**Result:**

### Step 11 of 12: Set up a run that needs you, for the live view (US1, US3)

**Why this step:** the live view in Step 12 needs every kind of ending line: refused pushes with one reason, a held fix, and routine work. Upstream moves once more, machine B rebases `three` (so the build moves A's older copy), and the fork refuses pushes again.

**Needs:** Step 10.

**Run:**

```
(cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)" && (cd seed && echo 'up 4' > up.txt && git commit -qam "upstream: up 4" && git push -q origin main) && (cd b && git fetch -q origin && git fetch -q upstream && git switch -qc three origin/three && git rebase -q upstream/main && git push -q -f origin three) && printf '#!/bin/sh\necho "refused for the test" >&2\nexit 1\n' > gh/fork.git/hooks/pre-receive && chmod +x gh/fork.git/hooks/pre-receive && cd a && git fetch -q origin && echo "a has three at $(git rev-parse --short=7 three), origin at $(git rev-parse --short=7 origin/three)" && pwd)
```

**What you should see:** `a has three at` and `origin at` with two different short ids, then the absolute path of the world's `a` directory.

**If you see something else:** the same id twice means B's rebase changed nothing; a git error from `switch` means `b` already has a `three` branch (the step ran before).

**Result:**

### Step 12 of 12: The live view's short ending, colored and clickable names (US1, US5, US6)

**Why this step:** in a real terminal, the end card keeps its bars and counts and then says only what needs you (most severe first, one command each), what was done for you, and where the details are (FR-003 to FR-007, SC-001); `--verbose` puts the details in its place (FR-001). Names carry the colors of `list` and, where their page is known, a link (FR-018 to FR-020). The world's `origin` is a local path, so its branch names are colored but not linked; links need a clone whose `origin` is on github.com.

**Needs:** Step 11.

**Do:**

1. Open a terminal window about 100 columns wide (iTerm2, Ghostty, WezTerm or kitty show OSC 8 links), make sure `NO_COLOR` is not set, and from this worktree's root run `cd "$(cat specs/013-clear-build-ending/.walkthrough/world-dir)/a"`.
2. Run `../bin/debaser build --rebase all --push`, watch the stages, then read the end card below the counts.
3. Cmd-click the `report.md` path in the `details` line.
4. Run `../bin/debaser build --rebase all --push --verbose` and read what follows the counts this time.
5. Run `../bin/debaser status`, then `../bin/debaser list`.
6. In a clone of your own whose `origin` is on github.com and that has a debaser patch list (your corgi checkout, for example), run `/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013/release/debaser status` and `/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013/release/debaser list`; hover over and click a PR number and an own branch name. Neither command changes anything there (only `status --fetch` writes).

**What you should see:**
- Item 2: after the counts, ` ✗ needs you` in bold red; `   ✗ 2 pushes to origin failed: ! [remote rejected] <branch> -> <branch> (pre-receive hook declined)` with a red marker and `       debaser push` under it; `   ! 1 branch has agent fixes to review and was not pushed; the details say how to reject them` with an amber marker, `       two: git show` and a short id, `       accept and push: debaser push two`; ` ✓ done for you` with a green check and dim text, `   1 older copy moved to origin's copy`; the last line ` details   ` with the path of `report.md` and `  · or run with --verbose`. About 10 lines in all; no log path, no `undo`, no 40-character id, no per-branch list. `one` and `two` are blue (own branches).
- Item 3: `report.md` opens (the path is a `file://` link).
- Item 4: the live view runs as before; after the counts come the details instead of the short ending: `push of one refused: …` with its log path and `retry: debaser push one`, `push of debaser to origin failed: …` and `retry: debaser push debaser`, the `agent fixes to review:` block with the reject command, and `report:`.
- Item 5: `status` shows the short hints (`1 rebased branch and the build branch wait for a push: debaser push` dimmed, the fix hint for `two` with its `git show` and `accept and push` lines undimmed), the PATCH column's names in blue, and the amber cells `! rebased, push pending` and `! rebased, fixes to review`; `list` shows the same blue names.
- Item 6: PR numbers in cyan, own branches in blue, fork branches in magenta; hovering shows a `https://github.com/…/pull/…` or `…/tree/…` address, and a click opens that page.

**If you see something else:** the full details with `retry:` lines after a build without `--verbose` mean debaser did not see a terminal it draws in (`NO_COLOR` set, or `TERM=dumb`); one item per refused push, or a 40-character id in the ending, means the grouping by reason does not work (FR-005); names without color mean the same as the first case; names in the github.com clone that do not react to hover mean the terminal ignores OSC 8 links or the origin is not on github.com.

**Result:**

## Not covered here

- **Rejecting with `git rebase -i` when you committed after the fix (FR-015, second form):** it needs an interactive editor; `push::a_user_commit_after_the_fix_gets_rebase_i_which_keeps_it` in `crates/debaser/tests/integration/push.rs` covers it.
- **A held branch rebased again before you decide keeps its fix unaccepted (FR-012a):** `push::a_held_branch_rebased_again_or_behind_upstream_again_stays_held` and `push::later_builds_and_rebase_runs_with_a_push_never_push_the_held_branch` cover it.
- **Accepted fixes stay accepted when the push is refused (FR-016):** `push::the_printed_reject_keeps_the_rebase_waiting_and_acceptance_outlives_a_refusal`.
- **`continue` keeps `--accept-fixes` after a stop, and `--accept-fixes` without a push accepts nothing:** `push::continue_keeps_accept_fixes` and `push::accept_fixes_without_a_push_accepts_nothing_and_debaser_push_takes_it_too`.
- **The other needs-you items (different refusal reasons, branches not rebased, a failed after-build command, a refused publish, a divergence, warnings) and their order:** they need failures this world does not produce; the unit tests in `crates/debaser/src/run/ending.rs` (`different_reasons_are_one_item_each_and_only_whole_names_are_replaced`, `every_item_comes_in_the_contracts_order`, `the_corgi_situation_ends_in_ten_lines`) and `live::a_live_ending_names_a_failed_after_build_command_and_a_branch_it_could_not_rebase` cover them.
- **PR links in a scratch world and the absence of escape codes without a terminal:** `live::names_are_colored_and_linked_on_a_terminal_and_plain_elsewhere`; Step 12 checks links by hand in a github.com clone.
- **Parity re-recordings (FR-023):** `cargo test -p debaser --features slow-tests --test parity`, as listed in `quickstart.md`.

## Coverage

- **US1** (the short ending and the details): Steps 4, 5 and 12.
- **US2** (`debaser push`): Steps 7, 8 and 10.
- **US3** (agent fixes wait for review): Steps 4, 5, 6, 7, 8 and 10; the `rebase -i` reject is under "Not covered here".
- **US4** (`--accept-fixes`): Step 9; `continue` keeping the flag is under "Not covered here".
- **US5** (clickable, colored names): Step 12, by hand.
- **US6** (`status` short and verbose): Steps 6 and 12.

## Results
