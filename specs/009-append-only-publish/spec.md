# Feature Specification: Publish builds to an append-only branch

**Feature Branch**: `009-append-only-publish`

**Created**: 2026-12-10

**Status**: Draft

**Input**: Brainstorm `brainstorm/09-append-only-publish.md`: "debaser keeps rebuilding the integration branch from upstream, and publishes each successful build as a snapshot commit on top of an append-only branch: the commit has the build's tree and two parents (the published head first, the build second), and is pushed without force. Opt-in per patch list; publish only after a fully successful run; no publish when nothing changed; a rejected push ends with exit 1; commits on the published branch that debaser did not make, and a first publish onto an existing branch, need explicit consent after debaser shows what the build would change; the publish commit message lists the upstream commit and the patches; rollback never touches the published branch; status, `--json` and `result.json` show the publication state."

## Background

Every `debaser build` recreates the integration branch from the upstream tip, merges the patches in order, and `build --push` sends it to origin with a force-push guarded by a lease. For one person running a patched build, that is the point: the patch list is the source of truth, and the branch can be thrown away and rebuilt at any time.

Teams that ship a downstream fork need the opposite from the branch their tools consume. A downstream `main` is permanent: CI systems build images from its commits and record those commit ids, release branches are cut from it, people open pull requests against it, and branch protection forbids force-pushes. Every push must be a fast-forward. Such teams usually run a nightly job that merges upstream into downstream `main`, with downstream-only changes committed straight onto `main`. That job fails on every content conflict, pushes without running any checks, and buries the carried changes in the history.

debaser already resolves conflicts with an agent, checks the result before anything lands, tells "upstream is broken" apart from "a patch is broken", and keeps the carried changes as an explicit list. This feature lets its output feed an append-only branch without giving up the rebuild model.

How a publish works, in git terms (for orientation; the plan decides the details):

```bash
git commit-tree <build>^{tree} -p <published head> -p <build> -m "<message with marker>"
git push <publish remote> <publish commit>:refs/heads/<published branch>   # no force
```

## Clarifications

### Session 2026-12-10

- Q: Which commits does debaser list as "not published by debaser", and how many does it show? → A: The commits after the newest publish commit of this patch list on the branch's first-parent history; when there is none, the commits on the branch that the build does not contain (at the check before building, which has no build yet: that upstream does not contain). debaser shows the 20 newest and counts the rest.
- Q: What exit code does a run give when a publish needs consent and does not get it? → A: A no to the question on a terminal ends with exit 0 (outcome "declined"); without a terminal and without `--adopt` the run ends with exit 1 (outcome "refused").
- Q: When a build on a terminal both needs the publish question (no `--publish`) and consent (FR-012), does debaser ask once or twice? → A: Once: the publish question shows the foreign commits and the change summary, and a yes is the consent.
- Q: May `debaser publish` publish any integration branch tip? → A: No. Only the last build debaser finished, or the build `rollback` restored; any other tip (for example a commit made by hand on the integration branch) is refused with exit 1.
- Q: When does `status` say the published head "holds the last build"? → A: When the published head's content equals the content of the integration branch tip, the last finished build.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - A successful build lands on the published branch as a fast-forward (Priority: P1)

A maintainer has configured a publish target (a remote and a branch, for example `origin` and `main`) in the patch list. They run `debaser build --publish` (locally or in CI). After every step and acceptance check passes and the artifact is installed, debaser adds one publish commit on top of the published branch, whose content is exactly the build that was just checked, and pushes it without force. Consumers of the branch see an ordinary fast-forward.

**Why this priority**: This is the feature. Without it debaser's output cannot feed a branch that others build from.

**Independent Test**: In the test world, configure a publish target on a bare "origin" whose `main` already holds a publish commit from an earlier build, change upstream, run `build --publish`, and check that origin's `main` moved by fast-forward to a new commit whose content equals the integration branch, whose first parent is the old head and whose second parent is the build.

**Acceptance Scenarios**:

