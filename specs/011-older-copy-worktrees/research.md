# Research: Older copies in worktrees, and notes that say what to do

All paths are under `crates/debaser/` unless they start with `specs/`, `docs/` or `tests/`.

## R1: Comparing commits without context lines (FR-001, FR-002)

**Today.** `git/cherry.rs` `local_commits` runs `git log --cherry-mark --right-only` over `origin...local` (`marked`, :112-135), and only when a local commit is marked `=` a second `--left-only` call and one `git show --binary --patch` over both sides (`changes`, :53-95). `changes` drops `index ` and `@@` lines and keeps context lines; matching (:174-189) is one to one on change bytes plus full message. git's patch id includes context lines, so a commit rebased past changed surroundings is never marked `=` and never reaches the byte comparison.

**Decision.**

1. One listing call for both sides: `git log --no-show-signature --topo-order --left-right -z --format=%m%x1f%H%x1f%P%x1f%B --end-of-options <origin>...<local>`. Without `--cherry-mark`, `%m` keeps `<` and `>`. `records` splits with `splitn(4, '\x1f')` so the message stays the last field (the test for a message containing `\x1f` keeps passing).
2. A commit with two or more parents in `%P` is a merge: never equivalent and never in origin's pool (today this came from the missing patch id).
3. Candidates are local non-merge commits whose full message (trailing whitespace trimmed, as today) equals the message of some non-merge commit on origin's side; the pool is those origin commits. No candidate: return at once (one process).
4. Otherwise one `changes` call over candidates and pool with `-U0 --inter-hunk-context=0` added to the existing `git show` arguments (`--no-renames --binary --no-ext-diff --no-textconv` stay). `-U0` drops context lines and the context-attached `\ No newline at end of file` markers, and overrides `diff.context` and `diff.suppressBlankEmpty`. `--inter-hunk-context=0` overrides `diff.interHunkContext`, which would otherwise fuse close hunks and show the context lines between them even under `-U0` (checked with git 2.56). The `index ` and `@@` stripping stays (the `@@` line still carries function-name text under `-U0`).
5. The matching loop stays as it is (one to one, oldest local commit first).

