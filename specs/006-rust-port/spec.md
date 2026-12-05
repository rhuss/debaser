# Feature Specification: Port debaser to Rust

**Feature Branch**: `006-rust-port`

**Created**: 2026-11-30

**Status**: Draft

**Input**: User description: "Port debaser from TypeScript/Bun to Rust, based on the brainstorm at brainstorm/08-rust-port.md. Feature-frozen, faithful Rust port; commands, flags and output (plain output, live view, stops, handoffs) stay identical; on-disk files get fresh schemas with no 0.1.x compatibility and a documented upgrade break; output parity verified by running scenarios against both the TypeScript and Rust binaries; performance wins in scope: fewer git processes (batched queries) and parallel fetches of independent patches (the one allowed live-view difference); headless/CI mode out of scope but the event stream stays the single run-to-output boundary and all prompts go through one place; small dependency footprint, no TUI framework, no git library, binary size checked in CI; the release pipeline (asset names, checksums, Homebrew tap, COPR, AUR) stays and only the build step changes. Goal: binary of a few MB instead of 90 to 110 MB." Extended during planning: recipes get a streamlined format with a published JSON Schema and a `debaser recipe schema` command, aimed at people and agents writing recipes.

## Background

debaser 0.1.2 ships as a self-contained binary of 90 to 110 MB per platform, almost all of it an embedded JavaScript runtime. Reducing the size requires a native implementation, and the maintainer chose Rust (see `brainstorm/08-rust-port.md` for the alternatives considered). This feature replaces the implementation and keeps everything a user sees, with one deliberate exception: the recipe format is redesigned for clarity and gets a published schema (User Story 6), since debaser has no users yet beyond the maintainer. New features are frozen until the port is complete, and the TypeScript implementation is removed at the end of this feature.

## Clarifications

### Session 2026-11-30

- Q: When debaser refuses a 0.1.x debaser directory, how does the user get to a clean state so `debaser add` can work again? → A: The refusal message prints an exact command that moves the old directory aside (for example `mv <dir> <dir>.0.1`); debaser itself never moves, deletes or changes the old files.
- Q: How should the new state files mark their format version so debaser can tell them apart from 0.1.x files? → A: New formats start at `version: 2`; a state file with version 1 or no version field is a 0.1.x file.
- Q: Should the local recipe in the debaser directory (`<dir>/recipe.toml`) be carried over when the old directory is moved aside? → A: Yes. It is user input and never a 0.1.x state-file trigger; when one exists, the refusal message also prints the command that copies it into the fresh directory and says it must be rewritten in the new recipe format (amended by the recipe-format answer below).
- Q: Besides terminal output, exit codes and frames, which files written to disk should the parity suite compare against 0.1.2? → A: `report.md` and the handoff and harness prompt files, masked; step logs only need to exist at the same paths.
- Q: Should `manifest.json`, which recipe steps read through `DEBASER_MANIFEST`, keep its 0.1.2 content? → A: No. It gets a fresh v2 format like the other state files; step scripts that read it must adapt, and the release notes say so.
- Q: Should the recipe format stay as in 0.1.2? → A: No. Recipes (built-in, repository and local) get a streamlined v2 format optimized for people and agents writing them, described by a published JSON Schema with a description and example for every field, and printed by a new `debaser recipe schema` command. Broader CLI and output changes wait for a follow-up feature, because the parity suite needs unchanged output.
- Q: When a fetch fails during a parallel fetch phase, what should happen to the other fetches and to their output? → A: Results are buffered and released in patch-list order; once the first failing patch in list order is known, the remaining fetches are cancelled and only what 0.1.2 would print is shown (notes and warnings of earlier patches, then the failure).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Same tool, small download (Priority: P1)

A user who installs or upgrades debaser through Homebrew, a release binary, COPR or AUR gets a binary of a few MB. Every command (`add`, `remove`, `move`, `list`, `build`, `rebase`, `continue`, `rollback`, `status`, `recipe`, `trust`, `--version`, `--help`) accepts the same arguments, prints the same text, writes the same JSON to standard output with `--json`, and ends with the same exit codes as 0.1.2, apart from the recipe-related differences that FR-002a lists.

**Why this priority**: The smaller binary is the reason for the port. Identical behavior keeps it a drop-in replacement, so users and their scripts need no changes.

