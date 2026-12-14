# Feature Specification: A clear end of a build, `debaser push`, reviewed agent fixes, and clickable links

**Feature Branch**: `013-clear-build-ending`

**Created**: 2026-12-13

**Status**: Draft

**Input**: Brainstorm `brainstorm/12-clear-build-ending.md` (approach A, one feature). In a terminal without `--verbose`, the end of a build or `rebase` run is short: a prominent "needs you" section (most severe first, one line per cause, one command each), a dimmed "done for you" section, and a pointer to the details; without a terminal or with `--verbose`, the full details, tidied. `debaser status` follows the same rule and gets `--verbose`. A new `debaser push` pushes everything still waiting. Own branches with agent fixes are held back from every push until the user accepts the fixes (`debaser push <branch>`, a prompt in a terminal, or `--accept-fixes`); a printed command rejects them. Every PR and remote branch in terminal output is a clickable link, and patch names use `list`'s colors everywhere.

## Background

The maintainer's corgi build of 2026-12-13 (`debaser build --rebase all --in-worktree --push`) ended with about 70 lines after the stage bars. They said three things, in no order:

1. **Nothing was pushed, for one reason.** The SSH agent refused to sign, so all ten pushes failed (nine rebased own branches and the build branch). The output showed nine `push of <branch> refused (<log path>)` lines with `retry: git push --force-with-lease=…` commands carrying two 40-character commit ids each, wrapped in the middle of paths. The cause appeared once, at the bottom (`warning: push to origin failed: …`); the live card's list drops the reason that the plain summary has.
2. **Two branches needed a review.** `review <branch>: the harness fixed its checks in <commit>`: the agent had changed code on those branches. The guide says the user should review such fixes before pushing, but `build --push` pushes them anyway, and there is no way to accept or reject a fix.
3. **Routine work was listed twice.** Eight older copies moved to origin's copy (spec 011) appeared as `took origin's copy of …` lines and again in the `own branches:` block with undo commands, about 30 lines for work that needed nothing.

`debaser status` repeated the push problem as nine raw `git push` commands, though `debaser rebase --push` pushes every branch waiting for a push. Links exist only in the PATCH column of `status` and `list` and on the live view's patch rows; `list` colors patches by kind (PRs cyan, own branches blue, fork branches magenta), `status` does not.

## Clarifications

### Session 2026-12-13

- Q: Should the single "push everything" command be `debaser rebase --push` plus a raw `git push` for the build branch, or a new command? → A: A new `debaser push` (user's choice).
- Q: How does the user accept or reject an agent's fix? → A: Pushing accepts: a branch with unaccepted fixes is held back from every push; `debaser push <branch>` accepts its fixes and pushes it; a printed command rejects them (user's choice). A `debaser review` command and hints-only were rejected.
- Q: Should fixes be acceptable without asking? → A: Yes, with `--accept-fixes` on `build`, `rebase` and `push` (name chosen over `--auto-accept`, `--trust-fixes`, `--push-fixes`, `--yes`).
- Q: When are the detailed messages shown? → A: Only when standard output is not a terminal, or with `--verbose` (user's requirement).
- Q: In a terminal with `--verbose`, what does the end of a run look like? → A: The live view stays as it is during the run; after the end card's bars and counts, the details take the place of the short ending.
- Q: When do two refused pushes or failures count as the same cause? → A: When their refusal line (git's first refusal or error line, as shown today) is the same text once the branch name is left out.
- Q: What does the reject command do when the user committed on the branch after the agent's fixes? → A: When the fix commits are the newest commits of the branch, the details give the `reset --keep` command; otherwise they list the fix commits and say to drop them with `git rebase -i <commit before the first fix>`, since a reset would also drop the user's commits.
- Q: What does `status --verbose` show? → A: Today's per-branch hints, each pointing to `debaser push <branch>` instead of a raw `git push` command.
- Q: Where do spec 011's end block entries go in the short ending? → A: Moves to origin's copy and older copies left in their worktrees are counted under "done for you"; a real divergence is a "needs you" item (amber) that counts the branches and points to the details for the two ways out; every per-branch command of the block stays in the details and `report.md`.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - The end of a build says what needs me, briefly (Priority: P1)

The user runs a build in a terminal. When it ends, they see the stage bars and counts, then a prominent "needs you" section with one line per cause, most severe first, each with the one command that addresses it, then a dimmed "done for you" section with counted lines, and one line saying where the details are. Nothing in the short ending is a per-branch list, a log path, an undo command or a 40-character commit id.

**Why this priority**: It is the user's complaint: the end of the corgi build could not be read.

**Independent Test**: In a test world where nine own branches are rebased and every push is refused with the same reason, two branches got agent fixes, and eight older copies were moved, a build with the live view ends with one "needs you" line for the refused pushes (naming the reason and `debaser push`), one for the fixes to review, and one "done for you" line counting the moves; the same run without a terminal prints the details.

**Acceptance Scenarios**:

1. **Given** a build in a terminal without `--verbose` that left work for the user, **When** it ends, **Then** a "needs you" header appears in bold with a marker, colored by its most severe item (red when something failed, amber otherwise), followed by its items ordered by severity, each marked `✗` (red) or `!` (amber) with one command.
2. **Given** several items with the same cause (pushes refused with the same reason), **When** the ending is printed, **Then** they form one item that names the cause, the number of branches and one command.
3. **Given** routine work (moves to origin's copy, tests that passed on retry, pushes that worked), **When** the ending is printed, **Then** it appears in a dimmed "done for you" section marked with a green `✓` as counted lines, without per-branch commands.
4. **Given** any short ending, **When** it is printed, **Then** its last line points to the details: `report.md` and `--verbose`.
5. **Given** the same run with standard output not a terminal, or with `--verbose`, **When** it ends, **Then** the details are printed: every per-branch line, each fact once, the reason of every refused push, and every command whole.

---

### User Story 2 - One command pushes what is waiting (Priority: P1)

After a run whose pushes failed (or a run without `--push`), the user runs `debaser push`. It pushes every own branch whose rebase is waiting for a push, with a lease as today, and the build branch when the last build ran with `--push` and did not push it.

**Why this priority**: The short ending and `status` point to it; without it the "needs you" item has no one command.

**Independent Test**: In a test world with three rebased own branches whose pushes were refused and a build branch whose push failed, `debaser push` pushes all four and `status` shows no branch waiting for a push.

**Acceptance Scenarios**:

1. **Given** own branches waiting for a push, **When** the user runs `debaser push`, **Then** each is pushed to origin with a lease on the commit origin had when the branch was rebased, and `status` no longer shows it as waiting.
2. **Given** a last build run with `--push` whose push of the build branch failed, **When** the user runs `debaser push`, **Then** the build branch is pushed too.
3. **Given** `debaser push <branch>...`, **When** it runs, **Then** only the named branches are pushed.
4. **Given** nothing waiting, **When** the user runs `debaser push`, **Then** it says so and changes nothing.
5. **Given** a push that is refused, **When** `debaser push` ends, **Then** it reports the branch and the reason, keeps the branch waiting, and ends with the refused-push exit code.

---

### User Story 3 - An agent's fix waits for my review (Priority: P2)

The agent fixed a failing check on a rebased own branch. That branch is not pushed by `build --push`, `rebase --push` or a plain `debaser push` until the user accepts the fix. The "needs you" section lists such branches with `git show <id>` for each fix. `debaser push <branch>` accepts and pushes; in a terminal, a plain `debaser push` asks per branch; a printed command rejects the fixes.

**Why this priority**: The guide promises a review before pushing, but nothing waits for it today.

**Independent Test**: In a test world where the stand-in harness fixes a check on one rebased own branch, `build --push` pushes the other branches but not that one, and the ending lists it with `git show <id>`; `debaser push <branch>` then pushes it.

**Acceptance Scenarios**:

1. **Given** a rebased own branch with agent fix commits, **When** a build or `rebase` runs with `--push`, **Then** that branch is not pushed, and the "needs you" section lists it with one `git show <id>` per fix and the commands to accept or to see how to reject.
2. **Given** such a branch, **When** the user runs `debaser push <branch>`, **Then** its fixes count as accepted and it is pushed.
3. **Given** such a branch and a terminal, **When** the user runs a plain `debaser push`, **Then** it asks once per such branch, naming its fix commits, and pushes it only on yes.
4. **Given** such a branch and no terminal, **When** a plain `debaser push` runs, **Then** it does not ask, skips that branch with a note naming it, and pushes the rest.
5. **Given** such a branch, **When** the user runs the printed reject command, **Then** the fix commits are gone from the branch, the rebase stays, and the branch is still waiting for a push.

---

### User Story 4 - Accepting fixes without being asked (Priority: P3)

The user (or an agent, or CI) passes `--accept-fixes` to `build`, `rebase` or `push`. Branches with agent fixes are pushed like any other, and the fixes are listed under "done for you" so they can still be looked at.

**Why this priority**: It keeps unattended runs possible once fixes are held back by default.

**Independent Test**: The world of User Story 3 with `build --push --accept-fixes`: every branch is pushed, and the ending's "done for you" lists the branch with its fix commit.

**Acceptance Scenarios**:

1. **Given** `--accept-fixes` on a build or `rebase` with `--push`, or on `debaser push`, **When** it runs, **Then** branches with agent fixes are pushed without asking.
2. **Given** such a push, **When** the ending is printed, **Then** "done for you" lists the branches pushed with the agent's fixes and their fix commits.

---

### User Story 5 - Every PR and remote branch is clickable and colored (Priority: P3)

In a terminal, every mention of a PR or a remote branch can be clicked: in the live rows, the end card and short ending, the details, the `own branches:` block, the `status` table, its hints and Conflicts section, and `list`. Patch and branch names use `list`'s colors everywhere.

**Why this priority**: It saves copying names into a browser; it does not change what the user has to do.

**Independent Test**: Run `status`, `list` and a build with standard output as a terminal; every PR number and branch name in their output carries a link to its page and the color of its kind; the same runs without a terminal carry no escape codes.

**Acceptance Scenarios**:

1. **Given** terminal output that names a PR, **When** it is printed, **Then** the name links to the PR's page.
2. **Given** terminal output that names an own branch or the build branch, **When** it is printed, **Then** the name links to that branch's page on origin.
3. **Given** a commit id of a commit that is on origin, **When** it is printed in terminal output, **Then** it links to the commit's page there.
4. **Given** output that is not a terminal, **When** anything is printed, **Then** it contains no escape codes, as today.
5. **Given** `report.md`, **When** it is written, **Then** PRs, branches and pushed commits in it are Markdown links.
6. **Given** a patch or branch name in terminal output, **When** it is printed, **Then** it has the color of its kind as in `list` (PRs cyan, own branches blue, fork branches magenta), the PATCH column of `status` included.

---

### User Story 6 - `status` is short too (Priority: P3)

`debaser status` in a terminal shows its table and short hints (for example `9 rebased branches wait for a push: debaser push`); `debaser status --verbose`, or `status` without a terminal, shows the per-branch hints with their commands.

**Why this priority**: The same reading problem, on a smaller scale.

**Independent Test**: In the world of User Story 2, `status` in a terminal shows one hint line for the waiting branches; `status --verbose` lists each branch.

**Acceptance Scenarios**:

1. **Given** several own branches waiting for a push, **When** the user runs `status` in a terminal, **Then** one hint names their number and `debaser push`.
2. **Given** the same, **When** the user runs `status --verbose` or `status` without a terminal, **Then** each branch gets its own hint line with its details.

---

### Edge Cases

- **A run with nothing for the user**: no "needs you" section; a "done for you" section when anything is worth counting, and the line pointing to the details.
- **A stopped run** (spec 007): the stop keeps its own layout; the short ending applies to runs that end.
- **A failed build** (exit other than 0 without a stop): its failure is the first "needs you" item.
- **Different refusal reasons**: one item per distinct reason, each with its branches counted.
- **The user committed on a branch after the agent's fix**: the fix commits are still listed; the details list them and say to drop them with `git rebase -i <commit before the first fix>` instead of giving a reset that would drop the user's commits (FR-015).
- **A branch with fixes whose push is accepted but refused**: it stays waiting with its fixes accepted; the next `debaser push` does not ask again.
- **A branch with unaccepted fixes that a later run rebases again** (upstream moved before the user decided): it stays held back with its fixes unaccepted (FR-012a).
- **`--accept-fixes` without `--push` on a build**: the flag only takes effect where a push happens (a yes to the run's push question in a terminal); otherwise nothing is pushed and the fixes stay unaccepted.
- **A branch named on `debaser push` that is not waiting**: it is reported as having nothing to push.
- **A name on `debaser push` that is neither an own branch of the patch list nor the build branch**: refused as a usage error; nothing is pushed (FR-009a).
- **`debaser push` while a run is running or stopped**: refused, as `debaser publish` is (FR-009a).
- **A link target that cannot be determined** (no origin URL, a remote that is not on a forge debaser knows): the name is printed without a link.
- **A terminal that does not support OSC 8**: modern terminals show the text; the feature relies on terminals ignoring the link part, as the existing links already do.
- **A narrow terminal**: the short ending's lines may wrap; commands in it are never cut by debaser.

## Requirements *(mandatory)*

### Functional Requirements

**Detail levels**

- **FR-001**: The end of a build or `rebase` run, also one that `continue` resumed, MUST be the short ending (FR-003 to FR-007) when standard output is a terminal and `--verbose` is not given, and the details (FR-008) otherwise. In a terminal with `--verbose`, the live view stays as it is during the run, and the details follow the end card's bars and counts in place of the short ending.
- **FR-002**: `debaser status` MUST accept `--verbose` and follow the same rule: short hints in a terminal without `--verbose` (FR-021), per-branch hints otherwise.

**The short ending**

- **FR-003**: The short ending MUST keep the stage bars, timings and counts the end card has today, then a "needs you" section when anything needs the user, then a "done for you" section when anything is worth counting, then one line pointing to the details (`report.md`, and `--verbose`).
- **FR-004**: The "needs you" header MUST be bold, carry a marker, and take the color of its most severe item: red when an item is a failure, amber otherwise. Each item MUST be marked `✗` (red) for a failure or `!` (amber) for something to look at.
- **FR-005**: Items MUST be ordered by severity, failures first, and MUST each name the cause and at most one command; the one exception is the item for agent fixes to review (FR-013). Items with the same cause MUST be one item that counts the branches; two failures have the same cause when their refusal or error line (git's first refusal or error line, as shown today) is the same text once the branch name is left out.
- **FR-005a**: The short ending MUST NOT leave out anything that needs the user. Failures (`✗`): a failed run, refused or failed pushes (own branches and the build branch), branches not rebased, a failed after-build command, a refused or failed publish. Items to look at (`!`): agent fixes to review (FR-013), real divergences (FR-007), rebased branches a run without `--push` left waiting for a push (one item with `debaser push`), and, in a `rebase` run, the other branches it left alone that its end card lists today (older copies are counted under "done for you", FR-007).
- **FR-006**: A refused push's item MUST name the refusal reason (git's refusal line); its log path is in the details (FR-008).
- **FR-007**: The "done for you" section MUST be dimmed with a green `✓` and hold counted lines for routine work: moves to origin's copy, older copies left in their worktrees (the build used origin's copy), tests that passed only on retry, pushes that worked, branches pushed with accepted fixes. A real divergence (spec 011) is a "needs you" item (amber) that counts the branches and points to the details for its two ways out. It MUST NOT hold per-branch commands. The short ending MUST NOT contain log paths, undo commands or 40-character commit ids. For the short ending, this replaces spec 011's rule that the end card shows the own-branch block (spec 011 FR-013); the details and `report.md` keep the block.

**The details**

- **FR-008**: The details MUST list each per-branch fact once (moves, rebases, refused pushes with their reason and log path, fixes, held-back branches, the spec 011 end block's entries), with every command whole and never wrapped or cut by debaser. A branch waiting for a push (refused, or not pushed by a run without `--push`) MUST point to `debaser push <branch>` instead of a raw `git push` command; the commands of the spec 011 block (a divergence's ways out) stay as they are. `report.md` MUST always contain the details.

**`debaser push`**

- **FR-009**: A new command `debaser push [--accept-fixes] [<branch>...]` MUST push every own branch whose rebase is waiting for a push, with the same lease as today's push, and the build branch when it is waiting: the last build debaser finished ran with `--push`, its push of the build branch did not succeed, the build branch is still at that build's tip, and it has not been pushed since. Named branches restrict it to those.
- **FR-009a**: `debaser push` MUST refuse to run while a run is running or stopped, as `debaser publish` does (exit 1): a stopped run pushes its rebased branches with its own leases when it ends. It MUST refuse a name that is neither an own branch of the patch list nor the build branch (exit 1, nothing pushed).
- **FR-010**: `debaser push` MUST report each branch pushed or refused (with the reason), keep a refused branch waiting, and end with exit 0 when everything named or waiting was pushed or held back for review, and with the refused-push exit code (1, as `rebase --push` today) when a push was refused.
- **FR-011**: When nothing is waiting, `debaser push` MUST say so and change nothing.

**Agent fixes**

- **FR-012**: An own branch with agent fix commits whose fixes are not accepted MUST NOT be pushed by any push of a build or `rebase` run (with `--push`, or after a yes to the run's push question in a terminal) or by a plain `debaser push`. It stays waiting for a push.
- **FR-012a**: debaser MUST keep the record of a waiting branch's fix commits, and whether they are accepted, until the branch is pushed, across runs: a later build, `rebase` or `debaser push` holds the branch back as the run that made the fixes did (today the fixes are only in that run's rebase result). A later run that rebases such a branch again MUST NOT lose its unaccepted fixes: it stays held back until they are accepted.
- **FR-013**: Such branches MUST form one "needs you" item (amber) that names each branch with one `git show <id>` per fix commit, and says how to accept (`debaser push <branch>`) and where to find the reject command (the details).
- **FR-014**: `debaser push <branch>` MUST accept that branch's fixes and push it. A plain `debaser push` in a terminal MUST ask once per such branch, naming its fix commits, and push it only on yes; without a terminal it MUST NOT ask, MUST skip such branches with a note naming them, and push the rest.
- **FR-015**: The details and `report.md` MUST give, per such branch, a command that drops its fix commits and keeps the rebase, run in the branch's worktree when it has one (`git -C <worktree> reset --keep <commit before the first fix>`), otherwise `git branch -f <branch> <commit before the first fix>`, when the fix commits are the newest commits of the branch. When the branch has other commits after the first fix, they MUST instead list the fix commits and say to drop them with `git rebase -i <commit before the first fix>`. debaser MUST NOT keep a "rejected" state: after either command the branch is still waiting for a push, without the fixes, and has no fixes left to accept, because its recorded fix commits are no longer on it.
- **FR-016**: A branch's fixes count as accepted once accepted by FR-014 or FR-017, including when the following push is refused; a pushed branch's fixes leave "needs you".
- **FR-017**: `build`, `rebase` and `push` MUST accept `--accept-fixes`, which accepts every agent fix of the branches they push, without asking. Their fixes MUST be listed under "done for you" with the branches and fix commits. A run that `continue` resumes keeps the `--accept-fixes` it was started with, as it keeps `--push`.

**Links and colors**

- **FR-018**: In terminal output, every mention of a PR MUST be an OSC 8 link to the PR's page, and every mention of an own branch or the build branch MUST link to its page on origin, wherever it appears: live rows, the end card and short ending, the details, the `own branches:` block, push lines, the `status` table, its hints and Conflicts section, and `list`. A fork branch MUST link to its page on its fork, as the PATCH column does today. A commit id of a commit known to be on origin MUST link to its page there.
- **FR-019**: Output that is not a terminal MUST contain no escape codes, as today; links and colors are on only when standard output is a terminal with colors, as today. `report.md` MUST use Markdown links for PRs, branches and commits known to be on origin. When no page can be determined for a name, it MUST be printed without a link.
- **FR-020**: Patch and branch names in terminal output MUST use `list`'s colors by kind (PRs cyan, own branches blue, fork branches magenta), the PATCH column of `status` included. The build branch keeps its current style.

**Status**

- **FR-021**: `status` in a terminal without `--verbose` MUST group hints of the same kind into one line with a count and one command (for example `9 rebased branches wait for a push: debaser push`). For branches waiting for a push it MUST point to `debaser push` instead of raw `git push` commands in every view; the commands of the spec 011 block (a divergence's ways out) stay as they are. With `--verbose` or without a terminal, `status` shows today's per-branch hints, each pointing to `debaser push <branch>`.
- **FR-021a**: Because `debaser push <branch>` accepts fixes without asking, `status` MUST name a waiting branch with unaccepted agent fixes as such in every view, with one `git show <id>` per fix commit. In a terminal without `--verbose`, these branches form one hint, like the agent-fix item of the short ending (FR-013); with `--verbose` or without a terminal, each branch's hint also gives the reject command of FR-015.

**Compatibility**

- **FR-022**: `--json` output, `result.json` and `status --json` MUST keep their structure; anything new is optional. Exit codes stay as they are, except that a build or `rebase` run whose only unpushed branches were held back for review MUST exit 0.
- **FR-023**: Parity scenarios whose output changes on purpose MUST be re-recorded with the reason in the parity notes (`specs/006-rust-port/parity-notes.md`); every other scenario keeps its output byte for byte.

**Documentation**

- **FR-024**: The guide MUST describe the short ending and the details, `debaser push`, reviewing, accepting and rejecting agent fixes, `--accept-fixes`, `status --verbose`, and the links; `debaser --help` and `--agent-help` MUST list `push`, `--accept-fixes` and `status --verbose`.

### Key Entities

- **Needs-you item**: one cause that needs the user, with its severity (failure or look-at), the count of branches or things it covers, and at most one command.
- **Done-for-you line**: one kind of routine work with its count.
- **Waiting push**: an own branch whose rebase is not pushed yet, or the build branch when FR-009 says it is waiting.
- **Agent fix**: a commit the harness made on a rebased own branch to make a check pass; accepted or not, and recorded until its branch is pushed (FR-012a).

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: For the corgi run's situation (nine refused pushes with one reason, two branches with fixes, eight moves), the short ending after the counts is at most 10 lines (today: about 70).
- **SC-002**: Every "needs you" item other than the agent-fix item (FR-013) carries at most one command, and every command in the short ending and the details is whole and valid: pasted into a shell in the test world, it runs without a usage or syntax error, in every recorded test.
- **SC-003**: No agent fix reaches its own branch on origin without being accepted (by naming, a yes, or `--accept-fixes`), in every recorded test, also when the push happens in a later run.
- **SC-004**: In terminal output of `status`, `list` and a build, every PR and branch name with a known page carries a link; output without a terminal carries no escape code.
- **SC-005**: Every parity scenario whose output is not changed on purpose keeps its recorded output byte for byte.

## Assumptions

- "Agent fix commits" are the commits recorded as the harness's fixes of a rebased branch (today's `fixes` of a rebase result); fixes made on the build branch during the merge phase are out of scope (they go to handoffs, as today).
- The lease of `debaser push` for an own branch is the same as today's rebase push (the commit origin had when the branch was rebased); for the build branch, today's `--force-with-lease`.
- The live view stays as it is during a run; only what is printed when it ends changes.
- "A terminal" in this spec (FR-001, FR-002, FR-021, FR-021a) is a terminal debaser draws in: standard output is a terminal, `NO_COLOR` is not set and `TERM` is not `dumb`, the condition under which it shows its live view, colors and links today. A terminal without colors has no live view and no end card, so it gets the details, as it gets plain output today (plan research R1).
- Page URLs are derived as today's links are (GitHub-style `pull/<n>`, `tree/<branch>`, `commit/<sha>` under the remote's web URL).
- A publish target (spec 009) is not pushed by `debaser push`; `debaser publish` stays the way to publish.
- The build branch is pushed as today with the build it holds, which merges the rebased own branches, unaccepted agent fixes included; holding fixes back applies to the pushes of own branches (FR-012), where open PRs show them.
- Accepting fixes through a patch list setting is out of scope; `--accept-fixes` is the only way to accept them without asking.
- debaser has a single user (the maintainer); held-back pushes need no migration.
