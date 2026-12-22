---
runbook_version: 1
feature: 015-config-cli
status: drafted
mode: light
steps_total: 9
step_results: pending,pending,pending,pending,pending,pending,pending,pending,pending
drafted_at: 4840485
drafted_fingerprint: 892662e4aca658111384ffcaa1520af2b162108a5c1439a9793632894c0320af
tested_at:
tested_fingerprint:
updated: 2026-12-19
---

# Try it: Config CLI and harness profiles

<!-- runbook-status -->
> **Status:** drafted · 0 of 9 steps · Mode: light · Drafted at 4840485 · 2026-12-19
<!-- /runbook-status -->

## What you're testing

Until now every debaser setting lived in `patches.json` inside `.git/debaser/`, and setting up a coding agent meant hand-writing a `harness` object with the right command array, prompt placeholder and permission flags. This feature adds `debaser config`, which shows every setting with its value and whether it is a built-in default or set by you, and `config set` / `config unset`, which change one key path at a time with validation. `harness.kind` becomes a profile: naming `claude`, `codex`, `pi` or `opencode` is enough to get a working call. `harness.timeout_seconds` is renamed to `harness.timeout` and takes durations such as `10m`.

The journey:

1. build debaser from this branch;
2. create a throwaway repository with one patch;
3. read the defaults with `debaser config`;
4. pick an agent with one command and see the expanded call;
5. replace the call with a custom command, then switch the kind and keep it;
6. set and clear a duration;
7. try the refusals that teach (an owned key, an unknown key, a bad value);
8. read the same settings as JSON;
9. load a patch list that still has `timeout_seconds`.

Run every command from the root of this worktree (the directory that holds `Cargo.toml`). Each command runs in a subshell, so your shell stays where it is. `NO_COLOR=1` keeps the output plain so it can be compared line by line, and standard input comes from `/dev/null` so debaser never stops to ask.

## Test environment

No fixtures. Step 2 creates a git repository in a fresh temporary directory (`mktemp -d` under `$TMPDIR`) and writes its path to `specs/015-config-cli/.walkthrough/world-dir` (the scratch folder ignores itself). The debaser binary is the debug build from Step 1 at `target/debug/debaser`. `jq` must be available.

## Steps

### Step 1 of 9: Build debaser from this branch (US1)

**Why this step:** every later step runs this branch's binary, not the installed one.

**Run:**

```
nice -n 15 cargo build --locked -p debaser && ./target/debug/debaser --version
```

**What you should see:** cargo finishes without errors, then one line `debaser 0.2.3-dev+<commit>` (with `.dirty` if the worktree has changes).

**If you see something else:** a compile error means the branch does not build; stop here.

**Result:**

### Step 2 of 9: Create a throwaway repository with one patch (US1)

**Why this step:** `debaser config` reads a patch list, so the world needs one. `debaser add` creates it, as it would for a new user.

**Needs:** Step 1.

**Run:**

```
(W=$(mktemp -d) && git -C "$W" init -q -b main widget && git -C "$W/widget" commit -q --allow-empty -m base && git -C "$W/widget" switch -q -c feature && git -C "$W/widget" commit -q --allow-empty -m feature && git -C "$W/widget" switch -q main && mkdir -p specs/015-config-cli/.walkthrough && echo "$W/widget" > specs/015-config-cli/.walkthrough/world-dir && cd "$W/widget" && NO_COLOR=1 "$OLDPWD/target/debug/debaser" add feature --upstream acme/widget </dev/null)
```

**What you should see:** one line `added feature: feature`.

**If you see something else:** an error about git identity means `user.name` or `user.email` is not configured.

**Result:**

### Step 3 of 9: Read the defaults (US1)

**Why this step:** this is the core promise: every setting, its value and its source, without opening the file.

**Needs:** Step 2.

**Run:**

```
(D=$PWD/target/debug/debaser && cd "$(cat specs/015-config-cli/.walkthrough/world-dir)" && NO_COLOR=1 "$D" config </dev/null)
```

**What you should see:** an `upstream` row reading `acme/widget · remote upstream · branch main` marked `set`; `branch debaser`, `base_recipe auto`, `tree ../widget-debaser` and `publish none` marked `default`; `rebase all` marked `set` (the bootstrap writes it); a `harness  no agent` section with `timeout 15m`, `attempts 3` and `tasks (none)`, all `default`; and a last line naming the patch list's path ending in `.git/debaser/patches.json`.

**If you see something else:** `branch` marked `set` means the value-based exception for `branch` is missing.

**Result:**

### Step 4 of 9: Pick an agent with one command (US2)

**Why this step:** naming a known agent must be enough to get a complete, working call.

**Needs:** Step 2.

**Run:**

```
(D=$PWD/target/debug/debaser && cd "$(cat specs/015-config-cli/.walkthrough/world-dir)" && NO_COLOR=1 "$D" config set harness.kind </dev/null; echo "---"; NO_COLOR=1 "$D" config set harness.kind claude </dev/null; echo "---"; NO_COLOR=1 "$D" config harness </dev/null)
```

**What you should see:** first, the five profiles `claude`, `codex`, `pi`, `opencode` and `plain`, each with a one-line description and whether its executable is found. Then `harness.kind` changing from none to `claude`, with the expanded call `claude -p "Follow the instructions in {prompt_file}" --allowedTools Read,Edit,Write,Grep,Glob --setting-sources user --strict-mcp-config`, and a warning if `claude` is not on `PATH` (the value is saved anyway). Last, the harness section with `kind claude` marked `set` and that call marked `default`.

