# Deep Review Findings

**Date:** 2026-12-17
**Branch:** 014-pin-and-share-patchlist
**Rounds:** 3 (round 1 full review, rounds 2 and 3 on the fix commits)
**Gate Outcome:** PASS
**Invocation:** quality-gate (ship pipeline)

## Summary

| Severity | Found | Fixed | Remaining |
|----------|-------|-------|-----------|
| Critical | 1 | 1 | 0 |
| Important | 27 | 27 | 0 |
| Minor | 30 | 15 | 15 |
| Notable | 8 | - | 8 |
| **Total** | **66** | **43** | **23** |

Counts are after deduplication across sources.

**Agents completed:** 5/5 internal (goal alignment skipped: no PR), plus CodeRabbit and Codex; Copilot disabled in config.
**Agents failed:** none. The first CodeRabbit call used an option the installed CLI lacks (`--files`) and was rerun with `--committed --base main`.

## Findings

### FINDING-1
- **Severity:** Critical
- **Confidence:** 90
- **File:** crates/debaser/src/share/import.rs (check_recipe, write_list), crates/debaser/src/share/export.rs (local_recipe)
- **Category:** security
- **Source:** security-agent (also reported by: correctness-agent, codex, coderabbit)
- **Round found:** 1
- **Resolution:** fixed (round 1, fb97038)

**What is wrong:** A prompt file path only had to stay inside debaser's directory. A shared recipe could name `recipe.toml`, `patches.json` or `trust.json` as a prompt file, and the import wrote it last, over the state it had just written.

**Why this matters:** A file could replace the confirmed recipe with unconfirmed commands, forge a trust record for an attacker's project recipe, or inject a harness or publish target into the list.

**How it was resolved:** `prompt_path_problem` refuses debaser's own file and directory names (and their temporary copies) on import and export, `without_links` refuses paths through symbolic links, and the import writes prompts, then the recipe, then the patch list.

### FINDING-2
- **Severity:** Important
- **File:** crates/debaser/src/share/import.rs (commands)
- **Category:** security
- **Source:** security-agent (also: codex)
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** Inline prompt overrides were never listed, and prompt files showed only their name, so a file bringing only an agent prompt imported without the FR-021 question. **How it was resolved:** every prompt override is listed with its text.

### FINDING-3
- **Severity:** Important
- **File:** crates/debaser/src/share/import.rs (commands)
- **Category:** security
- **Source:** security-agent (also: codex)
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** Acceptance arguments were printed raw and space-joined; escape sequences could hide what runs. **How it was resolved:** lines pass through `visible`, arguments with spaces, quotes or control characters are quoted.

### FINDING-4
- **Severity:** Important
- **File:** crates/debaser/src/share/import.rs, crates/debaser/src/share/export.rs
- **Category:** security
- **Source:** codex
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** A symlinked prompt directory let an import write outside debaser's directory, and let an export inline a file from anywhere. **How it was resolved:** `without_links` on both sides, checked again right before each write.

### FINDING-5
- **Severity:** Important
- **File:** crates/debaser/src/share/format.rs, crates/debaser/src/share/import.rs (read_file)
- **Category:** correctness
- **Source:** architecture-agent (also: correctness-agent, codex, coderabbit)
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** The shared file's own validator drifted from the patch list's: `timeout: 0` imported and left a list no command could load. **How it was resolved:** the list a file becomes passes `patchlist::validate` before anything changes; export runs `SharedList::check` so it never writes a file import refuses.

### FINDING-6
- **Severity:** Important
- **File:** crates/debaser/src/cli/commands/pin.rs (on_upstream)
- **Category:** correctness
- **Source:** correctness-agent (also: codex)
- **Round found:** 1
- **Resolution:** fixed (rounds 1 and 2)

**What is wrong:** A full commit the clone already had was checked only against the tracked branch and tags, so an untagged release-branch commit was refused (FR-002). **How it was resolved:** checked against all upstream branches, fetched into a per-process scratch namespace that is deleted afterwards, so stale or user refs never vouch.

### FINDING-7
- **Severity:** Important
- **File:** crates/debaser/src/rebase/rebase.rs (finish)
- **Category:** correctness
- **Source:** correctness-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** Under a pin, an aborted rebase of an own branch on a newer upstream passed the "rebased" check and carried post-pin commits into the build (FR-004). **How it was resolved:** under a pin the branch's cut point must be the pin.

### FINDING-8
- **Severity:** Important
- **File:** crates/debaser/src/share/import.rs (clone)
- **Category:** production-readiness
- **Source:** production-agent (also: codex)
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** `git clone` ran without `GIT_TERMINAL_PROMPT=0` or stall detection. **How it was resolved:** the clone runs with the network environment of the other remote commands.

