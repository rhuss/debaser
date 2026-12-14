# Quickstart: validating the end of a build, `debaser push`, agent fixes and links

Validation scenarios for spec 013. Each one runs against a scratch world made of bare repositories; the integration tests in `tests/integration/push.rs` (new), `rebase.rs`, `build.rs`, `status.rs` and `live.rs` build the same worlds. The exact texts are in [contracts/cli.md](contracts/cli.md), the JSON additions in [contracts/json.md](contracts/json.md), the records in [data-model.md](data-model.md).

## Prerequisites

- A debaser build of this branch: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 cargo build -p debaser` (binary `debaser` in that directory's `debug/`).
- git 2.38 or newer.
- A scratch directory with: a bare `upstream` repository, a bare `fork` repository (`origin`), a clone `a` with a patch list naming three own branches `one`, `two`, `three` and a recipe with one check `test` that fails on `two` once it is rebased; `upstream` one commit ahead of the branches' base; for `one`, an older local copy of what `origin` holds (spec 011's world), so the build moves it.
- A stand-in harness (`harness` in the recipe) that edits the file the check needs and exits 0, as `stub_harness` in `tests/integration/common.rs` does.
- A terminal run: `script -q /dev/null <command>` gives debaser a pty on macOS (colors on unless `NO_COLOR` is set).
- A refusing origin: a `pre-receive` hook in `fork` that prints `refused for the test` and exits 1.

## 1. The short ending, and the details without a terminal (US1)

1. With the refusing hook in place, run `script -q /dev/null debaser build --push` in `a`.

Expected after the card's counts:

- ` ✗ needs you` in bold red, then one item `3 pushes to origin failed: ! [remote rejected] <branch> -> <branch> (pre-receive hook declined)` with the command line `debaser push` (`one`, `three` and the build branch; `two` is held);
- one `!` item for `two` with `two: git show <id>` and `accept and push: debaser push two`;
- ` ✓ done for you` with `1 older copy moved to origin's copy`;
- the last line ` details   <report.md>  · or run with --verbose`;
- no log path, no `undo`, no 40-character id anywhere in the ending; exit code 1.

2. Reset the world and run the same build without `script` (standard output a pipe).

Expected: the details: one `push of <b> refused: … (<log>)` line and one `retry: debaser push <b>` line per own branch, `push of <build branch> to origin failed: … (<log>)` with `retry: debaser push <build branch>`, the `agent fixes to review:` block with `git show`, `debaser push two` and the reject command, the `own branches:` block with the move and its undo, and no `took origin's copy of one` line. `report.md` has the `## Pushes` and `## Agent fixes to review` sections.

3. Repeat step 1 with `--verbose`. Expected: the same details as step 2 after the card's counts, in place of the short ending.

