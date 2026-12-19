---
runbook_version: 1
feature: 014-pin-and-share-patchlist
status: passed
mode: light
steps_total: 10
step_results: passed,passed,passed,passed,passed,passed,passed,passed,passed,passed
drafted_at: 56b4843
drafted_fingerprint: 6a833a8aada41beae94833ca7dfda6336c9c4b9f210e584e72e2aca51756586f
tested_at: 61b65c8
tested_fingerprint: 5ca3beafe677af6aef871278de76432571faec551d0502ad897e1d41484e8539
updated: 2026-12-19
---

# Try it: Pin the upstream, and share a patch list to rebuild from

<!-- runbook-status -->
> **Status:** passed · 10 of 10 steps (10 passed) · Mode: light · Tested at 61b65c8 · 2026-12-19
<!-- /runbook-status -->











## What you're testing

Until now every build started from the tip of the upstream branch, and the patch list stayed private to its checkout. This feature adds `debaser pin <tag|commit>` (and `pin --clear`) so a build merges onto exactly one upstream commit, and `debaser export` / `debaser import` so a second person rebuilds the same thing from one file, with nothing but read access.

The journey, all in a throwaway world of local bare repositories that stand in for GitHub (`DEBASER_GITHUB=file://…/gh`):

1. build debaser from this branch;
2. create the world: upstream `acme/widget` with a tag `v1.0` and one newer commit, a fork `me/widget`, and machine A with one own branch `feat` based on the newer tip;
3. pin `v1.0` and build: the build sits on `v1.0`, the newer upstream commit stays out, `feat` carries only its own commit;
4. read `status` and `status --json` under the pin;
5. export before and after pushing the rebased `feat`;
6. import without a terminal and without `--yes` (refused, commands listed), then with `--yes` into an empty directory;
7. build on the receiving side and compare with machine A;
8. the receiver clears the pin and builds on the tip;
9. a second import into the receiver's clone is refused and changes nothing.

Run every command from the worktree root (`/Users/roland/Projects/tools/debaser/.claude/worktrees/014-pin-and-share-patchlist`).

## Test environment

No fixtures: everything runs against local bare git repositories in a temporary directory whose path is kept in `specs/014-pin-and-share-patchlist/.walkthrough/world-dir`. Teardown: `rm -rf "$(cat specs/014-pin-and-share-patchlist/.walkthrough/world-dir)"`.

## Steps

### Step 1 of 10: Build debaser from this branch (US1, US2, US3)

**Why this step:** every later step runs the binary built from this worktree. Its help must list the three new commands.

**Run:**

```
CARGO_TARGET_DIR=/private/tmp/claude-501/s/033203559592/scratchpad/tgt-014 nice -n 15 cargo build --release -p debaser && /private/tmp/claude-501/s/033203559592/scratchpad/tgt-014/release/debaser --version && /private/tmp/claude-501/s/033203559592/scratchpad/tgt-014/release/debaser --help 2>&1 | rg '^\s+(pin|export|import)\b'
```

**What you should see:** cargo ends with `Finished` for the `release` profile, then `debaser 0.2.3-dev+` and a commit id, then help lines starting with `pin`, `export` and `import`.

**If you see something else:** a compile error means the branch does not build here; stop. Missing help lines mean the usage text of spec 014 is not in this build.

**Result:** passed (agent). Release build finished; `debaser 0.2.3-dev+61b65c8`; help lists `pin [<tag>|<commit>] [--json]`, `pin --clear`, `export [--output <file>]`, `import <file> [--into <dir>] [--branch <name>] [--yes] [--json]`.

### Step 2 of 10: Create the world: upstream with a tag, a fork, and machine A

**Why this step:** it builds the stand-in GitHub. `seed` commits `base`, tags it `v1.0`, then commits `after.txt` (an upstream change newer than the tag). Machine A (`a`) clones upstream as `upstream`, uses `me/widget` as `origin`, creates the own branch `feat` on the newer tip, pushes it to the fork, writes a local recipe with one trivial step, and adds `feat` to the patch list.

**Needs:** Step 1.

**Run:**

