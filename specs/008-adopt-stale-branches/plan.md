# Implementation Plan: Adopt stale own branches from origin

**Branch**: `008-adopt-stale-branches` | **Date**: 2026-12-12 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/008-adopt-stale-branches/spec.md`

> **Revision 2026-12-12: scope trim.** After implementation, the user cut the feature down to lower risk and code (spec clarifications of 2026-12-12, FR-003, FR-005, FR-009, FR-010). This replaces the following decisions of this plan and research.md, and the text below is kept as it was written:
>
> - A branch checked out in any worktree, the main checkout included, or rebased or bisected in a worktree, is never moved. The rebase phase leaves it alone with a note that says it is an older copy and gives `git -C <worktree> reset --keep <origin commit>`; the merge phase merges origin's commit. This replaces the move with the worktree's files by `reset --keep` (research R5): the checks for changes to tracked files, for untracked and ignored files in the way (`added_paths`, `in_the_way`, the `ls-files` batching), the "checked out more than once" and "unreadable worktree" holds, and the restore after a failed `reset --keep` are gone. `Hold` is now `Free`, `CheckedOut`, `Rebasing` or `Bisecting`, and `Replaced` has no `worktree`.
> - No keep-ref (replaces research R6): `refs/debaser/replaced_local/<branch>` is gone. A move is one compare-and-swap of the branch's ref alone; the undo command, always `git branch -f <branch> <old commit>`, names the old commit, which the branch's reflog keeps.
> - JSON (replaces research R12): `replacedLocal` appears only on `patches` entries an output already has (`build --json`, a build's `result.json`). A `rebase` run adds no entries for moved patches, so `rebase --json` stays as before this feature.
> - `status` (amends research R13): an older copy a worktree has checked out shows `! older copy, checked out`, and its hint says the next run merges origin's copy but leaves the branch and the worktree as they are, with the command that updates them. `status --json` gives `stale` in both cases, as before.
>
> The equivalence check, moving branches no worktree has checked out (in the rebase phase, or with `--rebase off` after the fetch phase), the note for a real divergence, `run.json` across `continue`, the live view and report lines, and FR-010a stay as planned.

## Summary

When an own branch and its copy on `origin` have diverged, debaser now compares the local commits with origin's (git's cherry-pick check plus the commit message, merges never equivalent). When every local commit has an equivalent, the local branch is an older copy: the rebase phase (or, with `--rebase off`, the step after a successful fetch phase) moves it to origin's commit, keeps the old commit under `refs/debaser/replaced_local/<branch>`, and reports one line with the undo command; the rest of the run uses origin's commit. A branch held by a worktree (uncommitted changes, untracked files in the way, a rebase or bisect in progress) is not moved, and the build merges origin's commit for it. A real divergence is still left alone, but its note lists the local-only commits and two copyable commands. `status` shows an older copy as `stale`; `--json` and `result.json` gain `replacedLocal`.

The work splits into: a git comparison helper; a new `rebase::origin_copy` module (compare, check the worktree, move, texts); planning in `rebase/select.rs` (shared with `status`); executing the moves in `run/rebase_phase.rs` (rebase phase and rebasing off); the fetch's choice in `plugins/sources/branch.rs`; run state fields; reports, `status`, the live view; tests and docs.

## Technical Context

**Language/Version**: Rust 1.93.0 (pinned in `rust-toolchain.toml`), edition as in `crates/debaser/Cargo.toml`

**Primary Dependencies**: existing crates only (serde, serde_json, libc). No new dependency. git 2.38 or newer at run time (already required); every git feature used here is older (`log --cherry-mark`, `reset --keep`, `--literal-pathspecs ls-files --others -- <paths>`; `ls-files` has no `--pathspec-from-file`, so the paths go as arguments, research R5).

**Storage**: `run.json` gains optional fields (`RebaseTarget.replaced`, `RebaseResult.replaced`, `.stale`, `.divergence`, `PlannedPatch.older`, `.replaced`), all `#[serde(default, skip_serializing_if = "Option::is_none")]`, so `run.json` v2 stays readable both ways. One new ref per moved branch: `refs/debaser/replaced_local/<branch>`.

