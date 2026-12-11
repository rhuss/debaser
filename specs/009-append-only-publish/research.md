# Research: Publish builds to an append-only branch

Decisions for the plan, each with its reason and the alternatives considered. File references are to the worktree at the start of the feature (commit 15e4f71).

## R1. Where the publish target lives in the patch list

- **Decision**: a new optional key `publish` on `PatchList` (`core/patchlist.rs`), placed after `tree` and before `patches`, as `Option<PublishTarget>` with `#[serde(default, skip_serializing_if = "Option::is_none")]`. `PublishTarget { remote: Option<String>, branch: String }`; `remote` defaults to `origin` at use and is written only when the user wrote it. Hand validation in `validate` follows the `tree` pattern (`patchlist.rs:389-463`): `publish` must be an object, `branch` a valid branch name, `remote` non-empty text when present. Add it to `create`, to the literal in `validate`, to the schema examples, and regenerate `schemas/patches-2.json`.
- **Rationale**: every other optional setting is modeled this way; loading is by hand to keep 0.1.2's error wording; unknown keys are dropped on save today, so the field must be a real struct member to survive `add`/`remove`/`move`.
- **Alternatives**: a separate `publish.json` (rejected: one more file for one setting, and the patch list is where branch names live); a command-line-only target (rejected: CI and `status` need to know it without flags).

## R2. Refusing a target that would push to upstream or to the `--push` branch (FR-002)

- **Decision**: loading (`validate`) checks only the shape, so `list` and `status` keep working with a bad target (FR-002). All refusals run in one place:
  - By name: the publish remote (default `origin`) is the upstream remote and `publish.branch == upstream.branch`, or the remote is `origin` and `publish.branch == branch`.
  - By destination, before anything changes (`publish_preflight` in `run/preflight.rs`, called from `preflight` for `build`, from `rebase_command` and `resume` for `rebase` and `continue`, which do not call `preflight`, and from the `publish` command): compare destinations, reusing `git/remotes.rs` (`repository_of`, `same_repository`, `remote_target`) and the snapshot's `remote_urls(remote, true)`, exactly like `fork_problem` (`run/preflight.rs:12-32`). The target is refused when any push URL of the publish remote is the upstream repository (the upstream remote's fetch target, or `upstream.repo` by `same_repository`) and the branch is `upstream.branch`; or when any push URL of the publish remote equals any push URL of `origin` and the branch is the integration branch.
  - Both kinds run in `publish_preflight`, before `build`, `rebase`, `continue` and `publish` change anything.
- **Rationale**: destination checks need git and belong where `--push` checks its own destinations; keeping the name checks next to them means a bad target never stops `list` or `status`, so the user can see and fix it.
- **Alternatives**: destination checks at load time (rejected: `validate` has no repository, and refusing `list` would hide the setting the user must fix).

## R3. Command line

- **Decision**: `Opt::Publish` and `Opt::Adopt` in `cli/args.rs`, `Options.publish`/`Options.adopt`, accepted by `build` only. A new verb `publish` (`VERBS` becomes 12 entries) accepting `[Adopt, Json]`, `locks: true`, no live view (`Command::of` unchanged). `--adopt` implies `--publish`. Both flags without a publish target: usage error naming the setting (the exact text is in contracts/cli.md "Flags"). `rebase` and `continue` do not accept them.
- **Usage text**: two new entries, each a block of whole lines that the parity runner can remove (the existing `build` lines stay byte for byte):

  ```text
    build --publish [--adopt]
                          also publish the build to the patch list's publish
                          target; --adopt replaces what debaser did not publish
    publish [--adopt] [--json]
                          publish the last build to the publish target
  ```

  The first block goes right after the `build` entry, the second after `rollback`. The mask list in `tests/support/mask.rs` gains these lines (R18).
- **Alternatives**: adding `[--publish] [--adopt]` to the existing `build` line (rejected: it cannot be masked by removing lines, and 47 recordings pin that line).