```
(cd "$(mktemp -d "${TMPDIR:-/tmp}/debaser-014.XXXXXX")" && pwd -P) > specs/014-pin-and-share-patchlist/.walkthrough/world-dir && (cd "$(cat specs/014-pin-and-share-patchlist/.walkthrough/world-dir)" && mkdir -p bin gh/acme gh/me && ln -s /private/tmp/claude-501/s/033203559592/scratchpad/tgt-014/release/debaser bin/debaser && git init -q --bare -b main gh/acme/widget.git && git init -q --bare -b main gh/me/widget.git && git clone -q gh/acme/widget.git seed && (cd seed && echo base > README && git add README && git commit -qm base && git tag -a v1.0 -m v1.0 && echo after > after.txt && git add after.txt && git commit -qm "up: after v1.0" && git push -q origin main v1.0) && git clone -q -o upstream "file://$PWD/gh/acme/widget.git" a && cd a && git remote add origin "file://$(cd .. && pwd -P)/gh/me/widget.git" && git push -q origin main && git switch -qc feat main && echo feat > feat.txt && git add feat.txt && git commit -qm "feat: add feat.txt" && git push -q origin feat && git switch -q main && mkdir -p .git/debaser && printf 'version = 2\nreplace_steps = true\n\n[[steps]]\nname = "check"\nrun = ["true"]\n' > .git/debaser/recipe.toml && DEBASER_GITHUB="file://$(cd .. && pwd -P)/gh" NO_COLOR=1 ../bin/debaser add feat "carry: feat" < /dev/null && jq -c .upstream .git/debaser/patches.json)
```

**What you should see:** an `added feat: carry: feat` line, then `{"repo":"acme/widget","remote":"upstream","branch":"main"}` (no `pin` key).

**If you see something else:** a git error about the author identity means `user.name` or `user.email` is not set; a different `repo` means debaser read the upstream URL differently than the stand-in GitHub expects, and later export and import steps will not line up.

**Result:** passed (agent). `added feat: carry: feat`, then `{"repo":"acme/widget","remote":"upstream","branch":"main"}` (no `pin`). Git's "cloned an empty repository" warning for the seed clone is expected.

### Step 3 of 10: Pin `v1.0` and build on it (US1)

**Why this step:** the core of the pin. `pin v1.0` fetches the tag from upstream and records its commit; the build must merge onto that commit, rebase `feat` so it carries only its own commit, and keep `after.txt` (newer than the pin) out.

**Needs:** Step 2.

**Run:**

```
cd "$(cat specs/014-pin-and-share-patchlist/.walkthrough/world-dir)/a" && export DEBASER_GITHUB="file://$(cd .. && pwd -P)/gh" NO_COLOR=1 && ../bin/debaser pin v1.0 < /dev/null && ../bin/debaser pin < /dev/null && ../bin/debaser build < /dev/null 2>&1 | rg 'resetting debaser|built debaser on upstream'; git merge-base --is-ancestor 'v1.0^{commit}' debaser && echo base-is-v1.0; git cat-file -e debaser:after.txt 2>/dev/null && echo after-present || echo after-absent; git rev-list --count 'v1.0..feat'
```

**What you should see:** `pinned at v1.0 (<full 40-character commit>)`, then `pinned at v1.0 (<short>) on upstream/main`, then the build's lines `debaser: resetting debaser to upstream v1.0 (<short>)` and `debaser: built debaser on upstream v1.0 (<short>) with 1 patch`, then `base-is-v1.0`, `after-absent`, and `1` (feat carries one commit on top of the tag).

**If you see something else:** `after-present` means the build used the branch tip or `feat` dragged the newer upstream commit in (FR-004); a count of `2` means the rebase replayed `up: after v1.0` along with `feat`'s own commit.

**Result:** passed (agent, after a runbook correction).

Expected vs actual:
- ✔ `pinned at v1.0 (<full commit>)` → `pinned at v1.0 (637aa93e3c3cef5743f457205740c0eb608e28a8)`
- ✔ `pinned at v1.0 (<short>) on upstream/main` → `pinned at v1.0 (637aa93) on upstream/main`
- ✔ build lines → `debaser: resetting debaser to upstream v1.0 (637aa93)`, `debaser: built debaser on upstream v1.0 (637aa93) with 1 patch`
- ✔ `base-is-v1.0`, `after-absent`, `1`
- Report: `Reset to v1.0 (637aa93)`, `rebased feat: 74f22b2 to 1ea0082 (clean)`; manifest `upstream.pin` is `{"commit":"637aa93…","tag":"v1.0"}`.

Correction: the first run piped the build through `tail -3`, which since spec 013 shows only the detail lines (`merged …`, `report: …`, `push: …`) after the summary line. The command now filters for the reset and summary lines; the feature output was right both times.


### Step 4 of 10: `status` under the pin (US1)

