# Feature Specification: Pin the upstream, and share a patch list to rebuild from

**Feature Branch**: `014-pin-and-share-patchlist`

**Created**: 2026-12-17

**Status**: Draft

**Input**: Brainstorm `brainstorm/13-pin-and-share-patchlist.md` (approach A, issue [#20](https://github.com/rhuss/debaser/issues/20)). Two small features in this order: (1) an optional upstream pin, set with `debaser pin <ref>` and cleared with `debaser pin --clear`, that makes a build start from exactly one recorded commit instead of the branch tip; (2) an export/import pair: `debaser export` writes one portable, schema-versioned file describing the build (upstream reference, pin or head-following mode, integration branch, live patches in merge order with their acceptance checks, own branches as references to the fork, the local recipe override inlined), and `debaser import <file>` recreates a normal patch list from it, cloning upstream when needed, and ends with the commands to run next instead of building.

## Background

Every build starts from the fetched tip of `upstream.remote`/`upstream.branch`. There is no way to build on a release such as `v1.2.3` exactly; the workaround is to park a fork branch at the tag's commit and point the upstream config at it, which nothing reports, pins or shares.

The patch list is private to the checkout (`<git-common-dir>/debaser/patches.json`) and no command exports or imports it. Patch sources are already portable (`owner/repo#123`, `owner/repo:branch`, `add --pin <sha>`), but the upstream repository, the integration branch name, the local recipe override (`recipe.toml` beside the patch list, with its `after_build` and validation steps) and the fork that holds the own branches are written down nowhere a receiver can use. A teammate, a second machine or a reader of a blog post has no supported way to rebuild the same artifact.

Out of scope (parked for a later brainstorm): refreshing the exported file on `build --publish`, and `import --from <owner/repo[:branch]>`. Dropped: moving the patch list into the repository.

## Clarifications

### Session 2026-12-17

- Q: Should the export hold every patch at the commit of the last build, so the receiver gets exactly the same patch content? → A: No. Patches travel as they stand in the list: a patch pin set with `add --pin` travels, an unpinned PR or branch follows its current head on the receiving side, as it does for the sharer. The upstream pin is what makes the base exact.
- Q: How does `debaser pin <ref>` resolve the ref? → A: It fetches the ref from the upstream remote and records the full commit; when the remote cannot provide it, `pin` refuses and changes nothing (no fallback to local-only refs), so a recorded pin is always one a build and a receiver can fetch.
- Q: How do `status --json` and the manifest show a pin? → A: Both gain a `pin` object (`commit`, `tag` or null) under `upstream` only when a pin is set; the manifest's upstream commit is the pinned commit. Unpinned output keeps its exact current shape.
- Q: Does `import` ask for confirmation when the file brings no commands? → A: No. The confirmation appears only when the file carries recipe steps or acceptance checks; `--yes` skips it.
- Q: (review-spec) How are the review's open calls settled? → A: Own branches replay only their own commits onto the pin and still move; patches bringing post-pin upstream commits warn; prompt files are inlined; the upstream URL is built from `upstream.repo` and clones match on normalized `owner/repo`; non-public fork URLs stop the export; full SHAs and tags are fetched directly, abbreviated SHAs resolve among the tracked branch and tags; the remaining calls are in FR-002, FR-005, FR-007, FR-015, FR-017 and FR-019.
- Q: What does `debaser pin` without arguments do? → A: It prints the current pin (tag and commit), or that the build follows the head of `<remote>/<branch>`, and changes nothing.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Build on a release exactly (Priority: P1)

The user wants their custom build on top of upstream's `v1.2.3` release, not on whatever `main` holds today. They run `debaser pin v1.2.3`. debaser resolves the tag against the upstream remote, records the commit it points to together with the tag name, and confirms both. The next `debaser build` merges every patch onto that commit, rebases own branches onto it, and the status, the build manifest, the report and the publish message all name `v1.2.3` and its commit as the base. Later, `debaser pin v1.3.0` moves the pin forward, and `debaser pin --clear` returns to following the branch tip.

**Why this priority**: It is the smallest independent slice, it removes the fork-branch workaround today, and the export (Story 2) needs it to describe a reproducible base.

**Independent Test**: In a fixture with an upstream that has a tag behind the branch tip, pin the tag, build, and check that the integration branch's base is the tagged commit and that `status`, the manifest and the report name the tag; clear the pin, build again, and check the base is the tip.

**Acceptance Scenarios**:

1. **Given** a patch list without a pin, **When** the user runs `debaser pin v1.2.3`, **Then** the patch list records the tag name and the full commit it resolves to, and the command prints both.
2. **Given** a pinned patch list, **When** the user runs `debaser build`, **Then** the patches are merged onto the recorded commit (not the branch tip), own branches are rebased onto it, and the build's manifest, report and publish message name the pinned tag and commit as the base.
3. **Given** a pinned patch list, **When** the user runs `debaser status`, **Then** it shows the base as pinned (tag and short commit) and reports upstream commits newer than the pin as information, not as drift that needs action.
4. **Given** a pinned patch list, **When** the user runs `debaser pin --clear`, **Then** the pin is removed and the next build starts from the branch tip again, with output identical to a list that was never pinned.
5. **Given** a patch list without a pin, **When** the user builds, runs `status` or asks for `--json` output, **Then** everything behaves and reads exactly as before this feature.
6. **Given** a pinned commit the upstream remote can no longer provide, **When** the user builds, **Then** the build stops before merging with a reason that names the pinned tag and commit and the two ways out (re-pin or clear the pin).

---

### User Story 2 - Export the patch list as one portable file (Priority: P2)

The user has a working custom build and wants to share it: with a teammate, on a second machine, or in a blog post. They run `debaser export` and get one file that describes the build: the upstream repository by URL, the pin (or that it follows the branch head), the integration branch name, the live patches in merge order with their descriptions, pins and acceptance checks, their own branches as references to the fork's URL, and their local recipe override inlined. It contains no source code, no credentials, no paths of their machine, no agent harness setup, no publish target and no retired patches.

**Why this priority**: It turns the private list into something another person can use; import (Story 3) needs it, but the file is useful on its own as a readable record of what the build contains.

**Independent Test**: Export a fixture list with each patch kind, a pin and a local recipe override; validate the file against its published schema and check each field against the source list.

**Acceptance Scenarios**:

1. **Given** a patch list with PRs, fork branches and own branches, **When** the user runs `debaser export`, **Then** the output lists every live patch in merge order, with PRs and fork branches unchanged and each own branch rewritten as a branch of the fork's repository URL.
2. **Given** a pinned list, **When** the user exports, **Then** the file carries the pinned commit and its tag; **given** an unpinned list, the file says the build follows the upstream branch head.
3. **Given** a local recipe override, **When** the user exports, **Then** its content is inlined in the file; **given** none, the file has no recipe section.
4. **Given** remotes configured with SSH URLs or URLs carrying credentials, **When** the user exports, **Then** every URL in the file is a read-only, credential-free URL a receiver can fetch from without an account on the sharer's hosts.
5. **Given** an own branch that has never been pushed to the fork, **When** the user exports, **Then** the export stops, names the branch and says to push it first (`debaser push <branch>`), and writes no file.
6. **Given** an own branch whose local commits are ahead of its pushed copy, **When** the user exports, **Then** the export succeeds and warns that the receiver will get the pushed state of that branch.
7. **Given** `--output <file>`, **When** the user exports, **Then** the file is written there; without it, the description goes to standard output.

---

### User Story 3 - Rebuild someone else's build from the file (Priority: P3)

A receiver has the exported file and nothing else: no `gh` login, no write access to anything. In an empty directory they run `debaser import shared.json`. debaser clones the upstream repository into a directory named after it, creates the patch list from the file, writes the inlined recipe override, and ends by printing what to run next (`debaser list`, `debaser build`). Run inside an existing clone of the same upstream, `import` adopts that clone instead of cloning. The imported list is an ordinary patch list: the receiver can clear the pin to follow head, re-pin to a newer tag, add, move and remove patches with the usual commands.

**Why this priority**: It completes the sharing loop, but depends on Stories 1 and 2.

**Independent Test**: Export from a fixture, import into an empty directory against a local fixture upstream, check the resulting list matches the export, build without network credentials, and compare the integration result with the sharer's build.

**Acceptance Scenarios**:

1. **Given** an exported file and an empty working directory, **When** the receiver runs `debaser import <file>`, **Then** the upstream is cloned into a directory named from the repository, the patch list and recipe override are created there, and the output ends with the next commands to run, without building.
2. **Given** `--into <dir>`, **When** the receiver imports outside a clone, **Then** the clone goes to that directory.
3. **Given** the receiver runs `import` inside a clone of the same upstream that has no patch list, **Then** the current clone is adopted (no second clone), and the upstream remote is the clone's remote that points at the file's upstream repository.
4. **Given** a target clone that already holds a patch list, **When** the receiver imports, **Then** the import is refused with a reason, and nothing in the existing list, recipe override or repository changes.
5. **Given** `--branch <name>`, **When** the receiver imports, **Then** the integration branch takes that name instead of the one in the file.
6. **Given** an imported list, **When** the receiver builds, **Then** every patch is fetched read-only (the way `add someone/project#56` works today) and the build's base is the pin from the file, or the branch tip when the file follows head.
7. **Given** an imported list, **When** the receiver runs `debaser pin --clear`, `debaser pin <newer tag>`, `add`, `move` or `remove`, **Then** each works as on a list they made themselves.
8. **Given** the file inlines a recipe override with commands, **When** the receiver imports, **Then** the import lists every command the file brings (recipe steps and acceptance checks) before writing them, and asks for confirmation in a terminal; without a terminal it requires an explicit `--yes`. A file that brings no commands imports without a prompt.

---

### Edge Cases

- **Moved tag**: the tag recorded in the pin (or in an imported file) now points to a different commit. The build uses the recorded commit and warns that the tag has moved, naming both commits; `debaser pin <tag>` re-resolves it on request.
- **Ambiguous or unknown ref**: `debaser pin <ref>` with a name that is neither a tag nor a commit reachable from the upstream remote stops with a reason and changes nothing.
- **Pin off the tracked branch**: pinning a commit that is not on `upstream.branch` (a release branch tag, for example) is allowed; status says the pin is off the tracked branch.
- **Criss-cross history**: an own branch with several incomparable merge bases with the tracked branch and the pin is cut at git's own merge-base pick, so an upstream commit newer than the pin can come along in its rebase; the run warns to check that none did (the proper replay set against every merge base is deferred).
- **Upstream unreachable without a tracking ref**: the tracked branch tip is unknown, so nothing can tell an own branch's own commits from upstream commits newer than the pin; the build rebases own branches onto the pin all the same and warns that newer upstream commits may have come along.
- **Pin and `move --propose`**: the merged-upstream lookup checks against the pinned commit, so a patch merged upstream after the pin still counts as needed by the build; a second check against the branch tip lets status mention it as "merged upstream after the pin".
- **Own branch whose fork is unreachable on import**: the import succeeds (it does not fetch patches); the first build reports that patch's fetch failure like any other unreachable source.
- **Integration branch already exists in the target clone**: import refuses unless `--branch` names a free branch, so no existing branch is overwritten.
- **File from a newer debaser**: an exported file with a schema version this debaser does not know is refused with the version it found and the versions it reads.
- **File with unknown fields or a broken structure**: refused with the field and the reason; nothing is written.
- **Upstream repository in the file differs from the clone `import` runs in**: refused, naming the file's repository and each remote of the clone with its repository.
- **Prompt file path that escapes or overwrites**: a recipe's prompt file that is a symbolic link, an absolute path, a path with `..`, or one of debaser's own files (`patches.json`, `recipe.toml`, `trust.json`...) stops `export` and makes `import` refuse the file, so an import never writes outside debaser's directory or replaces the list, the recipe or the trust record.
- **Credential or local path in the inlined recipe**: a credential in `recipe.toml` or a prompt file stops the export, naming the file and line; an absolute path of the exporting machine (an `install_to` of `/opt/widget`, for example) only warns, because the receiver may need to change it.
- **Project recipe committed in upstream** (`.debaser/recipe.toml`): not carried by the file; when the cloned upstream holds one that is not trusted yet, import's closing lines include `debaser trust` among the next commands.

## Requirements *(mandatory)*

### Functional Requirements

**Upstream pin**

- **FR-001**: The patch list MUST accept an optional pin in its upstream configuration that holds the full commit and, when it came from a tag, the tag name. Without a pin, every build, report and `--json` output MUST behave exactly as before this feature.
- **FR-002**: `debaser pin <ref>` MUST accept at least a tag name and a full or abbreviated commit, fetch it from the upstream remote, record the full commit and the tag name (if any), and print both. A full commit MUST be fetched directly and a tag by name; an abbreviated commit MUST be looked up, after a fetch, among the tracked upstream branch and the tags, and when it is not found there `pin` MUST refuse and ask for the full commit. When the remote cannot provide the ref, it MUST refuse and change nothing. `pin` and `pin --clear` MUST refuse when there is no patch list yet, and while a build is running or stopped. Running it on a pinned list MUST replace the pin. A commit that is not on the tracked upstream branch MUST be accepted. `debaser pin` without arguments MUST print the current pin, or that the build follows the head of `<remote>/<branch>`, and change nothing. Every form of `pin` with `--json` MUST print `{"pin": {"commit", "tag"} or null, "following": "<remote>/<branch>"}` (contracts/cli.md).
- **FR-003**: `debaser pin --clear` MUST remove the pin; running it on an unpinned list MUST succeed and say there was no pin.
- **FR-004**: A build of a pinned list MUST merge onto the recorded commit and never use the branch tip as its base. Own branches MUST be rebased onto the pin by replaying only their own commits (those not on the tracked upstream branch), so no upstream commit newer than the pin reaches the build through them, except under criss-cross history (see Edge Cases); the own branches themselves move to the pin, as in an unpinned rebase.
- **FR-004a**: When a PR or fork-branch patch brings upstream commits newer than the pin into the build, the build MUST warn, naming the patch and counting those commits, and MUST NOT refuse the patch.
- **FR-005**: A build of a pinned list MUST stop before merging, with a reason naming the pin and the ways out, when the recorded commit cannot be fetched from the upstream remote and is not present locally. When the fetch fails but the commit is present locally, the build MUST go ahead and warn.
- **FR-006**: When a pin's tag now resolves to a different commit than the recorded one, the build MUST use the recorded commit and warn, naming both commits.
- **FR-007**: `status`, the build manifest, the report and the publish message MUST name the pinned base (tag and commit) instead of the branch tip when a pin is set. `status` MUST present upstream commits newer than the pin as information, not as drift that needs action, and MUST say when the pin is off the tracked branch. `status --json` and the manifest MUST add a `pin` object (`commit`, `tag` or null) under `upstream` only when a pin is set, and the manifest's upstream commit MUST be the pinned commit; `status --json`'s `upstream.tip` stays the branch tip. In `status --json`, `upstream.pin` also carries `newerCommits` (how many upstream commits are newer than the pin) and `onBranch` (whether the tracked branch contains the pin), both null while the pinned commit is not local, and a patch row carries `mergedAfterPin: true` when that patch was merged upstream after the pin; all three appear only when pinned. Upstream commits newer than the pin are the commits of the tip that the pin does not contain. Unpinned output keeps its current shape.
- **FR-008**: The merged-upstream lookup used by `move --propose` and `status` MUST check patches against the pinned commit when a pin is set, and `status` MUST additionally check against the branch tip to report patches merged upstream after the pin.

**Export**

- **FR-009**: `debaser export` MUST write one file describing the build, to standard output by default and to `--output <file>` when given.
- **FR-010**: The file MUST carry a schema version and MUST be described by a published schema beside the patch list's schema.
- **FR-011**: The file MUST contain: the upstream repository as a fetchable URL and the upstream branch; the pin (commit and tag) or the head-following mode; the integration branch name; the built-in base recipe choice when one is set; every live patch in merge order with its description, added date, patch pin (when set; unpinned patches stay unpinned) and acceptance check; and the local recipe override's content, inlined, when one exists, together with the text of every prompt file it references (`prompts.<name>.file`). The recipe and its prompt files are inlined as they are: when one of them holds a credential (a URL with a user and password or a token, or a GitHub or GitLab token), the export MUST stop, naming the file and line but never the credential; when one of them names an absolute path of the exporting machine (starting with `/`, `~/` or a Windows drive such as `C:\`), the export MUST warn, naming the file and line, and export it unchanged.
- **FR-012**: Own branches MUST be written as branches of the fork's repository URL, so the receiver fetches them like any fork branch.
- **FR-013**: The upstream MUST be written as `https://github.com/<owner>/<repo>.git`, built from the patch list's `upstream.repo` and never from the remote's URL. Fork URLs MUST be credential-free and fetchable read-only: GitHub SSH URLs become their HTTPS equivalent, HTTPS URLs on other hosts are kept with credentials removed, and an SSH URL on another host or a local path MUST stop the export, naming the affected branches.
- **FR-014**: The file MUST NOT contain source code, credentials, the agent harness configuration, the build directory, the publish target, the rebase mode or retired patches.
- **FR-015**: The export MUST stop, naming the branches and the command to push them, when an own branch has no pushed copy on the fork, and MUST warn when an own branch's local commits are ahead of or have diverged from its pushed copy. An own branch's patch pin on a commit that its pushed copy does not contain MUST stop the export; PR and fork-branch pins came from their remote and are exported as they are.

**Import**

- **FR-016**: `debaser import <file>` MUST validate the file against its schema version before changing anything, and refuse unknown versions and malformed files with a reason.
- **FR-017**: Run outside a git repository, `import` MUST clone the upstream repository into a directory named from the repository, or into `--into <dir>`; it MUST refuse an existing non-empty target directory. Inside a clone, `--into` MUST be refused.
- **FR-016a**: `import` MUST map the file's upstream URL back to `owner/repo` and refuse a URL that is not on GitHub.
- **FR-018**: Run inside a clone of the same upstream (one of its remotes points at the file's upstream repository, compared as normalized `owner/repo` so SSH, HTTPS, a `.git` suffix and `insteadOf` rewrites count as the same repository), `import` MUST adopt that clone and use that remote as the upstream remote; inside a clone of a different repository it MUST refuse.
- **FR-019**: `import` MUST refuse, without changing anything, a target that already holds a patch list, and MUST refuse an integration branch name that already exists as a local branch in the target (or that equals the upstream branch, as existing validation does); `--branch <name>` MUST override the file's integration branch name.
- **FR-020**: `import` MUST create an ordinary patch list (the same format the existing commands read and write) holding the file's upstream, pin, integration branch, base recipe choice and patches, and write the inlined recipe override to the local recipe location, with its prompt files beside it at the paths the override references.
- **FR-021**: When the file brings commands or agent prompts (recipe steps, acceptance checks, prompt overrides), `import` MUST show every one of them and get confirmation in a terminal before writing; without a terminal it MUST require `--yes`. A file without commands MUST import without a prompt. A prompt file path that is absolute, contains `..`, names one of debaser's own files (`patches.json`, `recipe.toml`, `trust.json`, `run.json` and the others beside the patch list, or a temporary copy of one) or leads through a symbolic link MUST be refused, by `export` (stop) and by `import` (refusal, nothing written) alike.
- **FR-022**: `import` MUST NOT build, fetch patches, need a `gh` login or write access; it MUST end by printing the next commands (`debaser list`, `debaser build`, and `debaser trust` when the clone holds an untrusted project recipe). With `--json` it MUST print `{"directory", "cloned", "patches", "pin": {"commit", "tag"} or null, "next"}` (contracts/cli.md).
- **FR-023**: An imported list MUST be evolvable with the existing commands (`pin`, `pin --clear`, `add`, `move`, `remove`, `build`) without any import-specific state.

### Key Entities

- **Upstream pin**: part of the upstream configuration in the patch list; a full commit (what builds) and an optional tag name (for readability and moved-tag detection). Absent means "follow the branch head".
- **Shared patch list (exported file)**: a versioned, self-contained description of a build: upstream URL and branch, pin or head mode, integration branch, base recipe choice, live patches in merge order (source, description, added date, patch pin, acceptance check), and the inlined local recipe override. References only; never source code or secrets.
- **Patch list**: the existing private list in the git common directory; import creates one, export reads one.
- **Local recipe override**: the existing `recipe.toml` beside the patch list; inlined on export, written back on import.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: A user can move a build from the branch tip to a release tag, and back, with one command each, and the next build's base matches the request in 100% of fixture runs.
- **SC-002**: Every existing test for unpinned lists passes unchanged, and an unpinned list's `--json` output is byte-identical to before.
- **SC-003**: A receiver with only the exported file, network access and no credentials can go from an empty directory to a completed build of the same patches in two commands (`import`, then `build`). Warnings that `gh` could not tell a PR's state are expected for such a receiver and do not count against this.
- **SC-004**: For a fixture list whose patch sources have not moved since the export (or are held by patch pins), the receiver's build merges the same patch commits onto the same base commit as the sharer's build.
- **SC-005**: An import into a target with an existing patch list leaves every file and branch of the target unchanged in 100% of fixture runs.
- **SC-006**: No exported file in the test suite contains a credential, an absolute local path, a harness setting, a publish target or a retired patch.

## Assumptions

- Only one user maintains debaser; the patch list format can gain an optional field without a migration, and older debaser versions do not need to read pinned lists.
- The pin accepts tags and commits. Branch names and pull requests are refused by `pin` (a branch is what the unpinned mode already follows).
- The exported file is JSON with its own schema (`schemas/shared-1.json`) beside `schemas/patches-2.json`, because its own-branch translation, inlined recipe and URL-only upstream differ from the private list's shape.
- The rebase mode does not travel: on the receiving side own branches become fork branches, so there is nothing for it to rebase.
- The upstream remote name is not carried; on import the upstream remote is `origin` of a fresh clone, or the adopted clone's remote that points at the upstream repository.
- The project recipe committed in the upstream repository needs the receiver's own `debaser trust`; import gives this as guidance among the next commands, not as a flag.
- The fork URL for own branches is the URL of the remote own branches are pushed to (origin, as the manifest's fork URL is today).
