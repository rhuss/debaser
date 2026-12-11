---
runbook_version: 1
feature: 009-append-only-publish
status: passed
mode: light
steps_total: 11
step_results: passed,passed,passed,passed,passed,passed,passed,passed,passed,passed,passed
drafted_at: 9f19ac3
drafted_fingerprint: 515a5be4643a57fc8848e2bb35fdfaed1b672165f8bbac8eb3ba0448785cfd72
tested_at: 683458a
tested_fingerprint: 0f7060bfd135f7e95647524881df97c8d0e6c6dca82f2b3a14fc112cedb23e0b
updated: 2026-12-11
---

# Try it: Publish builds to an append-only branch

<!-- runbook-status -->
> **Status:** passed · 11 of 11 steps (11 passed) · Mode: light · Tested at 683458a · 2026-12-11
<!-- /runbook-status -->












## What you're testing

debaser can now publish each successful build to a branch that only ever moves forward. You will set up a tiny project with three local "GitHub" repositories (upstream, your fork, and a team repository whose `main` others consume), carry one patch, and then:

1. publish a first build, which creates `downstream/main`;
2. rebuild without changes and see that nothing is pushed;
3. move upstream and see a fast-forward publish with two parents and the build's exact content;
4. read the publish commit message;
5. push a commit to `downstream/main` by hand and see debaser refuse to drop it, then take it over with `--adopt`;
6. check `status`;
7. decline a publish, publish later with `debaser publish`, roll back and publish the restored build;
8. remove the publish target and see `--publish` refused.

Run every command from the root of this worktree (the directory that holds `Cargo.toml`). The scratch project lives in `specs/009-append-only-publish/.walkthrough/world`, which git ignores.

## Test environment

No fixtures: step 2 creates three bare repositories and a clone under `specs/009-append-only-publish/.walkthrough/world`. Remove everything afterwards with `rm -rf specs/009-append-only-publish/.walkthrough/world`. git must have `user.name` and `user.email` configured.

## Steps

### Step 1 of 11: Build the release binary (US1)

**Why this step:** every later step runs the debaser binary from this branch.

**Run:**

```
cargo build --release && target/release/debaser --version
```

**What you should see:** cargo ends with `Finished` for the release profile, then a version line starting with `debaser 0.2.1-dev`.

**If you see something else:** a compile error means the branch does not build on this machine; a missing `target/release/debaser` means the build did not finish.

**Result:** passed (agent). `Finished release` profile in 35.00s; `debaser 0.2.1-dev+683458a`.

### Step 2 of 11: Create the scratch project with a publish target (US1)

**Why this step:** it builds a small world like the test suite's: upstream `acme/widget`, your fork as `origin`, a team repository as `downstream`, one own branch `my-fix` carried as a patch, a stub recipe, and the publish target `downstream/main`.

**Run:**

```
mkdir -p specs/009-append-only-publish/.walkthrough/world && cd specs/009-append-only-publish/.walkthrough/world && export PATH="$(cd ../../../.. && pwd)/target/release:$PATH" && for r in upstream fork team; do git init -q --bare -b main "$r.git"; done && git clone -q upstream.git seed && cd seed && printf '{}\n' > package.json && echo one > a.txt && git add . && git commit -qm base && git push -q origin main && cd .. && git clone -q -o upstream upstream.git widget && cd widget && git remote add origin ../fork.git && git push -q origin main && git remote add downstream ../team.git && git switch -qc my-fix && echo fix >> a.txt && git commit -qam "my fix" && git switch -q main && debaser add my-fix "carry: my fix" && printf 'version = 2\nreplace_steps = true\n\n[dependencies]\nstep = "install"\nwhen_changed = ["package.json"]\n\n[artifact]\npath = "out/build"\ninstall_to = "dist/widget-custom"\n\n[[steps]]\nname = "install"\nrun = ["true"]\n\n[[steps]]\nname = "test"\nrun = ["true"]\n\n[[steps]]\nname = "build"\nrun = ["sh", "-c", "mkdir -p out && git log --oneline -3 > out/build"]\n' > .git/debaser/recipe.toml && jq '. + {publish: {remote: "downstream", branch: "main"}}' .git/debaser/patches.json > .git/debaser/patches.new && mv .git/debaser/patches.new .git/debaser/patches.json && debaser list
```

**What you should see:** `debaser add` reports the patch `my-fix`. `debaser list` starts with the location header (`data`, `config`, `build`) followed by a fourth line `publish downstream/main`, then the patch `my-fix` with the description `carry: my fix`.

