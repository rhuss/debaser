---

description: "Task list for a clear end of a build, debaser push, reviewed agent fixes and clickable links"
---

# Tasks: A clear end of a build, `debaser push`, reviewed agent fixes, and clickable links

**Input**: Design documents from `specs/013-clear-build-ending/`

**Prerequisites**: plan.md, spec.md, research.md (R1 to R15), data-model.md, contracts/cli.md, contracts/json.md, quickstart.md

**Tests**: Requested. Every user story names an independent test and acceptance scenarios, and the project works test-first. Unit tests sit beside the code (`#[cfg(test)] mod tests`); integration tests go in `crates/debaser/tests/integration/` (the new module `push.rs`, plus `build.rs`, `rebase.rs`, `status.rs`, `live.rs`, `origin_copy.rs`). Write each test task, or the test part of a "tests first" task, before the code it covers and see it fail.

**Organization**: Tasks are grouped by user story. Paths are relative to the repository root; source lives in `crates/debaser/src/`, tests in `crates/debaser/tests/`.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: Which user story this task belongs to (US1 to US6)

## Rule for every task

Copied from plan.md "Global Constraints"; every task inherits them.

- FR-001: "The end of a build or `rebase` run, also one that `continue` resumed, MUST be the short ending (FR-003 to FR-007) when standard output is a terminal and `--verbose` is not given, and the details (FR-008) otherwise." ("terminal" as the spec's assumption defines it, research R1)
- FR-005: "Items MUST be ordered by severity, failures first, and MUST each name the cause and at most one command; the one exception is the item for agent fixes to review (FR-013)."
- FR-005a: "The short ending MUST NOT leave out anything that needs the user."
- FR-007: "The short ending MUST NOT contain log paths, undo commands or 40-character commit ids."
- FR-008: "The details MUST list each per-branch fact once (...), with every command whole and never wrapped or cut by debaser." "`report.md` MUST always contain the details."
- FR-009a: "`debaser push` MUST refuse to run while a run is running or stopped, as `debaser publish` does (exit 1)"
- FR-012: "An own branch with agent fix commits whose fixes are not accepted MUST NOT be pushed by any push of a build or `rebase` run (...) or by a plain `debaser push`."
- FR-012a: "A later run that rebases such a branch again MUST NOT lose its unaccepted fixes: it stays held back until they are accepted."
- FR-015: "debaser MUST NOT keep a "rejected" state"
- FR-019: "Output that is not a terminal MUST contain no escape codes, as today"
- FR-022: "`--json` output, `result.json` and `status --json` MUST keep their structure; anything new is optional."
- FR-023: "every other scenario keeps its output byte for byte."
- SC-003: "No agent fix reaches its own branch on origin without being accepted (by naming, a yes, or `--accept-fixes`), in every recorded test, also when the push happens in a later run."

Output goes through `ctx.progress`, returned lines and the view only (`cargo xtask lint`): `run/ending.rs`, `rebase/fix_block.rs`, `rebase/fixes.rs` and `views/names.rs` return data or lines, and the new question goes through `ask/`. Every text the user reads follows `contracts/cli.md` exactly; JSON follows `contracts/json.md`. Every new `run.json` field is optional with `#[serde(default, skip_serializing_if = ...)]` (data-model.md, first paragraph). Carried tests keep their names (a test whose asserted text changes on purpose keeps its name and changes its assertion); `docs/test-inventory.md` and `docs/behavior-contract.md` are not touched. No em-dash or en-dash characters anywhere.

## Checks

Every cargo command sets its own target directory; never share it with another session. Per-task checks use the fast tier plus the integration modules the task touches, not the full suite (the machine is shared; the slow tier is heavy).

- **Fast check**: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test`
- **Module checks**, one command per touched module:
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration push::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration rebase::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration build::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration status::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration live::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration origin_copy::`
- **Parity check**: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test parity`
- **Boundary checks**: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo xtask lint` and `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo xtask inventory check`
- **Full suite** (T036 only): `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test-all`

## Review Focus

Failure modes the spec implies but does not list, each pinned by a test in the owning task:

- An own push pushes a commit id (`<to>:refs/heads/<b>`), so git's refusal line reads `! [remote rejected] <40-character id> -> <b> (pre-receive hook declined)`: the ending reads the pushed id (`RebaseResult.to`) as the branch name before grouping, so own branches group with the build branch (`<b> -> <b>`) and no 40-character id reaches the short ending; any other 40-character hex word in an item is cut to 7 characters; the details keep git's line as shown today (T007, T008).
- A branch name that is also part of other words (a branch `e` and the word `rejected`): only whole names become `<branch>` (T007).
- Reasons that differ only in the branch name form one item; reasons that differ otherwise form one item each, each counted (T007).
- A branch with unaccepted fixes left unpushed by a run without `--push`: it is in the fixes item only, never also counted in "rebased branch waits for a push" (T007); `status` leaves it out of the waiting hint in the same way (T032).
- A failed run whose exit a failure item already explains gets no extra "the run failed" item; a non-zero exit without such an item gets it (T007).
- A 60-column card: item text wraps, every command line is drawn whole on one line (T012).
- Warnings the view collected stay in the details (prepended as today) and become one `!` item each in the ending (T013).
- `continue --verbose` of a run started without `--verbose`: the details, since `--verbose` is never stored in `run.json` (T013, T015).
- `build --json` with standard output a terminal: no live view, the details go to stderr and carry no escape code (FR-019), so a run's names are `Terminal` only when the live view draws them (T029, T031).
- A child process writes escape codes into the run's output: `styled()` turns only `term::paint`'s SGR codes and `term::link`'s OSC 8 into styles and drops every other escape (T028).
- The build branch's push failed, then the branch moved (a later build, a commit by hand) or reached origin another way: `debaser push` does not push it and `refs/debaser/unpushed_build` goes; a later build without `--push` deletes the ref too (T010, T017, T018).
- A pending branch that is behind upstream again is a target of `select`, not a result: `debaser push` still pushes it, with `to = from` (T017); `fixes::attach` runs on `push::waiting`'s list after that conversion, so its unaccepted fixes still hold it back (T024, T025), and `status` counts it as waiting and names its fixes (T032, T033). Attaching before the conversion would push its fixes unreviewed (SC-003).
- A pending branch with fixes that moves while a later run rebases it again (`the branch moved while it was rebased`, the ref update fails): `fixes.json` and `refs/debaser/rebased/<b>` stay as they were, so the branch is still held; the record is written only after the ref update succeeded (T021).
- A `rebase` run ended with `rollback` before its push offer: a branch with unaccepted fixes gets the `agent fixes to review:` block, never a bare `push: debaser push <b>` line, since naming it accepts its fixes (T023).
- `debaser push` never pushes the published branch, as `offer_push` does not (`published_own_branch`, spec 009) (T017).
- A `--verbose` card at 60 columns: the details' `push:` and `retry:` lines are drawn whole, as the block's commands are (T012, T013).
- A name on `debaser push` that is neither an own branch nor the build branch fails the command before any push, also next to good names; a good name that does not wait gives `<b>: nothing to push` (T017, T018).
- Two recorded fixes with the same subject and author time (the harness fixed the same step twice in one second): both carried, one to one, oldest first (T019).
- A re-rebase where git drops a recorded fix (upstream took the same change): it leaves the record; with none left the entry goes and the branch is no longer held (T019, T021).
- A re-rebase where upstream changed the fix's context: the fix is found by subject and author time, not by commit or patch id (T019, T025).
- A record entry left from a branch pushed by hand, for a branch a later run rebases as a target that was not pending: the entry is replaced, never carried (T021).
- `fixes.json` with bad JSON or `"version": 2`: an error for `build`, `rebase`, `continue` and `debaser push` (never treated as empty, never overwritten), a warning in `status` (T019, T021, T022, T024, T025, T032).
- The user committed on the branch after the agent's fix: the reject is `rebase -i` naming the fix lines, never `reset --keep` (T020); run with `GIT_SEQUENCE_EDITOR`, it keeps the user's commit and the branch still waits for a push (T025).
- After either reject command `refs/debaser/rebased/<b>` (the base) is still an ancestor of the branch, so `push_pending` still sees a pending push, and `fixes::attach` finds no fix, so the branch is not held (T019, T025).
- A branch whose fixes were accepted and whose push was refused: still accepted in the record; the next plain `debaser push` without a terminal pushes it without asking (T024, T025).
- A run whose only unpushed branches were held: exit 0, no push question, no push stage (T022, T025).
- `--accept-fixes` and a no to the push question: nothing accepted, the record unchanged (T026).
- A stopped `build --push --accept-fixes` continued with a plain `continue` keeps `--accept-fixes` (T026, T027).
- A run without agent fixes and without a failed build push runs no extra git process: `fixes::attach` runs `git rev-list` only for branches with a record entry, and no record file is written (T019, T022).
- Plain runs build their names in `Plain` mode, so every parity scenario that is not tagged keeps its bytes (T009, T029, T034).

## Interfaces

Names and types that cross task boundaries; the owning task is in parentheses. A task that uses one of them uses it as written here.

```text
core/runstate.rs (T002)
  RunState.accept_fixes: bool                           // serde default, skipped when false
  RunState.branch_push: Option<BranchPush>              // serde default, skipped when None
  pub struct BranchPush { pub pushed: bool, pub tip: String, pub reason: Option<String>, pub log: Option<String> }
  RebaseResult.review: Option<Review>                   // serde default, skipped when None
  pub struct Review { pub fixes: Vec<String>, pub accepted: bool, pub base: String, pub newest: bool, pub worktree: Option<String> }
  pub enum PushOutcome { Pushed, Refused, Held }        // serde lowercase: "pushed", "refused", "held"

core/paths.rs (T003)
  Paths::fixes(&self) -> PathBuf                        // <debaser dir>/fixes.json
git/refs.rs (T003)
  pub fn unpushed_build() -> String                     // "refs/debaser/unpushed_build"

rebase/push.rs
  pub fn refusal_line(text: &str) -> String                                         // (T004)
  pub fn lines(results: &[RebaseResult], current: bool, names: &Names) -> Vec<String>  // (T009)
  pub fn push(repo: &Path, dir: &Path, report_dir: &str, results: &mut [&mut RebaseResult],
              published: Option<&str>, names: &Names) -> Result<Vec<String>>
      // T009 adds names; T021 adds dir (debaser's directory) and drops the branch's record entry on success;
      // T021: a result whose `review` is present and not accepted is never pushed (set to Held, no line)
  pub fn push_build(repo: &Path, branch: &str, log: &Path) -> BranchPush              // (T010)
      // today's `git push --force-with-lease origin <b>:<b>`; git's whole output to `log` only on failure
  pub fn build_waiting(repo: &Path, branch: &str) -> Option<String>                  // (T017)
      // the tip under unpushed_build when it exists, refs/heads/<b> equals it and refs/remotes/origin/<b> does not
  pub fn waiting(sel: &Selection) -> Vec<RebaseResult>                               // (T017)
      // results with pending == Some(true), plus targets with pending == Some(true) turned into results
      // with to = from and pending = Some(true) (as select does at rebase/select.rs:424-427), patch-list order;
      // what `debaser push` pushes and what `status` counts and attaches fixes to (T024, T032)
  push_command(r) unchanged (status --json, the push log's first line); attention() removed (T014)

views/names.rs (T005)
  pub enum NameMode { Plain, Terminal, Markdown }
  pub struct Names { mode: NameMode, origin: Option<String>, build: String, sources: BTreeMap<String, Source> }
  pub fn new(mode: NameMode, list: &PatchList, snap: &RepoSnapshot) -> Names
  pub fn plain() -> Names                               // no list: every method returns its text
  pub fn with_mode(&self, mode: NameMode) -> Names
  pub fn origin(&self) -> Option<&str>                  // https://github.com/<owner>/<repo>
  pub fn patch(&self, display: &str) -> String
  pub fn branch(&self, name: &str) -> String            // own branch: blue, <origin>/tree/<b>
  pub fn build_branch(&self) -> String                  // link only, style unchanged
  pub fn commit(&self, full: &str, shown: &str) -> String   // <origin>/commit/<full>
  pub fn tone(&self, display: &str) -> Option<Tone>
views/list.rs (T005)
  pub fn kind_tone(s: &Source) -> Tone                  // now public

run/ending.rs (T007, T008)
  pub struct Ending { pub needs: Vec<Need>, pub done: Vec<String>, pub report: String, pub handoffs: u32 }
  pub struct Need { pub severity: Severity, pub text: String, pub lines: Vec<NeedLine> }
  pub enum Severity { Failure, Look }                   // Failure orders first
  pub struct NeedLine { pub label: Option<String>, pub command: String }
      // each derives Debug, Clone, PartialEq, Eq (RunEvent derives Debug, Clone, PartialEq)
  pub struct Extra { pub failed: Option<String>, pub after_build_failed: bool, pub report: String, pub handoffs: u32 }
      // what the run state does not hold; `failed` is write_report's reason
  pub fn of_run(ctx: &Context, run: &RunState, kind: RunKind, extra: &Extra, names: &Names) -> Ending
  impl Ending { pub fn add_warnings(&mut self, warnings: &[String]) }
      // one Look item per warning, without "warning: ", placed before the notes-count item

cli/outcome.rs, live/events.rs, live/state.rs (T013 adds, T014 removes brief)
  Outcome.ending: Option<Ending>; RunEvent::End.ending: Option<Ending>; Ended.ending: Option<Ending>
      // `Ended` is the card's copy of the End event (`LiveState.ended`), where `Ended.brief` lives today

run/rebase_phase.rs
  pub struct Pushed { pub lines: Vec<String>, pub refused: bool, pub held: Vec<String> }   // held: T022

rebase/fixes.rs (T019)
  pub struct Record { pub version: u64, pub branches: BTreeMap<String, BranchFixes> }
  pub struct BranchFixes { pub base: String, pub fixes: Vec<Fix>, pub accepted: bool }
  pub struct Fix { pub commit: String, pub subject: String, pub authored: i64 }
  pub fn load(dir: &Path) -> Result<Record, String>     // no file: empty; bad JSON or version != 1: Err
  pub fn unreadable(dir: &Path, error: &str) -> String  // contracts/cli.md's "cannot read <dir>/fixes.json: ..." message
  pub fn save(dir: &Path, record: &Record) -> Result<()>   // write_json_atomic; an empty record removes the file
  pub fn carry(repo: &Path, entry: &BranchFixes, upstream: &str, to: &str) -> Result<Vec<Fix>>
  pub fn attach(repo: &Path, record: &Record, snap: &RepoSnapshot, results: &mut [RebaseResult])
  pub fn accept(record: &mut Record, r: &mut RebaseResult)
  pub fn forget(record: &mut Record, branch: &str)

rebase/fix_block.rs (T020)
  pub struct Entry { pub branch: String, pub review: Review }
  pub fn entries_of_run(run: &RunState) -> Vec<Entry>   // review not accepted, push not Pushed; patch-list order
  pub fn commits_of(entries: &[Entry]) -> Vec<String>  // every fix id and every base, for the one short_ids call
  pub fn lines(entries: &[Entry], kind: RunKind, style: &PathStyle, short: &HashMap<String, String>, names: &Names) -> Vec<String>
      // Build and Rebase: indent 2/4/6/8; Status: 0/2/4/6
  pub fn markdown(entries: &[Entry], short: &HashMap<String, String>, names: &Names) -> Vec<String>

rebase/own_block.rs (T029, T030)
  lines(..., names: &Names) and markdown(..., names: &Names) gain a last parameter

ask/mod.rs (T024)
  Question::AcceptFixes { branch: String, shown: Vec<String> }

cli/args.rs
  Opt::AcceptFixes, Options.accept_fixes: bool, status accepts Verbose (T006); Verb "push" (T016)
cli/commands/push.rs (T016, T017)
  pub fn run(ctx: &Context, o: &Options) -> Result<Outcome>

live/events.rs, live/state.rs, live/render.rs (T028)
  RunEvent::Begin.tones: BTreeMap<String, Tone>
  RunEvent::Stage.tones: Option<BTreeMap<String, Tone>>   // beside links
  LiveState.tones: BTreeMap<String, Tone>                 // merged like links
  fn styled(line: &str) -> segments with tones and URLs

views/status.rs
  Row.tone: Option<Tone> (T029)
  View.short: bool; View.unpushed_build: Option<(String, String)> (T032)
  Own::Pending { command, fixes: Option<Vec<String>>, fixes_accepted: Option<bool>, review: Option<Review> } (T032)
      // fixes -> "fixes", fixes_accepted -> "fixesAccepted", both skipped when None; review #[serde(skip)]
```

---

## Phase 1: Setup

- [X] T001 Record the baseline: run the fast check, the module checks `rebase::` and `status::`, and the parity check on the unchanged branch, and note any failure in this task's line before changing code (none expected). Baseline: fast check passes, `rebase::` 48 passed, `status::` 10 passed, parity 116 passed; no failure.

---

## Phase 2: Foundational (blocks every user story)

- [X] T002 Run state, test first, in `crates/debaser/src/core/runstate.rs`: add `RunState.accept_fixes` (data-model.md `RunState.accept_fixes`: `bool`, "`default`, skipped when `false`"), `RunState.branch_push` (data-model.md `RunState.branch_push`: `Option<BranchPush>`, "`default`, skipped when `None`") with `BranchPush` (data-model.md `BranchPush.pushed` "the push went through", `BranchPush.tip` "the build branch tip that was pushed", `BranchPush.reason` "git's refusal or error line (`push::refusal_line`), when not pushed", `BranchPush.log` "absolute path of `<report>/push.log`, when not pushed"), `RebaseResult.review` (data-model.md `RebaseResult.review`: `Option<Review>`, "`default`, skipped when `None`") with `Review` (data-model.md `Review.fixes` "full ids of the fix commits on the branch, oldest first", `Review.accepted` "accepted by naming, a yes, or `--accept-fixes` (FR-016)", `Review.base` "the commit before the first fix, which reject commands reset or rebase to", `Review.newest` "every commit after `base` is a fix", `Review.worktree` "absolute path of the worktree that has the branch checked out, for `git -C`"), and `PushOutcome::Held` (data-model.md `PushOutcome`: lowercase `held`, "A branch with `held` is not offered again by `continue` (`push` is no longer `None`) and is not a refusal"); a `///` doc on each; add the new fields to every struct literal in the crate and give `Held` its arm in every `match` on `PushOutcome` (not pushed, not refused). Unit tests: a 0.2.x `run.json` without the new keys loads; one with them round-trips; a value without them serializes byte for byte as before; `"held"` reads and writes as `PushOutcome::Held`.
- [X] T003 [P] `Paths::fixes()` in `crates/debaser/src/core/paths.rs` (`<dir>/fixes.json`, next to `published()`) and `refs::unpushed_build()` in `crates/debaser/src/git/refs.rs` (data-model.md "Refs" `refs/debaser/unpushed_build`: "the build branch tip whose push in `build --push` failed"; `_` in the name, as `last_build` has), each with a unit test beside the existing ones.
- [X] T004 [P] `refusal_line(text)` in `crates/debaser/src/rebase/push.rs`, test first: today's extraction (`push.rs:73-77`: the first line starting with `!`, `error:` or `fatal:` that is not "failed to push some refs", else the last line) moves into the function and `push()` calls it, so its output is unchanged. Unit tests: a pre-receive refusal, a `fatal: Could not read from remote repository.` output, git's "failed to push some refs" skipped, output without such a line gives its last line.
- [X] T005 [P] `Names` in `crates/debaser/src/views/names.rs` (new; `pub mod names;` in `crates/debaser/src/views/mod.rs`), test first, per research R11 and data-model.md "Names" (`Names.mode`: "`Plain` (no escapes), `Terminal` (paint and OSC 8 when colors are on), `Markdown` (`[text](url)`)"; `Names.origin`: "`https://github.com/<owner>/<repo>` from origin's push target, when it is on github.com"; `Names.sources`: "patch display to `Source`, for PR and fork pages and the kind color"): pages per data-model.md "Pages" (PR through `plugins/sources/pr.rs` `link`, own branch and build branch `<origin>/tree/<branch>`, fork branch through `fork_branch::link`, commit `<origin>/commit/<sha>`), the origin taken from `remote_target(snap, "origin", Push)` when it starts with `github.com/` (as `views/list.rs` `patch_link` decides today); colors by `kind_tone`, made `pub` in `crates/debaser/src/views/list.rs` (PRs cyan, own branches blue, fork branches magenta); `build_branch()` links only and keeps its style (FR-020); `Terminal` writes `term::paint` and `term::link` (the caller picks `Terminal` only when colors are on); `Markdown` writes `[text](url)`; no page gives the text alone in every mode (FR-019). Unit tests: every method in every mode; GitHub origins in the forms `git@github.com:owner/repo.git`, `https://github.com/owner/repo.git` and `ssh://git@github.com/owner/repo`; an origin that is a local path or on another forge gives no page; an unknown display gives the text; `plain()` returns every text unchanged. Nothing uses `Names` yet.
- [X] T006 [P] Flags on existing verbs, tests first, in `crates/debaser/src/cli/args.rs` and `crates/debaser/src/cli/usage.rs` (research R9, R10, R14; data-model.md "Options and questions": `Opt::AcceptFixes`, `Options.accept_fixes` "`--accept-fixes` on `build`, `rebase`, `push`", `Options.verbose` on `status` "`status` accepts `Verbose`"): add `Opt::AcceptFixes` (`--accept-fixes`) and `Options.accept_fixes`, accepted by `build` and `rebase` (the `push` verb comes in T016); `status` accepts `Verbose`; the usage text gains the whole lines of contracts/cli.md "Help" for `build --accept-fixes` (after the `build --publish` lines), `rebase --accept-fixes` (after the `rebase --skip-branch` lines), `status --verbose` (after the `status` lines) and `At the end, the live view says what needs you; --verbose prints the details.` (after the live-view paragraph), 0.1.2's lines unchanged; append the new lines to `ADDED_USAGE_LINES` in `crates/debaser/tests/support/mask.rs` (array size; the indexes used at `mask.rs:571-576` stay valid). Change the tests at `cli/usage.rs:79-108`, `cli/main.rs:342-349` and :389, and `cli/args.rs:402` (`status --verbose` is no longer a usage error). The flags are parsed and not used yet (T026, T032). Run the fast check.

**Checkpoint**: fast check passes; no behavior changed except the accepted flags and the usage lines.

---

## Phase 3: User Story 1 - The end of a build says what needs me, briefly (Priority: P1, MVP)

**Goal**: FR-001, FR-003 to FR-008: the card ends in the short ending; plain output, `--json`'s stderr, `--verbose` and `report.md` carry the tidied details.

**Independent Test**: a build with the live view in a world whose fork refuses every push, with one own branch an older copy of origin's: the card ends with one `✗` item for the refused pushes (the reason and `debaser push`), one done line counting the move, and the details line; the same run without a terminal prints the details. (The fixes item of the spec's test arrives with US3.)

