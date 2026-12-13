---

description: "Task list for older copies in worktrees and clearer own-branch notes"
---

# Tasks: Older copies in worktrees, and notes that say what to do

**Input**: Design documents from `specs/011-older-copy-worktrees/`

**Prerequisites**: plan.md, spec.md, research.md (R1 to R9), data-model.md, contracts/cli.md, quickstart.md

**Tests**: Requested. Every user story names an independent test and acceptance scenarios, and the project works test-first. Unit tests sit beside the code (`#[cfg(test)] mod tests`); integration tests go in `crates/debaser/tests/integration/origin_copy.rs`. Write each test task before the code it covers and see it fail.

**Organization**: Tasks are grouped by user story. Paths are relative to the repository root; source lives in `crates/debaser/src/`, tests in `crates/debaser/tests/`.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: Which user story this task belongs to (US1 to US3)

## Rule for every task

Copied from plan.md "Global Constraints"; every task inherits them.

- FR-001: "Unchanged context lines and line numbers MUST NOT count; everything else in the change counts as it does since spec 008."
- FR-005: "A worktree with uncommitted changes to tracked files, or one that is rebasing or bisecting the branch, MUST NOT be touched."
- FR-008: "Without `--in-worktree`, or with rebasing off, debaser MUST NOT change any worktree's files for this feature"
- FR-012: "A live row for these cases MUST NOT contain a path, a full commit id or a command"
- FR-013: "debaser MUST NOT wrap, cut or shorten a command line in any view at any width"
- FR-013a: "each command appears once in the run's human output"
- FR-019: "The structure of `--json` output, `result.json` and `status --json`, and every exit code, MUST stay as they are."
- SC-004: "No local-only work is lost"
- SC-006: "Every parity scenario without an older copy or divergence keeps its recorded output byte for byte."

Output goes through `ctx.progress` and returned lines only (`cargo xtask lint`). Moves happen only in `take_selected`/`take_planned`, before the run's first `save` (research R2). Every text the user reads follows `contracts/cli.md` exactly; no em-dash or en-dash characters anywhere.

## Checks

Every cargo command sets its own target directory; never share it with another session. Per-task checks use the fast tier plus the targeted integration module, not the full suite.

- **Fast check**: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-011 nice -n 15 rtk proxy cargo test`
- **Module check**: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-011 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration origin_copy::`
- **Carried modules** (story checkpoints only), one command each:
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-011 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration build::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-011 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration rebase::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-011 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration status::`
  - `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-011 nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test parity`

## Review Focus

Failure modes the spec implies but does not list, each pinned by a test in the owning task:

- The worktree changes between selection and the move (HEAD moved, branch switched, tracked file edited): `take` checks again and refuses; the branch is held with `move-failed` (T020).
- An untracked file in the worktree at a path origin's commit adds: `reset --keep` refuses; git's error reaches the block (T020).
- The same diverged branch is seen by the rebase phase and the merge phase: one block entry (T008, T013).
- debaser runs from a subdirectory of the checkout: a worktree outside it gets an absolute path, never a `..` path (T006).
- The short-id call (`git log --no-walk=unsorted`) fails: full ids are used, nothing else breaks (T004).
- A stopped run from 0.2.1 (`run.json` without the new fields) continues (T002).
- A 60-column live card: label lines may wrap, command lines never (T011).
- The user's git config sets `diff.interHunkContext`: under `-U0` git would show the context lines between close hunks again; `--inter-hunk-context=0` keeps them out (T017, T018).
- The directory debaser runs from is reached through a symlink (macOS `/var` and `/private/var`), while git lists worktrees by their real path: the inside-or-outside check compares canonical paths and falls back to the absolute path when either cannot be canonicalized (T005, T006).
- A worktree git still lists is gone or unreadable, so `git::is_clean` fails: the branch is held with `MoveFailed(<error>)`, never moved (T022).
- The rebase in the worktree fails after the move: the branch and worktree stay at origin's copy and the block lists the move's undo (T023).
- A run without any of these branches: no `## Own branches` section in `report.md`, no block anywhere (T013, SC-006).

## Interfaces

Names and types that cross task boundaries; the owning task is in parentheses. A task that uses one of them uses it as written here.

