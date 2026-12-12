# Feature Specification: Adopt stale own branches from origin

**Feature Branch**: `008-adopt-stale-branches`

**Created**: 2026-12-06

**Status**: Draft

**Input**: User description: "Adopt stale own branches from origin. When an own branch and origin/<branch> have diverged, debaser today leaves the branch alone in the rebase phase ("left alone: the local branch and origin/<branch> have diverged") and the merge phase still merges the local branch with only a warning ("local branch and origin/<branch> have diverged; using the local branch"). This happens regularly when the same own branches are worked on from two machines: one machine rebases and force-pushes, the other keeps an older local copy (seen on pirx for 8 corgi branches). Goal: (1) when every local commit since the merge base with origin/<branch> has a patch-equivalent commit on origin/<branch> (git cherry / patch-id), the local branch is a stale copy: debaser moves the local branch to origin/<branch> automatically (never when it is checked out in a worktree with uncommitted changes), reports it in one line, and both the rebase and the merge phase use origin's commit; (2) when the local branch has commits without an equivalent on origin, it stays left alone, but the note names the local-only commits and gives the two ways out as copyable commands (adopt origin: git branch -f <branch> origin/<branch>; keep local: git push --force-with-lease origin <branch>). Applies to build and rebase runs; --json and exit codes keep their shape except for the new outcome. Single user (the maintainer), so no setting to opt out."

## Background

The maintainer works on the same own branches (branches in the project's own fork, pushed to `origin`) from two machines. When one machine runs debaser, it rebases the own branches onto upstream and force-pushes them to `origin`. The other machine still has the branches as they were before that rebase. On its next run, debaser sees that the local branch and `origin/<branch>` have diverged:

```text
  ↷ 010-workspace-auto-order     left alone: the local branch and origin/010-workspace-auto-order have diverged
  ↷ fix-jump-to-blocked          left alone: the local branch and origin/fix-jump-to-blocked have diverged
  …
```

Every one of these branches is only an older copy of what `origin` holds: each local commit exists on `origin` in rebased form. Yet debaser leaves them alone, and the merge phase then builds from the stale local copies. The user has to notice this and reset each branch by hand. This feature makes debaser recognize an older copy and take `origin`'s version, and makes the note for a real divergence say what to do.

## Clarifications

### Session 2026-12-12

- Q: Publish mode already uses the word "adopt" (`build --publish --adopt`); what should debaser call moving a stale local branch to origin's commit in its output and JSON? → A: "taking origin's copy"; user-visible text, flags and JSON never use "adopt" for this feature, so the two features cannot be confused.
- Q: Which commit of `origin/<branch>` is compared and taken when the run does not fetch origin? → A: The same origin commit the rebase phase uses as the branch's push lease: the commit the run fetched when it fetches, otherwise the freshest local record (git's `origin/<branch>`, else debaser's own record of origin).
- Q: How do `--json` and the run's result file represent a branch whose local copy was replaced by origin's? → A: An optional field `replacedLocal` (camelCase, like every key debaser prints) holding the old local commit, on the patch's entry in `patches` wherever an output already lists that patch (`build --json` and a build's `result.json`), whichever phase moved the branch; no entries are added, so a `rebase` run's output, which lists no own patches, stays unchanged. The existing values keep their meaning. (Revised after the spec review: those outputs carry no per-branch rebase result, only the `patches` entries. Trimmed after implementation: no new entries for rebase runs.)
- Q: Which state value does `status --json` give an own branch that is an older copy of origin? → A: `stale`, a single word like the existing values (`behind`, `diverged`): `"rebase": "stale"` and `"rebaseDetail": {"kind": "stale"}`, shaped like `diverged`.
- Q: What should the command that makes the local branch origin's be when the branch is checked out in a worktree, where `git branch -f` refuses to move it? → A: `git -C <worktree> reset --keep <origin commit>` when the branch is checked out (it refuses to overwrite uncommitted changes), `git branch -f <branch> <origin commit>` otherwise, where `<origin commit>` is the origin commit the run saw (git's `origin/<branch>` can name another repository when origin fetches from elsewhere); the push command follows debaser's existing push command: `git push --force-with-lease=refs/heads/<branch>:<origin commit> origin <branch>:refs/heads/<branch>`, shell-quoted the same way. (Revised after the spec review.)
- Q: How is a move to origin's copy undone, given that `debaser rollback` never restores own branches (it keeps rebases on purpose) and a moved branch is usually rebased right after the move? → A: Like a rebase, rollback does not undo it. The one-line report prints the undo command with the old commit's id, which git's reflog keeps. (Trimmed after implementation: debaser keeps no ref of its own for the old commit.)
- Q: Which commit does the build merge for an older copy that cannot be moved (checked out in a worktree with uncommitted changes, or the move failed)? → A: Origin's commit, without moving the branch, as for a branch behind origin; it holds every committed local change. The note says why the branch was not moved. This covers every older copy checked out in a worktree and every failed move.
- Q: Should debaser move an older copy that is checked out in a worktree, together with that worktree's files? → A: No (decided after implementation, to cut risk and code): such a branch is never moved. The merge phase merges origin's commit, which gives the same build, and the note gives the command that updates the worktree. As before, only `--in-worktree` ever changes another worktree's files.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - An older copy of a branch is replaced by origin's (Priority: P1)

