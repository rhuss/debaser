# Idea Inbox

Ideas captured from code reviews for future brainstorming.

### structured-recipe-layer-sources

- **Source**: deep-review
- **Date**: 2026-11-23
- **Reference**: 002-build-worktree
- **Summary**: `debaser recipe` recovers each layer's source by parsing the layer id (`repo:<path>@<sha7>`); the resolver could attach a structured source to each layer instead.

> A change to the id format would silently turn repository layers into "built-in" (src/views/recipe.ts, src/recipes/trust.ts).

### named-config-info-type

- **Source**: deep-review
- **Date**: 2026-11-23
- **Reference**: 002-build-worktree
- **Summary**: The configuration display's input type is `ReturnType<typeof configInfo>` in the view; a named `ConfigInfo` type in core would give the data model's shape a home.

> Views elsewhere import named types from core (src/views/config.ts).

### trust-flags-outside-paths

- **Source**: deep-review
- **Date**: 2026-11-23
- **Reference**: 002-build-worktree
- **Summary**: Absolute `artifact.install`/`artifact.output` paths are allowed for trusted repository recipes too; `debaser trust` and `debaser recipe` could point out paths outside the build directory.

> Not wider than before (`../` already escaped and steps run arbitrary commands), but worth making visible at the trust prompt.

### lighter-list-inspection

- **Source**: deep-review
- **Date**: 2026-11-23
- **Reference**: 002-build-worktree
- **Summary**: `list` now spawns about eight git processes, including a `git status` of the build directory, though it only needs paths and "not created yet".

> The modified-file state is a `status` concern; `inspect(ctx, { state: false })` could skip it for `list`.

### first-build-checkout-feedback

- **Source**: deep-review
- **Date**: 2026-11-23
- **Reference**: 002-build-worktree
- **Summary**: The first build's `git worktree add --quiet` (a full checkout, then a fresh install) shows only one progress line, and the disk cost is undocumented.

> On large repositories the build looks hung, which invites Ctrl-C at the slowest step.

### build-refusal-ordering

- **Source**: deep-review
- **Date**: 2026-11-23
- **Reference**: 002-build-worktree
- **Summary**: The build creates the build directory before fetching and before the headless trust refusal, so those failures can leave a new (valid, reused) directory behind, contrary to a code comment.

> Either tighten the comment or move the directory-independent work before `prepare()` (src/run/build.ts).

### install-stamp-upgrade-note

- **Source**: deep-review
- **Date**: 2026-11-23
- **Reference**: 002-build-worktree
- **Summary**: Existing build directories and in-place checkouts with a recipe without an install marker install once after upgrading, because they have no install stamp yet.

> One-time cost; worth a release-note line.

### proposal-reasons-in-view

- **Source**: deep-review
- **Date**: 2026-11-26
- **Reference**: 003-patch-ordering
- **Summary**: `core/order.ts` builds the proposal's reason sentences itself; returning the constraints and rendering them in `views/propose.ts` would keep core free of wording.

> Wording or styling changes to reasons currently have to be made in the pure core module, unlike every other part of the proposal.

### perf-test-by-default

- **Source**: deep-review
- **Date**: 2026-11-26
- **Reference**: 003-patch-ordering
- **Summary**: The SC-004 timing test runs only with `DEBASER_PERF`; a scheduled run or a cheap merge-count check would guard it by default.

> A slowdown in the proposal's merge testing would go unnoticed in the normal test run.

### channel-workflow-dedup

- **Source**: deep-review
- **Date**: 2026-11-27
- **Reference**: 005-release-pipeline
- **Summary**: The four channel workflows repeat the same resolve, pre-release skip and download-and-verify prologue, so an asset naming or checksum change needs four coordinated edits.

> A reusable workflow or composite action would remove the divergence risk that actionlint cannot detect.

### release-trust-anchors

- **Source**: deep-review
- **Date**: 2026-11-27
- **Reference**: 005-release-pipeline
- **Summary**: Publication runs workflow and guard code from the tagged commit, actions are pinned to major tags, and `SHA256SUMS` is unsigned, so the trust anchors are GitHub account security and tag protection.