1. **Given** a publish target whose head is a debaser publish commit, **When** `build --publish` succeeds, **Then** debaser pushes one new commit whose content equals the build, whose first parent is the previous head and whose second parent is the integration branch tip, and the push is a fast-forward (no force).
2. **Given** a publish target that does not exist on the remote yet, **When** `build --publish` succeeds, **Then** debaser creates the branch with a publish commit whose only parent is the build.
3. **Given** a build whose content equals the published head's content, **When** `build --publish` succeeds, **Then** debaser pushes nothing and says the published branch already holds this build; the exit code is 0.
4. **Given** a run that stops (conflict, failed step, failed acceptance check, harness failure) and is later finished with `debaser continue`, **When** the run finishes successfully, **Then** it publishes as the original `build --publish` asked; a run that never finishes successfully never publishes.
5. **Given** a publish target and a build run without `--publish` on a terminal, **When** the build succeeds, **Then** debaser asks whether to publish (default no); without a terminal it does not publish and its summary says how to publish.
6. **Given** a patch list without a publish target, **When** the user runs any command, **Then** debaser behaves exactly as before, and `--publish` is refused with a usage error that names the missing setting.
7. **Given** the remote rejects the push (someone pushed in between, or the branch is protected against the account), **When** debaser publishes, **Then** the run ends with exit 1 after the artifact was installed, says the publish failed with git's reason, and leaves the published branch untouched; the next build tries again.

---

### User Story 2 - Nothing on the published branch disappears without consent (Priority: P1)

The publish replaces the branch's content with the build. If someone pushed commits straight onto the published branch, or the branch held content before debaser took it over, that content would vanish. debaser publishes without asking only when the published head is a commit debaser itself published. Otherwise it shows what is on the branch that debaser did not publish and what the build would change, and publishes only with explicit consent.

**Why this priority**: A publish that silently drops someone's change is a failure even if everything else works. This guards the anti-goal and makes taking over an existing branch (for example a downstream `main` maintained by a nightly merge job) safe.

**Independent Test**: In the test world, push a commit by hand onto origin's published branch after a publish, then run `build --publish` headless: debaser refuses before building, lists the commit, and changes nothing. Run it again with `--adopt`: debaser builds, prints the list and the change summary, publishes, and the next plain `build --publish` needs no consent.

**Acceptance Scenarios**:

1. **Given** a published head that carries no debaser publish marker (commits pushed by someone else, or a branch debaser never published to), **When** `build --publish` starts without `--adopt` and without a terminal, **Then** debaser stops before fetching patches or building, with exit 1, lists the newest 20 commits since the last debaser publish and counts the rest (or, for a branch debaser never published to, the commits on it that upstream does not contain), and names `--adopt` and adding the change as a patch as the ways forward.
2. **Given** the same branch and a terminal, **When** the build succeeds, **Then** debaser lists those commits, shows a summary of what the build changes relative to the published head (FR-012), and asks one question for consent (default no); on no, nothing is pushed, the summary says the build was not published, and the run ends with exit 0.
3. **Given** the same branch and `--adopt`, **When** the build succeeds, **Then** debaser prints the list and the change summary and publishes; the resulting publish commit makes the branch a debaser-published branch again.
4. **Given** a branch that someone pushed to after the run started (between the start check and the end), **When** debaser is about to publish, **Then** it checks the published head again and applies the same rule to the new head; `--adopt` does not cover commits pushed after the start check, so they need a yes on a terminal, and without one the run ends with exit 1 and outcome "refused".
5. **Given** foreign commits on the published branch whose changes the user has since added as a patch, **When** the user publishes with `--adopt`, **Then** the change summary does not list those files as removed or changed (unless upstream or another patch changed them too), and the publish proceeds.

---

### User Story 3 - The published history says what was built (Priority: P2)

A team member reads the published branch's first-parent history and sees one commit per publish. Each publish commit names the upstream repository and commit it was built on and lists every patch in merge order with its source, description and the commit that was merged. The second parent leads to the build's own merge commits, so per-file history and blame still show which patch introduced a line.