### FINDING-9
- **Severity:** Important
- **File:** crates/debaser/src/cli/main.rs, crates/debaser/src/share/import.rs
- **Category:** external
- **Source:** coderabbit (major)
- **Round found:** 1
- **Resolution:** fixed (rounds 1 and 2)

**What is wrong:** `import` ignored `--dir` and `DEBASER_DIR`. **How it was resolved:** the directory resolves as for every command, is checked (upgrade state, list, recipe, prompts) before the question, locked, and named in the next commands.

### FINDING-10
- **Severity:** Important
- **File:** crates/debaser/src/share/import.rs (write_list, undo)
- **Category:** correctness
- **Source:** codex (also: production-agent, correctness-agent, coderabbit)
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** A failed write after `patches.json` left a half import that blocked retries; an existing local recipe was overwritten. **How it was resolved:** the patch list is written last, written files are removed on failure, an existing recipe or prompt file is refused.

### FINDING-11
- **Severity:** Important
- **File:** crates/debaser/src/cli/commands/pin.rs
- **Category:** correctness
- **Source:** codex (also: correctness-agent, production-agent, coderabbit)
- **Round found:** 1
- **Resolution:** fixed (round 1)

**What is wrong:** A refused full-commit pin deleted `refs/debaser/upstream_pin`, the gc anchor of the pin in force. **How it was resolved:** candidates are fetched into a scratch ref.

### FINDING-12 to FINDING-15
- **Severity:** Important
- **Source:** codex
- **Round found:** 1
- **Resolution:** fixed (rounds 1 and 2)

- A fetched pin id that is no commit was recorded or built: now `is_commit_object` is required (also annotated tag ids, round 2).
- Deleted upstream tags still vouched for a short commit: mirrored tags are refreshed and pruned to the pin's own tag.
- A pinned build stopped when the server refused the commit by id while its tag served it: the tag is tried first, fetched once.
- `move --propose` trusted a build on a different base under a pin (FR-008): only a build on the pin or on a base it contains.

### FINDING-16 to FINDING-18
- **Severity:** Important
- **Category:** test-quality
- **Source:** test-agent
- **Round found:** 1
- **Resolution:** fixed (round 1)

- The `move --propose` assertions in the pin test could not fail: replaced with the real skipped header and a control after `pin --clear`.
- US1-3 never checked that newer upstream commits are no drift: `0 upstream commits since the last build` and `newCommitsSinceBuild: 0` asserted.
- The fork-branch local-path stop was untested: test added.

### FINDING-19 to FINDING-25 (round 2)
- **Severity:** Important
- **Source:** codex (also: re-review agent)
- **Resolution:** fixed (round 2, 61f280c)

- A full annotated tag id passed `has_commit` (it peels): `cat-file -t` now.
- A clone failure emptied a directory files had appeared in during the question: a directory that existed is left alone and re-checked after the question.
- Stale remote-tracking branches vouched for a full commit: scratch namespace.
- `--dir` was not in the next commands: added, shell-quoted.
- The moved-tag check was skipped when only the tracked branch fetch failed: the tag is always fetched.
- A custom directory on a fresh import had no upgrade check and no lock: both added.
- A false "cannot provide" warning after the tag brought the commit: cleared.

### FINDING-26 to FINDING-28 (round 3)
- **Severity:** Important
- **Source:** re-review agent, codex
- **Resolution:** fixed (round 3)

- The round 2 propose test had one patch, so `move --propose` returned before the proposal logic: a second patch added, and the test now fails with the filter removed (checked).
- No test refused an annotated tag id or a commit only a deleted branch held: added.
- No test refused a populated `--dir` before the question: added.

## Notable Observations

### NOTABLE-1
- **File:** crates/debaser/src/run/fetch.rs, run/rebase_phase.rs, cli/commands/status.rs
- **Category:** architecture
- **Description:** "tracked only matters when pinned" is re-checked by hand at six sites; one accessor or a `Pinned { pin, tracked }` type would hold it.

### NOTABLE-2
- **File:** cli/commands/status.rs, run/fetch.rs
- **Category:** architecture
- **Description:** "merged upstream after the pin" is decided by two different expressions in `status` and `build`.

### NOTABLE-3
- **File:** cli/commands/status.rs
- **Category:** production-readiness
- **Description:** a pinned `status` adds up to four ancestry processes per row; the snapshot's batched merge checks could serve them.

### NOTABLE-4
- **File:** share/export.rs
- **Category:** correctness
- **Description:** FR-015's local-only patch pin rule is enforced for own branches only.

### NOTABLE-5
- **File:** run/rebase_phase.rs
- **Category:** correctness
- **Description:** pinned with an unknown tracked tip (offline, no remote-tracking ref), own branches fall back to the unpinned rule.