> Protect `v*` tags and add an approval environment, pin actions to commit SHAs, and sign `SHA256SUMS` with an out-of-band key to move from corruption detection to release verification.

### single-sourced-package-metadata

- **Source**: deep-review
- **Date**: 2026-11-27
- **Reference**: 005-release-pipeline
- **Summary**: The git floor 2.38, the `SHA256SUMS` grammar and the AUR `.SRCINFO` are each written in more than one place, and `versionMatchesTag` is tested but unused by the release path.

> Inject a `{{git_min}}` value, share one sums parser, generate `.SRCINFO` with `makepkg --printsrcinfo`, and make guard.sh call the tested matcher.

### release-docs-staleness

- **Source**: deep-review
- **Date**: 2026-11-27
- **Reference**: 005-release-pipeline
- **Summary**: docs/release.md keeps a one-time verification status section and research.md still says COPR fetches sources over the network, while the SRPM now embeds them.

> Move one-time verification notes to the PR, and align the research document with the implemented no-network SRPM.

### rebase-parts-hidden-reset

- **Source**: deep-review
- **Date**: 2026-12-04
- **Reference**: 006-rust-port
- **Summary**: `run::rebase_phase::rebase_parts` looks like an accessor but silently replaces any non-rebase phase with an empty `Phase::Rebase`, then relies on `unreachable!()`.

> No reachable path triggers it today, but a future caller would lose the rebase targets and stop without an error; returning `Result` or `Option` would make the precondition explicit.

### group-child-wait-needs-drain

- **Source**: deep-review
- **Date**: 2026-12-04
- **Reference**: 006-rust-port
- **Summary**: With the bounded output channel, `proc::GroupChild::wait()` deadlocks when the caller has not drained the child's output first.

> Only tests call it today; discarding chunks while waiting, making it test-only, or documenting the requirement would keep the next `spawn_group` caller from a hang that shows only with large output.

### cleanup-closure-generic-api

- **Source**: deep-review
- **Date**: 2026-12-04
- **Reference**: 006-rust-port
- **Summary**: Every interrupt cleanup is boxed at the call site (`CleanupFn`) and then converted into an `Arc` by the registry.

> Taking `impl Fn() + Send + Sync + 'static` in `on_interrupt` and `start_registered` would drop the public alias and one allocation per registration.

### drop-c1-controls-in-views

- **Source**: deep-review
- **Date**: 2026-12-04
- **Reference**: 006-rust-port
- **Summary**: C1 control characters (U+0080 to U+009F) in step or agent output reach the live view's frame, cards and OSC 9 notice; only the verbose log drops them, as in 0.1.x.

> Terminals that act on 8-bit controls could be driven by output from code being built; dropping them in `clean` and `notify` is a small, deliberate deviation to list once byte parity with 0.1.x no longer binds.

### panic-runs-interrupt-cleanups

- **Source**: deep-review
- **Date**: 2026-12-04
- **Reference**: 006-rust-port
- **Summary**: A release-build panic (`panic = "abort"`) restores the terminal but skips the interrupt cleanups, so step and harness process groups outlive debaser and worktree cleanups do not run.

> Running the registered cleanups from the panic hook (a `try_lock` snapshot, newest first) would make a rendering bug end the run as cleanly as Ctrl-C does.

### bounded-verbose-log

- **Source**: deep-review
- **Date**: 2026-12-04
- **Reference**: 006-rust-port
- **Summary**: A long `--verbose` run keeps every log line for the final replay, and the channel to the drawing thread is unbounded; a step that floods output can delay the card past the 3 s finish wait.

> Capping the replay with a pointer to the step logs on disk, and joining queued log events on the drawing thread, would bound memory and keep the card visible (0.1.x has the same design).

### pin-actions-to-shas

- **Source**: deep-review
- **Date**: 2026-12-05
- **Reference**: 006-rust-port
- **Summary**: CI and the release workflow use movable action tags (`actions/checkout@v4`, `actions-rust-lang/setup-rust-toolchain@v1`); the release jobs have write permissions.

> Pinning each `uses:` to a commit SHA (tag as a comment) with Dependabot for github-actions would close the supply-chain gap; it predates the port.

### rename-ci-rust-job

