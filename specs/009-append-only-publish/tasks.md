---

description: "Task list for publishing builds to an append-only branch"
---

# Tasks: Publish builds to an append-only branch

**Input**: Design documents from `specs/009-append-only-publish/`

**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/ (cli.md, json.md, commit-message.md), quickstart.md

**Tests**: Requested. The spec's success criteria are stated against the test suite (SC-001 to SC-007), and every user story names an independent test in the test world. Write each story's tests first and see them fail.

**Organization**: Tasks are grouped by user story. Paths are relative to the repository root; source lives in `crates/debaser/src/`, tests in `crates/debaser/tests/`.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: Which user story this task belongs to (US1 to US5)

## Rule for every task

Without a publish target in the patch list, no output, JSON key, file or ref may change (SC-006, research R13). Every new line, key, file and ref is conditional on `list.publish.is_some()`.

## Interfaces

Names and types that cross task boundaries; the owning task is in parentheses. A task that uses one of them uses it as written here. Output goes through `ctx.progress` and questions through an `ask` function (`cargo xtask lint`).

```text
core/patchlist.rs (T003)
  pub struct PublishTarget { pub remote: Option<String>, pub branch: String }
  PatchList.publish: Option<PublishTarget>

core/runstate.rs (T010)
  pub struct PublishRun { pub requested: bool, pub adopt: bool, pub seen: Option<Seen> }
  pub enum Seen { Absent, At { commit: String, foreign: usize } }      // serde tag "kind": "absent" | "at"
  pub enum PublishOutcome { Published, Unchanged, NotRequested, Declined, Refused, Failed }  // kebab-case
  pub struct Publication { pub outcome: PublishOutcome, pub remote: String, pub branch: String,
      pub commit: Option<String>, pub head: Option<String>, pub build: String,
      pub foreign: usize, pub reason: Option<String> }
  impl Publication { pub fn exit(&self) -> Exit }
  RunState.publish: Option<PublishRun>;  RunState.publication: Option<Publication>

git/git.rs, git/remotes.rs (T005)
  commit_tree(cwd: &Path, tree: &str, parents: &[&str], message: &str) -> Result<String, String>  // new commit, or git's stderr
  committer_ident(cwd: &Path) -> Result<(), String>
  tree_of(cwd: &Path, rev: &str) -> Option<String>
  count(cwd: &Path, range: &str) -> usize
  newest(cwd: &Path, range: &str, n: usize) -> Vec<(String, String)>   // (short commit, subject), newest first
  name_status(cwd: &Path, a: &str, b: &str) -> Vec<(char, String)>    // (status letter, path)
  push_ff(cwd: &Path, remote: &str, commit: &str, branch: &str) -> Result<(), String>  // Err: git's reason

publish/target.rs (T006)
  impl PublishTarget { pub fn remote(&self) -> &str; pub fn display(&self) -> String }
  destination_problem(snap: &RepoSnapshot, list: &PatchList, upstream_remote: &str) -> Option<String>

run/preflight.rs (T007)
  publish_preflight(ctx: &Context) -> Result<()>                      // Ok(()) without a target

publish/record.rs (T014)
  pub struct BuildRecord { .. }                                       // fields as data-model.md "BuildRecord"
  BuildRecord::of_run(ctx: &Context, run: &RunState, commit: &str) -> Result<BuildRecord>
  save(dir: &Path, r: &BuildRecord) -> Result<()>;  load(dir: &Path, commit: &str) -> Option<BuildRecord>
  prune(dir: &Path, keep: usize, protect: &[&str])
  set_built(repo: &Path, commit: &str) -> bool;  built(repo: &Path) -> Option<String>   // refs/debaser/last_build

publish/message.rs (T015)
  render(r: &BuildRecord) -> String

publish/marker.rs (T016)
  pub struct Trailers { pub build: String, pub branch: String, pub upstream: String }
  parse(trailers: &str) -> Option<Trailers>
  is_own(t: &Trailers, list: &PatchList) -> bool
  last_own(repo: &Path, head: &str, list: &PatchList) -> Option<String>   // the head is own when this returns the head

publish/summary.rs (T024)
  ForeignSummary::of(repo: &Path, head: &str, base: &str, list: &PatchList) -> ForeignSummary
  ChangeSummary::of(repo: &Path, head: &str, build: &str) -> ChangeSummary
  ForeignSummary::lines(&self, target: &PublishTarget) -> Vec<String>
  ChangeSummary::lines(&self, target: &PublishTarget) -> Vec<String>

publish/mod.rs (T017, T026)
  pub enum Head { Absent, At(String) }
  fetch_head(repo: &Path, target: &PublishTarget) -> Result<Head, String>
  pub enum Adopt { No, Seen(Seen), Any }    // build --adopt: the head the start check saw; publish --adopt: the head it finds
  pub struct Consent { pub requested: bool, pub adopt: Adopt, pub terminal: bool }
  publish(ctx: &Context, record: &BuildRecord, target: &PublishTarget, consent: &Consent,
          ask: &mut dyn FnMut(&Question) -> Result<Answer>) -> Publication

ask/mod.rs (T018)
  Question::Publish { target: String, build: String, consent: bool }
```