**Rationale.** Filtering context lines out of `-U3` output would also have to drop a `\` line after a context line and handle `suppressBlankEmpty`; `-U0` gives the same added and removed lines, file headers, mode lines and binary data (FR-002 needs no separate path). Process count per comparison: one when no message matches, two otherwise (today one or three). `status` and the `git_process_count` test are unaffected: its own branches are not diverged, so `compare` never runs there.

**Alternatives considered.** Keep `--cherry-mark` for candidates and add a message-only pass: two listing calls, and still a special case. Compute a context-free patch id ourselves: no gain over comparing bytes. Match by message alone: rejected in the brainstorm (would lose amended work).

**Accepted limits.** xdiff may slide an ambiguous block (an added line equal to its neighbour) differently in new surroundings; the added and removed text then differs and the branch counts as diverged, which is safe. An amendment that only moves a line within a file counts as equivalent (spec Edge Cases).

## R2: Moving an older copy in its worktree with `--in-worktree` (FR-004 to FR-008)

**Today.** `rebase/select.rs` `assess` returns a stale result for an older copy whose hold is not `Free` (:357-364) before the in-worktree branch (:404-411). `origin_copy::take` refuses any hold but `Free` (:206-211). An in-worktree rebase (`rebase/rebase.rs` `in_own_worktree`, :173-220) expects the worktree's HEAD at `t.from` and clean tracked files, and on failure resets the worktree to `t.from`.

**Decision.**

- `Replaced` (`core/runstate.rs:136-141`) gains `worktree: Option<String>` (serde default, skipped when `None`). `RebaseResult.worktree` is not reused: `status` reads it as "checked out".
- In `assess`, an older copy with `Hold::CheckedOut(w)` and `o.in_worktree` is planned like a free one, `(pushed, Some(Replaced { local, origin: pushed, worktree: Some(w) }))`, when `w`'s tracked files are clean (`git::is_clean`). A dirty worktree, or `Rebasing`/`Bisecting`, keeps the held result. The main checkout counts as a worktree, as `--in-worktree` already treats it. The rest of `assess` then works unchanged: `local = from` makes the branch rebasable in its worktree (`Target { worktree: Some(w), replaced }`), or `current(...)` carries `replaced` when nothing needs rebasing.
- `take` handles `r.worktree`: the fresh snapshot must still show `Hold::CheckedOut(w)` for that path, the worktree's current branch must be the branch, its HEAD must equal `r.local`, its tracked files must be clean, and no bisect may be running there; then `git -C <w> reset --keep <origin>`. Any failure returns git's first error line, and `take_selected` already turns it into a stale result at origin's commit (FR-006).
- `undo_command` becomes `take_command(branch, &r.local, r.worktree.as_deref())`, so a worktree move's undo is `git -C <w> reset --keep <old>`.
- `status` calls `select` with `SelectOpts::default()` (`in_worktree: false`), so it never plans such a move.

**Rationale.** `take_selected` runs before the first `save` in both the build and the `rebase` command (`run/rebase_phase.rs:392-401`, `run/build.rs:126-129`), so "moved at most once per run, also across `continue`" holds as for spec 008. A branch that needs no rebase after the move never reaches `rebase.rs`, so the move cannot live there. After the move the worktree's HEAD is `t.from` (origin's commit), so `in_own_worktree` and its restore on failure work unchanged and match the spec's edge case.

**Alternatives considered.** Doing the reset at the start of `in_own_worktree`: misses branches that need no rebase. A separate pass after selection: duplicates `take_selected`.

## R3: Structured data for the end block (FR-013, FR-013a, FR-016)

**Today.** The worktree path of a held older copy exists only inside `RebaseResult.reason`; with rebasing off the hold reason (`take_planned`) and the merge-phase divergence (`plugins/sources/branch.rs:157-167`) exist only as `note`/`warning` event strings. `RebaseResult.divergence` exists for the rebase phase.

**Decision.** Add optional, serde-default fields to `run.json` structures:

- `RebaseResult.held: Option<Held>` and `PlannedPatch.held: Option<Held>`, where `Held { worktree: String, origin: String, why: HeldWhy }` and `HeldWhy` is `CheckedOut`, `Dirty`, `Rebasing`, `Bisecting` or `MoveFailed(String)`.
- `PlannedPatch.divergence: Option<Divergence>` (and `FetchedPatch.divergence`), filled by the fetch when it finds a divergence, with the origin commit it compared with; `Divergence` gains `origin: String` so the commands can be built later.
- The end block is built from these fields, never by parsing text. Each branch appears once: an entry from the rebase phase wins over the merge phase's for the same branch.

**Rationale.** FR-013a needs deduplication and FR-015 needs paths and commits in two forms (relative or absolute, short ids); both need data, not text. All new fields are optional, so `run.json` v2 stays readable both ways (stopped runs from 0.2.1 continue).

## R4: Short commit ids and relative paths (FR-015)

**Decision.**

- `Context` gains `cwd: PathBuf`, set from `Io.cwd` in `cli/main.rs` (today only `home`, the top level, is kept).
- A worktree inside `cwd` is shown relative to it (`.` when it is `cwd` itself); any other path is absolute. No `..` paths. `report.md` always gets absolute paths. "Inside" compares canonical paths: git lists worktrees by their real path, while `cwd` may come through a symlink (macOS `/var` and `/private/var`); when either path cannot be canonicalized, the absolute path is used.
- A new `git::short_ids(repo, &[sha]) -> HashMap<String, String>` runs one `git log --no-walk=unsorted --no-show-signature --format=%H%x20%h --end-of-options <sha>...` for all commits of the block (`%h`: unique abbreviations of at least `core.abbrev`, git's default 7). `git rev-parse --short` cannot do this in one call: it implies `--verify` and fails with "Needed a single revision" for two or more ids. When the call fails, every id maps to itself and the full ids are used. One extra git process per run or `status` call that prints a non-empty block.
- Commands are shell-quoted with the existing `rebase::push::word`.

## R5: Live rows, severity and counts (FR-009 to FR-012, FR-018)

**Today.** `live/state.rs` `rebase_item` (:715-740) maps Skipped to the `left-alone` outcome with the reason as detail; `live/render.rs` `outcome()` renders `left-alone` dim and `not-rebased` amber; `WRAP_ROWS` (3) and `wrap_up_to` cut with `…`; `problems()` counts `left-alone` in a rebase run; `BRANCH_OUTCOMES` shows "left alone" in amber; `rebase_summary` counts Skipped as "left alone".

**Decision.**

- Two new outcomes. `older-copy` (dim) for a held older copy, with an optional short reason as detail; `diverged` (amber) with the local-only count as detail. `rebase_item` chooses them from `held` and `diverged`. With rebasing off, the fetch stage's patch row gets the same outcomes (`take_planned` and the fetch's divergence).
- `outcome()` renders the text from `LiveState.rebase_run`: `older copy, building origin's` or `older copy, builds use origin's`, plus `: <reason>`; `diverged, building your local copy (N local-only commits)` or `diverged, builds use your local copy (…)`.
- `BRANCH_OUTCOMES` gets "older copies" (dim) and "diverged" (amber) entries; `rebase_summary` counts them apart from "left alone"; `problems()` treats `diverged` like `left-alone` and ignores `older-copy`.
- Exit codes do not change: they never depended on these outcomes.

## R6: Where the end block is printed (FR-013, FR-013a, FR-014, FR-017)

**Decision.** One builder, `rebase/own_block.rs` (new), returns lines from structured entries plus a `PathStyle` (`Relative(cwd)` or `Absolute`) and the short-id map. Called from:

- `run/finish.rs` `summary` right before the `report:` line (:429), and `attention` for the live card's brief;
- `run/rebase_phase.rs` `rebase_loop` before its `report:` line (:454) and in its brief (:458-464), and `rollback_rebase` (:705-720) for undo commands of moves it reports;
- `report/report.rs` `report_text`: a new section "Own branches" after "Warnings and notes" (build) or "Notes" (rebase run), with absolute paths;
- `views/status.rs` hints (with `cli/commands/status.rs` `own_state` keeping `Divergence` and `Held` instead of dropping them).

Removed from human output (FR-013a): `move_line`'s inline undo in `push::lines`/`attention`, `finish` `planned_moves` and `report.rs` `notes_items`/`unfinished_moves`; the divergence block in `push::lines` and in the merge-phase warning; the held-copy notes from `take_planned`; the held reason (with its update command) that `push::line_of` prints for a skipped result, which reaches the build summary, `rebase_loop`, `rollback_rebase` and `report.md`'s "Rebased branches". `plan_own_branches` keeps its plain note for an older copy the rebase phase did not look at: it carries no command, and no `HeldWhy` fits such a copy. Their short forms stay: `<p>: skipped: the local branch is an older copy of origin/<b>`, `took origin's copy of <b> (a to b)`, `warning: <patch>: diverged from origin/<b>; using the local copy (N local-only commits)`.