**Independent Test**: Run the parity scenario suite against the 0.1.2 binary and the new binary in the same test world and compare standard output, standard error and exit code per scenario; compare the release asset sizes.

**Acceptance Scenarios**:

1. **Given** a scenario from the parity suite (for example adding an upstream PR, a fork branch and an own branch, then building), **When** it runs against both binaries, **Then** standard output, standard error and exit code match after masking the values that differ by nature (the test world's temporary paths, process ids and the version number); timestamps, durations and commit ids are made identical by the test hooks of FR-011a and are compared unmasked.
2. **Given** a merge conflict without a harness, **When** `build` stops, **Then** the stop message, the log path, the ready-to-run prompt and exit code 2 match 0.1.2, and `continue` and `rollback` behave as in 0.1.2.
3. **Given** a published release, **When** a user downloads the asset for their platform, **Then** it is at most 10 MB and verifies against `SHA256SUMS`.
4. **Given** `--help` or a usage error, **When** debaser prints its usage, **Then** the text is identical to 0.1.2 except for the added `recipe schema` line (FR-002a).

---

### User Story 2 - The live view looks and behaves the same (Priority: P1)

On a terminal, `build`, `rebase` and `continue` show the live view with the same layout, colors, gradients, spinners, clocks, hyperlinks, end cards and desktop notification as 0.1.2. `--verbose` pins the view above the full log on tall terminals and draws inline on short ones. Spinners and clocks keep moving while long git operations run. Piped output stays plain.

**Why this priority**: The live view is the part of debaser users look at the most; a port that changes its look would be noticed immediately.

**Independent Test**: Record the frames both binaries draw for the same scenarios at fixed terminal sizes and with a fixed clock, and compare them.

**Acceptance Scenarios**:

1. **Given** a terminal of a fixed size and a fixed clock, **When** the same scenario runs under both binaries, **Then** the recorded frames match, except where FR-002a allows a difference.
2. **Given** a git operation that blocks for several seconds, **When** the live view is shown, **Then** the spinner and clock keep updating at least every 200 ms.
3. **Given** a run interrupted with Ctrl-C, **When** debaser exits, **Then** the terminal is restored (cursor, colors, scroll region) and the exit code is 130.
4. **Given** output redirected to a file or pipe, **When** `build` runs, **Then** no escape sequences are written and the plain lines match 0.1.2.
5. **Given** a run that waits for an answer or takes longer than one minute, **When** the question appears or the run ends, **Then** the same desktop notification as in 0.1.2 is sent.

---

### User Story 3 - Builds with many patches finish sooner (Priority: P2)

A user with many patches from different forks and PRs sees the fetch phase of `build` take roughly as long as the slowest single fetch, not the sum of all fetches. Quick commands (`list`, `status`, `--version`) respond without a noticeable startup delay.

**Why this priority**: The maintainer asked for the most performant approach. Network fetches and git calls dominate run time, so this is where users notice speed.

**Independent Test**: In a test world whose remotes add a fixed delay to each fetch, time the fetch phase for a list of eight patches from separate remotes; count the git processes `list` and `status` start.

**Acceptance Scenarios**:

1. **Given** eight patches on eight remotes, each fetch delayed by one second, **When** `build` runs, **Then** the fetch phase takes less than three seconds.
2. **Given** several fetches in progress at once, **When** the live view is shown, **Then** each fetch in progress is visible with its own spinner, and the finished fetches are listed in patch-list order.
3. **Given** two fetches that fail in the same run, **When** the run stops, **Then** it stops before anything is reset (as in 0.1.2), cancels the fetches still running, and reports the failure of the patch that comes first in the patch list, with the same wording and plain output as 0.1.2.
4. **Given** a patch list of ten patches, **When** `list` runs, **Then** it starts at most half as many git processes as 0.1.2 does for the same list.

---

### User Story 4 - A clear break when upgrading from 0.1.x (Priority: P2)

A user who upgrades from 0.1.x finds that debaser no longer reads the state it kept before (patch list, run state, trust records, timings, manifests, reports). debaser recognizes the old files, does not misread or silently overwrite them, and tells the user what to do. The release notes and README describe the break before the user upgrades.

**Why this priority**: Starting afresh with the file formats was an explicit decision; the cost of that decision must not be a confusing failure or lost data.

**Independent Test**: Create a debaser directory with 0.1.2, including a stopped run, then run each command of the new binary against it.

**Acceptance Scenarios**:

1. **Given** a debaser directory written by 0.1.x, **When** any command that reads state runs, **Then** debaser refuses with exit code 1 and a message that names the directory, says the files come from 0.1.x, and prints the exact command that moves the old directory aside, and it changes no file.
2. **Given** a stopped 0.1.x run, **When** the user reads the release notes, **Then** they learn to finish or roll back the run with 0.1.x before upgrading.
3. **Given** a 0.1.x patch list, **When** debaser refuses it, **Then** the message tells the user to re-add their patches with `debaser add` after moving the old directory aside (FR-019).
4. **Given** the user ran the printed move command, **When** they run `debaser add`, **Then** debaser starts a fresh debaser directory and the moved directory is untouched.
5. **Given** a 0.1.x debaser directory that also holds a local `recipe.toml`, **When** debaser refuses it, **Then** the message also prints the command that copies the recipe into the fresh directory and says the recipe must be rewritten in the new recipe format.

---

### User Story 5 - Releases ship the new binary through the same channels (Priority: P3)

The maintainer tags a release and the existing pipeline builds the four platform binaries, publishes them under the same asset names with `SHA256SUMS`, and updates the Homebrew tap, COPR and AUR as today. The pipeline refuses a release whose binary grows past the size limit.

**Why this priority**: The release pipeline was just finished (spec 005); the port must reuse it, not rebuild it.

**Independent Test**: Run the release workflow for a test tag and check asset names, checksums, the size check and the generated channel files.

**Acceptance Scenarios**:

1. **Given** a release tag, **When** the release workflow runs, **Then** it publishes `debaser-<version>-<os>-<arch>` for linux-amd64, linux-arm64, darwin-arm64 and darwin-amd64, plus `SHA256SUMS`, as in 0.1.2.
2. **Given** a binary larger than 10 MB, **When** CI or the release workflow builds it, **Then** the job fails and names the binary and its size.
3. **Given** the Linux binaries, **When** installed on a supported distribution or in a minimal container, **Then** they run without extra system libraries beyond what 0.1.2 needed.

---

### User Story 6 - Writing a recipe is easy for people and agents (Priority: P2)

A user, or a coding agent working for them, writes a recipe for a project (`.debaser/recipe.toml` in the repository or `recipe.toml` in the debaser directory). Every concept in the format has one obvious name and place. A published JSON Schema describes every key with a description and an example, so editors complete and check the file while it is written, and an agent can generate a valid recipe from the schema alone. `debaser recipe schema` prints that schema. When a recipe is wrong, debaser names the file, the line and column, the key and what it expected, and suggests the closest known key for a typo.

**Why this priority**: Recipes are the main thing users write for debaser. The 0.1.2 format has avoidable stumbling blocks (one word with two meanings, two keys that pick a base recipe, rules hidden in naming), and agents write recipes more reliably against a real schema.

**Independent Test**: Write each built-in recipe and a set of example recipes in the new format; validate them against the published schema with a standard JSON Schema tool and with debaser; feed deliberately broken recipes to debaser and check the error messages; compare `debaser recipe schema` with the published schema file.

**Acceptance Scenarios**:

1. **Given** any binary of this release, **When** the user runs `debaser recipe schema`, **Then** it prints the recipe JSON Schema to standard output and exits 0, without needing a repository, a debaser directory or the lock.
2. **Given** the published schema, **When** it is compared with what debaser accepts, **Then** every recipe the schema accepts is accepted by debaser and every key debaser accepts appears in the schema with a description and an example. **SUPERSEDED**
2. **Given** the published schema, **When** it is compared with what debaser accepts, **Then** every recipe debaser accepts passes the schema, every recipe the schema accepts passes debaser's key and type checks, and every key debaser accepts appears in the schema with a description and an example. debaser also refuses what the schema cannot express, because the schema describes one file without knowing where it lies: a key in a layer that does not allow it (`name` and `detect_files` outside built-in base recipes, `repository` outside built-in project recipes, `base` and `replace_steps` in a base recipe) and a step name used twice in one file.
3. **Given** a recipe with a misspelt key, **When** debaser reads it, **Then** it refuses with exit code 1 and a message that names the file, line and column, the key path, and the closest known key.
4. **Given** a recipe written in the 0.1.x format, **When** debaser reads it, **Then** it refuses with exit code 1 and a message that names the file, says it uses the 0.1.x recipe format, and points to `debaser recipe schema` and the guide.
5. **Given** the built-in recipes rewritten in the new format, **When** builds run with them, **Then** they run the same steps in the same order with the same commands as in 0.1.2.

---

### Edge Cases

- A debaser directory contains files from both 0.1.x and the new version (for example after a downgrade and upgrade again): debaser treats any 0.1.x file as the old format and refuses, as in User Story 4.
- A newer debaser's files are read by this version: debaser refuses with the same "from a newer tool" message as 0.1.2 does today.
- A user downgrades to 0.1.2 after the new version wrote its files: 0.1.2 sees `version` 2 and refuses with its existing "newer than this debaser understands" message (FR-017).
- A terminal is resized while the live view runs: the view redraws at the new size as in 0.1.2.
- Text with wide characters, emoji or combining marks in patch titles: widths, wrapping and cutting with `…` match 0.1.2.
- An ssh remote needs an answer on the terminal (a key passphrase without an agent, an unknown host key): debaser's fetches run without a terminal, several at once, so ssh cannot ask; it fails at once with its own message ("Permission denied (publickey)", "Host key verification failed.") and the fetch fails as in 0.1.2, with nothing reset (FR-002a f). The user loads the key into ssh-agent or connects once with ssh.
- A fetch hangs: other fetches continue, and the run behaves on SIGINT, SIGTERM and SIGHUP as in 0.1.2 (exit codes 130, 143, 129, terminal restored, lock released).
- More patches than the fetch concurrency limit: the extra fetches wait their turn and the output order stays the patch-list order.
- A later patch's fetch fails before an earlier patch's fetch finishes: debaser waits for the earlier patches, then stops at the first failure in patch-list order and cancels what is still running (FR-015).
- `git` or `gh` missing or too old: the same messages and exit codes as 0.1.2.
- A repository recipe (`.debaser/recipe.toml`) committed for 0.1.x: debaser refuses it with the 0.1.x recipe message (User Story 6), naming the file inside the upstream tip, and asks for no trust before it parses.
- A recipe file references the schema with a `#:schema` comment pointing at an older or newer schema version: debaser decides by the recipe's own version key, not by the comment.

## Requirements *(mandatory)*

### Functional Requirements

**Behavior parity**

- **FR-001**: debaser MUST accept the same commands, arguments, flags, environment variables (including `DEBASER_DIR`) and defaults as 0.1.2.
- **FR-002**: debaser MUST print the same text to standard output and standard error as 0.1.2 for every command, including usage, errors with their hints, progress lines, stop messages, handoff prompts and end-of-run summaries.
- **FR-002a**: Output may differ from 0.1.2 only in these places, each listed in the parity suite with the reason: (a) the fetch section of the live view (FR-014); (b) messages about recipe contents, recipe validation and recipe syntax errors, and the output of `debaser recipe` (plain and `--json`), which follow the new recipe format; (c) the usage text, which gains the `recipe schema` command; (d) `--version`, which prints the new version number; (e) a command named like a property of a JavaScript object (`toString`, `constructor`, `__proto__`), where 0.1.2 crashed with an engine error and the port reports an unknown command (exit 1 in both); (f) a fetch over ssh that needs an answer on the terminal (a key passphrase, an unknown host key): 0.1.2 let ssh ask there, the port runs fetches without a terminal, so ssh fails at once with its own message and the fetch fails as any failed fetch does.
- **FR-003**: The JSON that `list`, `build`, `rebase` and `status` print with `--json` MUST keep the 0.1.2 shape, since scripts read it. `recipe --json` follows the new recipe format (FR-002a).
- **FR-004**: debaser MUST end with the same exit codes as 0.1.2 (0 to 6 and 129, 130, 143) in the same situations.
- **FR-005**: The live view MUST draw the same frames as 0.1.2 for the same state, terminal size and clock, with the exceptions of FR-002a.
- **FR-006**: Animations in the live view MUST keep updating while git, gh, recipe steps or harnesses run.
- **FR-007**: debaser MUST restore the terminal on every way a run ends, including signals and errors.
- **FR-008**: The behavior of the built-in recipes (steps, order, commands), recipe layering, trust prompt, acceptance checks, harness invocation and verification, rerere replay, worktree handling, rollback and report contents MUST behave as in 0.1.2.
- **FR-009**: debaser MUST keep shelling out to `git` and `gh` for all repository and GitHub operations, with the same minimum `git` version as 0.1.2.

**Verification**

- **FR-010**: The project MUST have a parity suite of scenarios that runs against any debaser binary in a scripted test world (temporary repositories, a fake `gh`, stub harnesses) and records standard output, standard error, exit code, the contents of `report.md` and of the handoff and harness prompt files (masked like terminal output), and, for the live view, frames at fixed terminal sizes with a fixed clock. Step logs are checked only for existence at the 0.1.2 paths, not for content.
- **FR-011**: Until the TypeScript implementation is removed, the parity suite MUST compare the new binary against the TypeScript binary built from the same commit; after removal, it MUST compare against the recorded expected outputs.
- **FR-011a**: Both implementations MAY expose test-only hooks, set through environment variables, that fix the clock, the terminal size and similar run-specific inputs for recording. The hooks MUST NOT change behavior when unset. The TypeScript hooks are added at the start of the freeze, before any Rust code is compared against them.
- **FR-012**: `docs/behavior-contract.md` MUST be rewritten for the new suite: each scenario of the current contract is listed as carried (with the test that covers it) or dropped (with the reason, for example "pins the 0.1.x file format").
- **FR-012a**: Every test case of the current TypeScript suite (unit tests beside the modules and tests under `tests/`) MUST be listed as carried (with the new test that covers it) or dropped (with the reason), and an automated check MUST fail when a carried entry names a test that does not exist, as `tests/contract.test.ts` does today.
- **FR-012b**: Any bug fix released for 0.1.x while this feature is open MUST add a parity scenario that covers the fix, so the port inherits it.

**Performance**

- **FR-013**: debaser MUST fetch independent patches in parallel, up to a fixed concurrency limit of at least 4, and MUST NOT start resetting or merging until every fetch has finished.
- **FR-014**: When fetches run in parallel, the live view MAY show several fetches in progress at once; apart from the recipe-related text of FR-002a, this is the only allowed live-view difference from 0.1.2. Plain output and the report MUST list fetch results in patch-list order.
- **FR-015**: Fetch results (each patch's progress line, notes, warnings and outcome) MUST be released to the event stream in patch-list order. The live view's fetch items (FR-014) MAY show a fetch as finished as soon as it finishes, in its patch-list position; a failed fetch shows as failed only once its failure is the one reported. When fetches fail, debaser MUST report the failure of the first failing patch in patch-list order, with 0.1.2's wording, MUST cancel the fetches still running as soon as that patch is known, and MUST NOT show notes or warnings of patches after it, so plain output matches 0.1.2.
- **FR-016**: `list` and `status` (without `--fetch`) MUST start at most half as many git processes as 0.1.2 for the same patch list.

**Fresh file formats and the upgrade break**

- **FR-017**: debaser's state files (patch list, run state, trust records, timings, manifest, report result) MUST use new formats that each carry a numeric `version` field starting at 2. A state file with `version` 1 or without a `version` field is a 0.1.x file. Because 0.1.2 refuses versions above 1 as "newer", a downgrade to 0.1.2 refuses the new files without changes to 0.1.x.
- **FR-017a**: Only file contents change. File names, the directory layout (debaser directory, build directory, report and log locations, the `latest` link) and every path debaser prints MUST stay as in 0.1.2.
- **FR-018**: When debaser finds a 0.1.x state file, it MUST refuse with exit code 1, change nothing, and print a message naming the file's directory, its origin (0.1.x) and an exact, copy-pasteable command that moves the old directory aside (for example `mv <dir> <dir>.0.1`). debaser MUST NOT move, rename or delete the old directory itself, and offers no flag to do so. When the old directory holds a local recipe (`<dir>/recipe.toml`), the message also prints the exact command that copies it into the fresh directory after the move and says that the recipe must then be rewritten in the new recipe format (FR-031).
- **FR-019**: debaser MUST NOT read, import or convert a 0.1.x patch list. Users move the old directory aside with the command from FR-018, then recreate their list with `debaser add`; the refusal message says so.
- **FR-020**: The README and the release notes of the first Rust release MUST describe the break: finish or roll back any stopped run with 0.1.x, upgrade, recreate the patch list as FR-019 defines, rewrite any recipe in the new format (FR-027), and adapt recipe steps that read `DEBASER_MANIFEST` to the v2 manifest.

**Recipe format and schema**

- **FR-027**: Recipes (built-in, repository `.debaser/recipe.toml` and local `<dir>/recipe.toml`) MUST use a new format that carries an explicit format version and gives every concept one name and one place: no key with two meanings, a single way to name the recipe a file builds on, and no rule hidden in naming conventions. The plan defines the format.
- **FR-028**: A JSON Schema of the recipe format MUST be published in the repository and in the guide. It MUST give every key a description and at least one example, and MUST come from the same definitions debaser validates against, so the two cannot drift; a test MUST fail when they differ. Recipe files MAY reference it with a `#:schema` comment so editors validate them.
- **FR-029**: `debaser recipe schema` MUST print the recipe JSON Schema to standard output and exit 0. It needs no repository, debaser directory or lock.
- **FR-030**: Recipe errors MUST name the file, the line and column where known, the key path and what was expected; an unknown key MUST be refused with the closest known key suggested when one is close.
- **FR-031**: A recipe in the 0.1.x format MUST be refused with exit code 1 and a message that names the file, says it uses the 0.1.x recipe format and points to `debaser recipe schema` and the guide. debaser does not convert recipes.
- **FR-032**: The built-in recipes MUST be rewritten in the new format and MUST pass the published schema in CI.
- **FR-033**: The guide pages about recipes MUST describe the new format, and each example recipe in the guide MUST pass the schema in CI.

**Later headless mode**

- **FR-021**: Everything a run shows MUST come from its stream of run events, so a later output mode for CI can consume the same stream without changes to the run logic.
- **FR-022**: Every interactive question (trust prompt, numbered reordering, live-view questions) MUST go through a single point that a later non-interactive mode can answer or refuse.

**Size, footprint and release**

- **FR-023**: Each platform binary MUST be at most 10 MB; CI and the release workflow MUST fail a build that exceeds it.
- **FR-024**: debaser MUST NOT use a full-screen terminal UI framework or an in-process git implementation.
- **FR-025**: The release workflow MUST keep asset names, `SHA256SUMS`, the supported platforms and the Homebrew, COPR and AUR channels of spec 005. Only the build step and the calls to the release helpers change (from Bun scripts to `cargo xtask release`); the channel workflows otherwise keep their triggers, destinations and steps. **SUPERSEDED by FR-034**
- **FR-034**: The release workflow MUST keep asset names, `SHA256SUMS`, the supported platforms and the Homebrew, COPR and AUR channels of spec 005, and MUST refuse a tagged release for the same reasons as spec 005. The build step and the calls to the release helpers change (from Bun scripts to `cargo xtask release`); the channel workflows otherwise keep their triggers, destinations and steps. Two further changes make the dry run show what a release would publish: a job without write permission names the four assets, writes and checks `SHA256SUMS` and renders the channel packaging in every run, dry or not, and the publishing job only uploads what that job produced; and in a dry run the guard reports, without refusing, a commit outside `origin/main` or without a green CI run, so the pipeline can be tried from a branch before merge. A dry run still refuses a malformed tag, a version mismatch and an existing release.
- **FR-026**: At the end of this feature, the TypeScript sources, their tests and the JavaScript tooling (package manifest, lockfile, compiler configuration) MUST be removed from the repository, and contributor documentation MUST describe the new build and test commands.

### Key Entities

- **Patch list**: the ordered patches (source, description, pin, retired state and reason, position) and the upstream; the user's main data.
- **Run state**: a stopped or running build, its phase, the stop reason and what `continue` and `rollback` need.
- **Trust record**: which repository recipe versions the user trusted.
- **Timing history**: durations of earlier runs' phases, used for progress estimates.
- **Manifest and report result**: what a build installed and how each step ended; the report is also printed by `--json`.
- **Recipe**: user-written instructions for building a project (steps, dependency installation, artifact, prompts), layered from built-in, repository and local files; input, not state.
- **Recipe schema**: the published JSON Schema of the recipe format, generated from the definitions debaser validates against.
- **Run event**: one thing that happened during a run (a phase started, a line of output, a question, the end); the only input to every view.
- **Parity scenario**: a scripted session in the test world with its recorded expected output, exit code and frames.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Each published release asset is at most 10 MB, down from 90 to 110 MB in 0.1.2.
- **SC-002**: 100% of parity scenarios produce identical masked standard output, standard error, exit code, `report.md` and handoff and harness prompt files under both binaries; live-view frames are identical except where FR-002a allows a difference.
- **SC-003**: Every scenario of the current behavior contract is listed as carried or dropped, and every dropped scenario names a reason tied to the file-format break.
- **SC-004**: With eight patches on eight remotes and a one-second delay per fetch, the fetch phase finishes in under three seconds (0.1.2: about eight seconds).
- **SC-005**: `debaser --version` completes in under 20 ms on a warm start and under 100 ms on a cold start (0.1.2: about 35 ms and 320 ms), measured by a repeatable script on the maintainer's macOS machine before the release; the measured values are recorded with the feature.
- **SC-006**: `list` and `status` (without `--fetch`) start at most half as many git processes as 0.1.2 for a ten-patch list.
- **SC-009**: Every test case of the current TypeScript suite is listed as carried or dropped (FR-012a), and the automated check passes.
- **SC-007**: Running any command of the new binary against a 0.1.x directory changes no file and exits with code 1 and the upgrade message.
- **SC-010**: All built-in recipes and every example recipe in the guide pass the published recipe schema in CI, and `debaser recipe schema` prints exactly the published schema.
- **SC-011**: Every key in the recipe schema has a description and an example (checked by a test).
- **SC-008**: A tagged release publishes all four platform binaries and updates all three channels; the channel workflows differ from spec 005 only in how they call the release helpers.

## Assumptions

- The language is Rust (the maintainer's choice in the brainstorm); this spec states outcomes, and the plan covers how.
- debaser has a single user today: the maintainer, who uses it for the corgi project. The upgrade break therefore needs no migration tooling. The corgi patch list is migrated by hand once, outside the product: before switching, the maintainer records it with 0.1.2 (`debaser list --json`, including order, pins and descriptions), then re-adds it with the new binary and checks that `list` shows the same order. This one-off step is part of rolling out the release, not a requirement on debaser.
- Recipes are input, not debaser state: they never trigger the 0.1.x state-file refusal, but they move to the new recipe format of FR-027 (maintainer decision during planning). The only committed recipe in use is the one for the maintainer's corgi project, rewritten by hand when switching.
- Broader changes to commands, flags and output text are out of scope; they come in a follow-up feature once the Rust binary is the reference, because the parity suite depends on unchanged output.
- `--json` output counts as output and keeps its shape (FR-003); only the on-disk copies of state may change format. (Proposed by Claude, following "commands and output stay the same".)
- The first Rust release is 0.2.0, since the file formats break compatibility within 0.x.
- 0.1.3 (the current release when this feature started) differs from 0.1.2 only by its MIT license and version number. Every behavior this spec pins to 0.1.2 holds for 0.1.3 too, and the parity reference is always the TypeScript build of the same commit (FR-011).
- The fetch concurrency limit is a fixed default of at least 4 (the plan picks the value) and not a user setting in this feature.
- The port is large (about 11k lines of production code). Implementation may proceed in phases on the feature branch (for example: read-only commands first, then build and the live view), but it ships as one release; main never carries a half-ported debaser.
- The Homebrew, COPR and AUR channels repackage the release binaries (they do today), so they need no build toolchain change.
- Feature freeze: no other feature merges to main while this feature is open, apart from release and security fixes to 0.1.x.
- The parity suite runs on macOS and Linux in CI, like the current tests.
- The docs site under `docs/guide` describes behavior, not implementation, and needs only updates where it mentions how debaser is built.

## Revision Notes

### 2026-12-04: Schema acceptance in US6 scenario 2

- Superseded: US6/AS2 (replacement directly after it)
- Rationale: a JSON Schema describes one recipe file and cannot know its layer or require unique step names, so "every recipe the schema accepts is accepted by debaser" cannot hold; the layer rules (run 4) and the duplicate-step refusal stay, and the run 14 corpus marks those files `# schema: passes`.

### 2026-12-04: Release dry run shows the release files

- Superseded: FR-025 → FR-034
- Added: FR-034
- Rationale: run 15 moved naming, hashing and rendering into a read-only `assemble` job and let the guard only warn about `origin/main` and CI in a dry run, so quickstart step 9 (`SHA256SUMS`, rendered channel files) can be observed before merge; tagged releases refuse and publish as before.