**Why this step:** status must name the pinned base and treat the newer upstream commit as information, and `status --json` must add `upstream.pin` while `upstream.tip` stays the branch tip.

**Needs:** Step 3.

**Run:**

```
cd "$(cat specs/014-pin-and-share-patchlist/.walkthrough/world-dir)/a" && export DEBASER_GITHUB="file://$(cd .. && pwd -P)/gh" NO_COLOR=1 && ../bin/debaser status < /dev/null | head -5; ../bin/debaser status --json < /dev/null | jq -c '.upstream'; git rev-parse upstream/main
```

**What you should see:** a header line naming `pinned at v1.0 (<short>)` with `1 newer upstream commit`; a JSON line whose `pin` has `commit`, `tag: "v1.0"`, `newerCommits: 1` and `onBranch: true`, and whose `tip` equals the commit printed on the last line (the branch tip, not the pin).

**If you see something else:** no `pin` key means status ignores the pin (FR-007); a `tip` equal to the pin means the JSON shape changed for existing consumers.

**Result:** passed (agent).
- ✔ header → `debaser · no run in progress · upstream upstream/main pinned at v1.0 (637aa93), 1 newer upstream commit`
- ✔ JSON → `"pin":{"commit":"637aa93…","tag":"v1.0","newerCommits":1,"onBranch":true}`
- ✔ `tip` `8f434d36…` equals `git rev-parse upstream/main`, not the pin
- With `--json` the text block goes to stderr, so it shows a second time in a combined terminal; not a duplicate.

### Step 5 of 10: Export before and after pushing the rebased `feat` (US2)

**Why this step:** the build rebased `feat` onto `v1.0`, so the fork still holds the old `feat`. Export must warn that the receiver gets the pushed state. After `debaser push feat` the warning must go away. The file must name upstream as a GitHub URL, `feat` as a fork branch of `me/widget`, carry the pin and the inlined recipe, and nothing local.

**Needs:** Step 3.

**Run:**

```
cd "$(cat specs/014-pin-and-share-patchlist/.walkthrough/world-dir)/a" && export DEBASER_GITHUB="file://$(cd .. && pwd -P)/gh" NO_COLOR=1 && ../bin/debaser export --output ../shared.json < /dev/null; ../bin/debaser push feat < /dev/null | tail -1; ../bin/debaser export --output ../shared.json < /dev/null && jq -c '{v: .version, up: .upstream, branch, src: [.patches[].source], recipe: (.recipe.text | length > 0)}' ../shared.json && rg -c 'harness|publish|retired|file://|/private/|/tmp/' ../shared.json || echo clean
```

**What you should see:** first a `debaser: warning:` line saying the receiver gets the pushed state of `feat`, then `exported 1 patch to ../shared.json`; then the push line; then a second `exported 1 patch to ../shared.json` without a warning; then `{"v":1,"up":{"url":"https://github.com/acme/widget.git","branch":"main","pin":{"commit":"…","tag":"v1.0"}},"branch":"debaser","src":[{"kind":"fork-branch","repo":"me/widget","branch":"feat"}],"recipe":true}` and finally `clean`.

**If you see something else:** `cannot export: … not publicly readable` means the anonymous check could not read the `file://` fork; any count instead of `clean` means a local path, harness or publish setting leaked into the file (FR-014, SC-006).

**Result:** passed (agent).
- ✔ before the push → `debaser: warning: the receiver gets the pushed state of feat (local has diverged from its pushed copy)`, `exported 1 patch to ../shared.json`
- ✔ `debaser push feat` → `pushed feat to origin`; second export without warning
- ✔ file → `{"v":1,"up":{"url":"https://github.com/acme/widget.git","branch":"main","pin":{"commit":"637aa93…","tag":"v1.0"}},"branch":"debaser","src":[{"kind":"fork-branch","repo":"me/widget","branch":"feat"}],"recipe":true}`
- ✔ `clean`

### Step 6 of 10: Import without `--yes`, then with `--yes` into an empty directory (US3)

**Why this step:** the file brings a recipe command, so an import without a terminal must refuse and list it (FR-021). With `--yes` it clones upstream into `widget/`, writes the list and the recipe, and prints the next commands instead of building.

**Needs:** Step 5.

**Run:**

```
cd "$(cat specs/014-pin-and-share-patchlist/.walkthrough/world-dir)" && mkdir receiver && cd receiver && export DEBASER_GITHUB="file://$(cd .. && pwd -P)/gh" NO_COLOR=1 && ../bin/debaser import ../shared.json < /dev/null; echo "exit=$?"; ls; ../bin/debaser import ../shared.json --yes < /dev/null; ls; jq -c '.upstream' widget/.git/debaser/patches.json
```