**Why this priority**: "What do we carry, and since when" is the question nightly merge jobs cannot answer. It matters once publishing works.

**Independent Test**: After two publishes in the test world, read the first-parent log of the published branch and check that each publish commit's message lists the upstream commit and every patch with source and merged commit, and that blame of a line added by a patch reaches that patch's commit.

**Acceptance Scenarios**:

1. **Given** a publish, **When** the user reads the publish commit, **Then** its subject names the upstream repository, the upstream commit (short) and the number of merged patches, and its body lists the upstream commit (full) and each merged patch in merge order with source, description and merged commit, followed by a machine-readable marker naming the build commit.
2. **Given** a patch that was retired before a build, **When** that build is published, **Then** the publish commit no longer lists it and the published content no longer contains its changes, without a revert commit.
3. **Given** the published branch, **When** the user runs per-file history or blame on a line a patch introduced, **Then** it leads to that patch's commit through the publish commit's second parent.

---

### User Story 4 - Status and reports show the publication state (Priority: P2)

A maintainer runs `debaser status` and sees the publish target, the published head, whether that head holds the last build, and whether commits debaser did not publish sit on top. A CI job reads the same from `status --json`, and from the run's `result.json` and `build --json`, which record whether the run published and which commit it pushed.

**Why this priority**: CI and people need to know whether the nightly publish happened without reading git.

**Independent Test**: In the test world, check `status` and `status --json` before any publish, after a publish, after a foreign push, and after a build that was not published; check `result.json` of published, unchanged, declined and failed publishes.

**Acceptance Scenarios**:

1. **Given** a publish target, **When** the user runs `status`, **Then** it shows the target, the published head (short commit and age) as of the last fetch, whether it holds the last build, and the number of commits debaser did not publish on top; `status --fetch` fetches the published branch first.
2. **Given** a finished run, **When** the user reads `result.json` or `build --json`, **Then** it records the publication outcome (published, already up to date, not requested, declined, refused, failed), the publish target and, when published, the publish commit.
3. **Given** no publish target, **When** the user runs `status`, **Then** its output is unchanged from before this feature.

---

### User Story 5 - Publish a build without rebuilding (Priority: P3)

After a rejected push, after declining at the prompt, or after `debaser rollback` restored the previous build, the maintainer runs `debaser publish` to publish the integration branch as it is, with the same checks and consent rules as a publish at the end of a build. `rollback` itself never touches the published branch; it says the published branch still holds the rolled-back build and suggests `debaser publish`.

**Why this priority**: Rerunning a whole build (possibly with an agent) just to retry a push is wasteful, and without this command a rollback cannot be published at all.

**Independent Test**: In the test world, publish build A, publish build B, run `rollback`, check the published branch is unchanged and the message suggests `debaser publish`, then run `debaser publish` and check a new publish commit with build A's content sits on top of B's publish commit.

**Acceptance Scenarios**:

1. **Given** a successful build that was not published, **When** the user runs `debaser publish`, **Then** debaser publishes the integration branch tip exactly as at the end of a build, including the foreign-commit check, the consent rules and the unchanged-content check.
2. **Given** a stopped or running run, **When** the user runs `debaser publish`, **Then** debaser refuses with exit 1 and says to finish (`continue`) or undo (`rollback`) the run first.
3. **Given** a rollback to the previous build, **When** it finishes, **Then** the published branch is unchanged and the rollback message names the publish target and suggests `debaser publish` (or, for a restored build that finished before the target was set, says it cannot be published with `debaser publish`); with no publish target, or after rolling back a stopped run, the message is unchanged.
4. **Given** no publish target, **When** the user runs `debaser publish`, **Then** debaser refuses with a usage error that names the missing setting.
5. **Given** an integration branch whose tip is neither the last finished build nor the build `rollback` restored (for example after a commit made by hand in the build directory), **When** the user runs `debaser publish`, **Then** debaser refuses with exit 1 and says that only a build debaser finished can be published.

---

### Edge Cases