### NOTABLE-6
- **File:** share/export.rs
- **Category:** security
- **Description:** a local recipe often holds absolute home paths (`install_to`, `after_install`) that travel verbatim, against SC-006's letter.

### NOTABLE-7
- **File:** share/export.rs
- **Category:** test-quality
- **Description:** no test covers `base_recipe` or a PR patch pin traveling end to end, nor the "cannot reach the fork" fallback.

### NOTABLE-8
- **File:** rebase/cut.rs
- **Category:** correctness
- **Description:** with criss-cross history (two incomparable merge bases) the single merge base can let a post-pin upstream commit be replayed.

## Post-Fix Spec Coverage

All spec requirements verified after the fix loop. The fixes added checks and reordered writes; no requirement lost its implementation.

## Test Suite Results

| Round | Test Command | Exit Code | Failures | Status |
|-------|-------------|-----------|----------|--------|
| baseline | `cargo test` (fast tier) | 0 | 0 | passed (783 unit + 157) |
| 1 | `cargo test`; integration pin, share, rebase, propose_merged, status, recipes | 0 | 0 | passed (2 share tests failed once on a message order, fixed before commit) |
| 2 | same set | 0 | 0 | passed |
| 3 | `cargo test`; integration pin, share | 0 | 0 | passed |

`cargo clippy --all-targets --features debaser/slow-tests` and `cargo fmt --check` clean after every round. The full slow tier (`cargo test-all`) was not run here.

## Remaining Findings

No Critical or Important finding remains. Remaining Minor findings, by decision or left for later:

- Recipe steps and `after_install` in the confirmation and trust question are still space-joined (acceptance checks are quoted) (crates/debaser/src/recipes/trust.rs `runs_of`).
- ForkRef to SharedSource mapping written twice; pin JSON object built by hand in four places; `has_commit`, `safe_relative`, merge-base helpers live in feature modules; `KnownBase::tracked_tip` unused (architecture).
- A pinned build makes up to three fetches; `status --fetch` under a pin fetches the tracked branch twice; `known_base` adds one `rev-parse` process to unpinned `status` and `push` (production).
- No test for the base.rs tag fallback, an aborted rebase under a pin, a clone failure into an existing `--into` directory, `undo` on interruption, a running-build `pin` refusal, the move/remove assertions in the receiver test (test quality).
- A clone that fetches but fails on checkout inside an existing `--into` directory relies on git's own cleanup (codex round 3).
- Under a pin, a report from an ancestor base is reused by source key even when the PR gained commits since; the same holds for unpinned lists since spec 010 (codex round 3).
- Credentials typed into a recipe command travel verbatim in the export (coderabbit; FR-011 inlines the recipe as is, FR-014 forbids credentials).
- Export checks own branches through the authenticated push URL; a private fork passes even though a receiver cannot fetch it (codex).

## Resolved after review

The maintainer decided the three open findings; each is implemented test first.

- **Credentials in the inlined recipe** (coderabbit, FR-014 against FR-011): `debaser export` now stops, with nothing written, when `recipe.toml` or an inlined prompt file holds a URL with credentials (`user:password@`, `https://token@`) or a token starting with `ghp_`, `gho_`, `ghs_`, `github_pat_` or `glpat-`: `cannot export: <file> line <n> looks like it holds a credential; remove it from the recipe first`. The check is `share/credentials.rs`, built on the fork URL rule `url_problem`; unit tests there, integration test `a_credential_in_the_recipe_or_a_prompt_file_stops_the_export`.
- **Private fork passes export** (codex, FR-013 and US2 acceptance 4): own branches are now checked at the URL the file names (`{DEBASER_GITHUB base}/<owner>/<repo>.git` for a GitHub fork, the credential-free HTTPS URL otherwise) with an anonymous `git ls-remote` (no credential helper, `GIT_TERMINAL_PROMPT=0`, no askpass, `protocol.ssh.allow=never`). When it fails, the export stops: `cannot export: the fork <url> is not publicly readable; own branches <b...> need a public fork`. The old fallback to the last fetched copies (and its untested "cannot reach the fork" warning, NOTABLE-7) is gone. Integration test `a_fork_a_receiver_cannot_read_stops_the_export`.
- **Criss-cross history under a pin** (NOTABLE-8): the cut point keeps git's own pick of the merge bases, and a pinned build or rebase now warns for each own branch to rebase that has several merge bases with the tracked tip or the pin: `<branch> has several merge bases with upstream; check that no upstream commit newer than the pin came along` (a `base-warning` event, shown with the run's other warnings). Unit tests in `rebase/cut.rs`; the proper fix is in brainstorm/idea-inbox.md as `criss-cross-cut-point-replay-set`.