## R4. Run state

- **Decision**: `RunState.publish: Option<PublishRun>` and `RunState.publication: Option<Publication>`, both `#[serde(default, skip_serializing_if = "Option::is_none")]`, so `run.json` v2 stays readable both ways. `PublishRun { requested: bool, adopt: bool, seen: Option<Seen> }`, where `requested` is true for `--publish`/`--adopt` and false when only a target is set (the terminal question may still publish). `Seen` records the published head found by the start check (absent, or a commit), so `--adopt` covers exactly that head (FR-012). Set in `build()` next to `run.push = o.push` (`run/build.rs:85`); `continue` restores it with the rest of the run (`run/resume.rs`).
- **Rationale**: `continue` re-reads nothing from the command line; everything it needs is in `run.json` (FR-006).
- **Alternatives**: a separate state file (rejected: one more thing `rollback` and `continue` must keep in sync).

## R5. Fetching the published branch

- **Decision**: `remote_tip(repo, remote, "refs/heads/<branch>")` (`git/remotes.rs:138`) tells absent (`Ok("")`), present (`Ok(sha)`) or unreachable (`Err`). When present, fetch it with `git::fetch(repo, remote, "+refs/heads/<b>:refs/remotes/<remote>/<b>")` (`git/git.rs:248`) so the objects are local and `status` can read the remote-tracking ref "as of the last fetch". The fetch happens at the start check (only when the run publishes), before the terminal question or the publish at the end, in `debaser publish`, and in `status --fetch`.
- **Rationale**: `fetch_remote` fails on a missing branch; a new branch is a legal target (FR-010). Using the standard remote-tracking ref matches what users and `status` expect.
- **Alternatives**: a private ref under `refs/debaser/` (rejected: `status` would show something `git` itself does not).

## R6. Recognizing debaser's own publishes; foreign commits

- **Decision**: each publish commit ends with three git trailers:

  ```text
  Debaser-Build: <full build commit>
  Debaser-Branch: <integration branch>
  Debaser-Upstream: <owner/repo>
  ```

  A commit is "published by this patch list" when it has all three and `Debaser-Branch`/`Debaser-Upstream` match the list. The newest such commit on the head's first-parent history is found with one `git log --first-parent --format=%H%x1f%(trailers:unfold,only)%x1e <head>` scan, stopping at the first match. Foreign commits: `git rev-list <last>..<head>` when found; otherwise `git rev-list <build>..<head>` (at the start check: `<upstream tip>..<head>`). The count comes from `rev-list --count`, the newest 20 from `git log --format=%h %s -n 20`.
- **Rationale**: trailers are standard, survive cherry-picks and are parseable by git itself; matching branch and upstream keeps another patch list's publishes from counting (Edge Cases). No local state is needed, so a fresh CI clone works (FR-015).
- **Alternatives**: git notes (rejected: notes are not fetched by default); a tag per publish (rejected: clutters the remote and needs its own push).

## R7. Change summary

- **Decision**: `git diff --name-status --no-renames <published head> <build>`; `A` counts as added, `D` as removed, everything else as changed. Print the count per kind and up to 20 paths per kind, then `and N more`. Shared by the consent question, the refusal message and the report.
- **Rationale**: `--no-renames` keeps the three kinds the spec names; renames show as a removal and an addition, which is what a reviewer needs to see when a takeover would drop a file.

## R8. Creating the publish commit

- **Decision**: a new helper `commit_tree(cwd, tree, parents, message)` in `git/git.rs` that runs `git commit-tree <build>^{tree} -p <head> -p <build> -F -` with the message on stdin (`GitOpts.stdin`), using the user's git identity (no fixed identity, unlike `merge_onto` in `git/merge.rs:95-126`). Before it, `git var GIT_COMMITTER_IDENT` checks the identity; on failure the outcome is "failed" with a message naming `user.name`/`user.email`. For a new branch the only parent is the build (FR-010).
- **Rationale**: `commit-tree` makes the tree equal the build by construction (SC-002) and never touches a worktree or the index.