- The publish target is the upstream branch on a remote that pushes to the upstream repository (named `upstream`, `origin` or anything else): refused (FR-002), since debaser would push to upstream.
- The publish target is the integration branch in the repository that `--push` force-pushes to: refused (FR-002), since `--push` would rewrite the published branch.
- `build --push --publish`: both happen; the integration branch push stays a guarded force-push to its own branch, the publish stays a fast-forward to the publish target. A failure of either ends the run with exit 1 after the artifact was installed, and the summary names which one failed.
- The published branch cannot be fetched (network, authentication, missing remote): at the start of `build --publish` this stops the run before building with exit 1 (FR-013); at the end it ends the run with exit 1 after the artifact was installed, with nothing pushed. When publishing was not requested and the fetch before the publish question (FR-007) fails, debaser does not ask, says why, and the run ends with exit 0 and outcome "not requested".
- git has no committer identity configured (common on CI runners): the publish fails before pushing with exit 1 and a message naming the missing identity; the build and the installed artifact stand.
- `debaser rebase` never publishes; `--publish` is not accepted there.
- The published head is a debaser publish commit from a different patch list (another integration branch or upstream): treated like a commit debaser did not publish, so consent is needed.
- The run was started with `--adopt` but the published head turned out to be a debaser publish commit: the publish proceeds without showing anything extra.
- A published branch that is itself one of the patches (merged onto upstream, then published back): allowed. The rebase phase never rebases or pushes it (FR-016), so it is merged as it is, like a pinned patch; commits pushed straight onto it still need consent at the next publish.
- Two runs publish at about the same time: the second push is rejected as a non-fast-forward and that run ends with exit 1; nothing is lost.
- The publish remote has several push URLs: refused, since a publish could land on some of them only. The fetch of the published branch fails with a message naming the number of URLs: at the start of `build --publish` the run stops with exit 1, changing nothing (FR-013); at the end of a run, or in `debaser publish`, the publish fails with exit 1 (FR-017).

## Requirements *(mandatory)*

### Functional Requirements

**Configuration**

- **FR-001**: The patch list MUST accept an optional publish target naming a remote (default `origin`) and a branch. Without it, every command MUST behave exactly as before this feature.
- **FR-002**: debaser MUST refuse a publish target that is the upstream branch of the upstream repository, or the integration branch in the repository `--push` pushes to. The check runs before any build, rebase, continue or publish changes anything. It refuses what the names alone show (the upstream remote and branch, or `origin` and the integration branch), and it MUST also compare where the remotes push to, not their names, as `--push`'s own check does: a publish remote whose push URL is the upstream repository counts as upstream, whatever it is called. The push URLs it compares are the ones the publish itself uses, as git resolves them. Loading the patch list does not refuse such a target, so `list` and `status` stay usable and the setting can be seen and fixed.
- **FR-003**: `debaser list` and the location header of `list` and `status` MUST show the publish target when one is set.

**When a publish happens**

- **FR-004**: `build` MUST accept `--publish` (publish without asking) and `--adopt` (consent to replace content debaser did not publish, see FR-012). Both MUST be refused with a usage error when no publish target is set. `--adopt` MUST imply `--publish`.
- **FR-005**: A run MUST publish only when it finishes fully successfully: every step and acceptance check passed and the artifact, when the recipe names one, was installed. A failing after-install command stays a warning, as it is for `--push` today, and does not prevent the publish. A run that stops MUST NOT publish until `continue` finishes it successfully; `rollback` of a stopped run MUST NOT publish.
- **FR-006**: The publish choices given to `build` MUST be kept with the run, so `continue` honors them.
- **FR-007**: When a publish target is set and `--publish` was not given, a successful build on a terminal MUST ask whether to publish (default no); a no records the outcome "declined" and the run ends with exit 0. When the publish also needs consent (FR-012), this one question MUST show the foreign commits and the change summary, and a yes is the consent. Without a terminal it MUST NOT publish, and its summary MUST say how to publish (`debaser publish`, or `--publish` next time).
- **FR-008**: `debaser publish` MUST publish the current integration branch tip with the same rules as a publish at the end of a build (FR-009 to FR-017). It MUST refuse with exit 1 while a run is stopped or running, and when the integration branch tip is neither the last build debaser finished nor the build `rollback` restored (for example a commit made by hand on the integration branch). It MUST accept `--adopt` with the same meaning as on `build`, and `--json`, which prints the publication record (outcome, publish target and, when published, the publish commit) in the shape `result.json` carries it. Its exit code follows the publication outcome (see Key Entities). It MUST NOT write a run report and MUST leave the reports of earlier builds unchanged.

