# Feature Specification: Older copies in worktrees, and notes that say what to do

**Feature Branch**: `011-older-copy-worktrees`

**Created**: 2026-12-12

**Status**: Draft

**Input**: Brainstorm `brainstorm/10-older-copy-worktrees.md`. One change with three parts. (1) With `--in-worktree`, an own branch that is an older copy of origin's and is checked out in a worktree whose tracked files are committed is moved to origin's copy in that worktree (as `reset --keep` does) and then rebased there; without the flag nothing changes (spec 008, FR-003). (2) Older copies are recognized by the commit message plus the added and removed lines, ignoring context lines and line numbers, wherever the older-copy check runs (rebase phase, fetch with `--rebase off`, status). (3) Notes become clear about severity and copyable: live rows say what the build uses and carry no command (older copy: dim note; updated in a worktree: took origin's copy, rebased; divergence: amber warning, building your local copy); commands print once at the end of the run in one block, one per line, short (worktree path relative to the working directory, short commit id), the same in `report.md` and `debaser status`. `--json`, `result.json` and exit codes stay compatible.

## Background

Spec 008 made debaser recognize an own branch whose local copy is older than `origin`'s and take `origin`'s copy. A branch checked out in a worktree is never moved: the build merges `origin`'s commit, and the rebase phase leaves the branch alone with a note that gives the command that updates the worktree.

The first real run with 0.2.1 (the maintainer's corgi checkout, `debaser build --rebase all --in-worktree --push`) showed three problems:

```text
 ◓ rebase        ██████████████░░ 9/9                               6:38
     ↷ fix-jump-to-blocked           left alone: the local branch is an older copy of origin/fix-jump-to-blocked; a build merges origin's copy and leaves
                                     the branch and its worktree as they are: it is checked out in /Users/roland/Projects/upstream/corgi/corgi/.claude/
                                     worktrees/fix-jump-to-blocked; update both with: git -C /Users/roland/Projects/upstream/corgi/corgi/.claude/worktrees/…
     ↷ 004-workspace-section-tint    left alone: the local branch and origin/004-workspace-section-tint have diverged
```

1. **The notes are noisy, and their severity is inverted.** Five branches checked out in agent worktrees (`.claude/worktrees/`) were older copies. Each got a three-row note that ends in `…`, so the command can't be copied from the live view. The harmless case (the build uses `origin`'s copy) gets three rows, while a real divergence, where the build uses the old local copy, gets one short line that doesn't say what is built. Both show as the same dim `↷ left alone`. The full commands appear only after the run, with an absolute path and a 40-character commit id.
2. **`--in-worktree` does not update these worktrees.** The user passed it expecting the checked-out branches to be brought up to date. It rebases a branch in its worktree only when the worktree holds the tip the rebase starts from; for an older copy the rebase starts from `origin`'s commit, so the branch is skipped.
3. **A rebase with changed surroundings counts as a divergence.** Two more branches had been rebased the same way, but upstream had changed lines right next to the branch's change. The commit's own added and removed lines are identical; only unchanged context lines differ. debaser's comparison includes context, so it reports a divergence, builds the old local copy, and that copy conflicts with upstream again.

These worktrees belong to agent sessions and hold older copies again whenever their branches are rebased elsewhere, so this is the normal state for this user, not an exception.

## Clarifications

### Session 2026-12-12

- Q: Should debaser update worktrees that hold older copies without `--in-worktree`? → A: No. Spec 008 decided that only `--in-worktree` changes another worktree's files, and an agent session working in such a worktree would see its files change under it.
- Q: Should commits be matched by their message alone? → A: No. That would treat a commit amended with new work as an older copy, and taking `origin`'s copy would drop that work.
- Q: Should there be a separate command that updates all held worktrees? → A: No. The user prefers a report plus a command over more automation, and `--in-worktree` is already that switch.
- Q: Should plain (non-live) output print the same short per-branch line during the run as the live row, with the commands only in the end block? → A: Yes; plain output and the live view say the same per-branch line, and the commands appear only in the end block.
- Q: What do the free-text fields of `--json` output and `result.json` (a rebase result's reason, a note's or warning's detail) carry for these branches? → A: A self-contained text that still includes the commands, with absolute worktree paths, because agents read it from any directory; only the human views (rows, plain lines, end block) are shortened. (Corrected during planning, research R7: `--json` and `result.json` carry none of these texts today, so they stay unchanged; the self-contained texts live only in the internal `run.json`.)
- Q: Which form do worktree paths take in `report.md`, which is read after the run and from anywhere? → A: Absolute paths; the relative form is only for output in the terminal where debaser ran (plain output, live view, `status`).
- Q: Where does the end block go when a build stops (a stop with its own layout from spec 007)? → A: Into `report.md` and `debaser status`; the stop's terminal output keeps its spec 007 layout, so a stop is not crowded with unrelated commands.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Notes say what the build uses and give commands that can be pasted (Priority: P1)

The user runs `debaser build` in a checkout where some own branches are older copies held in worktrees and one has really diverged. During the run, each such branch takes one short row that says which copy the build uses: older copies as a dim note, the divergence as an amber warning. No row carries a path or a command. When the run ends, one block lists what is left to do, with each command on a line of its own, short enough to copy and paste as it is.

**Why this priority**: It affects every run in this user's setup, and it was the user's direct complaint: the notes are noisy, don't say whether something is wrong, and the commands can't be copied.

**Independent Test**: In a test world with two own branches held as older copies in worktrees and one diverged own branch, run a build with the live view at 100 columns; each of the three rows fits on one line without a command, the divergence row is in the warning color, and the end block lists the commands, each on its own line, each of which runs successfully when pasted in the directory the build ran in.

**Acceptance Scenarios**:

1. **Given** an own branch that is an older copy held in a worktree, **When** the live view shows its row in the rebase stage, **Then** the row says the build uses `origin`'s copy, in the dim note style, without a path, commit id or command.
2. **Given** an own branch that has really diverged from `origin`, **When** the live view shows its row, **Then** the row says the build uses the local copy and how many local-only commits it has, in the warning style, without a command.
3. **Given** a run that left older copies or divergences behind, **When** the run ends (plain output, live view end card, and `report.md`), **Then** one block lists, per branch, a line that says what the command does followed by the command alone on its own line, and nothing else on that line.
4. **Given** a worktree inside the directory debaser was run from, **When** a command in the terminal output names it, **Then** the path is relative to that directory, and commit ids are short; `report.md` names the same worktree by its absolute path.
5. **Given** the same checkout, **When** the user runs `debaser status`, **Then** the same short wording and the same command lines appear.

---

### User Story 2 - A rebased branch is recognized even when its surroundings changed (Priority: P2)

Another machine rebased an own branch onto a newer upstream and force-pushed it. Upstream had changed lines right next to the branch's changes, so the rebased commits show different context, but they add and remove exactly the same lines. debaser recognizes the local branch as an older copy and treats it like any other older copy, instead of building the stale local copy as a divergence.

**Why this priority**: It decides which code the build contains. Treated as a divergence, the old local copy is built, and its conflicts with upstream have to be resolved again (four conflicts for one branch in the user's run).

**Independent Test**: In a test world, change upstream next to an own branch's change, rebase the branch onto it in a second clone and force-push; in the first clone, the build treats the branch as an older copy. Then amend the local commit with an additional changed line; the build treats it as a divergence.

**Acceptance Scenarios**:

1. **Given** a local commit whose message and added and removed lines match a commit on `origin`'s side, while its context lines differ, **When** debaser compares the branch with `origin`, **Then** the commit counts as having an equivalent, and a branch with only such commits is an older copy.
2. **Given** a local commit amended with a new or changed added or removed line, **When** debaser compares, **Then** the commit has no equivalent and the branch has diverged.
3. **Given** a rebase on `origin`'s side whose conflict resolution changed the commit's own added or removed lines, **When** debaser compares, **Then** the branch has diverged, as before.

---

### User Story 3 - `--in-worktree` brings worktrees with older copies up to date (Priority: P3)

The user runs `debaser build --in-worktree` (or `debaser rebase --in-worktree`). For each own branch that is an older copy checked out in a worktree with committed tracked files, debaser moves the branch and that worktree to `origin`'s copy, then rebases it there like any other branch that `--in-worktree` rebases. Afterwards the branch, the worktree and `origin` agree, and no note about an older copy remains.

**Why this priority**: It is what the user expected the flag to do, and it removes the notes for good in their setup; without it the user can still run the printed commands (User Story 1).

**Independent Test**: In a test world with an own branch checked out in a clean worktree at an older copy of `origin`'s commit, run `build --in-worktree`; the worktree ends at the rebased version of `origin`'s copy, the row reports that the worktree took `origin`'s copy and was rebased, and the end block lists for that branch only the command that undoes the move (FR-007, FR-016), no command that updates the worktree. Run the same without `--in-worktree`; nothing in the worktree changes.

**Acceptance Scenarios**:

1. **Given** an own branch that is an older copy, checked out in a worktree whose tracked files are committed, **When** the user runs a build or rebase with `--in-worktree`, **Then** debaser moves the branch and the worktree to `origin`'s copy, reports it with the command that undoes it, and then treats the branch like any branch `--in-worktree` rebases.
2. **Given** the same worktree with uncommitted changes to tracked files, **When** the run reaches it, **Then** debaser does not touch it, the row says so in one short line, the build merges `origin`'s copy, and the end block gives the command that updates the worktree once its changes are stashed.
3. **Given** the same branch without `--in-worktree`, **When** the run reaches it, **Then** nothing in the worktree changes, and the build merges `origin`'s copy (spec 008, FR-003).

---

### Edge Cases

- **A worktree in the middle of a rebase or bisect** holding the branch: never moved, also with `--in-worktree`; the row says the worktree is busy, and the end block says to finish or abort that rebase or bisect first, then gives the command that updates the worktree.
- **Untracked files in the worktree that `origin`'s copy would overwrite**: moving fails; the branch is left alone with git's error, the build merges `origin`'s copy, and the end block gives the command (spec 008, FR-005a).
- **`origin`'s copy is already on top of upstream** (nothing to rebase): with `--in-worktree`, the worktree is still moved to `origin`'s copy, and no rebase follows.
- **`--rebase off` with `--in-worktree`**: `--in-worktree` has no effect when rebasing is off, as before; a held older copy is merged at `origin`'s commit and appears in the end block.
- **The rebase after an in-worktree move fails or leaves no commits**: debaser puts the branch back at the commit the rebase started from, as `--in-worktree` does today, which is `origin`'s copy; the move itself stays, and its report line gives the undo command.
- **A commit with no added or removed text lines** (an empty commit, a mode change, a binary file): it is compared by its whole change, as before this feature.
- **A commit with text lines and other changes** (a binary file, a mode change, a created or deleted file next to the text change): the other changes count in full (FR-001); a local amendment that adds or changes one of them is a divergence.
- **A file renamed or moved on `origin`'s side**: the same lines in a different file are a different change; the branch has diverged.
- **A local amendment that only moves an added or removed line to another place in the same file**, without changing its text: line numbers and context do not count (FR-001), so the commit counts as having an equivalent and the branch may be moved. This is an accepted limit; the move's undo command (FR-007, spec 008 FR-004) and git's reflog keep the old commit.
- **Upstream removed the line between two of the commit's changes**: the changes may then show in another order; the commit has no equivalent and the branch has diverged, which never loses work.
- **A worktree outside the directory debaser was run from**: the command uses its absolute path.
- **A short commit id that would be ambiguous** in the repository: the command uses a longer id that git resolves to exactly that commit.
- **A run stopped and continued**: a worktree moved before the stop stays moved and is not reported twice.
- **Older copies and divergences in `debaser status` with rebasing off in the patch list**: status shows no own-branch state, as before (spec 008, FR-009).

## Requirements *(mandatory)*

### Functional Requirements

**Recognizing older copies**

- **FR-001**: A local commit MUST count as having an equivalent on `origin`'s side when a commit there has the same message and the same change apart from unchanged context lines and line numbers: the same files, the same file-level changes (a file created or deleted, a mode change, a binary file's data), and the same added and removed lines in each file, in the same order. Unchanged context lines and line numbers MUST NOT count; everything else in the change counts as it does since spec 008. Added and removed lines compare exactly, whitespace and line endings included, as debaser compares changes since spec 008. Each commit on `origin`'s side matches at most one local commit, as before.
- **FR-002**: A commit without added or removed text lines (an empty commit, a mode-only change, a binary change) MUST be compared by its whole change, as spec 008 does.
- **FR-003**: FR-001 and FR-002 MUST apply wherever debaser decides whether a branch is an older copy: the rebase phase, the fetch with rebasing off, and `debaser status`. Everything spec 008 does with an older copy applies to the branches FR-001 now recognizes.

**`--in-worktree` and older copies**

- **FR-004**: With `--in-worktree`, an own branch that is an older copy of `origin`'s and is checked out in a worktree MUST be moved to `origin`'s commit together with that worktree's files, when that worktree's tracked files are committed. The move keeps untracked files and refuses to overwrite them, as `git reset --keep` does. After the move, the branch MUST be handled in that worktree like any branch `--in-worktree` rebases: rebased there when the rebase mode rebases it, otherwise left at `origin`'s copy. The move happens in both cases.
- **FR-005**: A worktree with uncommitted changes to tracked files, or one that is rebasing or bisecting the branch, MUST NOT be touched. The branch is left alone, and the build merges `origin`'s commit for it (spec 008, FR-003).
- **FR-006**: When the move fails, debaser MUST leave the branch and the worktree as they were, keep git's error for the end block, merge `origin`'s commit for the branch, and go on with the run (spec 008, FR-005a).
- **FR-007**: Each in-worktree move MUST be reported like spec 008's moves (old and new commit), and the end block MUST give the command that undoes it (`git -C <worktree> reset --keep <old commit>`). `debaser rollback` does not undo it, as it does not undo a rebase.
- **FR-008**: Without `--in-worktree`, or with rebasing off, debaser MUST NOT change any worktree's files for this feature (spec 008, FR-003, unchanged).

**Live rows**

The rows in FR-009 to FR-012 are the branch's row in the rebase stage, or, with rebasing off, the patch's row in the stage that fetches the patches (as spec 008, FR-004). In a `rebase` run, which builds nothing, they say what a build uses.

- **FR-009**: The row of an own branch that is an older copy and was not moved MUST say, in the dim note style, that the build uses `origin`'s copy, plus at most a short reason when debaser could not update it (for example uncommitted changes or a busy worktree). Proposed wording: `older copy, building origin's`.
- **FR-010**: The row of a branch moved in its worktree (FR-004) MUST say that it took `origin`'s copy and, when it was rebased, that it was rebased, like the row of a moved branch that was not checked out (spec 008, FR-004).
- **FR-011**: The row of a branch that has really diverged MUST say, in the warning style, that the build uses the local copy and how many local-only commits it has. Proposed wording: `diverged, building your local copy (1 local-only commit)`.
- **FR-012**: A live row for these cases MUST NOT contain a path, a full commit id or a command, so that each fits on one line of a 100-column live view next to a branch name of up to 30 characters. The per-branch line plain output prints during the run MUST say the same as the live row, without a path or command.

**The end block**

- **FR-013**: When a run leaves at least one held older copy or divergence, or moved at least one branch (spec 008, or FR-004), it MUST print one block, after the run's other notes and before the report path, that lists per branch: what the build used, then for each way out a line saying what the command does, followed by a line with the command alone (indented, nothing after it). For a divergence the block MUST also list the local-only commits (short id and subject, at most five, then the number of the others), and give both ways out (take `origin`'s copy, keep the local commits). debaser MUST NOT wrap, cut or shorten a command line in any view at any width; the terminal may wrap it on screen.
- **FR-013a**: In the human end-of-run output (plain output, the live view's end card, `report.md`), the block MUST replace what these branches print there today: the older-copy notes with their update command, the divergence's lines under the rebase result and under the merge phase's warning, and the undo command at the end of a move's line. Each branch appears once in the block, also when both the rebase phase and the merge phase saw it, and each command appears once in the run's human output. The self-contained texts stay in the JSON outputs (FR-019).
- **FR-014**: The block MUST appear the same way in plain output, at the end of the live view, and in `report.md`. When a run stops (a build or a rebase run, spec 007), the block MUST appear in `report.md` and in `debaser status`, and the stop's terminal output MUST keep its spec 007 layout.
- **FR-015**: In terminal output (plain output, the live view, `debaser status`), a command MUST name a worktree by its path relative to the directory debaser was run from when the worktree lies inside that directory, and by its absolute path otherwise; `report.md` MUST always use absolute paths. It MUST name commits by a short id that git resolves to exactly that commit in the repository, never by a branch name such as `origin/<branch>`. The commands otherwise keep the forms spec 008 defined (FR-008 there), shell-quoted the same way.
- **FR-016**: A branch moved by the run (spec 008, or FR-004) MUST appear in the block only with its undo command; a branch that needs nothing MUST NOT appear.

**Status**

- **FR-017**: `debaser status` MUST use the same short wording, the same severity (an older copy is not shown as a warning, a divergence is) and the same command lines as the end block, for the older copies and divergences it reads at that moment; the undo commands of a stopped run's moves are in that run's `report.md`. For an older copy checked out in a worktree (not one being rebased or bisected there) it MUST also say that `--in-worktree` updates that worktree once it has no uncommitted changes.

**Severity**

- **FR-018**: An older copy that was left alone MUST NOT make a run end as having problems; a real divergence keeps doing so wherever a left-alone branch does today (the end card of a `rebase` run says "with problems"; a build's does not; exit codes are not affected). The rebase stage's summary line and the end card's branch counts MUST count held older copies apart from the branches left alone, and not in the warning color.

**Compatibility**

- **FR-019**: The structure of `--json` output, `result.json` and `status --json`, and every exit code, MUST stay as they are. A branch moved in its worktree MUST carry spec 008's optional `replacedLocal` field wherever a moved branch does. No public JSON output carries these free texts (research R7); the run's internal state (`run.json`, kept while a run is stopped) MUST keep everything the end block needs to print the commands (the structured held, divergence and move data, with absolute worktree paths), and may gain optional fields; its free-text notes and warnings may be shortened like the human output.
- **FR-020**: Parity scenarios whose output contains these notes MUST be re-recorded on purpose, with the reason in the parity notes, as specs 007 and 008 did; every other scenario keeps its recorded output byte for byte.

**Documentation**

- **FR-021**: The user guide (`user/own-branches.adoc`, `user/status.adoc`) MUST explain what `--in-worktree` does for older copies held in worktrees, what each row and the end block mean, and that a rebase past changed surroundings counts as an older copy.

### Key Entities

- **Older copy**: an own branch whose every local commit since the common base with `origin/<branch>` has an equivalent there (FR-001, FR-002).
- **Held older copy**: an older copy checked out in a worktree, or being rebased or bisected there, that the run did not move.
- **Real divergence**: an own branch with at least one local commit that has no equivalent on `origin/<branch>`.
- **End block**: the one list at the end of a run (and in `report.md` and `status`) of what is left to do for held older copies and divergences, and of the undo commands of the run's moves, with copyable commands (FR-013, FR-016).

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In a test world modeled on the user's run (five own branches held as older copies in clean worktrees, two rebased past changed surroundings), a single `build --rebase all --in-worktree` leaves no older-copy or divergence note, and every one of the seven worktrees or branches ends at the rebased version of `origin`'s copy.
- **SC-002**: In the same world without `--in-worktree`, at 100 columns, each of these branches takes exactly one row in the rebase stage, and no row contains a path or a command (today: three rows each, cut off).
- **SC-003**: Every command printed in the end block runs successfully when pasted as one line in the directory debaser was run from, and does what its label says, in every recorded test.
- **SC-004**: No local-only work is lost: a branch with at least one new local commit, or a local commit amended with a new or changed added or removed line or file-level change, is never moved, in every recorded test (spec 008, SC-002, kept; the accepted limit for an amendment that only moves a line is in Edge Cases).
- **SC-005**: From the live row alone, a reader can tell whether the build used `origin`'s copy or the local copy for each of these branches.
- **SC-006**: Every parity scenario without an older copy or divergence keeps its recorded output byte for byte.

## Assumptions

- "Adds and removes the same lines" compares the text of the added and removed lines and the files they belong to; it ignores the unchanged lines git shows around them and the line numbers. This tells a rebase past changed surroundings apart from an amended commit, because an amendment that changes the code changes an added or removed line (except an amendment that only moves a line, see Edge Cases).
- git's own patch id includes context lines, so git no longer finds every candidate pair for FR-001. Only a commit on `origin`'s side whose message equals a local commit's message can be an equivalent, so only those pairs need their changes compared; the check's cost then does not grow with the number of upstream commits between the two bases.
- `--in-worktree` keeps its current preconditions (tracked files committed) and its current failure handling (put the branch back at the commit the rebase started from); this feature only adds the move to `origin`'s copy before it.
- The main checkout counts as a worktree in the same way it does for `--in-worktree` today.
- The exact wording of rows and block headings is set in the plan and pinned by tests; the proposed wording in FR-009 and FR-011 shows the intent.
- debaser has a single user (the maintainer); no setting turns any of this off, as for spec 008.