**What you should see:** `cannot import: the file brings commands`, the listed `check` step running `true`, and `read them above and pass --yes to import`, then `exit=1` and an empty `ls`. Then `imported 1 patch for acme/widget, pinned at v1.0 (<short>)`, a `next:` block with `cd widget`, `debaser list`, `debaser build`, then `widget` from `ls`, and an upstream JSON with `"repo":"acme/widget"`, `"remote":"origin"` and the same `pin` as the sharer.

**If you see something else:** a directory created by the refused import breaks FR-016/FR-021 (nothing may change before confirmation); a `remote` other than `origin` means the fresh clone's remote was not used.

**Result:** passed (agent).
- ✔ without `--yes` → `cannot import: the file brings commands`, `check: true`, `read them above and pass --yes to import`, `exit=1`, empty `ls`
- ✔ with `--yes` → `imported 1 patch for acme/widget, pinned at v1.0 (637aa93)`, `next:` with `cd widget`, `debaser list`, `debaser build`
- ✔ `widget` created; upstream `{"repo":"acme/widget","remote":"origin","branch":"main","pin":{"commit":"637aa93…","tag":"v1.0"}}`

### Step 7 of 10: The receiver builds the same thing (US3)

**Why this step:** the success criterion of the whole feature: with only the file and read access, the receiver's build sits on the same base with the same patch content (SC-003, SC-004).

**Needs:** Step 6.

**Run:**

```
cd "$(cat specs/014-pin-and-share-patchlist/.walkthrough/world-dir)/receiver/widget" && export DEBASER_GITHUB="file://$(cd ../.. && pwd -P)/gh" NO_COLOR=1 && ../../bin/debaser list < /dev/null && ../../bin/debaser build < /dev/null 2>&1 | rg 'resetting debaser|built debaser on upstream'; git rev-parse 'debaser^{tree}' && git -C ../../a rev-parse 'debaser^{tree}'
```

**What you should see:** `list` shows one patch, the fork branch `me/widget:feat`; the build ends with `debaser: built debaser on upstream v1.0 (<short>) with 1 patch`; the last two lines are the same tree id (identical content on both machines).

**If you see something else:** a fetch failure for `me/widget:feat` means the fork reference in the file does not resolve through `DEBASER_GITHUB`; different tree ids mean the receiver built a different base or a different `feat`.

**Result:** passed (agent, after a runbook correction).
- ✔ `list` → `1  me/widget:feat  2026-12-19  carry: feat`
- ✔ build → `debaser: built debaser on upstream v1.0 (637aa93) with 1 patch`
- ✔ tree ids equal → `be9e4eb85b8dc855341a944a055e9f674904442e` on both machines

Correction: the step used `tail -1`, which shows a detail line since spec 013; it now filters for the reset and summary lines.

### Step 8 of 10: The receiver clears the pin and follows the tip (US3, US1)

**Why this step:** an imported list is a starting point, not a snapshot (FR-023). Clearing the pin must work like on any list and the next build must include the newer upstream commit.

**Needs:** Step 7.

**Run:**

```
cd "$(cat specs/014-pin-and-share-patchlist/.walkthrough/world-dir)/receiver/widget" && export DEBASER_GITHUB="file://$(cd ../.. && pwd -P)/gh" NO_COLOR=1 && ../../bin/debaser pin --clear < /dev/null && ../../bin/debaser pin --clear < /dev/null && ../../bin/debaser build < /dev/null 2>&1 | rg 'resetting debaser|built debaser on upstream'; git cat-file -e debaser:after.txt && echo after-present; jq -c '.upstream | has("pin")' .git/debaser/patches.json
```

**What you should see:** `cleared the pin; following origin/main`, then `not pinned; following origin/main`, then a build line `debaser: built debaser on upstream <short> with 1 patch` (no tag), `after-present`, and `false`.

**If you see something else:** a refusal on `pin --clear` means the imported list carries import-specific state; `after.txt` missing means the build still used the pin.

**Result:** passed (agent, build filter corrected before running as in Steps 3 and 7).
- ✔ `cleared the pin; following origin/main`, then `not pinned; following origin/main`
- ✔ `debaser: resetting debaser to origin/main (8f434d3)`, `debaser: built debaser on upstream 8f434d3 with 1 patch`
- ✔ `after-present`, `false`