**What a publish does**

- **FR-009**: Before publishing, debaser MUST fetch the published branch's current head from where the publish remote pushes to (its push URL as git resolves it), so the head it checks is the head the push moves, even when the remote fetches from somewhere else.
- **FR-010**: When the published branch does not exist, debaser MUST create it with a publish commit whose content equals the build and whose only parent is the build.
- **FR-011**: When the published head's content equals the build's content, debaser MUST NOT create or push a commit and MUST report that the published branch already holds this build. This check comes before FR-012: equal content needs no consent, since nothing would be dropped.
- **FR-012**: When the published head is not a commit debaser published for this patch list's integration branch and upstream, debaser MUST NOT publish without consent. It MUST list the foreign commits (the 20 newest, with a count of the rest; see Key Entities) and a summary of what the build changes relative to the published head: the number of files added, removed and changed, and the paths of up to 20 files of each kind with a count of the rest. Consent is `--adopt`, or a yes to a question on a terminal (default no). `--adopt` given to `build` covers the foreign commits up to the published head the start check found (FR-013); commits pushed after that need consent again, as if `--adopt` had not been given. `debaser publish --adopt` covers the commits it finds. Without consent, nothing is pushed: after a no on a terminal the run ends with exit 0 and outcome "declined"; without a terminal and without an `--adopt` that covers the commits it ends with exit 1 and outcome "refused".
- **FR-013**: When `build --publish` (or `build --adopt`) starts, debaser MUST fetch the published branch and upstream before fetching patches or building, and keep the published head it found with the run. When that fetch fails, the run MUST stop with exit 1, changing nothing: no build directory is created, the patch list does not record one, and no run state, report or branch is written. Without `--adopt` and without a terminal, it MUST also stop with exit 1, changing nothing, when FR-012 would require consent.
- **FR-014**: Otherwise debaser MUST create one publish commit whose content equals the build exactly and whose parents are the published head (first) and the integration branch tip (second).
- **FR-015**: The publish commit message MUST have a subject naming the upstream repository, the short upstream commit and the number of merged patches, and a body listing the full upstream commit and each patch the build merged, in merge order, with source, description and merged commit. Patches the run skipped (for example because upstream already contains them) are not listed. It MUST end with a machine-readable marker that names the build commit, the integration branch and the upstream repository, so FR-012 can recognize debaser's own publishes from the remote alone, without local state.
- **FR-016**: debaser MUST push the publish commit to the published branch without force. It MUST NOT force-push, delete or rewrite the published branch under any circumstances. This binds the rebase phase too: it MUST NOT rebase or push a patch whose branch is the published branch (the same branch in the repository the publish remote pushes to), even with `--push` or a yes to its push question; such a patch is merged as it is, like a pinned patch, and the summary says why it was not rebased.
- **FR-017**: When the push is rejected or fails, the run MUST end with exit 1 after the artifact was installed, say that the publish failed with git's reason, and keep the build (integration branch, installed artifact, backups) as a successful build.

**Other commands and output**