---

## Phase 1: Setup

- [X] T001 Create the module skeleton `crates/debaser/src/publish/{mod.rs,target.rs,marker.rs,message.rs,record.rs,summary.rs}` with module docs naming the FRs each covers (plan.md "Source Code"), and register `pub mod publish;` in `crates/debaser/src/lib.rs`
- [X] T002 [P] Prepare the test world: move the private `ls_remote` helper from `crates/debaser/tests/integration/build.rs:61-67` to `crates/debaser/tests/integration/common.rs` (keep `build.rs` using it), add a helper that creates a third bare repository `<root>/github/team/widget.git` (`git init -q --bare -b main`) and adds it to the clone as remote `downstream`, add a helper that writes `"publish": {"remote": ..., "branch": ...}` through `edit_list`, create `crates/debaser/tests/integration/publish.rs`, and add `mod publish;` to `crates/debaser/tests/integration/main.rs`

---

## Phase 2: Foundational (blocks every user story)

- [X] T003 Add `PublishTarget { remote: Option<String>, branch: String }` and `PatchList.publish: Option<PublishTarget>` in `crates/debaser/src/core/patchlist.rs`, after `tree` and before `patches`, with `#[serde(default, skip_serializing_if = "Option::is_none")]`, a `///` description and a `schemars(example = ...)` on every field (example `{"remote": "downstream", "branch": "main"}`); add it to `create` and to the literal in `validate`; validate by hand like `tree`: `publish` must be an object, `branch` "a valid branch name", `remote` "non-empty; written only when the user wrote it" (default `origin` at use); loading does NOT refuse a target that names upstream or the integration branch (FR-002: `list` and `status` stay usable; T006/T007 refuse it before anything changes); add unit tests beside the existing ones (round trip keeps `publish`, absent stays absent, each shape error message, `add`/`remove`/`move` saves keep the key)
- [X] T004 Regenerate `schemas/patches-2.json` with `cargo xtask schema` and confirm `cargo xtask schema --check` and `crates/debaser/tests/recipe_schema.rs` pass
- [X] T005 [P] Add git helpers with unit tests: `commit_tree(cwd, tree, parents, message)` in `crates/debaser/src/git/git.rs` (`git commit-tree <tree> -p ... -F -`, message on stdin through `GitOpts.stdin`, the user's identity, no fixed identity), `committer_ident(cwd) -> Result<(), String>` (`git var GIT_COMMITTER_IDENT`), `tree_of(cwd, rev)` (`rev-parse <rev>^{tree}`), `count(cwd, range)` and `newest(cwd, range, n)` (`rev-list --count`, `log --format=%h%x1f%s -n`), `name_status(cwd, a, b)` (`diff --name-status --no-renames`); and `push_ff(cwd, remote, commit, branch)` in `crates/debaser/src/git/remotes.rs` (`git push --quiet <remote> <commit>:refs/heads/<branch>`, no force, no `+`, no lease, network options from `git_with`; returns git's stderr on failure)
- [X] T006 [P] Implement `crates/debaser/src/publish/target.rs`: `remote()` resolving the default `origin`, `display()` as `<remote>/<branch>`, and `destination_problem(snap, list, upstream_remote) -> Option<String>` per research R2 and the messages in `data-model.md` (`upstream_remote` is the resolved name, as `rebase::select::fork_problem` takes it; by name: the publish remote is `upstream_remote` while the branch is `upstream.branch`, or the publish remote is `origin` while the branch is the integration branch; by destination: any push URL of the publish remote is the upstream repository via `remote_target(snap, upstream_remote, Fetch)` or `same_repository(upstream.repo, ..)` while the branch is `upstream.branch`; or any push URL of the publish remote equals any push URL of `origin` while the branch is the integration branch), reusing `repository_of`, `same_repository`, `remote_target` and `snap.remote_urls(remote, true)`; unit tests modeled on `crates/debaser/src/run/preflight.rs:132-165` (ssh versus https spellings, several push URLs, a remote named anything)
- [X] T007 Add `publish_preflight(ctx)` to `crates/debaser/src/run/preflight.rs`: with a publish target, refuse with the message from `publish::target::destination_problem` (upstream remote from `ctx.upstream_remote()`) plus `; nothing was changed`; without one, `Ok(())`. `preflight` is called by `build` only, so call `publish_preflight` from `preflight` (build), from `rebase_command` in `crates/debaser/src/run/rebase_phase.rs` right after its busy check, and from `resume` in `crates/debaser/src/run/resume.rs` after the `Phase::Rollback` branch and before the run changes anything (FR-002: build, rebase, continue; T034 calls it for `debaser publish`); unit tests beside the existing ones in `preflight.rs`
- [X] T008 Command line in `crates/debaser/src/cli/args.rs`: `Opt::Publish`, `Opt::Adopt`, `Options.publish`, `Options.adopt`, `read()` entries; `build` accepts `Publish, Adopt`; a new `Verb { name: "publish", accepts: &[Adopt, Json], positionals: 0, locks: true }` (`VERBS` becomes 12 entries) and update `the_verbs_that_change_something_take_the_lock`; add the two usage blocks from `specs/009-append-only-publish/contracts/cli.md` to `crates/debaser/src/cli/usage.rs` (after the `build` entry and after `rollback`), padded to column 24, and update the usage doc comment and the tests in `crates/debaser/src/cli/usage.rs` and `crates/debaser/src/cli/main.rs` that pin usage lines
- [X] T009 Parity mask (after T008): in `crates/debaser/tests/support/mask.rs` turn `RECIPE_SCHEMA_LINE` into a list of added usage lines (the recipe-schema line plus the five new lines from `contracts/cli.md`) that `drop_usage_line` removes, extend `the_usage_line_goes_in_both_line_ends`; make `the_removed_usage_line_is_the_binarys` in `crates/debaser/tests/integration/main.rs` check every listed line; update the `usage` row in `specs/006-rust-port/contracts/parity.md`; confirm `cargo test --test parity` passes with no recording changed
- [X] T010 [P] Run state in `crates/debaser/src/core/runstate.rs`: `PublishRun { requested: bool, adopt: bool, seen: Option<Seen> }`, `Seen` tagged `{ "kind": "absent" }` or `{ "kind": "at", "commit", "foreign" }`, `Publication { outcome, remote, branch, commit, head, build, foreign, reason }` with `outcome` one of `published`, `unchanged`, `not-requested`, `declined`, `refused`, `failed` and an `exit()` per data-model.md (refused and failed give `Exit::Usage`, the rest `Exit::Ok`); `RunState.publish` and `RunState.publication` with `#[serde(default, skip_serializing_if = "Option::is_none")]`; defaults in `RunState::new`; extend the run.json tests (an old run.json without the keys still loads; a run with them round-trips)
- [X] T011 [P] Live view stage: `Stage::Publish` after `Stage::Push` with `as_str` `"publish"` in `crates/debaser/src/live/events.rs`, a color arm in `crates/debaser/src/live/term.rs`, `STAGE_ORDER` (8 entries) and `stage_of_key` in `crates/debaser/src/live/render.rs`, and in `crates/debaser/src/live/state.rs` add the stage in `stages_of` and the key in `planned_keys` when `run.publish` is requested; update the tests in those files
- [X] T012 [P] Location header: `ConfigInfo.publish: Option<PublishInfo { remote, branch }>` skipped when `None` in `crates/debaser/src/core/tree.rs` (`config_info` fills it), and a fourth header line `publish <remote>/<branch>` (label padded to 6 like the others) only when set in `crates/debaser/src/views/config.rs::config_header`; unit tests that the three-line header is unchanged without a target