The user runs `debaser build` (or `debaser rebase`) on a machine whose own branches are older copies of what another machine force-pushed to `origin`. debaser recognizes that each such local branch holds nothing `origin` doesn't already have, moves it to `origin`'s commit, says so in one line per branch, and goes on as if the branch had never diverged: the rebase phase rebases `origin`'s version, and the merge phase merges it.

**Why this priority**: It is the case that happens regularly and that today silently builds stale branches.

**Independent Test**: In a test world, rebase and force-push an own branch from a second clone, then build in the first clone; the build moves the local branch to the pushed commit, reports it, and merges the pushed version.

**Acceptance Scenarios**:

1. **Given** an own branch whose every local commit since the common base has an equivalent commit on `origin/<branch>`, and the branch is not checked out anywhere, **When** the user runs `debaser build` or `debaser rebase`, **Then** debaser moves the local branch to `origin/<branch>`, reports one line naming the branch and the old and new commits, and the run continues with `origin`'s commit for that branch.
2. **Given** the same branch checked out in a worktree (the main checkout included), **When** the run reaches it, **Then** debaser does not move it, leaves it alone in the rebase phase as today, merges `origin`'s commit for it, and the note says the local branch is an older copy of `origin` and gives the command that updates that worktree.
3. **Given** a run that moved a local branch to `origin`, **When** the user runs the undo command from the move's report line, **Then** the local branch points to its old commit again; `debaser rollback` does not undo the move, as it does not undo a rebase.
4. **Given** a build with rebasing off (`--rebase off`), **When** the merge phase takes an own branch that is an older copy of `origin/<branch>`, **Then** it merges `origin`'s commit and moves the local branch the same way, instead of merging the stale local copy.

---

### User Story 2 - A real divergence says what to do (Priority: P2)

The user's local branch has work that `origin` doesn't have, and `origin` has work the local branch doesn't have. debaser still leaves the branch alone, because only the user can decide which side wins, but the note names the local-only commits and gives both ways out as commands that can be copied and run.

**Why this priority**: It makes the remaining, rarer case actionable instead of a dead end.

**Independent Test**: In a test world, commit a new change to an own branch locally and push a different change to `origin/<branch>` from a second clone; the run leaves the branch alone and the note lists the local-only commit and the two commands.

**Acceptance Scenarios**:

1. **Given** an own branch with at least one local commit that has no equivalent on `origin/<branch>`, **When** the run reaches it, **Then** debaser leaves it alone, as today, and the note names each local-only commit (short id and subject) and gives two commands: one that makes the local branch `origin`'s (discarding the local-only commits) and one that pushes the local branch over `origin`'s (keeping them).
2. **Given** such a branch, **When** the merge phase takes it, **Then** it merges the local branch, as today, and its warning names the same two commands.
3. **Given** more than five local-only commits, **When** the note lists them, **Then** it shows the first five and the number of the others.

---

### User Story 3 - Status shows an older copy before the run (Priority: P3)