### The ending model

- [X] T007 [P] [US1] Write failing unit tests for `crates/debaser/src/run/ending.rs` (create the file with the Interfaces types and `todo!()` bodies; register `pub mod ending;` in `crates/debaser/src/run/mod.rs`) on `RunState` values built in the test (data-model.md "Ending": `Ending` "carried by `Outcome.ending` and `RunEvent::End.ending`, which replace `brief`", `Need.text` "may hold links and colors written by `Names`", `Severity` "`Failure` (`✗`, red), `Look` (`!`, amber)", "the header takes the most severe", `NeedLine` "drawn on one line, never wrapped by debaser"): every item of contracts/cli.md "Needs-you items" in its order with its text and command lines; a refused own push and a failed build push (`RunState.branch_push`) with the same reason form one item `<n> pushes to origin failed: <reason>` with `debaser push`, a single one `the push of <b> to origin failed: <reason>` with `debaser push <b>`; different reasons give one item each; the pushed id (`RebaseResult.to`) in an own push's reason reads as the branch name before grouping, a group's branch names read `<branch>`, only whole names are replaced (a branch `e` leaves `rejected` alone); `<b> was not rebased: <reason>` grouped the same way; the after-build item; the publish items with `debaser publish --adopt` and `debaser publish`; the fixes item for results whose `review` is not accepted and whose `push` is not `Pushed` (data-model.md `PushOutcome` `held`), with one `<b>: git show <id>` line per fix and `accept and push: debaser push <b>...` (the only item with more than one command, FR-013); the divergence count from spec 011's `Diverged` entries, worded by `RunKind`; `<n> rebased branch waits for a push` with `debaser push` for due results with `push == None` that are not in the fixes item; in a rebase run only, left-alone reasons grouped, a trailing `` ; `rebase --in-worktree` rebases it there`` moved out of the reason into the command `debaser rebase --in-worktree`; `add_warnings` adds one `!` item per warning without its `warning: ` prefix, before `<n> note(s) and warning(s) in the details`, which counts the events `rebase-note`, `skipped-merged`, `closed-warning`, `warning` (not a divergence's) and `note` no other item covers; `the run failed: <reason>` only when the exit is not 0 and no other failure item explains it. Done lines of contracts/cli.md "Done-for-you lines" in order, each only with a count above zero (moves, held older copies worded by `RunKind`, checks passed on retry, branches pushed including the build branch, `pushed with accepted agent fixes: <b> (<ids>)`, the publication's line). No item text, line or done line holds a log path, `undo`, or a 40-character hex id (one left in a reason is cut to 7 characters) (FR-007). Singular and plural follow the count. The corgi situation of contracts/cli.md "Example" (nine rebased, two held with one fix each, seven own branches and the build branch refused with one reason, eight moves) gives the example's items and lines, ten lines in all with the two section headers and the details line (SC-001).
- [X] T008 [US1] Implement `crates/debaser/src/run/ending.rs` until T007 passes: `of_run` reads `run.rebased` (`outcome`, `reason`, `push`, `review`, `flaky`), `run.branch_push`, `run.publication`, `run.events`, spec 011's entries through `own_block::entries_of_run`, and `Extra`; short ids through one `git::short_ids` call for every id it shows; names through `Names`; the grouping key is the `push::refusal_line` reason with the pushed id read as the branch and whole branch names replaced by `<branch>`; it prints nothing (boundary lint) (depends on T002, T004, T005, T007).

### The details

- [X] T009 [P] [US1] Own pushes and rebases in the details, tests first in `crates/debaser/src/rebase/push.rs` and `crates/debaser/src/run/rebase_phase.rs` (research R5, contracts/cli.md "The details"): `push`, `lines` and `line_of` take `&Names` (callers pass `Names::new(NameMode::Plain, ...)` until T029); a refusal prints `  push of <b> refused: <reason> (<log>)` then `  retry: debaser push <b>` (was `retry: git push ...`); `offer_push` after a no or without a terminal, and `ended_lines`, print `  push: debaser push <b>` per branch (was the raw `git push` command); `push::lines` drops the `move_line` lines (`push.rs:162-164`), since the own-branch block states each move once; a rebase line with fixes reads `; the agent fixed its checks in <ids>, held for your review` when `review` is missing or not accepted and `; the agent fixed its checks in <ids> (accepted)` when accepted (was `the harness fixed`); a failed rebase keeps `; the harness's tries: <ids>`; `; pushed` and `; push refused` stay. `push_command` stays for `status --json` and the push log's first line. Unit tests for each line; a command line holds the command alone.
- [X] T010 [US1] The build branch's push and the build's details, tests first in `crates/debaser/src/rebase/push.rs` and `crates/debaser/src/run/finish.rs` (research R5, R6): `push_build(repo, branch, log)` runs today's `git push --force-with-lease origin <b>:<b>` and returns a `BranchPush` (data-model.md `BranchPush.reason` through `refusal_line`, `BranchPush.log` "absolute path of `<report>/push.log`, when not pushed"), writing git's whole output to the log only on failure; `finish` stores it in `run.branch_push` and prints `pushed <b> to origin` or `push of <b> to origin failed: <reason> (<log>)` then `  retry: debaser push <b>` (was `push to origin failed: <git's whole output>`), keeping the reason "the push of <b> to origin failed" for the report; `refs/debaser/unpushed_build` (data-model.md "Refs" `refs/debaser/unpushed_build`: "deleted by a successful push and by every finished build that did not fail to push") is set to the pushed tip when the push failed and deleted otherwise, also by a build without `--push`; `summary` takes `&Names` and no longer prints `planned_moves` (the own-branch block states each move once). Unit tests with `crate::git::git::tests::Repo` and a bare origin with a refusing `pre-receive` hook: the log holds git's output, the ref is set after a failed push and gone after a later successful or push-less build (depends on T002, T003, T004, T009).
- [X] T011 [US1] `report.md`, tests first in `crates/debaser/src/report/report.rs` (research R5, contracts/cli.md "`report.md`"): a section `## Pushes` after "Rebased branches", only when something was pushed, refused, held or left waiting (not through `section(..., "none")`, so every other report keeps its text, SC-005), with `- pushed <b> to origin`, ``- push of <b> refused: <reason> (log: <basename>); retry: `debaser push <b>` ``, ``- <b> waits for a push: `debaser push <b>` ``, `- <b> is held for review of its agent fixes (see "Agent fixes to review")` (for `PushOutcome::Held`), and the build branch's line from `run.branch_push`; the move items leave `notes_items` (:420) and "Rebased branches" (`rebased_items`, :383), since the "Own branches" section states them once; the rebase item names fixes as the details do (T009) and keeps `; push refused`; `write_report` takes `&Names` (`Plain` until T030). Unit tests: each line; a report without pushes has no section and keeps its bytes (depends on T009, T010).

### The card

- [X] T012 [P] [US1] Write failing tests for the card's ending in `crates/debaser/src/live/render.rs` (research R2, contracts/cli.md "The short ending"; the fixtures set the field `ending` that T013 adds): after the head line, bar, stage timings, `branches` and `patches` counts and token line (unchanged), ` ✗ needs you` bold in `RED` when an item is a failure and ` ! needs you` bold in `AMBER` otherwise; markers `✗` (`RED`) and `!` (`AMBER`) at column 3, item text at column 5 through `wrap`; each `NeedLine` (`<label>: <command>`, or the command alone) at column 7 as one unwrapped line through `cleaned`, as commands are drawn at `:1640-1641`; ` ✓ done for you` with `✓` in `GREEN` and the text dim, done lines dim at column 3; the last line ` details   <report>  · <n> handoffs  · or run with --verbose` (label dim, path linked with `file_url`, `· <n> handoffs` only with handoffs) in place of the ` report ` row; with an ending, no list of branches that need a look (:1560-1595) and no `↻ retried ... may be flaky` lines (:1596-1630), while harness and upstream `↻` lines stay; without an ending (`--verbose`, a stop, an error) the card is today's and draws `End.lines`, except that a line starting with `  push: ` or `  retry: ` is drawn as one unwrapped line through `cleaned`, as the indent-8 commands are (FR-008; a 60-column card with a 50-character branch name keeps `retry: debaser push <b>` on one line). At 60, 100 and 160 columns every command line appears whole; T007's corgi fixture draws in ten lines after the counts.
- [X] T013 [US1] The ending travels to the card (data-model.md "Live view" `RunEvent::End.brief`: "replaced by `ending: Option<Ending>`"): `Outcome.ending` in `crates/debaser/src/cli/outcome.rs`, `RunEvent::End.ending` in `crates/debaser/src/live/events.rs` (`end_from_outcome` copies it), `Ended.ending` in `crates/debaser/src/live/state.rs` (the card's copy of the end, `LiveState.ended`, copied where `Ended.brief` is today, `state.rs:532-546`), the literals in `crates/debaser/src/live/task_view.rs:318` and `crates/debaser/src/live/view.rs:775`, each beside `brief` for now (T014 removes `brief`); implement T012 in `crates/debaser/src/live/render.rs` (an ending wins over a brief; the unwrapped `push:` and `retry:` lines); in `crates/debaser/src/cli/commands/mod.rs`, `warned()` keeps prepending the warnings to `lines` and calls `Ending::add_warnings`, and `end_view` drops the ending from the `End` event when `opts.verbose` (research R1: `--verbose` belongs to the invocation and is never stored in `run.json`), so the card draws the details. Unit tests in `events.rs` (:313-363) and `cli/commands/mod.rs` (depends on T008, T012).
- [X] T014 [US1] The runs build their ending, tests first in `crates/debaser/src/run/finish.rs` and `crates/debaser/src/run/rebase_phase.rs`: `finish` and `rebase_loop` set `Outcome.ending` with `ending::of_run(ctx, run, RunKind::Build | RunKind::Rebase, &Extra { failed, after_build_failed, report, handoffs }, &names)` right after `write_report` (`failed` from the `reason` list); remove `Outcome.brief`, `RunEvent::End.brief`, `Ended.brief`, `push::attention`, `finish::attention` and `planned_moves` with their tests (what they listed is an item or done line now; move their assertions to `ending.rs` or to the ending); `continue` ends through these two functions and gets the same ending; the details (`Outcome.lines`) still end with the own-branch block and `report:`. Unit tests: a finished build's outcome carries the ending its run state gives; a rebase run's ending uses the rebase wording (depends on T008, T010, T011, T013).
- [X] T015 [US1] Integration tests: add `refuse_pushes(bare: &Path, text: &str)` to `crates/debaser/tests/integration/common.rs` (a `pre-receive` hook that prints `text` and exits 1, as `protect` in `publish.rs` does), then in `crates/debaser/tests/integration/live.rs` and `crates/debaser/tests/integration/build.rs`, a world with own branches behind upstream, one of them an older copy of origin's (`other_machine_rebases`), and `refuse_pushes(&fork(&w), ...)`: `build --rebase all --push` with `With::live()` ends with ` ✗ needs you`, one item `<n> pushes to origin failed: ...` counting every own branch and the build branch, the line `debaser push`, ` ✓ done for you` with `1 older copy moved to origin's copy`, the details line, and after the counts no log path, no `undo` and no 40-character id; exit 1; the same run plain prints one `push of <b> refused: ... (<log>)` and `retry: debaser push <b>` per own branch, `push of <build> to origin failed: ... (<log>)` and `retry: debaser push <build>`, the own-branch block with the move, no `took origin's copy of` line, each fact once; `With::live()` with `--verbose` draws the details after the counts instead of the ending, and so does `continue --verbose` of a stopped run started without it; `report.md` has `## Pushes`; in `crates/debaser/tests/integration/rebase.rs`, `rebase --push` on the live view with a branch left alone gives its `!` item. Change the assertions of carried tests whose text changes on purpose (`retry: git push`, `push: git push`, `took origin's copy of` in summaries, `push to origin failed:`, brief texts) in `build.rs`, `rebase.rs`, `live.rs` and `origin_copy.rs`, keeping their names. Run the module checks `build::`, `rebase::`, `live::`, `origin_copy::` (depends on T014).

**Checkpoint**: US1 works for runs without agent fixes; run the module checks `build::`, `rebase::`, `live::`, `origin_copy::` and the boundary checks.

---

## Phase 4: User Story 2 - One command pushes what is waiting (Priority: P1)

**Goal**: FR-009 to FR-011: `debaser push [<branch>...]` pushes the waiting own branches and the build branch.

**Independent Test**: three rebased own branches whose pushes were refused and a build branch whose push failed; `debaser push` pushes all four, and `status` shows no branch waiting.

- [X] T016 [US2] The `push` verb, tests first: in `crates/debaser/src/cli/args.rs` (data-model.md "Options and questions" `Verb "push"`: "`accepts: [AcceptFixes]`, `positionals: usize::MAX`, `locks: true`"; the read loop stops at the first option or the end), dispatched as `"push"` in `crates/debaser/src/cli/commands/mod.rs` to the new `crates/debaser/src/cli/commands/push.rs` (`pub mod push;`; `Command::of` gives it no live view; `run` is `todo!()` until T017); the usage block `push [--accept-fixes] [<branch>...]` of contracts/cli.md "Help" after the `publish` lines in `crates/debaser/src/cli/usage.rs`, appended to `ADDED_USAGE_LINES` in `crates/debaser/tests/support/mask.rs`. Unit tests in `args.rs` and `usage.rs`: `push`, `push a b` and `push --accept-fixes a` parse; `push --json` and `push --fetch` are usage errors (contracts/json.md "`debaser push`").
- [X] T017 [US2] `debaser push` in `crates/debaser/src/cli/commands/push.rs`, tests first (research R6, R9, contracts/cli.md "`debaser push`"): `refuse_while_running` (exit 1, FR-009a); `debaser: there is no origin remote to push to` without origin; `select` with `RebaseMode::All` and `SelectOpts::default()` (no fetch) after `ask_gh_ahead` (make it `pub(crate)` in `crates/debaser/src/cli/commands/status.rs`), as `status` does, with the upstream tip read from `refs/remotes/<upstream remote>/<branch>` in the snapshot as `status` reads it (no such ref: no own branch waits, only the build branch is looked at); what waits: `push::waiting(&selection)` (new in `crates/debaser/src/rebase/push.rs`, Interfaces: pending results plus pending targets turned into results with `to = from`), then the build branch when `push::build_waiting` (new in `crates/debaser/src/rebase/push.rs`) gives its tip, deleting the ref when the branch moved or is already on origin; each name must be an own branch of the patch list (one `select` saw, or a pinned branch patch, which never waits) or the list's branch, else the contract's error (one or several names) before any push, exit 1; a named branch that does not wait gives `  <b>: nothing to push`; nothing waiting: `debaser: nothing waits for a push`, exit 0 (FR-011); own branches go through `rebase::push::push` (same lease, same ref clean-up) with `published_own_branch(&ctx.repo, list)` as `offer_push` passes it, so the published branch is never pushed (spec 009), the build branch through `push::push_build`, its ref deleted on success; the report directory `reports/push-<stamp>/` (`new_report_dir(ctx, "push-")`, which creates it) is removed again when no push was refused, so it stays only with a refusal's logs, own logs under its `rebase/`, the build branch's in `push.log`; `report::prune` (`crates/debaser/src/report/report.rs:929`) keeps the newest `push-` directories as it does `rollback-`; headlines and lines per the contract; exit 0 when everything named or waiting was pushed, 1 on a refusal (FR-010). Unit tests: headline wording, the unknown-name messages, order, `build_waiting` for each of its three conditions, `waiting` with a pending result and a pending target (both in patch-list order, the target with `to = from`), a pinned own branch named on the command gives `<b>: nothing to push`, the published own branch is reported as today and not pushed (depends on T010, T016).
- [X] T018 [US2] Integration tests in `crates/debaser/tests/integration/push.rs` (new; `mod push;` in `crates/debaser/tests/integration/main.rs`): `build --rebase all --push` against `refuse_pushes` (T015) leaves the own branches and the build branch waiting; with the hook removed, `debaser push` pushes all of them (`ls_remote` of the fork shows each rebased tip and the build tip), `status` shows no branch waiting, `refs/debaser/unpushed_build` is gone; `debaser push <b>` pushes only `<b>`; nothing waiting: the headline, exit 0, no ref or branch changed; a named branch that does not wait; an unknown name, alone and next to a good one, exits 1 and pushes nothing; a stopped run (a conflict) makes it exit 1 with today's message; with the hook back, a refusal prints the reason, the log under `reports/push-<stamp>/rebase/` and `retry: debaser push <b>`, keeps the branch waiting, exit 1; a build branch that moved after its failed push, or was pushed by hand, is not pushed; SC-002: every `push:` and `retry:` command that plain `build --push` and `rebase` print (T009, T010) runs from the clone without a usage error and pushes its branch. Run the module checks `push::` and `status::` (depends on T015, T017).

**Checkpoint**: US1 and US2 work together; the commands of the ending and the details run.

---

## Phase 5: User Story 3 - An agent's fix waits for my review (Priority: P2)

**Goal**: FR-012 to FR-016: branches with unaccepted agent fixes are never pushed; the record survives runs; accepting and rejecting work.

**Independent Test**: the stand-in harness fixes a check on one rebased own branch; `build --push` pushes the other branches but not that one, and the ending lists it with `git show <id>`; `debaser push <branch>` then pushes it.

- [X] T019 [P] [US3] The fix record, tests first, in `crates/debaser/src/rebase/fixes.rs` (new; `pub mod fixes;` in `crates/debaser/src/rebase/mod.rs`; research R7, data-model.md "Fix record `fixes.json`"): `Record`, `BranchFixes` and `Fix` with the fields of data-model.md (`version` "`1`; another version is "unreadable"", `branches` "one entry per own branch with agent fixes not pushed yet", entry `base` "the commit before the first fix", `fixes[].commit` "full id", `fixes[].subject` "the commit's subject, to find the commit again after a rebase", `fixes[].authored` "author time (seconds), kept by a rebase", `accepted` "the branch's fixes are accepted"); `load(dir)` (no file: an empty record; bad JSON or another version: `Err`, "Never treated as empty"), `unreadable(dir, error)` (contracts/cli.md's message), `save(dir, record)` through `write_json_atomic` (an empty record removes the file); `carry(repo, entry, upstream, to)`: one `git log --format=%H%x1f%P%x1f%at%x1f%s <upstream>..<to>`, recorded fixes matched one to one, oldest first, to commits with the same subject and author time, unmatched ones dropped (data-model.md "Rules"); `attach(repo, record, snap, results)`: for each pending result with an entry, one `git rev-list <base>..<tip>`, the recorded fixes among it (none: no `review`), `Review { fixes, accepted, base, newest, worktree }` (data-model.md `Review.newest` "every commit after `base` is a fix", `Review.worktree` from `snap.checked_out_in(branch)`); no entry, no git process; `accept(record, result)` sets `accepted` in both; `forget(record, branch)`. Unit tests with `crate::git::git::tests::Repo`: round trip; bad JSON and `"version": 2` are unreadable; carry after a rebase past changed context; two fixes with the same subject and author time carried in order; a fix git dropped in the rebase is dropped; `attach` after `git branch -f <b> <base>` and after a `rebase -i` that drops the fix finds none; a user commit after the fix gives `newest: false`; `attach` with an empty record on a repository path that does not exist leaves the results unchanged and does not fail (no git process, plan "Performance Goals").
- [X] T020 [P] [US3] The fix block, tests first, in `crates/debaser/src/rebase/fix_block.rs` (new; `pub mod fix_block;` in `crates/debaser/src/rebase/mod.rs`; research R5, R7, contracts/cli.md "The details"): `entries_of_run(run)` (results whose `review` is not accepted and whose `push` is not `Pushed`, patch-list order); `lines(entries, kind, style, short, names)`: heading `agent fixes to review:`, per branch `<b>: not pushed until you accept the agent's fixes`, `look at them:` with one `git show <id>` per fix, `accept them and push:` with `debaser push <b>`, and the reject command of FR-015: with `Review.newest` (data-model.md `Review.newest`: "the reject is `reset --keep` / `branch -f`, else `rebase -i`") the label `reject them and keep the rebase:` and `git -C <w> reset --keep <base>` with a worktree (path through `own_block::shown_path`) or `git branch -f <b> <base>` without; otherwise the label `reject them and keep the rebase: later commits on the branch are yours, so delete only the line(s) of <ids> in the editor:` with `git -C <w> rebase -i <base>`, or with ` (this checks <b> out here first)` and `git rebase -i <base> <b>` without a worktree; indentation 2/4/6/8 for `Build` and `Rebase`, 0/2/4/6 for `Status`; a command line holds the command alone, shell-quoted with `push::word`; `markdown(entries, short, names)` with absolute paths and fenced commands as `own_block::markdown` writes them; `commits_of`. Unit tests: every form, a worktree path with a space, `line` and `lines`, no entry gives no line.
- [X] T021 [US3] Fixes follow a rebase, tests first in `crates/debaser/src/rebase/rebase.rs` and `crates/debaser/src/rebase/push.rs` (research R7): in `finish`, for a `Rebased` result and before the ref updates (`rebase.rs:852-877`): the record is loaded (unreadable: the run stops with `fixes::unreadable`); a target with `pending == Some(true)` and an entry gets its recorded fixes carried (`fixes::carry`), followed by this run's (`RebaseResult.fixes`, their subject and author time read in the same `git log`); `accepted` stays true only when it was and no fix was added; `RebaseResult.review` is set (data-model.md `RebaseResult.review`, `Review.*`); `refs/debaser/rebased/<b>` points at the commit before the first fix (data-model.md "Refs" `refs/debaser/rebased/<b>`: "the commit before the first fix when the branch has fixes, else the rebased tip as before"; its first parent from `%P`); the new entry is computed before the ref updates, but the record is saved only after `update_refs` succeeded (`moved`), with the branch's entry, or without it when there is no fix; when the update fails (`the branch moved while it was rebased`) the record and the refs stay as they were, so the branch's fixes keep matching its record; a target that was not pending replaces any entry. `push()` takes debaser's directory and, after a successful push, drops the branch's entry with its refs; it never pushes a result whose `review` is present and not accepted (it sets `PushOutcome::Held` and adds no line), one guard for SC-003 behind every caller's own filtering. Tests: a rebase whose harness fixed a check records one fix and `rebased/<b>` is its parent; a re-rebase of a pending branch with an unaccepted fix carries it (new id, same subject), still unaccepted; an accepted entry rebased again with a new fix is no longer accepted; a re-rebase whose ref update fails leaves `fixes.json` and `rebased/<b>` unchanged; a pushed branch leaves no entry; `push()` given a result with an unaccepted `review` leaves it unpushed with `Held` (depends on T019).
- [X] T022 [US3] Holding back in runs, tests first in `crates/debaser/src/run/rebase_phase.rs` (research R7, R8): `before_build` and `rebase_command` load the record (unreadable: the contract's error, the run does not start) and run `fixes::attach` after `select` on the pending results; `offer_push` holds a due branch whose `review` is not accepted (T026 adds `run.accept_fixes`): `push = Some(PushOutcome::Held)`, the progress line `holding back <b>: the agent fixed its checks in <ids>; review them first (git show <id>)` before the question (replaces `review <b> before pushing: ...`), left out of `Question::ForcePush` and of the push; no due branch left: no question and no push stage; `Pushed.held` names them; `Pushed.refused` alone decides exit 1, so a run whose only unpushed branches were held exits 0 (FR-022). Unit tests for the line, the question's branches and `Pushed`; a run without agent fixes and without a record file leaves no `fixes.json` behind (depends on T019, T021).
- [X] T023 [US3] Agent fixes in the details, `report.md` and `result.json`, tests first: `finish::summary` in `crates/debaser/src/run/finish.rs` and `rebase_run_lines` in `crates/debaser/src/run/rebase_phase.rs` print `fix_block::lines(..., RunKind::Build | RunKind::Rebase, &PathStyle::Relative(ctx.cwd.clone()), &short_ids(...), &names)` before the own-branch block; `rollback_rebase` (a `rebase` run ended before its push offer) does the same through `ended_lines`, whose `push: debaser push <b>` lines leave out the branches the block names (their `review` is not accepted), since naming such a branch accepts its fixes; `crates/debaser/src/report/report.rs` writes `## Agent fixes to review` (`fix_block::markdown`) before "Own branches", only with held branches, and gives each own patch's `result.json` entry `fixes` and `fixesAccepted` after `rebase` and `replacedLocal` when its result has `review` (contracts/json.md "`result.json`"; also `build --json` and `rebase --json`); the ending's fixes item (T008) reads the same results. Unit tests in each file; `ended_lines` with a branch whose fixes are not accepted gives the block and no `push:` line for it; a run without fixes keeps its lines, report and JSON (depends on T011, T014, T020, T022).
- [X] T024 [US3] Fixes in `debaser push`, tests first in `crates/debaser/src/cli/commands/push.rs` and `crates/debaser/src/ask/mod.rs` (research R9, FR-014, FR-016): the record is loaded (unreadable: the contract's error, exit 1, nothing pushed) and `fixes::attach` runs on `push::waiting`'s list, after the pending targets are turned into results (attaching to `select`'s results alone would miss a pending branch behind upstream again and push its fixes unreviewed, SC-003); a named branch's fixes are accepted, and the record is saved before the push, so a refused push leaves them accepted; an unnamed branch with unaccepted fixes: on a terminal (`ctx.asker.terminal()`), `Question::AcceptFixes { branch, shown }` (data-model.md "Options and questions" `Question::AcceptFixes`: "`shown` are the fix lines above it; prompted like `ForcePush`; `NoTerminalAsker` answers `No` (never reached: the command checks `terminal()` first)") with the contract's text (`<b> has fixes the agent made after its rebase:`, one `  <id> <subject>` line per fix, `Accept them and push <b>? [y/N] `), where yes accepts and pushes and no holds; without a terminal no question and the held note of contracts/cli.md (`  not pushed <b>: the agent's fixes wait for your review`, `    git show <id>`, `    accept them and push: debaser push <b>`); a pushed branch with fixes prints `  pushed <b> to origin with the agent's fixes (<ids>)`; a held branch does not make the exit 1 and the headline reads `pushed <k> of <n> branches waiting for a push`. Prompt the question where `ForcePush` is prompted under `crates/debaser/src/ask/`. Unit tests: the question's text, the held note, the headline (depends on T017, T019).
- [X] T025 [US3] Integration tests in `crates/debaser/tests/integration/push.rs`, `crates/debaser/tests/integration/build.rs` and `crates/debaser/tests/integration/rebase.rs`, with `stub_harness` fixing a check on one rebased own branch as `the_harness_adapts_a_rebased_branch_whose_checks_fail_as_a_fix_commit_to_review_before_pushing` does: `build --rebase all --push` pushes the other own branches and not that one (its fork tip unchanged, SC-003), prints `holding back <b>: ...`, exits 0 when nothing was refused; on the live view the `!` item with `<b>: git show <id>` and `accept and push: debaser push <b>`; plain, the `agent fixes to review:` block, `report.md`'s section and `result.json` `fixes` with `fixesAccepted: false`; `debaser push` without a terminal skips it with the note and pushes the rest; `With::answers(&["n"])` leaves it, then `With::answers(&["y"])` pushes it `with the agent's fixes (<id>)` and its entry leaves `fixes.json`; `debaser push <b>` pushes it without a question; the printed reject (`git branch -f` or `git -C <w> reset --keep`, run from the clone) leaves it waiting without fixes in `status`, and `debaser push` then pushes it at the base; with a user commit after the fix, the printed `git rebase -i` run with `GIT_SEQUENCE_EDITOR` deleting the fix's line keeps the user's commit and the branch still waits; upstream moves and `debaser rebase` rebases the held branch again: still held, a new id with the same subject in `fixes.json` and in the `git show` line; upstream moves and only the upstream ref is fetched (`git fetch upstream`), so the held branch is a pending target of `select`: plain `debaser push` without a terminal still skips it with the note and `status` still names its fixes (SC-003); an accepted branch whose push is refused stays accepted and the next plain `debaser push` without a terminal pushes it; an unreadable `fixes.json` stops `build` and `debaser push` with the contract's message and leaves the file as it was. Change `the_harness_adapts_a_rebased_branch_whose_checks_fail_as_a_fix_commit_to_review_before_pushing` (`rebase.rs:266`) for the new line and the held branch, keeping its name. Run the module checks `push::`, `rebase::`, `build::` (depends on T018, T021 to T024).

**Checkpoint**: SC-003 holds in every run and `debaser push`; run the module checks `push::`, `rebase::`, `build::`, `live::`.

---

## Phase 6: User Story 4 - Accepting fixes without being asked (Priority: P3)

**Goal**: FR-017: `--accept-fixes` on `build`, `rebase` and `push`.

**Independent Test**: the world of US3 with `build --push --accept-fixes`: every branch is pushed, and the ending's "done for you" lists the branch with its fix commit.

- [X] T026 [US4] `--accept-fixes`, tests first: `BuildOptions.accept_fixes` in `crates/debaser/src/run/build.rs` sets `RunState.accept_fixes` (data-model.md `RunState.accept_fixes`: "the run was started with `--accept-fixes` (FR-017); `continue` keeps it, as it keeps `push`"), passed from `crates/debaser/src/cli/commands/build.rs`, and from `crates/debaser/src/cli/commands/rebase.rs` through `rebase_command`; in `offer_push` (`crates/debaser/src/run/rebase_phase.rs`), with `run.accept_fixes` a branch with fixes is not held: after a yes or with `--push`, the fixes of every branch about to be pushed are accepted first (`fixes::accept`, record saved), and `pushing <b> with the agent's fixes in <ids> (--accept-fixes)` is printed only when the push happens; after a no nothing is accepted; in `crates/debaser/src/cli/commands/push.rs`, `--accept-fixes` accepts every unnamed branch's fixes without asking. Unit tests in `rebase_phase.rs` and `push.rs` (depends on T006, T022, T024).
- [X] T027 [US4] Integration tests in `crates/debaser/tests/integration/build.rs`, `crates/debaser/tests/integration/rebase.rs` and `crates/debaser/tests/integration/push.rs`, in T025's world: `build --rebase all --push --accept-fixes` pushes every branch, prints the progress line, writes `fixesAccepted: true`, and on the live view the done line `pushed with accepted agent fixes: <b> (<id>)`; `rebase --push --accept-fixes` the same; a stopped `build --rebase all --push --accept-fixes` (a conflict) resumed with a plain `continue` keeps the flag; `build --accept-fixes` without `--push` and without a terminal pushes nothing and leaves the fixes unaccepted; `debaser push --accept-fixes` without a terminal pushes the held branch. Run the module checks `build::`, `rebase::`, `push::` (depends on T025, T026).

**Checkpoint**: run the module checks `build::`, `rebase::`, `push::`.

---

## Phase 7: User Story 5 - Every PR and remote branch is clickable and colored (Priority: P3)

**Goal**: FR-018 to FR-020: links and kind colors on a terminal, Markdown links in `report.md`, no escape code anywhere else.

**Independent Test**: `status`, `list` and a build with standard output a terminal carry a link and the kind color on every PR and branch name with a known page; the same runs without a terminal carry no escape code.

- [X] T028 [P] [US5] The card's styles and the live rows, tests first in `crates/debaser/src/live/render.rs`, `crates/debaser/src/live/events.rs`, `crates/debaser/src/live/state.rs` and `crates/debaser/src/run/live.rs` (research R11): `styled(line)` turns `term::paint`'s SGR codes and `term::link`'s OSC 8 into segment tones and URLs and drops every other escape; the ending's texts and lines and the details lines of a `--verbose` card go through it, while progress lines and child output stay `cleaned`; `RunEvent::Begin.tones` (data-model.md "Live view" `RunEvent::Begin.tones`: "patch displays by kind (cyan PR, blue own branch, magenta fork branch)"), `RunEvent::Stage.tones` ("own branch ids of the rebase stage that are not patch displays", beside `links`), `LiveState.tones` ("merged from the events like `links`"); item ids drawn with their tone and link; `fork_path` in `run/live.rs` (:101) replaced by `Names::origin`. Unit tests: `styled` with paint, with a link, with both, and with a foreign escape; a row's id in its tone; a `--verbose` card keeps a name's link and measures only the visible width.
- [X] T029 [US5] Names on the terminal, tests first: a run's `Names` are `NameMode::Terminal` when the live view draws its output (colors on, no `--json`), else `Plain`; `status`'s and `list`'s are `Terminal` when colors are on; pass them in `crates/debaser/src/run/finish.rs`, `crates/debaser/src/run/rebase_phase.rs` (`offer_push`'s push lines, `rebase_run_lines`, `ended_lines`), `crates/debaser/src/rebase/push.rs`, `crates/debaser/src/rebase/own_block.rs` (`lines` gains `names`, names the branch and links origin's commits `Replaced.origin`, `Held.origin` and `Divergence.origin`), `crates/debaser/src/rebase/fix_block.rs`, `crates/debaser/src/run/ending.rs` and `crates/debaser/src/cli/commands/push.rs` (a pushed tip and pushed fixes link as commits on origin); in `crates/debaser/src/views/status.rs`, `Row.tone` (data-model.md "Status" `Row.tone`: "the PATCH cell's kind color") from `kind_tone`, and the hints and the Conflicts section through `Names`; `crates/debaser/src/views/list.rs` keeps its links and colors through `Names`. Unit tests: `own_block` and `fix_block` lines in `Terminal` mode carry the link and the blue; in `Plain` mode they are byte for byte today's; status rows carry their tone (depends on T005, T014, T020, T024).
- [X] T030 [US5] Markdown links in `report.md`, tests first in `crates/debaser/src/report/report.rs`: `write_report` uses `Names` in `NameMode::Markdown` for PRs, own branches, the build branch and commits known to be on origin (FR-019), `own_block::markdown` and `fix_block::markdown` included (they take `&Names`); fenced command lines stay plain. Unit tests: a PR item reads `[#12](https://github.com/acme/widget/pull/12)`; a name without a page stays plain (depends on T029).
- [X] T031 [US5] Integration tests (SC-004) in `crates/debaser/tests/integration/status.rs`, `crates/debaser/tests/integration/live.rs` and `crates/debaser/tests/integration/build.rs`: with a PR and own branches, `status`, `list` and a build on a colored pty (`With::live()`) give each PR id the OSC 8 link `https://github.com/acme/widget/pull/<n>` and cyan, and own branch names blue (no link: the test world's origin is a local path); the same commands plain, and `build --json` on a pty, carry no `\x1b` on stdout or stderr; `report.md` has `[#<n>](https://github.com/acme/widget/pull/<n>)`. Run the module checks `status::`, `live::`, `build::` (depends on T028, T029, T030).

**Checkpoint**: run the module checks `status::`, `live::`, `build::`.

---

## Phase 8: User Story 6 - `status` is short too (Priority: P3)

**Goal**: FR-002, FR-021, FR-021a.

**Independent Test**: in the world of US2, `status` in a terminal shows one hint line for the waiting branches; `status --verbose` lists each branch.

- [X] T032 [US6] `status`, short and verbose, tests first in `crates/debaser/src/views/status.rs` and `crates/debaser/src/cli/commands/status.rs` (research R10, R12, contracts/cli.md "`debaser status`", contracts/json.md "`status --json`"): `View.short` (data-model.md "Status" `View.short`: "short hints (colors on, no `--verbose`)") is `ctx.color && !o.verbose`; `View.unpushed_build` (data-model.md `View.unpushed_build`: `Option<(String, String)>`, "the build branch and its tip when it waits for a push") from `push::build_waiting`; `Own::Pending` gains `fixes`, `fixes_accepted` and `review` (data-model.md "Status" `Own::Pending`: "`fixes: Option<Vec<String>>` (serialized `fixes`, skipped when `None`), `fixes_accepted: Option<bool>` (`fixesAccepted`), and in memory `review: Option<Review>` (`#[serde(skip)]`); `command` unchanged"); the record is read without the lock and `fixes::attach` runs on `push::waiting`'s list (pending results and pending targets, so `status` and `debaser push` agree on what waits; unreadable: a warning line, no fixes shown); a pending target keeps its `behind upstream` row and JSON, and is counted in the waiting hint or named in the fixes hint like a pending result; the cell `! rebased, fixes to review` for a pending branch with unaccepted fixes (warning style); short hints: `<n> rebased branch(es) [and the build branch] wait(s) for a push: debaser push` and the variants of the contract, for pending branches without unaccepted fixes and the build branch, then `<n> rebased branch(es) have agent fixes to review before they are pushed:` with undimmed `  <b>: git show <id>` lines and `  accept and push: debaser push <b>...`, then the dim `  status --verbose shows how to reject them`; verbose or not a terminal: `<p> was rebased earlier; push it with: debaser push <b>` (not for a branch with unaccepted fixes), `the build branch <b> was not pushed by the last build; push it with: debaser push <b>`, and `fix_block::lines(..., RunKind::Status, ...)`; `status --json`: `fixes` and `fixesAccepted` on `rebaseDetail` of kind `pending`, and a top-level `unpushedBuild { branch, commit }`, last, only when the build branch waits. The other hints and spec 011's block are unchanged. Unit tests: each hint variant, the cell, both views, the JSON keys present and absent (depends on T017, T019, T020, T029).
- [X] T033 [US6] Integration tests in `crates/debaser/tests/integration/status.rs`: in T018's world after the refused `build --push`, `status` on a colored pty shows `<n> rebased branches and the build branch wait for a push: debaser push` and no raw `git push`; `status --verbose` on the pty and plain `status` show one `was rebased earlier; push it with: debaser push <b>` per branch and the build branch's line; with T025's held branch, the fixes hint in the short view and the fix block in the verbose one; `status --json` has `fixes`, `fixesAccepted: false` and `unpushedBuild` last; an unreadable `fixes.json` gives a warning, not an error. Change the carried status tests that assert `push it with: git push`, keeping their names. Run the module check `status::` (depends on T032).

**Checkpoint**: run the module check `status::`.

---

## Phase 9: Polish & Cross-Cutting Concerns

- [X] T034 Parity (research R13, FR-023, SC-005), in `crates/debaser/tests/support/scenario.rs`, `crates/debaser/tests/support/mask.rs` and `xtask/src/parity.rs`: a tag `ending` in `TAGS` (`scenario.rs:18`), `strictness` and `pins_v2`, compared like `stop-layout` for terminal files (pty and screen against `expected-v2/` only) and, against 0.1.x, through a new mask `cut_push_commands` that removes `push:` and `retry:` lines and the status hint `was rebased earlier; push it with:` on both sides and the `## Pushes` and `## Agent fixes to review` sections from `report.md`; an always-applied mask for 0.1.x comparisons that turns `[text](url)` in `report.md` into `text`; `ending` combines with a tag the scenario already has (research R13): `shape` applies `cut_push_commands` and the report cut after the other tag's mask, and the pty and screen comparison with 0.1.x is skipped, whenever the scenario has `ending`, so a `stop-layout` scenario that also gets `ending` (`live-rollback`, `rebase-continue-skip-branch`, `live-continue-rebase`, `live-long-run`, `live-plain-terminal`, `live-unicode-names`, `live-continue-step`, `live-narrow`) keeps its stop cut and gains the push cut; `recipe-format` scenarios (`live-question-trust`, `recipe-repo-0-1-x`) get no `ending` tag, only their re-recorded v2 pins; a unit test in `scenario.rs` for a scenario tagged `stop-layout` and `ending`; tag the scenarios research R13 lists and re-record their v2 pins with `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo xtask parity record --v2 --filter <name>`; bring the tag lists in `specs/006-rust-port/contracts/parity.md` (:58, :134-142) and `xtask/src/parity.rs` (:5-9, :19) up to date; add a section "## 013: a clear end of a build" with the reason and the scenario list to `specs/006-rust-port/parity-notes.md`, in the form of the 011 section (:404-409). Run the parity check: every failure before re-recording is one of R13's list, every other scenario keeps its bytes (depends on T015, T018, T025, T027, T031, T033).
- [X] T035 [P] Documentation (FR-024, research R14): `crates/debaser/src/cli/agent-help.md` gains step 5 of contracts/cli.md "Help"; the guide pages `docs/guide/content/modules/ROOT/pages/user/own-branches.adoc` (`#push`, the fix review, accepting and rejecting, the end block), `docs/guide/content/modules/ROOT/pages/recipe-author/harness-verification.adoc` (`#rebase-exception`, "Fixes stay in the build"), `docs/guide/content/modules/ROOT/pages/user/first-build.adoc` ("Run the build": the short ending and the details), `docs/guide/content/modules/ROOT/pages/user/status.adoc` (`#table`, `#hints`, the JSON keys), `docs/guide/content/modules/ROOT/pages/user/headless.adoc` (questions and flags, push without a question, `--accept-fixes`, exit codes), `docs/guide/content/modules/ROOT/pages/reference/commands.adoc` (a `push` row, `--accept-fixes`, `status --verbose`, "Terminal behavior", links), `docs/guide/content/modules/ROOT/pages/reference/files-and-codes.adoc` (`fixes.json`, the refs `unpushed_build` and the new meaning of `rebased/<b>`, `push-` report directories, the `result.json` keys, exit codes) and `docs/guide/content/modules/ROOT/pages/overview/how-it-works.adoc` ("Install and finish"); keep each page's `// Sources:` comments current; one sentence per line (AsciiDoc). Run the fast check (the agent-help test).
- [X] T036 Checkpoint: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, the boundary checks (`cargo xtask lint`, `cargo xtask inventory check`), `cargo xtask schema --check`, each with `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy`, then the full suite once: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-013 nice -n 15 rtk proxy cargo test-all`. Fix what fails.
- [X] T037 Walk through `specs/013-clear-build-ending/quickstart.md` scenarios 1 to 8 in a scratch world with the debug binary (scenario 8's github.com part read only, on the maintainer's own checkout) and note the result under each scenario.

---

## Dependencies & Execution Order

- Phase 1, then Phase 2, then the stories. T003 to T006 do not need T002 and run in parallel with it; T002 blocks T008, T010 and every story.
- **US1** (T007 to T015) needs Phase 2. Within it: T007 before T008; T009 before T010 (both in `push.rs`), T010 before T011; T012 before T013; T014 needs T008, T010, T011, T013; T015 after T014.
- **US2** (T016 to T018) needs T009 and T010 (`push()` with names, `push_build`, the ref) and, for T018, T015's `refuse_pushes` and the details commands.
- **US3** (T019 to T025) needs US1 (the ending's fixes item, the details) and US2 (`cli/commands/push.rs`). T019 and T020 are independent; T021 needs T019; T022 needs T019 and T021; T023 needs T011, T014, T020, T022; T024 needs T017 and T019; T025 after T021 to T024.
- **US4** (T026, T027) needs US3.
- **US5** (T028 to T031) needs US1, the `push.rs` command of US2 and `fix_block.rs` of US3. T028 is independent of T029 and T030.
- **US6** (T032, T033) needs `push::build_waiting` (T017), `fixes.rs` and `fix_block.rs` (T019, T020) and T029 (both edit `views/status.rs`).
- **Polish**: T034 after every integration task; T035 any time after the texts are settled (after T033); T036 after T034 and T035; T037 last.

## Parallel Example

```text
After Phase 2:
  Agent A: T007 -> T008 (run/ending.rs)
  Agent B: T009 -> T010 -> T011 (push.rs, rebase_phase.rs, finish.rs, report.rs)
  Agent C: T012 (live/render.rs tests)
  then one agent: T013 -> T014 -> T015
Phase 2: T003, T004, T005, T006 together (different files).
US3: T019 (fixes.rs) and T020 (fix_block.rs) together.
US5: T028 (live/) beside T029 (run/, rebase/, views/).
```

## Implementation Strategy

1. **MVP**: Phases 1 to 3 (US1). The corgi complaint is fixed: the card ends briefly, the details state each fact once and point to `debaser push`.
2. **Increment 2**: US2. The one command the ending and the details name exists and pushes everything waiting, the build branch included.
3. **Increment 3**: US3. Agent fixes are held back until accepted, across runs, with accept and reject commands (SC-003).
4. **Increment 4**: US4. `--accept-fixes` keeps unattended runs possible.
5. **Increment 5**: US5 and US6. Links and kind colors everywhere; `status` short by default, per-branch with `--verbose`.
6. Polish: parity tag and pins, guide and agent help, the full suite, the quickstart walk-through.
