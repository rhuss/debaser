# Contract: Parity suite, test hooks and allowed differences

Covers FR-002a, FR-005, FR-010 to FR-012b, SC-002, SC-003 and SC-009. The decisions are R17, R18 and R20 in [research.md](../research.md).

## Test hooks (FR-011a)

Both implementations read these variables. Unset, they change nothing.

| Variable | Value | Effect |
|---|---|---|
| `DEBASER_TEST_CLOCK` | epoch milliseconds | Every wall-clock and monotonic read returns `start + step × events`, where `events` is the number of run events emitted so far by this process |
| `DEBASER_TEST_CLOCK_STEP` | milliseconds, default `1000` | the `step` above |
| `DEBASER_TEST_FRAMES` | `events` | The live view draws once per run event and once at the end: no 100 ms ticks, no throttle |
| `DEBASER_TEST_FETCH_JOBS` | integer ≥ 1 | Rust only: the number of concurrent fetches (default 8) |
| `DEBASER_TEST_EVENTS` | file path | Rust only, integration tests: every run event appended to the file as one JSON line; turns the live view off like 0.1.2's test sink. Parity scenarios do not set it |

Existing variables keep their meaning: `DEBASER_GITHUB` (base URL of the fake GitHub), `DEBASER_DIR`, `NO_COLOR` and `TERM`.

## Scenario file

`crates/debaser/tests/parity/scenarios/<id>.toml`:

```toml
id = "build-three-sources"          # unique, also the file name
title = "a PR, a fork branch and an own branch merge and build"
covers = ["contract:14", "contract:15"]   # behavior-contract rows, optional

[world]                              # the test world (ports tests/support/world.ts)
clock = 1793786400000                # DEBASER_TEST_CLOCK; GIT_*_DATE derive from it
gh = "stub"                          # stub | none | missing
steps = "stub"                       # stub steps: test, typecheck, build

[recipe]                             # optional; the runner picks by binary
v1 = """..."""                       # 0.1.2 format, for the TypeScript binary
v2 = """..."""                       # v2 format, for the Rust binary

[[setup]]                            # world actions, in order
pull_request = { repo = "acme/widget", number = 1, file = "a.txt" }
[[setup]]
fork_branch = { name = "feature", file = "b.txt" }

[[run]]
args = ["add", "#1"]
[[run]]
args = ["build"]
tty = { cols = 100, rows = 40 }      # optional: run on a pseudo-terminal of this size
answers = ["y"]                      # optional: lines typed when asked
answer_after = "[y/N]  "             # optional, with tty: each answer also waits for this text
env = { NO_COLOR = "1" }             # optional extra environment
expect_code = 0                      # sanity check on top of the comparison
resize = [{ after_event = 12, cols = 80, rows = 24, touch = "held" }]   # optional: TIOCSWINSZ plus SIGWINCH after the n-th event; touch creates that file (relative to the root) right after
setup = [{ upstream_moves = { file = "c.txt" } }]     # optional: world actions applied just before this run
interrupt_after = { text = "running test", signal = "INT" }   # optional: { event = n } on a terminal, or { text = "..." }
cwd = "clone-debaser"                # optional: working directory relative to the world root (default "clone")
timeout = 120                        # optional: seconds before the run is killed
```

`tags` may only hold `recipe-format`, `stop-layout` (spec 007), `propose-note` (spec 010), `own-block` (spec 011), `ending` (spec 013) and `attribution` (spec 016). A scenario whose `id` differs from its file name, or that has unknown keys, is rejected.

A `recipe-format` scenario may set `compare` when its v2 output differs from 0.1.2 on purpose beyond the masks: `compare = "code"` compares only exit codes, also with a repository recipe; `compare = "none"` compares nothing with the reference, for a recipe 0.1.2 read and the port refuses (FR-031), where the exit codes differ too. The reference still runs (and is recorded), but its `expect_code` is not checked. Without the tag, `compare` is rejected. Either way the Rust output is pinned in `expected-v2/`.

The setup vocabulary is the Rust port of the world helpers (`crates/debaser/tests/support/world.rs`). Each `[[setup]]` entry, and each entry of a run's `setup`, is one action:

| Action | Keys | Effect |
|---|---|---|
| `pull_request` | `number`, `repo` (default `acme/widget`), change | a commit published as `refs/pull/<number>/head` on `<github>/<repo>.git` |
| `own_pull_request` | `number`, `name`, change | branch `name` pushed to the fork and published as upstream's `refs/pull/<number>/head`; no local branch |
| `fork_branch` | `name`, `repo` (default `other/widget`), change | a branch on `<github>/<repo>.git` |
| `own_branch` | `name`, `from` (default `upstream/main`), `push`, change | a branch in the clone, pushed to the fork with `push = true` |
| `upstream_moves` | change | a commit on upstream's `main` |
| `stub_gh` | a table keyed `"owner/repo#n"` of `{state, title, body, merge_commit, head}` | answers of the fake `gh`; `merge_commit` may name a commit as `@<name>`, `head` is `owner/repo:branch` |
| `no_gh` | none (`{}`) | a `gh` that always fails |
| `stub_harness` | `script` (list of `take_theirs`, `fix_broken`, `claude_stream`, `keep_args`), `body`, `kind`, `attempts`, `timeout_seconds` | a harness script that logs its calls, set as the patch list's `harness` |
| `stub_steps` | `steps.<name>` changes, `add_steps`, `artifact` (`false` or `{path, install_to}`), `dependencies` (`false` or `{step, when_changed, marker}`), `after_install`, `prompts.<name>` (`{text}` or `{file}`) | changes the stub recipe, written as the local recipe in each binary's format |
| `break_step` | `name`, `word` (default `BROKEN`), `always` | stub step `name` fails while a `.txt` file contains `word`, or always |
| `remote_delay` | `remote`, `ms` | every `git fetch` whose arguments contain `remote` waits `ms` first (SC-004) |
| `git_version` | `version` | `git --version` reports this version |
| `repo_recipe` | `v1`, `v2` | commits `.debaser/recipe.toml` to upstream's `main` (needs the `recipe-format` tag) |
| `patch_list` | top-level patch list keys, v2 names | sets them in the patch list debaser created |
| `patch` | `index` (1-based) plus patch keys | sets keys of one patch entry (for example `acceptance`) |
| `write` | `path` (relative to the root), `text` | writes a file, never a debaser state file |
| `shell` | `script`, `cwd` (relative to the root, default `clone`) | runs `sh -c script`; it must not write debaser state files |

A change is `files = { "<path>" = "<text>" }`, or the shorthand `file = "<path>"` with `text` (default `"<path>\n"`), plus optional `message` and `as = "<name>"`, which names the commit for `@<name>` references.

`[world] gh` sets the starting `gh`: `stub` (the default, the fake `gh`), `none` (always fails) or `missing` (no `gh` on `PATH`). `[world] steps = "stub"` writes the stub recipe of the TypeScript world (install, typecheck failing on `BROKEN`, test, build) as the local recipe; it cannot be combined with `[recipe]`.

`patch_list`, `patch` and `stub_harness` edit the patch list the way a user does by hand, with the key names of the binary's format (`base_recipe` and `harness.timeout_seconds` become `recipe` and `harness.timeoutSeconds` for 0.1.x). They wait until debaser has created the patch list and apply before the next run.

`interrupt_after` and `resize` count live-view frames (each `ESC[?2026h`): under `DEBASER_TEST_FRAMES=events` every run event draws at least one frame, so the count is the same for both binaries. `event` needs `tty`; `text` works on any run and fires once the output contains the text. The signal (`INT`, `TERM` or `HUP`) goes to the binary, or with `group = true` to its process group. A signal or resize reaches the binary while it keeps working, so a scenario that compares the output after one should hold the binary at a known point first (for example in a step that waits for a file). A resize's `touch` creates an empty file (a path relative to the world root) right after the terminal has its new size: a stub step that waits for that file holds the build at the frame `after_event` names until the resize happened, so the frames after it are drawn at a known point (`live-resize`, `live-narrow`).