## R9. Pushing without force

- **Decision**: a new helper `push_ff(cwd, remote, commit, branch)` in `git/remotes.rs`: `git push --quiet <remote> <commit>:refs/heads/<branch>` (no `--force`, no `+`, no lease). A rejection or failure returns git's stderr; on success update `refs/remotes/<remote>/<branch>` with `update_refs` so `status` is current without a fetch. Network options come from `git_with` (timeout, `GIT_TERMINAL_PROMPT=0`).
- **Rationale**: the remote enforces the fast-forward; a concurrent publish is rejected (Edge Cases). There is no existing non-force push helper (`push_with_lease` forces).

## R10. Which build may be published; the data for the message

- **Decision**: with a publish target, a successful `finish` writes a build record `builds/<commit>.json` in the data directory and moves `refs/debaser/last_build` to the integration tip (`update_refs`). `rollback`'s `restore_previous` moves `refs/debaser/last_build` to the restored `-prev` commit. `debaser publish` requires `refs/heads/<branch> == refs/debaser/last_build` and a record for that commit. The record holds what the message needs: upstream repo, branch and commit; integration branch; each merged patch's source, display, description and merged commit; pinned flag; finish time. Records are pruned to the ten newest, never removing the one `refs/debaser/last_build` names or the one for `-prev`.
- **Rationale**: there is no record of the last finished build today (`manifest.json` is rewritten by stopped runs, `result.json` does not hold the build commit, reports are pruned with stopped runs). A ref gives FR-008's exact rule ("the last finished build or the build rollback restored"); the record gives the message data for both publish paths without a run state.
- **Alternatives**: derive the message from the merge commits on the integration branch (rejected: fix commits and skipped patches make the walk fragile); read the newest successful `result.json` (rejected: can be pruned away by ten stopped runs, and lacks the build commit).
- **Without a publish target** nothing is written (SC-006: data directory listings in recordings stay as they are). A build made before the target was configured cannot be published with `debaser publish`; the message says to build again.

## R11. The question on a terminal

- **Decision**: `Question::Publish { target: String, build: String, consent: bool }` in `ask/mod.rs`, text `Publish <short build> to <remote>/<branch>? [y/N] `; when consent is needed the foreign commits and the change summary are printed as progress lines just before it, and the question reads `Publish <short> to <remote>/<branch>, replacing what debaser did not publish? [y/N] `. `NoTerminalAsker` answers `No` (never reached in practice: headless runs do not ask). Asked through `run::common::ask` so the live view and timing pause correctly.
- **Rationale**: one question per publish (clarification Q3); the wording follows `ForcePush`.

## R12. Where the publish runs in `finish`, and exit codes

- **Decision**: after the integration branch push (`run/finish.rs:135-159`) and before `write_report` (`:165`). The publication outcome sets `code = Exit::Usage` for `refused` and `failed` (as a failed `--push` does), appends a `reason` line for `result.json`, a summary line, and a `brief` warning. `published`, `unchanged`, `not requested` and `declined` keep the code. Expected failures are outcomes, not `Err`, so `finish` always completes (artifact installed, backups moved, report written, `run.json` cleared).
- **Rationale**: FR-017 and the outcome table in Key Entities.

## R13. Output without a publish target stays byte for byte

- **Decision**: every new line, JSON key and file is conditional on `list.publish.is_some()`: the header line (`views/config.rs`), `ConfigInfo.publish` (`core/tree.rs`, skipped when `None`), the status line and `publish` key, the report section and `publication` key, the live stage, the build record and ref.
- **Rationale**: the `status-*`, `patches-*`, `build-push` parity scenarios compare 0.1.2 recordings byte for byte (SC-006).