- **FR-018**: `rollback` MUST NOT change the published branch. When a publish target is set and the rollback restored the previous build (`<branch>-prev`), its message MUST say that the published branch still holds the build it had, and suggest `debaser publish` when that command would publish the restored build (it finished with a publish target set); otherwise it MUST say that the restored build cannot be published with `debaser publish`. Rolling back a stopped run, which never published, leaves the message as it is today.
- **FR-019**: `status` MUST show, for a publish target, the published head as of the last fetch (short commit and age), whether it holds the last build (its content equals the content of the integration branch tip), and how many commits debaser did not publish sit on top. `status --fetch` MUST fetch the published branch too. `status --json` MUST carry the same information.
- **FR-020**: The run report, `result.json` and `--json` output MUST record the publication outcome (published, already up to date, not requested, declined, refused, failed), the publish target and, when published, the publish commit.
- **FR-021**: The live view and plain progress output MUST show publishing as its own stage at the end of a run, like the existing push stage.
- **FR-022**: The README and the guide MUST describe the publish target, `--publish`, `--adopt`, `debaser publish`, how to take over an existing branch, and how a CI job publishes nightly.

### Key Entities

- **Publish target**: the remote and branch that receive publish commits. Part of the patch list. Distinct from the upstream branch and from the integration branch `--push` pushes.
- **Published head**: the commit the published branch points at where the publish remote pushes to, as fetched just before publishing.
- **Publish commit**: a commit with the build's content, the published head as first parent and the build as second parent (or only the build when the branch is new), a message listing upstream and patches, and a marker naming the build, integration branch and upstream.
- **Foreign commits**: commits after the newest publish commit of this patch list on the published branch's first-parent history; when there is none, the commits on the published branch that the build does not contain (before building: that upstream does not contain). Consent is needed whenever the published head is not a publish commit of this patch list (FR-012), even when there are no foreign commits to list. Output shows the 20 newest and counts the rest.
- **Publication outcome**: what a run did about publishing, with the exit code it gives: published (0), already up to date (0), not requested (0: no `--publish` and no terminal, or the fetch before the publish question failed), declined (0: a no to the publish or consent question), refused (1: consent needed, none given, no terminal), failed (1: fetch, commit or push failed). A run that stops records no outcome until `continue` finishes it. Without a publish target, reports and `--json` output carry no publication fields.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In every publish scenario of the test suite, the published branch only ever moves by fast-forward; no commit that was on it before a publish is unreachable from it afterwards.
- **SC-002**: In every successful publish, the published content is identical to the content of the build that passed all steps and acceptance checks.
- **SC-003**: In every scenario with commits debaser did not publish, or a first publish onto an existing branch, debaser stops or asks before anything is pushed; zero scenarios drop such content silently.
- **SC-004**: A nightly run with no upstream or patch change, whose merges are clean or reuse recorded conflict resolutions, adds no commit to the published branch.
- **SC-005**: For any publish, a reader can name the upstream commit and every carried patch with its merged commit from that one publish commit's message.
- **SC-006**: With no publish target configured, every existing test and recorded output passes unchanged, except the usage text, which lists the new `publish` command and the `--publish` and `--adopt` flags; the parity runner masks those new usage lines, as it masks the `recipe schema` line.
- **SC-007**: A downstream branch with existing history can be taken over with one consented publish, after which the next publish needs no consent and is a fast-forward for its consumers.

## Assumptions

- One maintainer runs debaser for a patch list, locally or in CI; the patch list is not edited by several people. Team features around it are out of scope.
- Pushing uses git's own credentials, as `--push` does today; debaser adds no authentication of its own.
- The publish target is a branch that accepts direct pushes. Branches that only accept changes through pull requests are out of scope; a user can publish to a side branch and open the pull request themselves.
- Signing publish commits is out of scope for this version.
- A single-parent ("squash") publish, accumulating history inside debaser, and revert commits for dropped patches are out of scope (see the brainstorm's rejected approaches).
- The patch list format gains an optional field; per the project's single-user status, no migration is needed for existing patch lists, which stay valid unchanged.
- The publish marker identifies debaser's own publishes; a person forging the marker by hand is not guarded against.
- A build with unchanged upstream and patches has the same content as the last one when its conflicts resolve the same way. A conflict that an agent resolves anew (for example on a CI runner that starts without git's recorded resolutions) can produce different content, which is then published as a new build.