**Testing**: fast tier `nice -n 15 rtk proxy cargo test -p debaser` (unit, smoke, schema); slow tier per module, for example `nice -n 15 rtk proxy cargo test -p debaser --features slow-tests --test integration origin_copy::`, the touched modules `build::`, `rebase::`, `status::`, and the parity suite `--test parity`; full run `nice -n 15 rtk proxy cargo test-all` at checkpoints. Also `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, `cargo xtask lint`, `cargo xtask inventory check`, `cargo xtask schema --check`. Each session builds into its own `CARGO_TARGET_DIR`.

**Target Platform**: macOS and Linux, amd64 and arm64.

**Project Type**: CLI (single crate `crates/debaser` plus `xtask`).

**Performance Goals**: no extra git process for an own branch that has not diverged (the `git_process_count` test stays as it is). A diverged branch costs one `git log --cherry-mark` (two when it turns out to be an older copy, for the message check), plus, for an older copy checked out in a worktree, one `git status`, one `git diff --name-only` and one `git ls-files`. The fetch phase and the rebase phase each compare once.

**Constraints**: a branch with a local-only commit is never moved (SC-002); no move before the whole fetch phase succeeded; no move after the first `save` of the run (at most once, FR-006); every output without a divergence stays byte for byte (SC-005); the word "adopt" appears nowhere in this feature's text, flags or JSON (FR-010a).

**Scale/Scope**: patch lists of tens of patches, a handful of own branches diverged at a time (eight on pirx). The note lists at most five local-only commits per branch.

## Global Constraints

Copied from the spec; every task inherits them.

- FR-001: "A merge commit never counts as having an equivalent."
- FR-003: "debaser MUST NOT move a branch that is checked out in a worktree with uncommitted changes to tracked files, or with an untracked file at a path that `origin/<branch>`'s commit tracks"
- FR-006: "The merge phase's patch fetch never moves a branch ... so a build that fails while fetching moves nothing. A branch is moved at most once per run, including across `continue`."
- FR-010: "These are the only additions: every other field and value, and every exit code, MUST stay as they are."
- FR-010a: "User-visible text, flags and JSON ... MUST NOT use the word "adopt""
- SC-002: "a branch with at least one local-only commit is never moved, in every recorded test."
- SC-005: "Every parity scenario without an own-branch divergence keeps its recorded output byte for byte."

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

`.specify/memory/constitution.md` is the unfilled template, so there are no ratified principles to check. The plan follows the project's working rules instead, as specs 007 and 009 did:

- **Parity with recorded behavior** (spec 006 contract): new lines, keys and refs appear only for a diverged own branch. The only parity scenario with a divergence (`status-own-branches`) holds a real divergence, whose output does not change, so no recording changes (research R15). Pass by design.
- **Test world over mocks**: every behavior is covered by integration tests that run the binary against bare repositories, with the test world's `seed` clone playing the other machine (research R16). Pass.
- **Boundary lint** (`cargo xtask lint`): no output or input outside the allowed files; the new module prints only through `ctx.progress` and returned lines. Pass, to be confirmed by the lint.
- **Frozen inventories**: `docs/test-inventory.md` and `docs/behavior-contract.md` are not touched; the carried tests they name keep their names and keep passing (research R15). Pass.

Post-design re-check: unchanged; the design adds no exception.

## Project Structure

### Documentation (this feature)

```text
specs/008-adopt-stale-branches/
├── plan.md              # This file
├── research.md          # Phase 0: decisions R1-R17
├── data-model.md        # Phase 1: comparison, divergence, move, keep-ref, run state, status, JSON
├── quickstart.md        # Phase 1: validation with two clones
├── contracts/
│   ├── cli.md           # progress, summary and note lines, live rows, status rows, exit codes
│   └── json.md          # replacedLocal in build/rebase --json and result.json, status --json "stale"
├── checklists/requirements.md
└── tasks.md             # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
crates/debaser/src/
├── git/cherry.rs            # NEW: local commits of <local> not in <origin>, each with "equivalent" (R2)
├── git/mod.rs               # pub mod cherry
├── git/rebase.rs            # bisecting_branch() next to rebasing_branch() (rebase.rs:115-126)
├── git/refs.rs              # replaced_local(<b>) ref name; try_update_refs() returning git's error, with a reflog message
├── git/worktree.rs          # untracked_among(worktree, paths): untracked files, ignored ones included (R5)
├── rebase/origin_copy.rs    # NEW: compare(), hold(), take(), take_selected(), take_planned(), texts (R1, R4-R6, R10, R11)
├── rebase/mod.rs            # pub mod origin_copy
├── rebase/select.rs         # assess(): the diverged case (select.rs:327-337) compares, checks the worktree, plans the move
├── rebase/rebase.rs         # result_of() (rebase.rs:101-123) carries `replaced`
├── rebase/push.rs           # lines() (push.rs:150-202): move line, divergence block; attention(): move lines
├── plugins/sources/mod.rs   # FetchedPatch.older
├── plugins/sources/branch.rs # fetched() (branch.rs:125-143): older copy takes origin's commit; divergence warning block
├── plugins/sources/{pr,fork_branch}.rs # FetchedPatch literals: older: None
├── core/runstate.rs         # Replaced, Divergence; fields on RebaseTarget, RebaseResult, PlannedPatch
├── run/fetch.rs             # finish() (fetch.rs:186-297): PlannedPatch.older from the fetch
├── run/rebase_phase.rs      # before_build(): moves, plan updates, rebasing off; rebase_command(): moves before save;
│                            # rebase_loop() brief; rollback_rebase() move lines
├── run/finish.rs            # summary()/attention() (finish.rs:329-399): move lines with rebasing off; multi-line notes
├── report/report.rs         # result() (report.rs:694-816): replacedLocal, rebase-run entries; report_text(): continuation lines
├── live/state.rs            # rebase_item() (state.rs:713-730) detail; from_run() fetch rows for moves with rebasing off
├── live/render.rs           # outcome() (render.rs:698): "rebased" shows its detail
├── views/status.rs          # Own::Stale, kind "stale", own_cell(), hints (status.rs:11-48, 213-234, 379-401)
└── cli/commands/status.rs   # own_state() (status.rs:42-75) and targets (status.rs:284-287): Stale first