**If you see something else:** no `publish` header line means the patch list edit did not land (check `.git/debaser/patches.json` in `widget`); `debaser: command not found` means the `PATH` export did not point at `target/release`.

**Result:** passed (agent). `added my-fix: carry: my fix`; `debaser list` header shows a fourth line `publish downstream/main` and patch 1 `my-fix` with `carry: my fix`.

### Step 3 of 11: First publish creates the branch (US1)

**Why this step:** a publish target that does not exist yet is created with one commit whose only parent is the build (FR-010).

**Needs:** step 2.

**Run:**

```
cd specs/009-append-only-publish/.walkthrough/world/widget && export PATH="$(cd ../../../../.. && pwd)/target/release:$PATH" && debaser build --publish < /dev/null; echo "exit=$?"; git fetch -q downstream && git log -1 --format='parents: %P' downstream/main && git rev-parse debaser
```

**What you should see:** progress lines ending with `published <build> to downstream/main as <commit>` and `exit=0`. The `parents:` line shows exactly one commit id, the same id `git rev-parse debaser` prints on the last line.

**If you see something else:** `exit=1` with "has commits debaser did not publish" means `team.git` was not empty; a "no matching recipe" error means the recipe written in step 2 is missing.

**Result:** passed (agent). `published 7bc60d7 to downstream/main as 3bc18b6`, `exit=0`; `parents: 7bc60d70...` equals `git rev-parse debaser` (7bc60d70...).

### Step 4 of 11: An unchanged rebuild pushes nothing (US1)

**Why this step:** a nightly run without upstream or patch changes must not add a commit (FR-011, SC-004).

**Needs:** step 3.

**Run:**

```
cd specs/009-append-only-publish/.walkthrough/world/widget && export PATH="$(cd ../../../../.. && pwd)/target/release:$PATH" && git ls-remote downstream main && debaser build --publish < /dev/null; echo "exit=$?"; git ls-remote downstream main
```

**What you should see:** the run ends with `downstream/main already holds this build; nothing to publish` and `exit=0`; both `ls-remote` lines show the same commit id.

**If you see something else:** a second publish commit means the content comparison failed, for example because the build step writes something that changes every run into tracked files.

**Result:** passed (agent). `downstream/main already holds this build; nothing to publish`, `exit=0`; `ls-remote` showed `3bc18b6...` before and after. (The first attempt piped the output through `tail`, which hid the exit code; rerun with the exact command.)

### Step 5 of 11: Upstream moves; the publish is a fast-forward with two parents (US1)

**Why this step:** this is the core promise: the published branch only moves forward, and its content equals the checked build (SC-001, SC-002).

**Needs:** step 4.

**Run:**

```
cd specs/009-append-only-publish/.walkthrough/world && export PATH="$(cd ../../../.. && pwd)/target/release:$PATH" && (cd seed && echo two > b.txt && git add b.txt && git commit -qm "upstream moves" && git push -q origin main) && cd widget && git fetch -q downstream && git rev-parse downstream/main > ../old-head && debaser build --publish < /dev/null; echo "exit=$?"; git fetch -q downstream && git log -1 --format='parents: %P' downstream/main && echo "first parent was the old head: $(git rev-parse downstream/main^1 | cmp -s - ../old-head && echo yes || echo no)" && echo "second parent is the build: $(test "$(git rev-parse downstream/main^2)" = "$(git rev-parse debaser)" && echo yes || echo no)" && git diff --quiet debaser downstream/main && echo "same content: yes" && git merge-base --is-ancestor "$(cat ../old-head)" downstream/main && echo "old head still reachable: yes"
```

**What you should see:** `published ... to downstream/main as ...`, `exit=0`, a `parents:` line with two ids, then `first parent was the old head: yes`, `second parent is the build: yes`, `same content: yes` and `old head still reachable: yes`.

**If you see something else:** any `no`, or a missing `yes` line, means the publish rewrote history or published different content; that is a bug.

**Result:** passed (agent). `published f18f7fe to downstream/main as ccbaa65`; result.json exitCode 0; `parents: 3bc18b6... f18f7fe...`; first parent was the old head: yes; second parent is the build: yes; same content: yes; old head still reachable: yes.

### Step 6 of 11: The publish commit says what was built (US3)

**Why this step:** `git log --first-parent` on the published branch should answer "which upstream commit, which patches" without any other tool (FR-015, SC-005).

**Needs:** step 5.

**Run:**

```
cd specs/009-append-only-publish/.walkthrough/world/widget && git log --first-parent -1 downstream/main
```