**Checkpoint**: the patch list, CLI, run state, header and stage exist; nothing publishes yet; `cargo test --workspace` passes with no recording changed.

---

## Phase 3: User Story 1 - A successful build lands on the published branch as a fast-forward (Priority: P1) 🎯 MVP

**Goal**: `build --publish` adds one publish commit (tree equals the build, parents `<published head>`, `<build>`) and pushes it without force; a terminal asks when `--publish` was not given.

**Independent Test**: a test-world build with a publish target on `downstream` moves `downstream/main` by fast-forward to a commit whose tree equals the integration branch, first parent the old head, second parent the build.

### Tests for User Story 1

- [X] T013 [US1] Write failing integration tests in `crates/debaser/tests/integration/publish.rs` for US1 AS1 to AS7 and FR-004/005/006/010/011/014/016/017: first `build --publish` creates `downstream/main` with one parent (the build) and the trailers; a second build after an upstream change pushes a commit whose parents are the old head and the build and whose tree equals `refs/heads/debaser`, and the old head is an ancestor (SC-001, SC-002); an unchanged rebuild pushes nothing and prints `downstream/main already holds this build; nothing to publish` (exit 0); `--publish` and `--adopt` without a target exit 1 naming the setting; a headless build with a target but no `--publish` does not publish and prints `not published: run debaser publish, or build --publish next time`; on a terminal (`With::answers(&["y"])` / `&["n"]`) the question `Publish <short> to downstream/main? [y/N]` publishes or records "declined" with exit 0; a rejected push (pre-push a different commit to the bare repo between runs) ends with exit 1 after the artifact is installed and says `publish to downstream/main failed:`; a missing committer identity ends with exit 1 naming `user.name`/`user.email`; a run that stops on a failing step and is finished with `continue` publishes; `build --push --publish` does both; with `origin` as the default remote, publishing to `origin`'s `main` works; a failing after-build command still publishes (FR-005); on a terminal without `--publish`, an unreachable publish remote means no question, exit 0 and outcome `not-requested` (edge case); `rebase --publish` and `continue --publish` are refused as unknown options; FR-002: the two load-time name refusals print their messages, and a `downstream` remote whose push URL is the upstream repository with branch `main` makes `build --publish`, `rebase` and `continue` (of a stopped run) exit 1 with `; nothing was changed` while `list` and `status` still run and show the target