- **Source**: deep-review
- **Date**: 2026-12-05
- **Reference**: 006-rust-port
- **Summary**: The only CI job is still called `rust (...)`, a name that told it apart from the removed Bun `test` job.

> Renaming it to `test (...)` is cosmetic; `main` has no required checks, so nothing else needs to change.

### clean-plain-stop-quote

- **Source**: deep-review
- **Date**: 2026-12-05
- **Reference**: 007-clear-harness-stops
- **Summary**: The plain stop prints the harness's quote without `clean()`, while the live card cleans it.

> Same exposure as 0.1.2, but the quote is now uncut; cleaning control characters in plain output too would close it.

### cap-or-mask-long-quotes

- **Source**: deep-review
- **Date**: 2026-12-05
- **Reference**: 007-clear-harness-stops
- **Summary**: The uncut harness quote can carry a multi-MB line or secrets in a long error body to stdout.

> A generous cap (a few KB) with a pointer to the Harness log, or masking token shapes, would bound it without cutting real error lines.

### stop-reason-in-notification

- **Source**: deep-review
- **Date**: 2026-12-05
- **Reference**: 007-clear-harness-stops
- **Summary**: The desktop notification of a stop no longer says why the run stopped, since headlines dropped the harness's words.

> Adding the short failure name (`not logged in`) would tell an absent user what to fix.

### stop-view-module-home

- **Source**: deep-review
- **Date**: 2026-12-05
- **Reference**: 007-clear-harness-stops
- **Summary**: `StopView` lives in `run/` but is a model shared by run, live and cli; `harness::failure` imports its `Command` type.

> A top-level module for the stop model would keep the classifier free of display types.

### pin-json-and-frames-for-stops

- **Source**: deep-review
- **Date**: 2026-12-05
- **Reference**: 007-clear-harness-stops
- **Summary**: `--json` byte identity at a stop is pinned against 0.1.2 for a step stop only, and stop-layout frames only by expected-v2.

> Cutting frames from the first `✗ stopped after` on, like the stream cut, would keep comparing the frames before a stop with 0.1.2.

### status-older-copy-with-rebasing-off

- **Source**: deep-review
- **Date**: 2026-12-12
- **Reference**: 008-adopt-stale-branches
- **Summary**: With `"rebase": "off"` in the patch list, `status` shows no own-branch state, so it does not announce an older copy that the next build moves to origin's copy.

> FR-009 has no mode qualifier; either status runs the read-only older-copy check in that mode too, or the spec says status does not predict moves with rebasing off.

### build-rollback-prints-moves

- **Source**: deep-review
- **Date**: 2026-12-12
- **Reference**: 008-adopt-stale-branches
- **Summary**: A build that took origin's copy of branches, stopped in the merge phase and was rolled back names the undo commands only in report.md.

> `rollback` of a rebase run lists them; doing the same for a build (or in the stop view) would keep the undo in plain sight.

### divergence-block-printed-twice

- **Source**: deep-review
- **Date**: 2026-12-12
- **Reference**: 008-adopt-stale-branches
- **Summary**: With rebasing on, a real divergence's block appears under the rebase line and again under the fetch warning, in plain output and report.md.

> The warning could keep only its first line and the two commands when the rebase phase already listed the local-only commits.

### older-copy-naming

- **Source**: deep-review
- **Date**: 2026-12-12
- **Reference**: 008-adopt-stale-branches
- **Summary**: One concept carries five internal names (`older`, `stale`, `replaced`, `Hold`, `unmoved`), and `stale` means different things in `RebaseResult` and in status.

> Using `older` internally and keeping `stale` only as the status JSON word would make the merge-phase choice easier to read.

### patch-equivalence-ignores-location

- **Source**: deep-review
- **Date**: 2026-12-12
- **Reference**: 008-adopt-stale-branches
- **Summary**: Equivalence drops hunk headers, as git's patch id does, so the same edit to a different copy of a repeated block counts as the same change.

> One-to-one matching limits it; a location check would have to tell a hunk a rebase shifted from one applied elsewhere.

### aggregate-lookup-budget

- **Source**: deep-review
- **Date**: 2026-12-12
- **Reference**: 010-propose-merged-state
- **Summary**: The plain `move --propose` looks up each upstream PR with a 15-second per-call cap but no aggregate budget, so a degraded-but-answering GitHub can hold a large proposal for N times ~15 seconds.