The live card prints the block's command lines through single-line `cleaned` rows, as `stop_card_lines` does, never through `wrap`; label lines may wrap. Stops keep their spec 007 layout; `report.md` is written before the stop view, so it gets the block.

## R7: JSON (FR-019, correcting a spec assumption)

**Finding.** `--json` for `build` and `rebase` prints the `result.json` document, which is built from selected fields (`report/report.rs` `result()` :797-890, `plan_entry` :736) and carries no `reason` and no events. `status --json` gives `rebaseDetail` from `Own` with `blocked` skipped. So no public JSON carries these texts today; only `run.json` (internal state of a stopped run) does.

**Decision.** Public JSON stays exactly as it is, apart from `replacedLocal` for in-worktree moves, which comes for free (`plan_entry` reads `replaced`). `run.json` keeps self-contained reasons (`RebaseResult.reason` keeps its full text with absolute paths) and gains the optional structured fields of R3. The spec's FR-019 and its clarification are corrected to say this (no behavior change: the clause guarded JSON readers that do not exist).

## R8: Parity (FR-020)

**Finding.** No recording contains "older copy", "have diverged", "took origin's copy", "reset --keep" or "local only". Only `status-own-branches` (`tests/parity/expected/status-own-branches/6.stdout:12`, `! diverged from origin`) shows a divergence.

**Decision.** The status hint block adds lines to that scenario. Add a tag `own-block` with a mask in `tests/support/mask.rs` that cuts the block from the 0.1.x comparison (like `propose-note`), tag the scenario, and pin its full new output in `expected-v2/status-own-branches` with `cargo xtask parity record --v2`. Record the reason in `specs/006-rust-port/parity-notes.md`. Every other scenario keeps its output byte for byte.

## R9: Tests and load

**Decision.** Fast tier per task: `nice -n 15 rtk proxy cargo test -p debaser` (unit, smoke, schema). Slow tier per module: `--features slow-tests --test integration origin_copy::`, `rebase::`, `build::`, `status::`, and `--test parity`. Full `cargo test-all`, niced, only at checkpoints. New and changed tests:

- unit: `cherry.rs` (context differs → equivalent; amended added line → not; a merge on either side; rewrite the three assertions that call `marked`), `origin_copy.rs` (`take` with a worktree: clean, dirty, switched branch, untracked file in the way; undo command), `own_block.rs` (every entry kind, relative and absolute paths, short ids, rebase run wording), `render.rs`/`state.rs` (outcomes, counts, `problems`), `status.rs` view;
- integration: `tests/integration/origin_copy.rs` changes `a_checked_out_older_copy_is_never_moved_…` (:316) to assert the move with `--in-worktree` and no move without it; new tests for `build --in-worktree` with a clean, a dirty and a busy worktree, the context-change world (rebased past changed surroundings), the end block's commands run from the build's directory (SC-003), and a 100-column live run (SC-002).

The SC-001 world is scaled to two held worktrees plus one context-changed branch to keep the slow tier's process count low; the property tested is the same.