```text
core/runstate.rs (T002)
  pub struct Replaced { pub local: String, pub origin: String, pub worktree: Option<String> }
  pub struct Held { pub worktree: String, pub origin: String, pub why: HeldWhy }
      // worktree empty: a free branch whose move failed (data-model.md "Held")
  pub enum HeldWhy { CheckedOut, Dirty, Rebasing, Bisecting, MoveFailed(String) }
      // serde: kebab-case ("checked-out", "dirty", "rebasing", "bisecting", {"move-failed": "<error>"})
  pub struct Divergence { local_only, more, error, worktree, pub origin: String /* serde default "" */ }
  RebaseResult.held: Option<Held>; PlannedPatch.held: Option<Held>; PlannedPatch.divergence: Option<Divergence>

plugins/sources/mod.rs (T002)
  FetchedPatch.divergence: Option<Divergence>

core/context.rs (T003)
  Context.cwd: PathBuf      // the directory debaser was run from (Io.cwd)

git/git.rs (T004)
  pub fn short_ids(cwd: &Path, shas: &[&str]) -> HashMap<String, String>
      // one `git log --no-walk=unsorted --no-show-signature --format=%H%x20%h --end-of-options <sha>...`
      // (`rev-parse --short` takes a single revision only); on failure every sha maps to itself

git/cherry.rs (T016)
  pub fn local_commits(cwd: &Path, origin: &str, local: &str) -> Result<Vec<LocalCommit>, String>  // unchanged signature

rebase/own_block.rs (T005, T006)
  pub enum RunKind { Build, Rebase, Status }
  pub enum PathStyle { Relative(PathBuf), Absolute }
  pub enum Entry {
      Moved { branch: String, patch: String, replaced: Replaced },
      Held { branch: String, patch: String, held: Held, in_worktree_hint: bool },
      Diverged { branch: String, patch: String, divergence: Divergence },
  }
  pub fn entries_of_run(run: &RunState) -> Vec<Entry>       // patch-list order, one per branch, rebase phase wins
  pub fn shown_path(path: &str, style: &PathStyle) -> String
      // `.` for cwd, relative below cwd (canonical paths compared), otherwise absolute; never `..`
  pub fn commits_of(entries: &[Entry]) -> Vec<String>       // every commit id the lines name, for short_ids
  pub fn lines(entries: &[Entry], kind: RunKind, style: &PathStyle, short: &HashMap<String, String>) -> Vec<String>
      // terminal form: heading at indent 2, branch 4, labels 6, commands 8; empty when no entry
  pub fn markdown(entries: &[Entry], kind: RunKind, short: &HashMap<String, String>) -> Vec<String>
      // report.md section body: absolute paths, commands as fenced code lines

rebase/origin_copy.rs
  pub fn undo_command(branch: &str, r: &Replaced) -> String   // `git -C <w> reset --keep <local>` with a worktree (T021)
  pub fn take(ctx: &Context, branch: &str, r: &Replaced) -> Result<(), String>   // worktree moves (T021)
```

---

## Phase 1: Setup

- [X] T001 Record the baseline: run the fast check and the module check on the unchanged branch and note any failure in this task's line before changing code (none expected). Baseline: fast check passed, module check `origin_copy::` 29 passed, no failure.

---

## Phase 2: Foundational (blocks every user story)