On a terminal, an answer is typed once the output has gone on past the echo of the previous answer and then been quiet for 400 ms, so a scenario with answers must not have slow steps between a question's text and the read of its answer. With `answer_after`, each answer also waits until the output since the previous answer contains that text, so git work that is quiet for longer than 400 ms before a question (a build's fetches before the trust question) can't take the answer early; the live-view scenarios use `answer_after = "[y/N]  "`, the end of the question as the prompt prints it (the desktop notification of the same question ends `[y/N] (waiting)`). Without `tty`, the answers are written to standard input up front, and `answer_after` is an error.

The world runs each binary with a fixed environment: the world's `PATH` (fake `gh` and git wrappers first), `HOME` and `TMPDIR` inside the world, `TZ=UTC`, `LC_ALL=C`, `TERM=xterm-256color`, `GIT_CONFIG_NOSYSTEM=1`, `DEBASER_GITHUB`, an empty `DEBASER_DIR`, and the test hooks. Every world root has the same length (44 bytes when the temporary directory allows it), so text that a live view cuts to the terminal width is cut at the same place in every world.

`[recipe]` is written as the local recipe `<dir>/recipe.toml` for both binaries and is never committed, so both worlds keep identical commit ids.

A scenario that needs a repository recipe (`.debaser/recipe.toml` at the upstream tip) declares it as `[repo_recipe]` with `v1` and `v2`, and must carry `tags = ["recipe-format"]`. The two file contents give the upstream tip different commit ids, so for these scenarios the runner compares the exit code exactly, and standard output, standard error and pty bytes after masking every 7 to 40 digit hex id as `<SHA>` (an id right after an escape sequence counts, as the colored upstream tip in a live view's header) and removing the recipe text the trust prompt shows (the lines between its header and its question). The full Rust output is pinned in `expected-v2/`. The runner rejects an untagged scenario that has `[repo_recipe]`.

Scenarios create debaser state only by running debaser. No scenario creates `patches.json`, `run.json` or any other state file, because the two binaries use different formats. The only exception to "only by running debaser" is the patch list, which users edit by hand: `patch_list`, `patch` and `stub_harness` change a patch list debaser created, in the key names of the binary's format, because the harness, `rebase`, `tree` and acceptance checks have no command that sets them.

## What is recorded per `[[run]]`

| Recorded | Compared |
|---|---|
| standard output | masked bytes |
| standard error | masked bytes |
| exit code | exactly |
| `reports/latest/report.md` | masked bytes, when the run made a report |
| `reports/latest/handoffs/*.md`, `fix-*.md`, `prompts/*.md` | masked bytes |
| step logs (`steps/*.log`, `acceptance/*.log`, `rebase/*.log`, `prompts/*.log`) | the set of paths only |
| pseudo-terminal output (with `tty`) | masked bytes, and the final `vt100` screen for readable diffs |

On a terminal, standard output and standard error arrive merged in the pseudo-terminal stream, as a user sees them.

A run made a report when `reports/latest` (its target or any file below it) changed. Recorded results live in `tests/parity/expected/<id>/` as `<n>.code` (the exit code, `signal <n>` or `timeout`), `<n>.stdout`, `<n>.stderr`, `<n>.pty` and `<n>.screen` (terminal runs), `<n>.report.md`, and `<n>.files`: one line `path <relative path>` per report file, and for each Markdown file `file <relative path> <bytes>` followed by its masked content. `<n>` counts the runs from 1.

## Masking

Applied to both sides before comparison, in this order:

1. The world's root directory becomes `<ROOT>`, and the debaser directory becomes `<DIR>`.
2. Process ids in lock messages (`pid <n>`) become `pid <PID>`.
3. The version string from `--version` and the usage header becomes `<VERSION>` (FR-002a, d).
4. The git version in `git ... or newer is required (found <v>)` becomes `<GITVERSION>`.
5. Terminal output only, at comparison time (recordings keep the bytes): a run of carriage returns becomes one. A second `\r` moves the cursor nowhere, and macOS's pseudo-terminal delivers one extra at a line end of some live-view frames where Linux's does not, the same for both binaries.

Timestamps, durations, report directory names and commit ids are not masked. The clock hook and the fixed `GIT_AUTHOR_DATE`/`GIT_COMMITTER_DATE` make them identical, and a difference there is a real bug.

## Allowed differences (FR-002a)

The runner knows these and treats each one as a named exception, never as a silent mask:

| Id | Difference | How the runner handles it |
|---|---|---|
| `fetch-frames` | several fetches in progress at once (FR-014) | parity runs set `DEBASER_TEST_FETCH_JOBS=1`; a Rust-only integration test covers the parallel display |
| `recipe-format` | recipe error messages, `debaser recipe` output, and scenarios with a repository recipe | scenarios tagged `recipe-format` compare exit codes exactly and, for repository-recipe scenarios, the masked output described under "Scenario file"; otherwise only exit codes against the reference; their full v2 output is pinned by Rust-only expected files under `tests/parity/expected-v2/`. Scenarios that only use recipes (without showing them) are not tagged and compare in full |
| `stop-layout` | the stop block of spec 007 (clearer harness failure stops): what debaser prints when a run stops, the first deliberate output change after the port | scenarios tagged `stop-layout` compare with the 0.1.2 recording after the stop block (from the line starting `debaser stopped:`, or 0.1.2's `debaser: <patch> still has unmerged files:`, to the end of the stream) is cut out of standard output and standard error; exit codes, `report.md`, handoff and prompt files compare in full; terminal frames are not compared with 0.1.2. Their full v2 output, frames included, is pinned in `tests/parity/expected-v2/`. A scenario with both tags is compared as `recipe-format` |
| `propose-note` | the notes spec 010 added to a plain `move --propose` (PR states unavailable, PR state unavailable, the merged-away progress note) | scenarios tagged `propose-note` compare in full after those note lines are cut; their full v2 output is pinned in `tests/parity/expected-v2/` |
| `own-block` | the `own branches:` block spec 011 added to `status` | scenarios tagged `own-block` compare in full after the heading `  own branches:` and every line after it indented by four spaces or more are cut; their full v2 output is pinned in `tests/parity/expected-v2/` |
| `ending` | the end of a build of spec 013: the live view's short ending, `debaser push` in the `push:` and `retry:` lines and in the `status` hint, the report's `## Pushes` and `## Agent fixes to review` sections | scenarios tagged `ending` compare with the 0.1.2 recording after the `push:` and `retry:` lines and the hint `<p> was rebased earlier; push it with:` are cut from standard output and standard error (after any other tag's mask) and the two sections from `report.md`; terminal frames are not compared with 0.1.2. The tag combines with any other. Their full v2 output, frames included, is pinned in `tests/parity/expected-v2/` |
| `attribution` | how spec 016 finds the patches a failure belongs to: other runs of the step, other progress lines, and other patches named | scenarios tagged `attribution` compare with the 0.1.2 recording after the attribution (from the line starting `debaser: working out which patches` to the stop block, or to the end) is cut from standard error; from the first run that attributes on, `report.md` and the report files are not compared with 0.1.2, because a later `continue` or `rollback` reports the same result again. The terminal output of the runs that attribute is not compared either. In the runs after them the lines `  handoff: <path>` are cut from standard output. Exit codes and the rest of standard output are always compared. The tag combines with any other. Their full v2 output is pinned in `tests/parity/expected-v2/` |
| `report-links` | spec 013 writes names in `report.md` as Markdown links `[text](url)` | in every comparison with the 0.1.2 recording, links to `http`, `https` and `file` URLs in `report.md` become their text on both sides; `expected-v2/` compares them as written |
| `usage` | the `recipe schema` line in the usage text, the publish lines of spec 009 (`  build --publish [--adopt]` with its two description lines, `  publish [--adopt] [--json]` with its description line), the `--agent-help` line, and the lines of spec 013 (`--accept-fixes` for `build` and `rebase`, `status --verbose`, the live view's end, `push` with its three description lines) | the runner removes exactly those whole lines from the Rust output before comparing |
| `version` | `--version` output | masking step 3 |
| `ssh-no-terminal` | a fetch over ssh that needs an answer on the terminal (passphrase, host key): 0.1.2 ran git in its foreground process group, so ssh could ask; the port runs every fetch in a session of its own, so ssh fails at once with its own message (FR-002a, f) | the parity worlds use local remotes, so no scenario meets it; `proc::tests::a_session_child_has_no_terminal_and_leads_its_own_group` pins the session |
| `object-property-command` | a command named like a property of a JavaScript object (`toString`, `constructor`, `__proto__`): 0.1.2 looked commands up in a plain object and crashed with `undefined is not an object (evaluating 'handler.accepts.includes')`; the port prints `unknown command <name>` and the usage (FR-002a, e). Both exit 1 | no scenario uses these names; `cli::main::tests::an_unknown_command_is_a_usage_error` pins the Rust output |

Any other difference fails the scenario.

## Modes

| Mode | Trigger | Compares |
|---|---|---|
| compare | `DEBASER_PARITY_REFERENCE=<path to TypeScript binary>` | Rust binary against the TypeScript binary built from the same commit |
| record | `cargo xtask parity record --reference <path>` | writes the TypeScript results to `tests/parity/expected/<id>/<n>.{stdout,stderr,code,report.md,pty,...}` |
| record v2 | `cargo xtask parity record --v2` (`DEBASER_PARITY_RECORD_V2=1`) | writes the Rust results of the tagged scenarios (all tags above) to `tests/parity/expected-v2/<id>/`, in the same layout; compare and check mode then compare the Rust output with them in full |
| check | default | Rust binary against `tests/parity/expected/` |

CI runs compare mode on macOS and Linux while TypeScript exists, and check mode afterwards. `cargo test --features slow-tests --test parity -- <filter>` runs a subset (parity belongs to the slow test tier) (`--skip` and `--exact` work as in libtest).

| Variable | Effect |
|---|---|
| `DEBASER_PARITY_REFERENCE` | the TypeScript binary (it must report a 0.1.x version); relative paths start at the workspace root |
| `DEBASER_PARITY_RECORD=1` | record mode (set by `cargo xtask parity record`) |
| `DEBASER_PARITY_RECORD_V2=1` | record v2 mode (set by `cargo xtask parity record --v2`); the subject must be a v2 binary |
| `DEBASER_PARITY_SUBJECT` | a binary to test instead of the crate's own, for example the TypeScript build for the self-check |
| `DEBASER_PARITY_SUBJECT_FORMAT` | `v1` or `v2`; by default `v1` when the subject reports a 0.1.x version |
| `DEBASER_PARITY_ALL=1` | every scenario file, not only the enabled ones |
| `DEBASER_PARITY_JOBS` | scenarios at a time (default half the CPUs, at most 8) |
| `DEBASER_PARITY_KEEP=1` | keep the world directories and name them in failures |
| `DEBASER_PARITY_TMP` | where worlds are created (default `/tmp`) |

The self-check (scenario `selfcheck`) runs the TypeScript build against itself: `DEBASER_PARITY_ALL=1 DEBASER_PARITY_REFERENCE=dist/debaser DEBASER_PARITY_SUBJECT=dist/debaser cargo test --features slow-tests --test parity -- selfcheck`.

Both modes run only the scenario ids listed in `crates/debaser/tests/parity/enabled.txt` (one per line), so CI stays green while commands are still being ported. `DEBASER_PARITY_ALL=1` runs every scenario file. The runner fails when a listed id has no scenario file. Before TypeScript is removed, the list must name every scenario.

## Inventories (FR-012, FR-012a)

`docs/behavior-contract.md` and `docs/test-inventory.md` are Markdown tables:

```text
| Reference | Status | Covered by or reason |
|---|---|---|
| tests/integration/build.test.ts :: a conflict stops the build with exit 2 | carried | parity:conflict-stop + run::stop::tests::conflict_message_names_files |
| src/core/patchlist.test.ts :: a version 0 patch list is upgraded | dropped | pins the 0.1.x file format |
```

`cargo xtask inventory check` fails when:

- a row has a status other than `carried` or `dropped`
- a carried row names a Rust test missing from `cargo test --workspace --features debaser/slow-tests,xtask/slow-tests -- --list`
- a carried row names a `parity:<id>` with no scenario file
- a dropped row has an empty reason
- a TypeScript test exists that has no row (checked while TypeScript exists)

`+` joins several targets, as in 0.1.2's `tests/contract.test.ts`.