crates/debaser/tests/
├── integration/origin_copy.rs  # NEW: every scenario of research R16
├── integration/main.rs         # mod origin_copy
└── integration/common.rs       # helper: the other machine rebases an own branch and force-pushes it

docs/guide/content/modules/ROOT/pages/
├── user/own-branches.adoc      # older copies, the move and its undo, the divergence note, left-alone reasons
├── user/status.adoc            # "! older copy of origin", hints, JSON value "stale"
├── user/headless.adoc          # result patches: a rebase run lists moved patches too
└── reference/files-and-codes.adoc # refs/debaser/replaced_local/<branch>, replacedLocal
README.md                       # "Own branches": one sentence on older copies
```

**Structure Decision**: single crate as today. Planning stays in `select` (read only, so `status` shows exactly what the next run will do); doing the moves and every text about them lives in the new `rebase::origin_copy`, called from the two places a move may happen (`before_build` and `rebase_command`).

## Design Overview

### Where each step happens

| Step | `build` (rebasing on) | `build --rebase off` | `rebase` | `status` |
|---|---|---|---|---|
| Fetch picks the commit to merge | `fetched()`: older copy takes origin's commit, marks `older` (no note) | same | (no fetch phase) | (none) |
| Compare with the lease, check the worktree, plan | `select()` in `before_build` (rebase_phase.rs:96) | (none) | `select()` in `rebase_command` (rebase_phase.rs:312) | `select()` (status.rs:266), never moves |
| Move | `take_selected()` right after `select()`, before any rebase | `take_planned()` in `before_build`'s `Off` branch (rebase_phase.rs:83), after `fetch_phase` succeeded, before `save` and the reset (build.rs:121-129) | `take_selected()` before `save` (rebase_phase.rs:335) | never |
| Merge uses | `before_build` sets every plan entry naming the branch to the moved, rebased or origin commit | origin's commit (the fetched copy) | (no merge) | (none) |

Moves happen only in `build()` and `rebase_command()`, before the run state is saved for the first time; `proceed`, `rebase_loop` and `resume_rebase` never move. That makes "at most once per run, including across `continue`" structural (R7).

### Flow for one diverged own branch

1. `select`/`assess` (select.rs:327): neither commit is an ancestor of the other and no push is pending. `origin_copy::compare(repo, lease, local)`:
   - a local-only commit, or the comparison failed: result `Skipped`, reason as today, `diverged: true`, `divergence` with up to five local-only commits, the count of the others, the error if any, and the worktree that has the branch checked out (for the "take" command).
   - none: an older copy. `origin_copy::hold(snap, repo, branch, local, lease)` checks for a worktree that has the branch checked out (uncommitted changes, untracked files in the way) or is rebasing or bisecting it. Held: result `Skipped`, `from` = origin's commit, `stale: true`, reason naming the worktree and why. Free: plan `Replaced { local, origin, worktree }`, then decide as for a branch at origin's commit (`current`, behind, checked out in a worktree, `--in-worktree`), with `local` taken as origin's commit.
2. `take_selected`: for each target and result carrying `replaced`, move the branch (R5). On failure the target becomes a `Skipped` result with `stale: true` and the error; a result becomes `Skipped` the same way.
3. The rebase loop runs as today; `result_of` carries `replaced` into the result.
4. `before_build` updates the plan (R9) and sets `PlannedPatch.replaced`.
5. Reports: the move line before the result's line, the divergence block after it (R11); `replacedLocal` in JSON (R12); the live row's detail (R14).

## Complexity Tracking

No constitution violations to justify.