- [X] T002 Run state, test first, in `crates/debaser/src/core/runstate.rs` and `crates/debaser/src/plugins/sources/mod.rs`: add `Replaced.worktree: Option<String>` ("absolute path of the worktree whose files move with the branch; `None` for a branch no worktree has checked out"), `Held { worktree, origin, why }`, `HeldWhy` (kebab-case serde, `MoveFailed(String)` carries git's first error line), `Divergence.origin: String` (`#[serde(default)]`, skipped when empty; "origin's commit compared with, for the two commands"), `RebaseResult.held`, `PlannedPatch.held`, `PlannedPatch.divergence`, `FetchedPatch.divergence`, every `Option` with `#[serde(default, skip_serializing_if = "Option::is_none")]` and a `///` doc; add the new fields to every struct literal in the crate. Unit tests: a 0.2.1 `run.json` without the new keys loads; one with them round-trips; a value without them serializes byte for byte as before.
- [X] T003 [P] `Context.cwd` in `crates/debaser/src/core/context.rs`: `Context::new` sets it to `repo`, as it does `home`, so the existing test helpers that build a `Context` need no change; `crates/debaser/src/cli/main.rs` then sets it from `Io.cwd` (today only `home`, the top level, is kept; research R4). Run the fast check.
- [X] T004 [P] `short_ids(cwd, shas)` in `crates/debaser/src/git/git.rs`, test first: one `git log --no-walk=unsorted --no-show-signature --format=%H%x20%h --end-of-options <sha>...` for all ids (not `rev-parse --short`, which fails with "Needed a single revision" for more than one id), mapping each full id (`%H`) to git's unique abbreviation (`%h`, at least `core.abbrev`); an empty list runs no git; any failure maps every id to itself. Unit tests with `crate::git::git::tests::Repo`: two commits get distinct short ids that `rev-parse --verify` resolves back; the same id twice maps once; an unknown id makes the whole call fall back to full ids.

**Checkpoint**: fast check passes; no behavior changed.

---

## Phase 3: User Story 1 - Notes say what the build uses and give commands that can be pasted (Priority: P1) 🎯 MVP

**Goal**: short dim or amber rows without commands; one end block with copyable commands in plain output, the live card, `report.md` and `status` (FR-009 to FR-018).

**Independent Test**: a build with two older copies held in worktrees and one real divergence, live view at 100 columns: each row fits one line without a command, the divergence row is amber, the end block's commands each run successfully when pasted in the build's directory.

### Tests and builder

- [X] T005 [P] [US1] Write failing unit tests for `crates/debaser/src/rebase/own_block.rs` (create the file with the Interfaces types and `todo!()` bodies; register `pub mod own_block;` in `crates/debaser/src/rebase/mod.rs`): every `Entry` kind in the exact `contracts/cli.md` text for `RunKind::Build`, `Rebase` and `Status` (headline wording "the build used" / "a build uses" / "the next build uses"); `HeldWhy` labels per data-model.md ("update the worktree:", "commit or stash the changes, then update the worktree:", "finish or abort that rebase, then update the worktree:", "finish the bisect (git bisect reset), then update the worktree:", "taking origin's copy failed: <error>; then update the worktree:", and for a `Held` with an empty `worktree` (a free branch whose move failed) "taking origin's copy failed: <error>; then update the branch:" with `git branch -f <b> <o>`); the headline's reason per `HeldWhy` (data-model.md "Held", column "Headline reason"); the status label "update the worktree, or build with --in-worktree once its tracked files are committed:" when `in_worktree_hint`; branch line `<b>:` or `<b> (<p>):`; local-only lines (five, then "and N more local-only commit(s)", or "cannot list the local-only commits: <error>"); free branch commands `git branch -f`; worktree commands `git -C <w> reset --keep <o>`; the push command in spec 008's form with a short id; `shown_path` with `PathStyle::Relative(cwd)` gives `.` for `cwd`, a path below `cwd` relative, anything else absolute (never `..`), also when `cwd` is given through a symlink and the worktree by its real path (canonical paths compared; absolute when either cannot be canonicalized), and a path with a space shell-quoted in the command; short ids from the map, full ids when missing; indentation 2/4/6/8 and nothing after a command on its line; `markdown` with absolute paths and fenced commands; an empty entry list gives no lines; `entries_of_run` keeps patch-list order and one entry per branch with the rebase phase's entry winning over `PlannedPatch.divergence`, `PlannedPatch.replaced` and `PlannedPatch.held`, and takes `RebaseTarget.replaced` only from a stopped rebase run's targets from the cursor on (earlier targets have results that carry `replaced`).
- [X] T006 [US1] Implement `crates/debaser/src/rebase/own_block.rs` until T005 passes; shell-quote with `crate::rebase::push::word`; `entries_of_run` reads `RebaseResult.{replaced, held, divergence}` from `run.rebased`, `RebaseTarget.replaced` from `Phase::Rebase { targets, cursor, .. }` for `targets[cursor..]` (as `report.rs` `unfinished_moves` does today), and `PlannedPatch.{replaced, held, divergence}` (depends on T002, T005).

### Data producers

- [X] T007 [US1] Fill `Held` in the rebase phase, tests first in each file: `crates/debaser/src/rebase/select.rs` (`assess`, held older copy: `held` with `CheckedOut`/`Rebasing`/`Bisecting`, `worktree` absolute, `origin` = the lease commit; keep `stale: true` and the full `held_reason` text for `run.json`), `crates/debaser/src/rebase/origin_copy.rs` (`take_selected`: a failed move sets `held` with `MoveFailed(error)`, `worktree` from `Replaced.worktree` or empty for a free branch; `take_planned` with rebasing off sets `PlannedPatch.held` for a held older copy or a failed move and emits no note for it, the end block replaces that note (research R6); an older copy nothing looks at (skipped, pinned, published) keeps the plain `unmoved_note(&name, None)` note, which carries no command, and gets no `held`). `crates/debaser/src/run/rebase_phase.rs` `plan_own_branches` is unchanged: its note is that plain note for an older copy the rebase phase did not look at, and no `HeldWhy` fits such a copy (depends on T002).
- [X] T008 [US1] Carry the merge phase's divergence as data, tests first: `crates/debaser/src/plugins/sources/branch.rs` sets `FetchedPatch.divergence` (with `origin` = the fetched commit and `worktree`) and shortens its warning to one line, the `contracts/cli.md` text `diverged from origin/<b>; using the local copy (N local-only commit(s))` (printed as `warning: <p>: …`), without the count when the commits could not be listed, and without the block; the warning for a branch name git would read as an option (no comparison, no divergence data) stays as it is; `crates/debaser/src/run/fetch.rs` copies it to `PlannedPatch.divergence`; the rebase phase's `Divergence` gets `origin` too (`select.rs`) (depends on T002).

### Live rows and counts

- [X] T009 [P] [US1] Write failing tests in `crates/debaser/src/live/state.rs` and `crates/debaser/src/live/render.rs`: `rebase_item` gives outcome `older-copy` (detail: the short reason or none) for a result with `held`, and `diverged` (detail: the local-only count) for one with `divergence`; the fetch stage's row with rebasing off gets the same outcomes, also when replayed; `outcome()` renders the contract texts for build and rebase runs (`LiveState.rebase_run`), `older-copy` dim, `diverged` amber; at 100 columns with a 30-character branch name each such row is exactly one line; `rebase_summary` counts "older copies" and "diverged" apart from "left alone"; `BRANCH_OUTCOMES` (an array of `(label, outcome, hex)`) gains "older copies" in `GRAY`, as "current" has, and "diverged" in `AMBER`; `problems()` is true for `diverged` in a rebase run and false for `older-copy` alone; the short card's list of branches that need a look (`card`, the filter at `render.rs:1512-1519`) takes `diverged` where it takes `left-alone` in a rebase run, never `older-copy`, and shows the row's text from `outcome()` rather than the raw detail (the local-only count).
- [X] T010 [US1] Implement T009 in `crates/debaser/src/live/state.rs` and `crates/debaser/src/live/render.rs`, and emit the fetch-stage outcomes from `take_planned` and the fetch (`crates/debaser/src/rebase/origin_copy.rs`, `crates/debaser/src/run/fetch.rs`) (depends on T007, T008, T009).

### End of run, report, status

- [X] T011 [US1] End of a build, tests first: `crates/debaser/src/run/finish.rs` `summary` prints `own_block::lines(..., RunKind::Build, PathStyle::Relative(ctx.cwd), short_ids(...))` right before the `report:` line, and `attention` adds the same lines to the card's brief; remove the duplicates (FR-013a): the `; undo: …` from `planned_moves` and from `crates/debaser/src/rebase/push.rs` `lines`/`attention` (`move_line` keeps `took origin's copy of <b> (<old> to <new>)`), the divergence block lines in `push::lines` and in the warning spread, and the held reason in `push::line_of`: a result with `held` prints `<p>: skipped: the local branch is an older copy of origin/<b>` (the reason's first clause, no path, no command), while `RebaseResult.reason` keeps its full text for `run.json` (research R7); this one change covers the build summary, `rebase_loop`, `rollback_rebase` and `report.md`'s "Rebased branches" (`report.rs` `rebased_items`); `crates/debaser/src/live/render.rs` `card` prints the block's command lines (indent 8) as single unwrapped rows like `stop_card_lines`, label lines through the normal wrap. The card tells a command line by its indent of 8 spaces; no other line of a summary or brief starts with 8 spaces. Tests: unit tests in `finish.rs`, `push.rs` and `render.rs` (60, 100 and 160 columns: every command line appears whole; each command appears once; a held result's line holds no path and no command) (depends on T006, T007, T008).
- [X] T012 [US1] End of a `rebase` run, tests first in `crates/debaser/src/run/rebase_phase.rs`: `rebase_loop` prints the block (`RunKind::Rebase`) before its `report:` line and in its brief (drop the divergence loop that repeats the block); `rollback_rebase` prints the undo commands of the moves it reports through the block's `Moved` entries instead of `move_line`'s inline undo (depends on T006, T011).
- [X] T013 [US1] `report.md`, tests first in `crates/debaser/src/report/report.rs`: a section `## Own branches` with `own_block::markdown(...)` after "Warnings and notes" (build) or "Notes" (rebase run), absolute paths, left out entirely when there is no entry (not through `section(…, "none")`, so every other report keeps its text, SC-006); remove the move undo commands from `notes_items` and `unfinished_moves`, and the divergence block from the warnings; a stopped build or rebase run (report written before the stop view) gets the section too, and the stop's terminal output is unchanged (FR-014) (depends on T006, T008).
- [X] T014 [US1] `debaser status`, tests first: `crates/debaser/src/cli/commands/status.rs` `own_state` keeps `Held` in `Own::Stale` and `Divergence` in `Own::Diverged` (`#[serde(skip)]`, so `status --json` is unchanged); `crates/debaser/src/views/status.rs`: cells `older copy of origin` and `older copy, checked out` dim, `! diverged from origin` keeps its color; the hint block is `own_block::lines(..., RunKind::Status, PathStyle::Relative(cwd), ...)` with `in_worktree_hint` for a held older copy checked out in a worktree; a free older copy (`Own::Stale` without `Held`, the next build moves it) gives no entry (FR-016); the hint `Older copies of origin: the next build or rebase takes origin's copy.` stays (it explains the dim cell of a free older copy, which has no block entry), and the per-patch hint lines `<patch>: <held_reason>` go (depends on T006, T007, T008: the divergence's commands need `Divergence.origin`).
- [X] T015 [US1] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` (update the text helpers `held()`, `checked_out_there()`, `moved()`, `block()`, `way_out()` to `contracts/cli.md`, keep test names where the behavior is the same): a build with two older copies held in worktrees (one inside the build's directory, one outside) and one real divergence: plain output shows the block before `report:` with a relative and an absolute path, each command appears once, and running every printed command line from the build's directory succeeds and does what its label says (SC-003; the divergence's "keep" command before its "take" command, or each in a world of its own); the same build started from a subdirectory of the clone (`With { cwd: … }`) names a worktree outside that subdirectory by its absolute path; the live view (`With::live()`, a 100-column terminal) shows each row on one line without a path (SC-002); `report.md` has `## Own branches` with absolute paths; `status` shows the block with the `--in-worktree` label; a stopped build has the block in `report.md`. Run the module check (depends on T010 to T014).
- [X] T016 [US1] Parity, in `crates/debaser/tests/support/scenario.rs` and `crates/debaser/tests/support/mask.rs`: a tag `own-block` whose mask cuts the status hint block (heading `own branches:` and its indented lines) from the 0.1.x comparison, like `propose-note`; tag `crates/debaser/tests/parity/scenarios/status-own-branches.toml`; re-pin `crates/debaser/tests/parity/expected-v2/status-own-branches/` with `cargo xtask parity record --v2 --filter status-own-branches`; add the reason to `specs/006-rust-port/parity-notes.md`. Run the parity check: every other scenario unchanged (SC-006) (depends on T014).

**Checkpoint**: US1 works with spec 008's comparison and without the in-worktree move; run the module check and the carried modules `build::`, `rebase::`, `status::`.

---

## Phase 4: User Story 2 - A rebased branch is recognized even when its surroundings changed (Priority: P2)

**Goal**: FR-001 to FR-003 (research R1).

**Independent Test**: upstream changes next to an own branch's change, a second clone rebases and force-pushes; the build treats the branch as an older copy. An amended local commit makes it a divergence.

- [X] T017 [P] [US2] Write failing unit tests in `crates/debaser/src/git/cherry.rs`: a commit rebased past an upstream change to its context lines is `equivalent`; an amended added line, an added binary file, a mode change next to the text change are not; a local merge and a merge on origin's side are never equivalent or matched; a rename on origin's side (`--no-renames`: delete plus create) is not; a message containing `\x1f` still parses; a local commit whose message matches no commit on origin's side is not equivalent even when its change matches one there (a reworded commit); an empty commit and a mode-only change, made the same way on both sides with the same message, are equivalent (FR-002); a commit rebased past changed context stays equivalent with `diff.interHunkContext=5` set in the repository's config, and one whose added line changed stays not equivalent. Rewrite the three assertions that call `marked` with `--cherry-mark` (research R1) so they test the new path.
- [X] T018 [US2] Rewrite `local_commits` and `changes` in `crates/debaser/src/git/cherry.rs` per research R1: one `git log --no-show-signature --topo-order --left-right -z --format=%m%x1f%H%x1f%P%x1f%B --end-of-options <origin>...<local>` (`records` with `splitn(4, '\x1f')`), merges by `%P`, candidates by full message, one `git show ... -U0 --inter-hunk-context=0 --binary --no-renames ...` over candidates and pool (`--inter-hunk-context=0` so a user's `diff.interHunkContext` cannot bring context lines back between close hunks), `index ` and `@@` lines dropped, the matching loop unchanged; update the module and field docs (`cherry.rs:1-9`, `:23-25`). Makes T017 pass (depends on T017).
- [X] T019 [US2] Integration tests in `crates/debaser/tests/integration/origin_copy.rs` (add a helper `upstream_changes_next_to(w: &World, branch: &str)` to `crates/debaser/tests/integration/common.rs`: upstream changes the line next to the branch's change, then `other_machine_rebases`): the build moves such a branch (row `rebased, took origin's copy …`, `replacedLocal` in `result.json`); `build --rebase off` merges origin's copy and moves it too (FR-003, the fetch's comparison); `status` shows it as an older copy; an amended local commit keeps it diverged and lists the commit. Run the module check (depends on T018).

**Checkpoint**: run the module check and the carried module `status::`.

---

## Phase 5: User Story 3 - `--in-worktree` brings worktrees with older copies up to date (Priority: P3)

**Goal**: FR-004 to FR-008 (research R2).

**Independent Test**: `build --in-worktree` moves a clean worktree that holds an older copy to origin's copy and rebases it; without the flag nothing changes.

- [X] T020 [P] [US3] Write failing unit tests in `crates/debaser/src/rebase/origin_copy.rs` for `take` with `Replaced.worktree` (use the `in_worktree` helper there): a clean worktree is moved, its files and branch at origin's commit, untracked files kept; refused with an error and nothing changed when the worktree's tracked files changed, when its HEAD moved since the plan, when it switched to another branch, when a bisect runs there, and when an untracked file sits at a path origin's commit adds (git's error text); `undo_command` gives `git -C <w> reset --keep <old>` with a worktree and `git branch -f <b> <old>` without.
- [X] T021 [US3] Implement T020 in `crates/debaser/src/rebase/origin_copy.rs`: `take` with `r.worktree` checks the fresh snapshot (`Hold::CheckedOut` at that path), `current_branch`, HEAD equals `r.local`, `git::is_clean`, no `bisecting_branch`, then `git -C <w> reset --keep <origin>`; progress line `taking origin's copy of <b> in <w> (<old> to <new>)` with `<w>` from `own_block::shown_path(w, &PathStyle::Relative(ctx.cwd.clone()))`; `undo_command` through `take_command(branch, &r.local, r.worktree.as_deref())` (depends on T002, T003, T006, T020).
- [X] T022 [US3] Plan the move in `crates/debaser/src/rebase/select.rs` `assess`, tests first in its unit tests: with `o.in_worktree`, an older copy with `Hold::CheckedOut(w)` and a clean `w` (main checkout included) gives `(pushed, Some(Replaced { local, origin: pushed, worktree: Some(w) }))` and then a `Target` with that worktree or a `current(...)` result carrying `replaced`; a dirty `w` gives the held result with `HeldWhy::Dirty`; `git::is_clean(w)` failing (a worktree gone since git listed it) gives the held result with `HeldWhy::MoveFailed(<error's first line>)`, never a planned move; `Rebasing`/`Bisecting` stay held; without `o.in_worktree` nothing changes; `status` (`SelectOpts::default()`) never plans such a move (depends on T007, T021).
- [X] T023 [US3] Integration tests in `crates/debaser/tests/integration/origin_copy.rs`: change `a_checked_out_older_copy_is_never_moved_the_build_merges_origins_commit_and_the_note_gives_the_update` so it asserts no move without `--in-worktree` and the move with it, and rename it to say so (origin_copy tests are not in the frozen inventories); new tests: a rebase in the worktree that conflicts after the move (the build keeps branch and worktree at origin's copy, merges it, and the block lists only the move's undo); `build --in-worktree --rebase all` with a clean worktree (worktree at the rebased origin copy, row `rebased, took origin's copy …`, block lists only `undo:` with `git -C <w> reset --keep <old>`, `replacedLocal` in `result.json`); a dirty worktree (untouched, row `older copy, building origin's: uncommitted changes`, block says commit or stash); a worktree rebasing the branch (untouched); `--rebase conflicting` where origin's copy merges cleanly (moved, not rebased); the main checkout with the branch checked out and `--in-worktree` (moved); a stopped `rebase --in-worktree` run and `continue` (moved once, reported once); `--rebase off --in-worktree` (nothing moves, the block gives the update command) (depends on T022).
- [X] T024 [US3] The user's run in small (SC-001) in `crates/debaser/tests/integration/origin_copy.rs`: two older copies held in clean worktrees plus one branch rebased past changed surroundings; one `build --rebase all --in-worktree` leaves no `older copy` or `diverged` row and no update command in the block, and every branch ends at the rebased version of origin's copy. Run the module check (depends on T019, T023).

**Checkpoint**: run the module check and the carried modules `build::`, `rebase::`.

---

## Phase 6: Polish & Cross-Cutting Concerns

- [X] T025 [P] Guide (FR-021): `docs/guide/content/modules/ROOT/pages/user/own-branches.adoc` (older copies, what `--in-worktree` does for a held older copy, a rebase past changed surroundings counts as an older copy, the rows and the end block with an example from `contracts/cli.md`) and `docs/guide/content/modules/ROOT/pages/user/status.adoc` (cell styles, the hint block); keep the guide's `// Sources:` comments current; one sentence per line (AsciiDoc).
- [X] T026 Checkpoint: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo xtask lint`, `cargo xtask inventory check`, `cargo xtask schema --check`, then the full suite once: `CARGO_TARGET_DIR=/private/tmp/claude-501/s/089367156551/scratchpad/tgt-011 nice -n 15 rtk proxy cargo test-all`. Fix what fails.
- [X] T027 Walk through `specs/011-older-copy-worktrees/quickstart.md` scenarios 1 to 4 against a scratch world with the debug binary and note the result under each scenario.

---

## Dependencies & Execution Order

- Phase 1 → Phase 2 → stories.
- **US1** (T005 to T016) needs Phase 2. **US2** (T017 to T019) needs only Phase 2 and touches `git/cherry.rs` and its tests, so it can run in parallel with US1. **US3** (T020 to T024) needs T006 (`shown_path`), T007 (held data) and, for its block assertions, US1's output (T011 to T015); T024 also needs US2.
- Within US1: T005 → T006; T007 and T008 before T010 to T014; T009 → T010; T011 → T012; T014 → T016; T015 after T010 to T014.

## Parallel Example

```text
After Phase 2:
  Agent A: T005 → T006 → T007 → T008 → T009 → T010 → T011 … (US1)
  Agent B: T017 → T018 → T019 (US2, git/cherry.rs only)
Within US1: T005 [P] and T009 [P] can be written together (different files).
```

## Implementation Strategy

1. **MVP**: Phases 1 to 3 (US1). The user's complaint (noisy notes, uncopyable commands, unclear severity) is fixed for every run.
2. **Increment 2**: US2: the two branches rebased past changed surroundings are handled as older copies.
3. **Increment 3**: US3: `--in-worktree` removes the remaining notes.
4. Polish: guide, full suite, quickstart walk-through.
