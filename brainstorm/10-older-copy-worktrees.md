# Brainstorm: Older copies in worktrees, and notes that say what to do

**Date:** 2026-12-12
**Status:** spec-created (specs/011-older-copy-worktrees, merged in 9395c3a)

## Problem Framing

Spec 008 (adopt stale own branches) made debaser recognize an own branch whose local copy is older than origin's and take origin's copy. A branch checked out in a worktree is never moved: the build merges origin's commit and the rebase phase leaves the branch alone with a note that gives the command that updates the worktree.

The first real run with 0.2.1 (corgi checkout, `debaser build --rebase all --in-worktree --push`, 2026-12-12) showed three problems.

1. **The notes are noisy and don't say whether something is wrong.** Five own branches were checked out in Claude Code worktrees under `.claude/worktrees/` at their Dec 2 commits, while origin had copies rebased elsewhere on Dec 6. Each got the full sentence `left alone: the local branch is an older copy of origin/<branch>; a build merges origin's copy and leaves the branch and its worktree as they are: it is checked out in <absolute path>; update both with: git -C <absolute path> reset --keep <40-character commit>`. The live view wraps it to three rows and cuts it with `…`, so the command can't be copied there. The full text only appears in the end-of-run summary, `report.md` and `debaser status`, and even there the absolute path and the full commit make it awkward to copy. The severity is inverted: this harmless case (the build uses origin's copy) gets three rows, while a real divergence, where the build uses the local copy, gets one short dim line (`left alone: the local branch and origin/<branch> have diverged`) that doesn't say what is built. Both show as the same dim `↷ left alone`.
2. **`--in-worktree` does not update these worktrees.** The user passed it expecting the checked-out branches to be brought up to date too. `--in-worktree` rebases a branch in its worktree only when the worktree holds the tip the rebase starts from (`rebase/select.rs`, `rebasable_there`); for an older copy the rebase starts from origin's commit, so the branch is skipped before the flag is considered. Spec 008 decided this on purpose ("never moved, to cut risk and code"), and the guide mentions it only in passing (`user/status.adoc`: "`--in-worktree` then leaves the branch alone too").
3. **A rebase with changed surroundings counts as a divergence.** Two more branches (`004-workspace-section-tint`, tals/corgi#93, and `claude-subagent-permission`) had been rebased the same way, but upstream had changed the lines right next to the branch's change (for example `edit?: boolean` became `log?: boolean` above it in `src/corgi_setup.ts`). The commit's own added and removed lines are identical (`git range-diff` shows only context lines changing), but the equivalence check includes context, so the fingerprints differ. debaser reports a divergence and builds the old local copy, which then conflicts with upstream again (4 conflicts for #93) and costs another harness resolution.

These worktrees belong to agent sessions and will hold older copies again whenever their branches are rebased elsewhere, so this is a steady state, not an exception.

Success: after `build --in-worktree`, the worktrees whose branches are older copies are on origin's copy and rebased, and their notes are gone. Without the flag, each such branch gets one short line that says what the build uses, and the commands that are still needed print once at the end, each on its own line, ready to paste. A real divergence stands out as a warning that says the local copy is built.

Anti-goals: debaser must not drop committed work (an amended commit with new work stays a divergence), must not change another worktree's files without `--in-worktree`, and must not add a new command for what the flag already promises.

## Approaches Considered

### A: One change covering all three parts (chosen)
- Pros: all three touch the code spec 008 added (`rebase/origin_copy.rs`, `rebase/select.rs`, the notes and their rendering); the new messages depend on the new `--in-worktree` behavior ("took origin's copy, rebased" only exists with it); one spec, one review and one walkthrough keep the wording consistent across the live view, the end of the run, `report.md` and `status`.
- Cons: a little larger than the user's usual small feature; the `--in-worktree` part is the one new behavior with risk.

### B: Two changes in a row
- First the comparison rule and the messages, then `--in-worktree` for older copies.
- Pros: each change is smaller and can ship alone.
- Cons: the messages are written twice, once without the in-worktree case and again when it lands.

### Dropped
- **Updating worktrees without `--in-worktree`.** Spec 008 decided that only that flag changes another worktree's files, and an agent session working in one of those worktrees would see its files change under it.
- **Matching commits by message alone.** It would treat a commit amended with new work as an older copy, and `reset --keep` would drop that work.
- **A separate command that updates all held worktrees.** The user prefers a report plus a command over more automation, and `--in-worktree` is already that switch.

## Decision

Approach A: one change with three parts.

## Key Requirements

1. **`--in-worktree` brings older copies up to date.** With `--in-worktree`, an own branch that is an older copy of origin's and is checked out in a worktree whose tracked files are committed (the condition `--in-worktree` already applies) is moved to origin's copy in that worktree (as `git -C <worktree> reset --keep <origin commit>` does), then rebased there like any other branch. A worktree with uncommitted tracked changes is skipped with the existing "commit or stash them first" reason, and the branch is merged at origin's commit as today. Without `--in-worktree`, a checked-out branch is never moved (spec 008, FR-003, unchanged). *(User's expectation; the mechanism is my proposal.)*
2. **Older copies are recognized by their own changes.** A local commit counts as equivalent to one on origin when the message and the added and removed lines match; unchanged context lines and line numbers do not count. This applies wherever the older-copy check runs: the rebase phase, the fetch with `--rebase off`, and `debaser status`. A commit amended with new work, or a rebase whose conflict resolution changed the commit's own lines, stays a divergence. *(User chose to include this.)*
3. **Live rows say what the build uses and carry no command.** My proposed wording:
   - an older copy debaser did not update: dim, "older copy, building origin's";
   - an older copy updated with `--in-worktree`: "took origin's copy, rebased";
   - a real divergence: amber, "diverged, building your local copy (N local-only commits)".
4. **Commands print once, at the end of the run.** One block, one command per line with nothing else on that line, so a single line or the whole block can be pasted. For a divergence the two ways out (take origin's copy, keep the local commits) each get a label. The same block appears in `report.md`. *(My proposal.)*
5. **Commands are short.** The worktree path is relative to the directory debaser ran in, and the commit is a short hash rather than 40 characters. It stays a fixed commit rather than `origin/<branch>`, so the command does the same thing if origin moves again. *(My proposal.)*
6. **`debaser status` uses the same wording,** with the commands on lines of their own.
7. `--json` output, `result.json` and exit codes stay compatible: existing fields keep their meaning; anything new is additive.
8. The guide explains what `--in-worktree` does for older copies (`user/own-branches.adoc`, `user/status.adoc`) and what each note means.

## Open Questions

- With `--in-worktree`, should a worktree that holds an older copy be moved to origin's copy even when origin's copy is already on top of upstream and no rebase follows?
- If the in-worktree rebase after the move stops on a conflict, what does `rollback` restore: the worktree's original older commit, or origin's copy? Which undo command does the note give?
- How is "same added and removed lines" computed so that it stays one git call per branch (for example a patch fingerprint over a diff without context)?
- Short hash length: seven characters as elsewhere in debaser, or longer to stay unambiguous in large repositories?
- When debaser runs from a directory where a relative path would be longer or unclear, does the command fall back to the absolute path?
- In a rebase-only run, does an older copy that was left alone still count as a problem for the end card (`live/render.rs`, `problems`)?
- Which parity scenarios and `expected-v2` recordings change with the new wording, and do they need a new tag like `stop-layout`?