**If you see something else:** an empty command, or the call missing `{prompt_file}`, means the profile did not expand.

**Result:**

### Step 5 of 9: Replace the call, then switch the kind (US2, US3)

**Why this step:** a custom command must win over the profile, keep the adapter, and survive a change of kind with a warning.

**Needs:** Step 4.

**Run:**

```
(D=$PWD/target/debug/debaser && cd "$(cat specs/015-config-cli/.walkthrough/world-dir)" && NO_COLOR=1 "$D" config set harness.command "my-agent -p '{prompt_file}' --fast" </dev/null; echo "---"; NO_COLOR=1 "$D" config set harness.kind codex </dev/null; echo "---"; NO_COLOR=1 "$D" config harness.command </dev/null)
```

**What you should see:** the command changing from the built-in call to `my-agent -p {prompt_file} --fast`; then `harness.kind claude → codex` with a warning that a custom command is still set and wins; last, the `command` row showing `my-agent -p {prompt_file} --fast` marked `set`.

**If you see something else:** the command reverting to the codex call means the kind change dropped the custom command.

**Result:**

### Step 6 of 9: Set and clear a duration (US4)

**Why this step:** `harness.timeout` takes durations, refuses nonsense, and goes back to `15m` when cleared.

**Needs:** Step 2.

**Run:**

```
(D=$PWD/target/debug/debaser && cd "$(cat specs/015-config-cli/.walkthrough/world-dir)" && NO_COLOR=1 "$D" config set harness.timeout 1h30m </dev/null; echo "--- exit $?"; NO_COLOR=1 "$D" config set harness.timeout ten </dev/null; echo "--- exit $?"; NO_COLOR=1 "$D" config unset harness.timeout </dev/null; echo "--- exit $?")
```

**What you should see:** `harness.timeout  15m → 1h30m` and exit 0; a refusal of `ten` naming the accepted forms (a whole number of seconds, or `s`, `m`, `h` such as `90s`, `10m`, `1h30m`) and exit 1; then `harness.timeout  1h30m → 15m` with a default marker and exit 0.

**If you see something else:** exit 2 on the refusal means the exit code does not follow debaser's usage-error code.

**Result:**

### Step 7 of 9: The refusals that teach (US3)

**Why this step:** wrong keys and values must be refused with the way out, and the file must stay unchanged.

**Needs:** Step 2.

**Run:**

```
(D=$PWD/target/debug/debaser && cd "$(cat specs/015-config-cli/.walkthrough/world-dir)" && before=$(shasum .git/debaser/patches.json) && NO_COLOR=1 "$D" config set upstream.repo acme/other </dev/null; echo "--- exit $?"; NO_COLOR=1 "$D" config set harness.timout 10m </dev/null; echo "--- exit $?"; NO_COLOR=1 "$D" config set harness.attempts 0 </dev/null; echo "--- exit $?"; [ "$before" = "$(shasum .git/debaser/patches.json)" ] && echo "file unchanged")
```

**What you should see:** `upstream.repo` refused, naming `debaser add` as the command that owns it, exit 1; `harness.timout` refused as unknown, listing the known key paths, exit 1; `harness.attempts 0` refused because it must be a whole number of at least 1, exit 1; last, `file unchanged`.

**If you see something else:** no `file unchanged` line means a refused write touched the patch list.

**Result:**

### Step 8 of 9: The same settings as JSON (US5)

**Why this step:** scripts get every setting with its effective value and source from one document.

**Needs:** Step 5.

**Run:**

```
(D=$PWD/target/debug/debaser && cd "$(cat specs/015-config-cli/.walkthrough/world-dir)" && "$D" config --json </dev/null | jq -c '{branch, base_recipe, tree, kind: .["harness.kind"], command: .["harness.command"], timeout: .["harness.timeout"]}')
```

**What you should see:** one JSON line with `branch` `{"value":"debaser","source":"default"}`, `base_recipe` `{"value":"auto","source":"default"}`, `tree` with a value ending in `widget-debaser` and source `default`, `kind` `{"value":"codex","source":"set"}`, `command` with the array `["my-agent","-p","{prompt_file}","--fast"]` and source `set`, and `timeout` `{"value":"15m","source":"default"}`.

**If you see something else:** `null` for `base_recipe` or `tree` means the effective defaults are not applied in JSON.

**Result:**

### Step 9 of 9: A patch list with the old timeout key (US4)

**Why this step:** the rename must not be silent: the old key fails with a message naming the new one.

**Needs:** Step 2.

**Run:**

```
(D=$PWD/target/debug/debaser && cd "$(cat specs/015-config-cli/.walkthrough/world-dir)" && jq '.harness.timeout_seconds = 900' .git/debaser/patches.json > patches.tmp && mv patches.tmp .git/debaser/patches.json && NO_COLOR=1 "$D" config </dev/null; echo "--- exit $?")
```

**What you should see:** an error that `harness.timeout_seconds` is now `harness.timeout`, and exit 1.

**If you see something else:** the normal display means the old key is silently ignored.

**Result:**

## Coverage

The journey covers all five user stories: US1 (read every setting) in Steps 3 and 4, US2 (choose an agent) in Steps 4 and 5, US3 (change without knowing the schema) in Steps 5 and 7, US4 (durations) in Steps 6 and 9, US5 (JSON) in Step 8. It does not run a build with a real agent; the integration tests in `crates/debaser/tests/integration/harness.rs` cover that the expanded call is the one that runs.

## Results