**What you should see:** a subject `debaser: world/upstream@... with 1 patch` (the scratch upstream is the local `upstream.git`, which debaser names after its last two path parts), an `Upstream: world/upstream main ...` line with the full upstream commit, a `Patches, in merge order:` list with `1. my-fix` and its short commit, then the three trailers `Debaser-Build:`, `Debaser-Branch: debaser` and `Debaser-Upstream: world/upstream`.

**If you see something else:** a missing trailer would make the next publish treat this commit as foreign; a missing patch line means the build record did not list the merged patch.

**Result:** passed (agent), with a corrected expectation. Subject `debaser: world/upstream@4342332 with 1 patch`, `Upstream: world/upstream main 4342332...`, `1. my-fix  f15c33a` with `carry: my fix`, trailers `Debaser-Build: f18f7fe...`, `Debaser-Branch: debaser`, `Debaser-Upstream: world/upstream`. The draft expected `acme/widget`; the scratch upstream is the local `upstream.git`, so the step text now says `world/upstream`.

### Step 7 of 11: A commit pushed by hand is never dropped silently (US2)

**Why this step:** someone pushes straight onto the published branch; a headless publish must refuse before building and name the commit (FR-012, FR-013, SC-003).

**Needs:** step 6.

**Run:**

```
cd specs/009-append-only-publish/.walkthrough/world && export PATH="$(cd ../../../.. && pwd)/target/release:$PATH" && rm -rf other && git clone -q team.git other && (cd other && echo urgent > hotfix.txt && git add hotfix.txt && git commit -qm "hotfix: urgent change" && git push -q origin main) && cd widget && debaser build --publish < /dev/null; echo "exit=$?"
```

**What you should see:** `debaser: downstream/main has 1 commit debaser did not publish:` (or the plural form), a line with a short id and `hotfix: urgent change`, a hint naming `--adopt` and adding the change as a patch, and `exit=1`. No build steps run.

**If you see something else:** `exit=0` with a publish would mean the hotfix was dropped silently, the failure this feature must prevent.

**Result:** passed (agent). `debaser: downstream/main has 1 commit debaser did not publish:`, `c460034 hotfix: urgent change`, the `--adopt` hint, `exit=1`; only `fetching downstream main` ran before the refusal, no build step.

### Step 8 of 11: Take the branch over with --adopt (US2)

**Why this step:** `--adopt` is the explicit consent; debaser first shows what the build changes, then publishes, and the branch is debaser's again (SC-007).

**Needs:** step 7.

**Run:**

```
cd specs/009-append-only-publish/.walkthrough/world/widget && export PATH="$(cd ../../../../.. && pwd)/target/release:$PATH" && debaser build --adopt < /dev/null; echo "exit=$?"; debaser build --publish < /dev/null; echo "exit=$?"
```

**What you should see:** the first run lists the hotfix commit and a change summary like `the build changes downstream/main: 0 files added, 1 removed, 0 changed` with `removed: hotfix.txt`, then `published ... to downstream/main as ...` and `exit=0`. The second run needs no consent: it ends with `downstream/main already holds this build; nothing to publish` and `exit=0`.

**If you see something else:** a second refusal means the adopted publish commit was not recognized as debaser's own.

**Result:** passed (agent). The `--adopt` run listed `c460034 hotfix: urgent change`, `the build changes downstream/main: 0 files added, 1 removed, 0 changed`, `removed: hotfix.txt`, then `published f019612 to downstream/main as 3c3ce08` (result.json exitCode 0, foreign 1). The next `build --publish` printed `downstream/main already holds this build; nothing to publish` (exitCode 0, unchanged) without asking.

### Step 9 of 11: Status shows the published branch (US4)

**Why this step:** people and CI jobs should see the publication state without reading git (FR-019).

**Needs:** step 8.

**Run:**

```
cd specs/009-append-only-publish/.walkthrough/world/widget && export PATH="$(cd ../../../../.. && pwd)/target/release:$PATH" && debaser status --fetch && debaser status --json | jq .publish
```

**What you should see:** the header with the `publish downstream/main` line, then a line `published <short> (<age>) · holds the last build`. The JSON shows `"remote": "downstream"`, `"branch": "main"`, `"exists": true`, `"holdsLastBuild": true` and `"foreignCommits": 0`.

**If you see something else:** `differs from the last build` right after step 8 would mean status compares against the wrong commit.

**Result:** passed (agent). Header line `publish downstream/main`; `published 3c3ce08 (6s ago) · holds the last build`; JSON `remote: downstream`, `branch: main`, `exists: true`, `holdsLastBuild: true`, `foreignCommits: 0`. (`status --json` also prints its human lines on stderr, as before this feature.)

### Step 10 of 11: Publish later, and after a rollback (US5)