### Implementation for User Story 1

- [X] T014 [P] [US1] Implement `crates/debaser/src/publish/record.rs`: `BuildRecord { version: 1, commit, branch, finished_at, upstream { repo, branch, commit }, patches [{ source, display, description, commit, pinned }] }` saved as `<data dir>/builds/<commit>.json` (add the path to `crates/debaser/src/core/paths.rs`), `load(dir, commit)`, `prune(dir, keep, protect)` that keeps the ten newest by `finishedAt` and never the records of the `protect` commits (the caller passes what `refs/debaser/last_build` and `refs/heads/<branch>-prev` point at), and `set_built(repo, commit)` / `built(repo)` for `refs/debaser/last_build` (add `built()` to `crates/debaser/src/git/refs.rs`, update with `update_refs`); build the record from the run's manifest data (`report/manifest.rs::manifest_of`) plus each patch's description from the patch list, merged patches only; unit tests
- [X] T015 [P] [US1] Implement `crates/debaser/src/publish/message.rs`: render the message exactly as `specs/009-append-only-publish/contracts/commit-message.md` (subject `debaser: <repo>@<short> with <n> patch[es]`, `Upstream:` line, numbered patch lines with display, source spelling when it differs, short commit, ` (pinned)`, folded description, then the three trailers `Debaser-Build`, `Debaser-Branch`, `Debaser-Upstream` as the last paragraph); unit tests including the contract's example byte for byte, one patch, zero patches
- [X] T016 [P] [US1] Implement `crates/debaser/src/publish/marker.rs`: parse the three trailers of a commit; `is_own(trailers, list)` (branch equal, upstream repo equal case-insensitive); `last_own(repo, head, list) -> Option<String>` scanning `git log --first-parent --format=%H%x1f%(trailers:unfold,only)%x1e <head>` and stopping at the first own commit; unit tests with crafted commits (own, other branch, other upstream, missing trailer, trailer not in last paragraph)
- [X] T017 [US1] Implement the core of `crates/debaser/src/publish/mod.rs` (`Head`, `fetch_head`, `Adopt`, `Consent`, `publish` as in Interfaces): `fetch_head` runs `remote_tip` then `git::fetch` into `refs/remotes/<remote>/<branch>`; `publish` follows the state diagram in `data-model.md`: not requested without a terminal gives `not-requested` without fetching; a fetch failure gives `failed`, or `not-requested` with the fetch error as its reason when not requested (no question); equal trees (`tree_of`) give `unchanged` before any consent check or question (FR-011); a head that is not own (`marker::last_own` does not return the head) and not covered by `consent.adopt` gives `refused` (consent and its question are completed in T026); when not requested and the head is absent or own, ask the plain `Question::Publish` through `ask` (no gives `declined`), so `publish` owns the one question of FR-007; identity check; `commit_tree(<build>^{tree}, [head, build] or [build])` with `message::render`; `push_ff`; on success update `refs/remotes/<remote>/<branch>`; returns `Publication` with outcome, head, commit, reason; plain progress `publishing <short> to <remote>/<branch>`; stage events `Stage::Publish` start/done
- [X] T018 [P] [US1] Add `Question::Publish { target, build, consent }` to `crates/debaser/src/ask/mod.rs` with the two texts from `contracts/cli.md`, include it in `prompted()` as the other yes/no questions are, and answer `No` in `NoTerminalAsker`; unit test the texts
- [X] T019 [US1] Thread the options: `BuildOptions.publish` and `BuildOptions.adopt` in `crates/debaser/src/run/build.rs` filled from `crates/debaser/src/cli/commands/build.rs` (`--adopt` implies `--publish`; without a target exit 1 with `debaser: --publish needs a publish target in <patches.json path> ("publish": {"remote": ..., "branch": ...})`); in `build()` next to `run.push = o.push` set `run.publish = Some(PublishRun { requested, adopt, seen: None })` whenever the list has a target
- [X] T020 [US1] Publish step in `crates/debaser/src/run/finish.rs` after the integration push (`:135-159`) and before `write_report` (`:165`): when the list has a target, save the build record (`BuildRecord::of_run`) and `set_built`, prune records (protecting the `refs/debaser/last_build` and `-prev` commits); then call `publish::publish` with `Consent { requested: run.publish.requested, adopt: Adopt::Seen(seen) when run.publish.adopt else Adopt::No, terminal: ctx.asker.terminal() }` and an `ask` that goes through `run::common::ask` (finish asks nothing itself: `publish` asks the one question, plain or with consent, FR-007); when `run.publish.requested`, record the `publish` timing item around the call (`start_item`/`end_item`, the key T011 plans); store `run.publication`; add the summary line from `contracts/cli.md`, a `brief` warning and a `reason` for `refused`/`failed`, and set `code = Exit::Usage` for those two (keep a worse code if the run already has one)
- [X] T021 [P] [US1] Widen the doc comment of `Exit::Usage` in `crates/debaser/src/core/errors.rs` to cover a refused or failed publish