## R14. Live view and plain progress

- **Decision**: `Stage::Publish` after `Stage::Push` in `live/events.rs` (`as_str` `"publish"`), a color in `live/term.rs`, `STAGE_ORDER` and `stage_of_key` in `live/render.rs`, planned in `stages_of`/`planned_keys` (`live/state.rs`) when `run.publish` is requested; a publish confirmed at the terminal appends the stage when first seen, as the push stage does. Plain progress prints `debaser: publishing <short> to <remote>/<branch>`.

## R15. Reports and `--json`

- **Decision**: report.md gets a `Publish` section before `Rollback`; `result()` (`report/report.rs:666-782`) inserts a `publication` key when the run has one (see contracts/json.md). `build --json` shows it through `result_of`. `debaser publish --json` prints the same object; it writes no report.

## R16. The rebase phase and the published branch (FR-016)

- **Decision**: in `rebase/select.rs`, when the publish remote pushes to the same repository as `origin` (where own branches are pushed), a patch whose branch equals `publish.branch` is skipped with the reason `"<branch>" is the published branch; it is merged as it is`. Because `select` decides both the rebase and the push, the push is excluded too. `push` in `rebase/push.rs` gets a second guard that drops such a branch from the results it pushes (a new `published` parameter, since `push` has no patch list).
- **Rationale**: FR-016 binds the rebase phase; the `reserved` list (`select.rs:144-148`) is the existing place for names debaser must not rewrite.

## R17. Rollback

- **Decision**: only `restore_previous` changes: move `refs/debaser/last_build` to `-prev` and add `  the published branch <remote>/<branch> still holds the build it had; run debaser publish to publish this one`. Rolling back a stopped run is unchanged (FR-018).

## R18. Parity

- **Decision**: no scenario changes. `tests/support/mask.rs` turns `RECIPE_SCHEMA_LINE` into a list of added usage lines (the recipe-schema line plus the five new lines) removed by `drop_usage_line`; the guard test in `tests/integration/main.rs` checks each line is in `--help`; `specs/006-rust-port/contracts/parity.md` names the new lines in its `usage` row.

## R19. Tests

- **Decision**: a new integration module `tests/integration/publish.rs`, using the test world: a third bare repository `team/widget.git` added as remote `downstream` (helper in `common.rs`), and `origin` (the fork) for the origin-default case. Cases follow the acceptance scenarios: first publish creates the branch; fast-forward with two parents and equal tree; unchanged content pushes nothing; headless without `--publish` does not publish and says how; terminal yes/no (`With::answers`); foreign commit refused headless before building (no run.json, nothing fetched beyond upstream and the target); `--adopt` publishes and lists commits and the change summary; a commit pushed during a run is not covered by `--adopt`; push rejected gives exit 1 after install; missing identity; `continue` publishes after a stop; `debaser publish` after declining, after rollback, refusal while stopped, refusal for a hand-made tip; `status` and `status --json` states; `list` header; FR-002 refusals by name and by destination; rebase phase skips the published branch; `--publish` without target; `--json` records. Unit tests for trailer parsing, message rendering, the summary formatter and record pruning live beside their modules.
- **Rationale**: the existing suite models (`build.rs:319-332` for `--push`, `build.rs:449-467` and `config.rs:177` for terminal answers).

## R20. Documentation

- **Decision**: README (Patch list keys, Commands table rows for `build --publish`/`publish`, Exit codes line 1 text, Data directory `builds/`), a new guide page `pages/user/publish.adoc` (configure, first takeover with `--adopt`, nightly CI job, rollback and `debaser publish`, what the commit message holds) linked from `nav.adoc`, and updates to `reference/commands.adoc`, `reference/patches-json.adoc`, `reference/files-and-codes.adoc` (data directory, refs, exit codes), `user/headless.adoc` (questions table, CI example), `user/status.adoc` (publish line and JSON key).