**Why this step:** a build that was not published can be published without rebuilding, and a rollback never touches the published branch (FR-008, FR-018).

**Needs:** step 9.

**Run:**

```
cd specs/009-append-only-publish/.walkthrough/world && export PATH="$(cd ../../../.. && pwd)/target/release:$PATH" && (cd seed && git pull -q && echo three > c.txt && git add c.txt && git commit -qm "upstream moves again" && git push -q origin main) && cd widget && debaser build < /dev/null; echo "exit=$?"; debaser publish; echo "exit=$?"; git fetch -q downstream && git rev-parse downstream/main > ../before-rollback && debaser rollback; echo "exit=$?"; git ls-remote downstream main | cut -c1-40 | cmp -s - ../before-rollback && echo "rollback left downstream/main alone: yes"; debaser publish; echo "exit=$?"; git fetch -q downstream && git diff --quiet debaser downstream/main && echo "published the restored build: yes"
```

**What you should see:** the plain build ends with `not published: run debaser publish, or build --publish next time` and `exit=0`; `debaser publish` prints `published ... to downstream/main as ...` and `exit=0`; the rollback prints its usual line plus `the published branch downstream/main still holds the build it had; run debaser publish to publish this one`; then `rollback left downstream/main alone: yes`, another `published ...`, `exit=0` and `published the restored build: yes`.

**If you see something else:** `debaser publish` refusing with "only a build debaser finished can be published" after the rollback means the last-build ref was not moved by the rollback.

**Result:** passed (agent). Plain build: `not published: run debaser publish, or build --publish next time` (exitCode 0, not-requested); `debaser publish`: `published 97c8419 to downstream/main as c698bd2`, `exit=0`; rollback: `rolled back to debaser-prev (f019612)` plus `the published branch downstream/main still holds the build it had; run debaser publish to publish this one`, `exit=0`; `rollback left downstream/main alone: yes`; second `debaser publish`: `published f019612 to downstream/main as 742a5ce`, `exit=0`; `published the restored build: yes`.

### Step 11 of 11: Without a publish target, --publish is refused (US1)

**Why this step:** without the setting nothing in this feature is active, and asking for it is a clear usage error (FR-004).

**Needs:** step 10.

**Run:**

```
cd specs/009-append-only-publish/.walkthrough/world/widget && export PATH="$(cd ../../../../.. && pwd)/target/release:$PATH" && jq 'del(.publish)' .git/debaser/patches.json > .git/debaser/patches.new && mv .git/debaser/patches.new .git/debaser/patches.json && debaser list | head -4 && debaser build --publish < /dev/null; echo "exit=$?"
```

**What you should see:** the `list` header has only the `data`, `config` and `build` lines; the build prints `debaser: --publish needs a publish target in ...patches.json ("publish": {"remote": ..., "branch": ...})` and `exit=1`.

**If you see something else:** a `publish` header line or a publish attempt means the setting was not removed.

**Result:** passed (agent). `debaser list` header shows only `data`, `config`, `build`; `debaser: --publish needs a publish target in .../patches.json ("publish": {"remote": ..., "branch": ...})` followed by the usage text (as for every usage error), `exit=1`.

## Coverage

- US1 (fast-forward publish): steps 3, 4, 5, 11.
- US2 (consent for foreign commits): steps 7, 8.
- US3 (what the history says): step 6 (blame through the second parent is covered by the integration tests, not here).
- US4 (status and reports): step 9 (`result.json` and report.md are covered by the integration tests).
- US5 (publish later, rollback): step 10.

## Not covered here

- The terminal questions (`Publish ...? [y/N]` and the consent form): they need an interactive terminal; run `debaser build` in `widget` without `< /dev/null` to see them. The integration tests answer them on a pseudo-terminal.
- A rejected push and a missing git identity: they need a remote that refuses pushes or a stripped git configuration; the integration tests cover both.

## Results

All 11 steps passed, run by the agent on 2026-12-11 with the release binary of 683458a. A first publish created `downstream/main` with the build as its only parent; an unchanged rebuild pushed nothing; after upstream moved, the publish was a fast-forward with two parents and the build's exact content; the publish commit names upstream, the patch and the trailers; a commit pushed by hand stopped a headless publish before building, and `--adopt` took it over after listing it and the removed file; `status` shows the published head and that it holds the last build; a declined build and a rolled-back build were published later with `debaser publish`, and rollback left the published branch alone; without a target `--publish` is a usage error. One expectation in step 6 was corrected (the scratch upstream is named `world/upstream`, not `acme/widget`). Not tried by hand: the terminal questions, a rejected push and a missing git identity (covered by integration tests).