### Step 9 of 10: A second import into the receiver's clone is refused (US3)

**Why this step:** import never destroys (FR-019, SC-005). Run inside a clone that already holds a list, it must refuse and leave the list byte-identical.

**Needs:** Step 8.

**Run:**

```
cd "$(cat specs/014-pin-and-share-patchlist/.walkthrough/world-dir)/receiver/widget" && export DEBASER_GITHUB="file://$(cd ../.. && pwd -P)/gh" NO_COLOR=1 && shasum .git/debaser/patches.json && ../../bin/debaser import ../../shared.json --yes < /dev/null; echo "exit=$?"; shasum .git/debaser/patches.json
```

**What you should see:** a checksum line, then `cannot import: … already holds a patch list`, `exit=1`, and the same checksum line again.

**If you see something else:** a changed checksum means the import touched an existing list, the one thing it must never do.

**Result:** passed (agent). Checksum `2cf5cff8…` before and after; `cannot import: …/receiver/widget/.git/debaser already holds a patch list`; `exit=1`.

### Step 10 of 10: Pin refusals on machine A (US1)

**Why this step:** `pin` takes a tag or a commit only, and a ref the upstream cannot provide must change nothing.

**Needs:** Step 3.

**Run:**

```
cd "$(cat specs/014-pin-and-share-patchlist/.walkthrough/world-dir)/a" && export DEBASER_GITHUB="file://$(cd .. && pwd -P)/gh" NO_COLOR=1 && ../bin/debaser pin main < /dev/null; echo "exit=$?"; ../bin/debaser pin v9.9 < /dev/null; echo "exit=$?"; ../bin/debaser pin < /dev/null
```

**What you should see:** a refusal for `main` saying `pin` takes a tag or a commit, `exit=1`; a refusal for `v9.9` (`pin takes a tag or a commit of acme/widget`), `exit=1`; then `pinned at v1.0 (<short>) on upstream/main`, unchanged.

**If you see something else:** an accepted `main` means branch names are not refused; a changed pin after a refusal breaks FR-002.

**Result:** passed (agent).
- ✔ `cannot pin "main": pin takes a tag or a commit of acme/widget`, `exit=1`
- ✔ `cannot pin "v9.9": pin takes a tag or a commit of acme/widget`, `exit=1` (the general refusal for a name that is neither a tag on upstream nor a commit, research R5; the step's guess "upstream cannot provide" was looser than the contract)
- ✔ `pinned at v1.0 (637aa93) on upstream/main`, unchanged

## Not covered here

- **PR patches that bring post-pin upstream commits** (FR-004a warning), **moved tags** and **an unreachable pinned commit**: they need a PR ref or a rewritten upstream tag; the integration tests in `crates/debaser/tests/integration/pin.rs` cover them.
- **The terminal confirmation of import** (yes/no in a pty) and **the publish message under a pin**: covered by `share.rs` and unit tests; the walkthrough runs without a terminal and without a publish target.
- **Export refusals** for credentials in the recipe, a private fork and a never-pushed own branch: covered by `share.rs`.

## Coverage

- **US1 (pin)**: Steps 3, 4, 8 and 10.
- **US2 (export)**: Step 5.
- **US3 (import)**: Steps 6, 7, 8 and 9.

## Results

All 10 steps passed, run by the agent on 2026-12-19 against the rebased branch (`61b65c8`). Three steps needed a runbook correction, not a code change: since spec 013 a plain build prints detail lines after its summary, so `tail` showed the wrong line; the build commands now filter for the reset and summary lines.

What the run shows: `debaser pin v1.0` records the tag's commit; a pinned build resets to `v1.0`, rebases the own branch `feat` so it carries only its own commit, and keeps the newer upstream commit out; `status`, the report and the manifest name the pin while `status --json` keeps `tip` as the branch tip. `debaser export` warns until the rebased branch is pushed, then writes a file with a GitHub upstream URL, the pin, `feat` as a fork branch and the inlined recipe, and nothing local. `debaser import` refuses without `--yes` and lists the command, then clones into an empty directory; the receiver's build has the same tree as the sharer's. The receiver can clear the pin and build on the tip, a second import into the same clone is refused without changing the list, and `pin` refuses branch names and unknown tags while keeping the current pin.

Possible improvement noted: for a tag-shaped name upstream does not have, `cannot pin "v9.9": no tag v9.9 on upstream` would say more than the general refusal.