**Result (T037, 2026-12-13, debug binary, scratch world built with the integration test helpers: `one` pushed, then rebased by another machine, so the build takes origin's copy):** Step 1: exit 1; ` ✗ needs you` with `2 pushes to origin failed: ! [remote rejected] <branch> -> <branch> (pre-receive hook declined)` and `debaser push` (`three` and the build branch: `one` is origin's copy, already current, so nothing of it waits), the `!` item for `two` with `two: git show e731be2` and `accept and push: debaser push two`, ` ✓ done for you` with `1 older copy moved to origin's copy`, then the details line; no log path, no `undo`, no full id. Step 2: the details as listed (refusal and `retry:` lines, the build branch's line, the fix block with `git branch -f two <base>`, the `own branches:` block with the move and its undo); `report.md` has both sections. Step 3: the details in place of the short ending, plus the flaky-retry line of `two`'s first try. One difference from contracts/cli.md's example: the build branch's `push of debaser to origin failed: ...` line starts at column 0, as `pushed debaser to origin` does since 0.1.2 (the contract's list, "The details", shows it without indentation; its abridged example indents it).

## 2. One command pushes what waits (US2)

1. Remove the hook. Run `debaser push` in `a` (no terminal).

Expected: `debaser: pushed 3 of 4 branches waiting for a push`, `pushed one to origin`, `pushed three to origin`, `pushed <build branch> to origin`, and the held note for `two` with `git show` and `debaser push two`; exit 0. `git -C ../fork rev-parse refs/heads/one` is the rebased tip; `refs/debaser/unpushed_build` is gone.

2. Run `debaser push` again. Expected: the note for `two` only, exit 0. `debaser push one` gives `one: nothing to push` and `debaser: nothing waits for a push`.

3. `debaser push ghost` exits 1 with `ghost is neither an own branch of the patch list nor the build branch`, and pushes nothing.

**Result (T037):** as expected, with 2 of 3 waiting (`three` and the build branch; see scenario 1): `debaser: pushed 2 of 3 branches waiting for a push`, the held note for `two`, `pushed three to origin`, `pushed debaser to origin`, exit 0, `refs/debaser/unpushed_build` gone. Again: `debaser: pushed 0 of 1 branch waiting for a push` and the note. `debaser push one`: `debaser: nothing waits for a push`, `  one: nothing to push`. `debaser push ghost`: exit 1 with the message.

## 3. An agent's fix waits for review (US3)

1. Run `script -q /dev/null debaser push` in `a`. Expected: the question `Accept them and push two? [y/N]` after `two has fixes the agent made after its rebase:` and the fix's line. Answer `n`: nothing pushed, exit 0. Answer `y` in a second run: `pushed two to origin with the agent's fixes (<id>)`.

2. In a fresh world at the point after scenario 1, run `debaser push two` (no terminal). Expected: no question, `two` pushed, its entry gone from `<debaser dir>/fixes.json`.

**Result (T037):** as expected. On a terminal: `two has fixes the agent made after its rebase:`, `  e731be2 fix: pass test on upstream d9dfce3`, `Accept them and push two? [y/N]`; `n` pushes nothing (exit 0), `y` prints `pushed two to origin with the agent's fixes (e731be2)`. `debaser push two` without a terminal: no question, pushed, `fixes.json` removed (its last entry left).

## 4. Rejecting a fix keeps the rebase and the waiting push (US3, FR-015)

1. In a fresh world after scenario 1, run the reject command the details print for `two` (`git branch -f two <base>` when `two` is not checked out).
2. Run `debaser status --verbose`. Expected: `two was rebased earlier; push it with: debaser push two`, no `agent fixes to review:` block for `two`.
3. Run `debaser push`. Expected: `two` is pushed without asking, at `<base>`.

With a commit of your own on `two` after the fix, the details instead say to delete the fix's line with `git rebase -i <base> two`; doing so (with `GIT_SEQUENCE_EDITOR` deleting the line) keeps your commit, and step 2 gives the same result.

**Result (T037):** as expected: the printed `git branch -f two f837ef1` drops the fix; `status --verbose` shows `two was rebased earlier; push it with: debaser push two` and no fix block; `debaser push` pushes `two` (at the base), `three` and the build branch without a question. The `rebase -i` route is covered by `push::a_user_commit_after_the_fix_gets_rebase_i_which_keeps_it`.

## 5. A second rebase keeps unaccepted fixes (FR-012a)

1. In a fresh world after scenario 1 (no push since), add a commit to `upstream` and run `debaser rebase`.
2. Expected: `two` is rebased again and still held: the `!` item and `status` name a new `git show <id>` whose commit has the same subject as before; `fixes.json` has the new id; `debaser push` (no terminal) still skips `two`.

**Result (T037):** as expected: `two` moved from `e731be2` to `c0ea3c7`, same subject `fix: pass test on upstream d9dfce3`, the details' block and the progress line name `git show c0ea3c7`, `fixes.json` holds the new id, and `debaser push` skips `two` with its note while pushing the rest.

## 6. Accepting without being asked (US4)

Run `debaser build --push --accept-fixes` in scenario 1's world without the hook. Expected: every branch pushed, the progress line `pushing two with the agent's fixes in <id> (--accept-fixes)`, and in a terminal the done-for-you line `pushed with accepted agent fixes: two (<id>)`. Stopping such a run at a conflict and running `debaser continue` keeps `--accept-fixes`.

**Result (T037):** as expected: exit 0, `debaser: pushing two with the agent's fixes in e731be2 (--accept-fixes)`, `two`, `three` and the build branch pushed; on a terminal only ` ✓ done for you` with `1 older copy moved to origin's copy`, `3 branches pushed to origin` and `pushed with accepted agent fixes: two (e731be2)`. `continue` keeping the flag is covered by `push::continue_keeps_accept_fixes`.

## 7. `status`, short and verbose (US6)

In scenario 1's state (pushes refused): `script -q /dev/null debaser status` shows `2 rebased branches and the build branch wait for a push: debaser push` and the fixes hint for `two`; `debaser status` without a terminal, and `script -q /dev/null debaser status --verbose`, show one `was rebased earlier; push it with: debaser push <b>` line per branch, the build branch's line and the fix block. `debaser status --json` has `fixes` and `fixesAccepted: false` on `two`'s `rebaseDetail` and `unpushedBuild` at the end.

**Result (T037):** as expected, with 1 waiting branch (see scenario 1): on a terminal `1 rebased branch and the build branch wait for a push: debaser push`, then the fixes hint (`two: git show e731be2`, `accept and push: debaser push two`, `status --verbose shows how to reject them`) and the cell `! rebased, fixes to review`; plain and `--verbose` show `three was rebased earlier; push it with: debaser push three`, the build branch's line and the fix block; `--json` has `fixes` and `fixesAccepted: false` on `two` and `unpushedBuild` as its last key.

## 8. Links and colors (US5)

In a checkout whose origin is on github.com (for instance the maintainer's own, read only): `script -q /dev/null debaser status | cat -v` shows `^[]8;;https://github.com/<owner>/<repo>/tree/<branch>^[\` around own branch names and `^[[34m` (blue) before them, `^[[36m` (cyan) before PR numbers; `debaser status | cat -v` (no terminal) shows no `^[`. In the scratch worlds (origin a local path), own branches are not linked and PRs link to `https://github.com/acme/widget/pull/<n>`; `report.md` shows `[#<n>](https://github.com/acme/widget/pull/<n>)`.

**Result (T037):** the scratch-world part as expected (covered by `live::names_are_colored_and_linked_on_a_terminal_and_plain_elsewhere`: PR links and cyan on a terminal for `status`, `list` and `build`, own branches blue and unlinked, no escape code without a terminal or with `--json`, `report.md` with `[acme/widget#12](https://github.com/acme/widget/pull/12)`). Not done: the github.com part on the maintainer's own checkout, because this implementation run was told not to touch the main checkout; it remains for the maintainer (`script -q /dev/null debaser status | cat -v`).

## 9. Automated checks

```bash
CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test
CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration push::
CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration rebase::
CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration build::
CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration status::
CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration live::
CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test parity
nice -n 15 rtk proxy cargo xtask lint
nice -n 15 rtk proxy cargo xtask inventory check
```

At checkpoints only: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test-all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`.