Before running a build, the user runs `debaser status`. For an own branch that is an older copy of `origin`, status says so (and that the next run takes `origin`'s version) instead of showing it as diverged; a real divergence is still shown as diverged.

**Why this priority**: It tells the user ahead of time what the next run will do, but the run itself handles the case without it.

**Independent Test**: In the test world of User Story 1, `debaser status` reports the branch as an older copy of `origin`; in the test world of User Story 2, as diverged.

**Acceptance Scenarios**:

1. **Given** an own branch that is an older copy of `origin/<branch>`, **When** the user runs `debaser status`, **Then** its row says the local branch is an older copy of `origin` that the next run replaces, and nothing is moved.
2. **Given** an own branch with local-only commits that has diverged from `origin`, **When** the user runs `debaser status`, **Then** its row shows it as diverged, as today.

---

### Edge Cases

- **The local branch holds a merge commit** not on `origin`: a merge commit has no comparable patch, so the branch counts as having local-only work and is left alone (User Story 2).
- **The other machine changed a commit while rebasing** (resolved a conflict differently, squashed or reworded commits): the changed commits have no equivalent patch on `origin`, so the branch is left alone with the User Story 2 note. debaser never guesses that differing changes are the same.
- **The local branch is behind `origin`** (an ancestor of it): unchanged; debaser already uses `origin`'s commit. It is not reported as taking origin's copy.
- **The local branch is ahead of `origin`** (unpushed commits on top of `origin`): unchanged; debaser uses the local branch.
- **A rebase debaser made earlier is waiting to be pushed** (push pending): unchanged; that is not a divergence.
- **No `origin/<branch>`**: unchanged; there is nothing to compare with.
- **The branch is checked out in the main checkout** debaser runs from: never moved, like any checked-out branch (User Story 1, scenario 2).
- **A pinned own branch**: never moved; a pinned patch is merged at its pin, as today.
- **The own branch publish mode publishes to** (spec 009): never moved; the rebase phase already skips it.
- **A branch being rebased or bisected in a worktree** (that worktree shows a detached HEAD): treated as checked out in that worktree and never moved, with a note naming the worktree; moving its ref would break the operation in progress.
- **A run that is stopped and later continued**: a branch moved before the stop stays moved; `continue` does not move it again or report it twice.

## Requirements *(mandatory)*

### Functional Requirements

**Older copies**

- **FR-001**: When an own branch and `origin/<branch>` have diverged, debaser MUST determine whether every commit on the local branch since their common base has an equivalent commit (the same change) on `origin/<branch>`. A merge commit never counts as having an equivalent. Here and in FR-002, `origin/<branch>` means the origin commit the rebase phase uses as the branch's push lease: the commit the run fetched when it fetches origin, otherwise the freshest local record (git's `origin/<branch>`, else debaser's own record of origin). With rebasing off there is no push lease: the merge phase compares with the copy of `origin/<branch>` it fetched, and when that fetch fails it compares and moves nothing (it then uses the local branch, as today).
- **FR-002**: When every local commit has an equivalent, debaser MUST move the local branch to `origin/<branch>`'s commit before the branch is rebased or merged, and the rest of the run MUST use that commit for the branch.
- **FR-003**: debaser MUST NOT move a branch that is checked out in any worktree, the main checkout included, or that a worktree is rebasing or bisecting. Such a branch is left alone in the rebase phase, as today, with a note that says the local branch is an older copy of `origin` and gives the command that updates that worktree (`git -C <worktree> reset --keep <origin commit>`), and the merge phase merges `origin`'s commit for it without moving the branch. debaser never changes another worktree's files for this feature.
- **FR-004**: Each moved branch MUST be reported in one line, naming the branch, its old commit and its new commit, followed by the command that undoes the move (`git branch -f <branch> <old commit>`), shell-quoted like debaser's other commands. The report appears in plain output, and in the live view on the branch's row in the rebase stage, or, with rebasing off, on the patch's row in the stage that fetches the patches.
- **FR-005**: `debaser rollback` does not undo a move, as it does not undo a rebase. The undo command names the old commit by its id, which git's reflog keeps; debaser keeps no ref of its own for it.
- **FR-005a**: When moving a branch fails (for example a locked ref or a git error), debaser MUST leave the branch alone with the error in its note, merge `origin`'s commit for it as in FR-003, and go on with the run, as for other per-branch problems.
- **FR-006**: FR-001 to FR-005a apply in `build` and `rebase` runs, whatever the rebase mode. The merge phase's patch fetch never moves a branch: for an older copy it only takes `origin`'s commit, as it does for a branch behind `origin`. The move happens in the rebase phase, or, with rebasing off, after every patch was fetched successfully and before the integration branch is reset, so a build that fails while fetching moves nothing. A branch is moved at most once per run, including across `continue`.

**Real divergence**

- **FR-007**: When at least one local commit has no equivalent on `origin/<branch>`, debaser MUST leave the branch alone in the rebase phase and merge the local branch in the merge phase, as today.
- **FR-008**: The note for such a branch MUST name the local-only commits (short id and subject, at most five, then the number of the others) and MUST give two commands, each on a line of its own that can be copied and run: one that makes the local branch `origin`'s, discarding the local-only commits (`git -C <worktree> reset --keep <origin commit>` when the branch is checked out in a worktree, `git branch -f <branch> <origin commit>` otherwise), and one that pushes the local branch to `origin`, replacing `origin`'s commits, with the origin commit the run saw as an explicit lease so a newer push is not overwritten (`git push --force-with-lease=refs/heads/<branch>:<origin commit> origin <branch>:refs/heads/<branch>`). `<origin commit>` is the origin commit the run compared with (FR-001), and the commands are shell-quoted like debaser's existing push command.

**Reporting**

- **FR-009**: `debaser status` MUST show an own branch that is an older copy of `origin/<branch>` as such (and that the next run takes `origin`'s version) instead of as diverged, without moving anything. When the branch is checked out in a worktree, status MUST say instead that the next run merges `origin`'s version but leaves the branch and that worktree as they are, and give the command that updates them. When the patch list turns rebasing off (`"rebase": "off"`), status shows no own-branch state at all, as before this feature, so FR-009 does not apply there; the build still takes origin's copy.
- **FR-010**: The `--json` output and the run's result file MUST report a moved branch with an optional field `replacedLocal` holding its old local commit, on the patch's entry in `patches` wherever an output already lists that patch, whichever phase moved it (no entries are added, so a `rebase` run's output stays unchanged), and `status --json` MUST give an older copy the state value `stale` (`"rebase": "stale"`, `"rebaseDetail": {"kind": "stale"}`) (FR-009). These are the only additions: every other field and value, and every exit code, MUST stay as they are.
- **FR-010a**: User-visible text, flags and JSON MUST describe the move as taking `origin`'s copy and MUST NOT use the word "adopt", which belongs to publish mode (`build --publish --adopt`).
- **FR-011**: There is no setting to turn the move off.

### Key Entities

- **Own branch**: a branch of the project's fork that debaser rebases and merges; it has a local branch and possibly `origin/<branch>`.
- **Older copy**: an own branch whose every local commit since the common base with `origin/<branch>` has an equivalent there.
- **Local-only commit**: a local commit with no equivalent on `origin/<branch>`.
- **Taking origin's copy**: debaser moving an older copy to `origin/<branch>`'s commit, with the old commit recorded for the report and its undo command. (Not to be confused with publish mode's `--adopt`.)

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: On a machine whose own branches are all older copies of what another machine pushed, a single `debaser build` merges the pushed versions of all of them, with no command typed by hand before it (today: one reset per branch, eight on pirx).
- **SC-002**: No local-only commit is ever lost by the feature: a branch with at least one local-only commit is never moved, in every recorded test.
- **SC-003**: For a real divergence, a user following one of the two printed commands and running the build again gets the branch handled like any own branch that has not diverged (rebased when it is behind upstream, then merged), without a divergence note.
- **SC-004**: After a run that moved branches, running each move's printed undo command leaves that branch at its old commit, in every recorded test.
- **SC-005**: Every parity scenario without an own-branch divergence keeps its recorded output byte for byte.

## Assumptions

- "Equivalent commit" means a commit that makes the same change (the same patch, ignoring where it sits in history); this is what git uses to tell that a rebased commit is already upstream. Commits whose changes differ (a conflict resolved differently, a squash) are not equivalent.
- debaser has a single user (the maintainer), so moving an older copy automatically needs no opt-in, and no setting turns it off (FR-011).
- `origin` is the fork debaser pushes own branches to, as today; branches without `origin/<branch>` are not affected.
- The comparison and the move use the origin commit the rebase phase already uses as the branch's push lease (FR-001), so the branch is taken from exactly the commit the run later pushes against; a run that fetches never takes a commit older than what `origin` holds at that moment.
- The parity suite records 0.1.2's behavior, where the diverged case is left alone; the scenarios that cover a divergence change on purpose and are re-recorded like spec 007's, with the reason in the parity notes.