**Checkpoint**: T013 passes; publishing works for branches debaser created or published before.

---

## Phase 4: User Story 2 - Nothing on the published branch disappears without consent (Priority: P1)

**Goal**: a head debaser did not publish needs consent (`--adopt` or a yes) after debaser lists the foreign commits and the change summary; headless runs refuse before building.

**Independent Test**: a commit pushed by hand onto `downstream/main` makes `build --publish < /dev/null` exit 1 before building with the commit listed; `build --adopt` publishes after printing the list and the summary; the next `build --publish` needs no consent.

### Tests for User Story 2

- [X] T022 [US2] Write failing integration tests in `crates/debaser/tests/integration/publish.rs` for US2 AS1 to AS5, FR-012/013 and the edge cases: a foreign commit makes headless `build --publish` exit 1 before any patch fetch (no run.json, the integration branch unchanged) and lists `a1b2c3d <subject>`; a branch debaser never published to (seed `team/widget.git` with history) is refused with `debaser never published to downstream/main; it has N commits that upstream does not contain:`; more than 20 foreign commits print 20 and `and N more`; `build --adopt` prints the list and `the build changes downstream/main: ... added, ... removed, ... changed` with paths and publishes, and the following `build --publish` needs no consent (SC-007); a commit pushed to `downstream/main` after the start check of a `build --adopt` run (push it from a stub step) is refused at the end with exit 1; on a terminal the consent question `..., replacing what debaser did not publish? [y/N]` publishes on yes and gives exit 0 "declined" on no; a publish commit of another patch list (different `Debaser-Branch`) counts as foreign; foreign changes that were added as a patch are not listed as removed or changed; a failed fetch of the published branch at the start of `build --publish` exits 1 with nothing changed; on a terminal, a foreign head whose tree equals the build (its change added as a patch, nothing else changed) gives `downstream/main already holds this build; nothing to publish` with no list and no question (FR-011 before FR-012); a branch debaser never published to whose commits upstream already contains (0 foreign commits) still needs consent (FR-012, SC-003); `build --adopt` over an own head publishes without printing a list or a change summary (edge case)
- [X] T023 [US2] Write failing integration tests for FR-016 in `crates/debaser/tests/integration/publish.rs`: with the publish target `{"remote": "origin", "branch": "release"}` and an own branch patch named `release` that is behind upstream, `build --push` neither rebases nor pushes it and the summary says `"release" is the published branch; it is merged as it is`; with the target on `downstream` (another repository) the own branch `release` is rebased and pushed as before. (Not `main`: the test world's upstream branch is `main`, which the `reserved` list in `rebase/select.rs` already skips.)

### Implementation for User Story 2

- [X] T024 [P] [US2] Implement `crates/debaser/src/publish/summary.rs`: `ForeignSummary { last, count, newest }` (range `<last>..<head>` when `marker::last_own` finds one, else `<base>..<head>` with base the build, or the upstream tip at the start check; `count` and the newest 20 via the git helpers) and `ChangeSummary { added, removed, changed, paths }` from `name_status(<head>, <build>)` (A added, D removed, everything else changed; up to 20 paths per kind); formatters that print exactly the lines in `contracts/cli.md` (including `and N more`); unit tests
- [X] T025 [US2] Start check in `crates/debaser/src/run/fetch.rs::fetch_phase` right after the upstream fetch (`:71`) and before the recipe load and patch fetch: when `run.publish.requested`, `publish::fetch_head`; a fetch failure returns an error (exit 1, nothing changed); for an existing head compute `ForeignSummary` against the upstream tip; store `run.publish.seen`; when the head is not own (`marker::last_own` does not return the head: the same rule T026 applies at the end, so a headless run never builds only to be refused, even when the foreign count is 0), without `--adopt` and without a terminal (`ctx.asker.terminal()` is false), return the refusal error with the lines from `contracts/cli.md` (exit 1); make sure no run.json or report is left behind
- [X] T026 [US2] Complete consent in `crates/debaser/src/publish/mod.rs` (`Consent` and `Adopt` as in Interfaces): when the head is not own, compute `ForeignSummary` (base: the build) and `ChangeSummary`, print their lines through `ctx.progress`, then: `Adopt::Seen` covers the head only when it is `Seen::At` with that same commit, `Adopt::Any` (`debaser publish --adopt`) covers the head it just found; otherwise on a terminal ask `Question::Publish { consent: true, .. }` through `ask` (this one question also stands for the publish question when `--publish` was not given, FR-007), yes publishes, no gives `declined`; otherwise `refused` with the summary line from `contracts/cli.md`; record `foreign` in the `Publication`
- [X] T027 [US2] Rebase phase in `crates/debaser/src/rebase/select.rs`: when the list has a publish target whose remote pushes to the same repository as `origin` (compare with `repository_of` on push URLs), skip a candidate whose branch equals `publish.branch` with the reason `"<branch>" is the published branch; it is merged as it is` (next to the `reserved` list at `:144-148`); add a second guard in `crates/debaser/src/rebase/push.rs` that drops such a branch from the branches to push (`push` has no patch list today: it gains a `published: Option<&str>` parameter, filled by its callers in `crates/debaser/src/run/rebase_phase.rs`)

**Checkpoint**: T022 and T023 pass; SC-003 holds in every scenario.

---

## Phase 5: User Story 3 - The published history says what was built (Priority: P2)

**Goal**: each publish commit names upstream and every merged patch; the second parent keeps per-patch history and blame.

**Independent Test**: after two publishes, the first-parent log of `downstream/main` lists upstream and each merged patch with its commit, and blame on a patch's line reaches that patch's commit.

- [X] T028 [US3] Write integration tests in `crates/debaser/tests/integration/publish.rs` for US3 AS1 to AS3 and SC-005: the publish commit's subject and body match `contracts/commit-message.md` for a list with a PR patch, a pinned patch and a description; a patch skipped because upstream already contains it is not listed; a retired patch disappears from the next publish's tree and message without a revert commit; `git blame` on the published branch attributes a patch's line to the patch's commit
- [X] T029 [US3] Make T028 pass: confirm `record.rs` lists merged patches only, in merge order, with the patch list's description and the merged commit from the run (`run.merged`/manifest), and fix `message.rs` or `record.rs` where the tests show gaps

**Checkpoint**: T028 passes.

---

## Phase 6: User Story 4 - Status and reports show the publication state (Priority: P2)

**Goal**: `status`, `status --json`, report.md, result.json and `--json` show the publish target and outcome.

**Independent Test**: `status --json` reports `publish.holdsLastBuild` and `foreignCommits` correctly before a publish, after a publish, after a foreign push, and after an unpublished build; result.json carries `publication` for each outcome.

### Tests for User Story 4

- [X] T030 [US4] Write failing integration tests: in `crates/debaser/tests/integration/publish.rs` for `status` (`published: downstream/main not fetched yet; status --fetch fetches it`, `does not exist yet`, `published <short> (<age>) · holds the last build`, `differs from the last build · N commits debaser did not publish`), `status --fetch` fetching the published branch, `status --json` `publish` key per `contracts/json.md`, the `list` header line and `list --json` `config.publish`, `result.json` and `build --json` `publication` for published, unchanged, not-requested, declined, refused and failed, and report.md's `Publish` section; and a test that with no target `status --json`, `list --json` and result.json have no new keys

### Implementation for User Story 4

- [X] T031 [P] [US4] `status` in `crates/debaser/src/cli/commands/status.rs`: with `--fetch`, also `publish::fetch_head` (failure is a warning like the upstream fetch); read `refs/remotes/<remote>/<branch>`, its commit time, tree equality with `refs/heads/<branch>`, and `ForeignSummary::count` against the last build (or the upstream tip); render the line from `contracts/cli.md` in `crates/debaser/src/views/status.rs` right after the header (a separate value in `View`, not part of the patch rows), and add the top-level `publish` key after `upstream` in the JSON built at `status.rs:259-288`
- [X] T032 [P] [US4] Reports in `crates/debaser/src/report/report.rs`: a `Publish` section before `Rollback` in `report_text` (target, outcome, head, publish commit, foreign count, reason), and a `publication` key inserted in `result()` when `run.publication` is set, shaped as `contracts/json.md`; `build --json` then carries it through `result_of`

**Checkpoint**: T030 passes; parity unchanged.

---

## Phase 7: User Story 5 - Publish a build without rebuilding (Priority: P3)

**Goal**: `debaser publish [--adopt] [--json]` publishes the last finished build; `rollback` never touches the published branch and suggests `debaser publish`.

**Independent Test**: publish build A, publish build B, `rollback`, then `debaser publish` adds a commit whose tree equals build A on top of B's publish commit.

### Tests for User Story 5

- [X] T033 [US5] Write failing integration tests in `crates/debaser/tests/integration/publish.rs` for US5 AS1 to AS5: `debaser publish` after a declined terminal publish; the rollback scenario above, with the rollback message `the published branch downstream/main still holds the build it had; run debaser publish to publish this one` and an unchanged published branch; rolling back a stopped run prints no hint; refusal with exit 1 while a run is stopped; refusal with exit 1 for a commit made by hand on the integration branch; `publish` without a target exits 1 naming the setting; `publish --adopt` over a foreign commit; `publish --json` prints the publication object and exits per outcome; `publish` writes no report and leaves `reports/latest` unchanged; a build finished before the target was configured (no build record) is refused with exit 1 and `only a build debaser finished can be published; build again`; a publish remote whose push URL is the upstream repository is refused with exit 1 and `; nothing was changed` (FR-002)

### Implementation for User Story 5

- [X] T034 [US5] Add `crates/debaser/src/cli/commands/publish.rs` and register it in `crates/debaser/src/cli/commands/mod.rs` (`pub mod publish;`, `"publish" => publish::run(ctx, o)`): refuse without a target (usage error naming the setting), while a run is stopped or running (exit 1, `finish (continue) or undo (rollback) the run first`), and unless `refs/heads/<branch>` equals `refs/debaser/last_build` and `builds/<commit>.json` exists (exit 1, `only a build debaser finished can be published; build again`); run the destination check (`publish_preflight`, T007); call `publish::publish` with `Consent { requested: true, adopt: Adopt::Any with --adopt else Adopt::No, terminal: ctx.asker.terminal() }` and an `ask` over `ctx.asker`; print the summary line, or with `--json` the publication object as `Outcome.json`; exit code from `Publication::exit()`; write no report
- [X] T035 [US5] `rollback` in `crates/debaser/src/run/rollback.rs::restore_previous`: with a publish target, move `refs/debaser/last_build` to the restored `-prev` commit and append the hint line from `contracts/cli.md`; leave the stopped-run paths unchanged

**Checkpoint**: T033 passes; all stories work together.

---

## Phase 8: Polish & Cross-Cutting Concerns

- [X] T036 [P] README.md: the `publish` key in "Patch list", the `build --publish [--adopt]` and `publish [--adopt] [--json]` rows in "Commands", exit code 1 covering a refused or failed publish in "Exit codes", `builds/` in "Data directory", and a short "Publishing to an append-only branch" section (configure, `--adopt` for a takeover, nightly CI)
- [X] T037 [P] Guide: a new page `docs/guide/content/modules/ROOT/pages/user/publish.adoc` (what a publish commit is, configuring the target, taking over an existing branch with `--adopt`, a nightly CI job with `build --publish --json < /dev/null`, `debaser publish` after a decline or rollback, reading the commit message) linked from `docs/guide/content/modules/ROOT/nav.adoc`
- [X] T038 [P] Guide references: `pages/reference/commands.adoc` (build flags, the `publish` command, JSON output), `pages/reference/patches-json.adoc` (the `publish` key with an example), `pages/reference/files-and-codes.adoc` (`builds/`, `refs/debaser/last_build`, exit code 1), `pages/user/headless.adoc` (questions table row, CI example), `pages/user/status.adoc` (the publish line and the `publish` JSON key), all under `docs/guide/content/modules/ROOT/`
- [X] T039 Run and fix: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test --test parity`, `cargo xtask schema --check`, `cargo xtask lint`, `cargo xtask inventory check`
- [X] T040 Walk through `specs/009-append-only-publish/quickstart.md` scenarios 1 to 8 in a scratch directory with the release binary and note any difference from the documented output

---

## Dependencies & Execution Order

### Phase Dependencies

- Setup (Phase 1) has no dependencies.
- Foundational (Phase 2) depends on Setup and blocks every story. T004 depends on T003; T007 depends on T006; T009 depends on T008.
- US1 (Phase 3) depends on Phase 2.
- US2 (Phase 4) depends on US1's `publish/mod.rs` core (T017) and `marker.rs` (T016).
- US3 (Phase 5) depends on US1 (T014, T015, T020).
- US4 (Phase 6) depends on US1 (publication in the run) and US2 (`summary.rs` for the foreign count).
- US5 (Phase 7) depends on US1 and US2 (the same publish path with consent).
- Polish (Phase 8) depends on all stories.

### Within Each Story

- Tests first (T013, T022/T023, T028, T030, T033), confirmed failing.
- Pure modules (record, message, marker, summary) before the code that wires them into runs and commands.
- `publish/mod.rs` (T017) after `ask` (T018), since `publish` asks the question; `finish.rs` (T020) after T017.
- `debaser publish` (T034) after `publish_preflight` (T007), the build record (T014) and consent (T026).

### Parallel Opportunities

- Phase 2: T005, T006, T010, T011 and T012 touch different files and can run together after T003.
- US1: T014, T015, T016, T018 and T021 in parallel; then T017, T019, T020 in order.
- US2: T024 in parallel with T027; T025 and T026 after T024.
- US4: T031 and T032 in parallel.
- Polish: T036, T037 and T038 in parallel.

## Parallel Example: User Story 1

```text
T014 publish/record.rs      T015 publish/message.rs      T016 publish/marker.rs
T018 ask/mod.rs             T021 core/errors.rs
then: T017 publish/mod.rs -> T019 run/build.rs + cli/commands/build.rs -> T020 run/finish.rs
```

## Implementation Strategy

### MVP First (User Story 1, then User Story 2)

1. Phases 1 and 2.
2. US1: publishing to a branch debaser owns. Validate with T013.
3. US2 right after: until consent exists, a foreign head is simply refused, which is safe but blocks taking over an existing branch. US1 plus US2 is the first shippable increment.

### Incremental Delivery

US3 (history), US4 (status and reports) and US5 (`debaser publish`, rollback) each add value on top and are tested on their own. Docs and the full check run last.

## Notes

- [P] tasks touch different files and do not depend on incomplete tasks.
- Commit after each task or logical group, without AI attribution trailers.
- Keep `status` changes out of the per-patch rows and the `Own` enum (branch 008-adopt-stale-branches will change those).