> SC-003 bounds the unreachable case (one timed-out lookup) and SC-004 the healthy one; the degraded middle ground is unbudgeted. A phase-wide deadline (the remaining part of spec 003's 30-second run budget) after which later PRs fall back would close it.

### lookup-answers-not-cached

- **Source**: deep-review
- **Date**: 2026-12-12
- **Reference**: 010-propose-merged-state
- **Summary**: The plain proposal's classified `lookup_pr` bypasses the `ANSWERS` memo cache, so nothing else in the same run can reuse the answers it pays for.

> Today nothing on the plain path re-asks, verified; but a future in-run `pr_info` caller for the same PR would re-ask gh and quietly break FR-001's "once per PR per run". Inserting its answered results under the same key would make the invariant structural.

### attribution-cost

- **Source**: brainstorm
- **Date**: 2026-12-13
- **Reference**: brainstorm/11-attribute-stage.md
- **Summary**: Attribution reruns the whole failing step (and every step before it) once per implicated patch, merged alone onto upstream; on the corgi run of 2026-12-12 that was 5 patches at about 3 minutes each, after the build was already installed and pushed. Think about how to cut its cost and time.

> Candidates are every merged patch that touches a file the fix changed or the failure names (`steps/attribute.rs`); each rerun runs install, typecheck, native and the full test step in a fresh worktree (`steps/isolated.rs`). Ideas to weigh: rerun only the failing tests, reuse build outputs across reruns, run reruns in parallel, narrow the candidates, or defer attribution after a successful build.

### guarded-update-commands

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 011-older-copy-worktrees
- **Summary**: The end block's update and undo commands (`git -C <w> reset --keep <id>`, `git branch -f`) move the branch from wherever it is when pasted, also from report.md long after the run, and reset whatever branch a switched worktree holds.

> FR-007 and FR-015 fix the command forms. A guarded one-liner (`test "$(git -C <w> symbolic-ref -q HEAD)" = refs/heads/<b> && test "$(git -C <w> rev-parse HEAD)" = <id> && git -C <w> reset --keep <target>`) or a label note would keep agent commits made since the run on the branch.

### failed-move-with-new-commits

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 011-older-copy-worktrees
- **Summary**: A move that fails because the branch gained a commit since debaser compared it is held as `move-failed`, and the block still offers the update command that would drop that commit.

> After such a failure the branch is no longer an older copy; re-comparing and reporting a divergence, or a failure kind without an update command, would match how the spec treats new local work.

### end-card-command-lines-by-indent

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 011-older-copy-worktrees
- **Summary**: The live end card recognizes the block's command lines by their eight-space indentation, an implicit protocol between own_block and render.

> Carrying the block as its own field on the end event (or a marked line type) would keep a future summary line indented the same way from being drawn unwrapped.

### own-branch-text-layering

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 011-older-copy-worktrees
- **Summary**: origin_copy, own_block and live/state import each other, `take` reports refusals as strings, and `stale` and `held` mark one state with two flags.

> A small text module for rows, labels and commands, a typed refusal from `take` (dirty, busy, moved, git error) and one `is_held_older_copy` helper would keep the views from drifting.

### cherry-pool-memory

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 011-older-copy-worktrees
- **Summary**: The commit comparison holds `git show --binary -U0` of every message-matched commit on origin's side in memory, base85 binary data included.

> A cheap pre-filter (`git diff-tree -r --raw --full-index` file lists and blob ids) before fetching patches, or comparing binary files by blob id, would bound it for commits with common messages and large binaries.

### push-accepts-seen-fixes-only

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 013-clear-build-ending
- **Summary**: `debaser push <b>` accepts whatever fixes the record holds when it runs, so a command remembered from an earlier `status` can accept a fix made since.

> A token from `status` (the fix ids it showed), or requiring `--accept-fixes` for a named branch without a terminal when it has fixes, would make naming accept only what was seen.

### status-json-push-command

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 013-clear-build-ending
- **Summary**: `status --json` keeps `rebaseDetail.command`, a raw `git push` that includes unaccepted agent fixes; `--agent-help` now says never to run it.

> A later spec could blank `command` while `fixesAccepted` is false, so no consumer can bypass the review by running it.

### typed-styled-text

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 013-clear-build-ending
- **Summary**: Names bake SGR and OSC 8 codes into plain strings that `styled` parses back; FR-019 rests on each caller choosing the right name mode.

> A typed styled-text value (segments with tone and link) would keep plain and terminal text apart by type.

### fix-record-single-owner

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 013-clear-build-ending
- **Summary**: `fixes.json` is loaded in several places and `push_each` reloads and saves it on its own.

> Passing one `&mut Record` through a command would make the guarantee that no unaccepted fix is pushed structural rather than conventional.

### parity-frames-for-ending-scenarios

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 013-clear-build-ending
- **Summary**: Parity scenarios tagged `ending` skip the 0.1.x comparison of terminal frames entirely, not only the end card.

> Comparing frames with escape codes stripped up to the card's head line would keep the live view's frames guarded against the reference.

### divergence-keep-command-and-fixes

- **Source**: deep-review
- **Date**: 2026-12-13
- **Reference**: 013-clear-build-ending
- **Summary**: A held branch whose copy on origin moved shows as a divergence, and spec 011's "keep" command pushes the local copy, agent fixes included.

> The own-branch block could name the branch's unaccepted fixes next to that command.

### pinned-tracked-accessor

- **Source**: deep-review
- **Date**: 2026-12-17
- **Reference**: 014-pin-and-share-patchlist
- **Summary**: "Tracked only matters when pinned" is re-checked by hand at six sites.

> One accessor, or a `Pinned { pin, tracked }` type, would keep a new consumer from treating an unpinned run as pinned.

### merged-after-pin-one-rule

- **Source**: deep-review
- **Date**: 2026-12-17
- **Reference**: 014-pin-and-share-patchlist
- **Summary**: `status` and `build` decide "merged upstream after the pin" with two different expressions.

> One function in `run::merged_state` would keep the two from drifting apart.

### pinned-status-batched-checks

- **Source**: deep-review
- **Date**: 2026-12-17
- **Reference**: 014-pin-and-share-patchlist
- **Summary**: A pinned `status` adds up to four ancestry processes per patch row.

> The snapshot's batched merge checks against the tracked tip could answer them in one call.

### fr015-pins-of-other-patches

- **Source**: deep-review
- **Date**: 2026-12-17
- **Reference**: 014-pin-and-share-patchlist
- **Summary**: FR-015's local-only patch pin rule is checked for own branches only.

> Either narrow the spec to own branches, or check PR and fork-branch pins against the fetched patch refs.

### pinned-offline-tracked-tip

- **Source**: deep-review
- **Date**: 2026-12-17
- **Reference**: 014-pin-and-share-patchlist
- **Summary**: Pinned with no known tracked tip (offline, no remote-tracking ref), own branches fall back to the unpinned rule.

> The pin could stand in for the tracked tip so own branches are still cut at their own base.

### export-absolute-recipe-paths

- **Source**: deep-review
- **Date**: 2026-12-17
- **Reference**: 014-pin-and-share-patchlist
- **Summary**: A local recipe's `install_to` and `after_install` often hold absolute home paths that travel verbatim in an export.

> Export could warn about or refuse absolute paths, as SC-006 asks for no local paths.

### share-end-to-end-coverage

- **Source**: deep-review
- **Date**: 2026-12-17
- **Reference**: 014-pin-and-share-patchlist
- **Summary**: No test carries `base_recipe` or a PR patch pin through export and import, nor the "cannot reach the fork" fallback.

> These spec-listed behaviors could change without a failing test.

### criss-cross-cut-point

- **Source**: deep-review
- **Date**: 2026-12-17
- **Reference**: 014-pin-and-share-patchlist
- **Summary**: With two incomparable merge bases, the cut point from one merge base can replay a post-pin upstream commit.

> Computing the replay set against the whole tracked history would close the gap.

### criss-cross-cut-point-replay-set

- **Source**: review decision
- **Date**: 2026-12-18
- **Reference**: 014-pin-and-share-patchlist
- **Summary**: Under a pin, replay an own branch's commits as `git rev-list --no-merges <branch> --not <tracked> <pin>` instead of `rebase --onto <pin> <cut>` from one merge base, so criss-cross history can never bring an upstream commit newer than the pin.

> Today `cut_point` takes git's first merge base and the run only warns when `merge-base --all` finds several (`<branch> has several merge bases with upstream; ...`). A proper fix computes the replay set against every merge base: the commits reachable from the branch but from neither the tracked tip nor the pin, replayed with `cherry-pick` or a generated rebase todo onto the pin, keeping rerere, the harness and the fix review as they are. Up to date then means that set is empty and the branch descends from the pin. Needs a criss-cross fixture in the integration world (a side line merged both into main and into the branch) and a check that the warning goes away.
### settings-keys-as-enum

- **Source**: deep-review
- **Date**: 2026-12-18
- **Reference**: 015-config-cli
- **Summary**: The settings registry dispatches on key strings in four `match` blocks, each with a catch-all arm.

> Keys as an enum matched exhaustively would turn a forgotten arm for a new setting into a compile error instead of a key that silently reads as absent.

### typed-patch-list-validator

- **Source**: deep-review
- **Date**: 2026-12-18
- **Reference**: 015-config-cli
- **Summary**: `config set` validates by serializing the list, rerunning the JSON loader and trimming its path prefix from the message.

> A validator over the typed `PatchList`, shared by the loader and the settings registry, would not depend on the loader's message format.

### builtin-agent-project-config

- **Source**: deep-review
- **Date**: 2026-12-18
- **Reference**: 015-config-cli
- **Summary**: The built-in claude and opencode calls still read project-level agent configuration (hooks, permissions, MCP) from the build directory, which holds merged third-party branches; pi is granted bash.

> FR-014 calls the allowed set deliberately small; flags such as claude's `--setting-sources user` would make that hold, but the argv is pinned by the spec.

### timeout-hints-name-config-command

- **Source**: deep-review
- **Date**: 2026-12-18
- **Reference**: 015-config-cli
- **Summary**: The old-key refusal and the timed-out stop still tell the user to edit `patches.json`.

> Both could name `debaser config set harness.timeout <duration>` now that the command exists.

### config-save-keeps-document

- **Source**: deep-review
- **Date**: 2026-12-18
- **Reference**: 015-config-cli
- **Summary**: Saving the typed patch list rewrites a custom `$schema` and fills omitted upstream fields, for every command but `config set` and `config unset`, which edit only their key since issue #25.

> Editing only what changed in the stored document (`core/json_edit.rs`) would keep hand-written parts as they were for `add`, `remove`, `move` and `pin` too.

### publish-target-on-another-remote

- **Source**: deep-review
- **Date**: 2026-12-18
- **Reference**: 015-config-cli
- **Summary**: A publish target on another remote whose branch matches the integration or upstream branch needs a placeholder branch first, because a new target starts on origin.

> Letting `config set publish.remote` come before the branch would remove the detour.

### one-list-of-failed-tests

- **Source**: deep-review
- **Date**: 2026-12-22
- **Reference**: 016-attribution-precision
- **Summary**: `ParsedFailure` holds the failed tests twice, as `failed_tests` and as `failures`, and only parser tests read the first.

> One list whose entries may lack a file would keep a new parser from filling only half of it.

### reuse-attribution-results-of-the-same-tree

- **Source**: deep-review
- **Date**: 2026-12-22
- **Reference**: 016-attribution-precision
- **Summary**: An attribution can run the step on the same tree up to three times (reproduction, last merge, first patch alone).

> Comparing tree ids would save these runs, but the spec asks for them, so it needs a sentence first.

### attribution-error-after-a-finished-build

- **Source**: deep-review
- **Date**: 2026-12-22
- **Reference**: 016-attribution-precision
- **Summary**: An error while attributing (a full disk, for example) ends a finished build before its report is written.

> Reporting the fix as not attributed and going on would keep the report and the handoffs.

### unused-attribution-run-times

- **Source**: deep-review
- **Date**: 2026-12-22
- **Reference**: 016-attribution-precision
- **Summary**: The time of every attribution run is still saved to the timing history, and nothing reads it from there.

> Drop the items when the history is written, or say that they are kept for diagnosis.
