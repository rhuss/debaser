# External PR Substitution Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal** — Let Debaser build an external PR from a rebased branch in the operator's fork and generate a maintainer handoff for the published candidate.

**Architecture** — Keep `Patch.source` and all selectors tied to the original PR. Resolve the optional substitute through the existing own-branch pipeline, and check the original PR independently before using it. Save the selected commits in run state so reports, the manifest, and resumed builds describe what was actually used.

**Tech stack** — Rust 2024, Rust 1.93, Git, GitHub CLI, Serde/Schemars, and the integration suite's local Git world.

**Spec** — [Rebase an external PR for a build and maintainer handoff](../specs/2026-12-14-external-pr-substitution-design.md)

## Global constraints

- Keep rebase modes, worktree rules, standalone checks, review of agent fixes, and push leases for substitutes. Substitution never grants Debaser write access to the original PR branch.
- Preserve ordering, patch identity, PR metadata, and the acceptance check. Add optional fields to existing formats. Leave serialized output for entries without substitutions as before, including `DEBASER_PATCHES` compatibility.
- Use freshly fetched original heads for a new build, standalone rebase, and handoff. A resumed run uses its saved snapshot. A delayed push can publish a snapshot to its recorded fork under the existing lease.
- Leave dependent branch restacking and submission of the handoff to the operator. Test with local repositories and the existing `gh` stub.

## Review focus

- A failed PR fetch with a matching cached ref must block a fresh build. Task 2 tests this alongside a successful fetch of a changed head.
- A merge or squash that landed upstream can make the substitute unnecessary even when its branch is gone. Task 2 checks the shared merge rule before resolving the alternative.
- A fetch URL and push URL may point to different repositories. Tasks 1 and 3 check branch reservations and actual push destinations independently.
- An existing stopped run has already selected its inputs. Task 2 checks that it can continue after the PR changes and that the next build catches the change.
- A checked local snapshot can differ from the fork snapshot. Task 4 requires matching tips and verifies that check evidence is tied to the full candidate SHA.

## File responsibilities

- `core/patchlist.rs`, `schemas/patches-2.json`, and `cli/commands/substitute.rs` persist and edit the substitute. The CLI registry and usage describe the command forms.
- `run/substitution.rs` resolves the original PR, checks freshness and fork identity, and resolves a substitute through the own-branch source. `run/fetch.rs`, `run/rebase_phase.rs`, `rebase/select.rs`, and `run/known.rs` use this data at their existing entry points. `run/propose.rs` uses the selected inputs for order analysis.
- `core/runstate.rs` stores the origin and effective inputs. `cli/commands/{list,status,push}.rs`, `views/{list,status}.rs`, and `report/{manifest,report}.rs` expose the relationship and use the exact planned commit. `rebase/push.rs` checks the destination at the actual push.
- `report/substitution.rs` renders the printable handoff and finds evidence for the candidate commit. The user guide links the workflow from the patch list, status, and command reference.
- New integration scenarios go in `crates/debaser/tests/integration/substitution.rs`, registered in `integration/main.rs`. Use the fixture helpers in `integration/common.rs` and bare refs for remote-side assertions.

### Task 1. Register and clear a substitute in place

**Files** — `core/patchlist.rs`, `cli/{args,usage}.rs`, `cli/commands/{mod,substitute}.rs`, `schemas/patches-2.json`, `tests/support/mask.rs`, and the substitution integration module. Paths are under `crates/debaser/src` for Rust source and `crates/debaser` for tests.

**Interfaces** — Add `pub struct Substitution { pub branch: String, pub fork: String, pub original_head: String, pub original_upstream: String }` and `Patch.substitution: Option<Substitution>`. Serialize nested SHA keys as `originalHead` and `originalUpstream`. Add `run(ctx: &mut Context, o: &Options) -> Result<Outcome>` in `cli/commands/substitute.rs`.

- [ ] Add failing CLI tests. `creates_and_clears_a_substitute_in_place` should assert that `substitute #74 rebase/corgi-74` creates `refs/heads/rebase/corgi-74` at the fetched PR SHA, saves the upstream SHA, and preserves the patch array order, source, description, addition date, and acceptance command. Assert that `--clear` removes only the `substitution` field. Register a second fresh branch and confirm the first remains accessible. Retire and re-add the PR and confirm the archived entry retains the metadata while the new entry has none.
- [ ] Add `refuses_collisions_and_invalid_sources` with a pinned PR, a non-PR patch, a PR from `origin`, an invalid branch name, a stopped run, and a branch visible only at `origin`'s push URL. Each refusal preserves the patch list and any existing local ref. Add a parser test for malformed substitutions and a checked ref update test that confirms cleanup will not delete a tip advanced by another Git process.
- [ ] Run `cargo test -p debaser --features slow-tests --test integration substitution::`. Expect the creation test to fail because `substitute` is unavailable.
- [ ] Implement locked dispatch using `refuse_while_running`, `resolve_ref`, `fork_problem`, and the original PR source. Read the actual push destination, separate a missing remote branch from a failed lookup, and exclude own patch branches and the integration, backup, upstream, and published branch names. Use `refs::try_update_refs` with `Old::Absent` for creation and `Old::Is(original_head)` for rollback if the atomic config save fails. Store a credential-free destination identity and validate full SHA values and source compatibility when loading. Accept `substitute <pr> <branch>` and `substitute <pr> --clear`; add the handoff form in Task 4. Update patch literals, generate the schema with `cargo xtask schema`, and extend the legacy usage mask for the new help line.
- [ ] Run the substitution integration module, the patch list unit tests with `cargo test -p debaser --lib core::patchlist::`, and `cargo xtask schema --check`. Expect success. Commit with `feat(cli): register external PR substitutes`.

### Task 2. Build and rebase from the recorded fork branch

**Files** — `crates/debaser/src/run/{mod,substitution,fetch,rebase_phase,known,propose}.rs`, `core/runstate.rs`, `core/patchlist.rs`, `rebase/{select,origin_copy}.rs`, and `tests/integration/substitution.rs`.

**Interfaces** — Add `Patch::effective_source(&self) -> Cow<'_, Source>`. Add `resolve(ctx: &Context, patch: &Patch, upstream: &str) -> Result<Option<ResolvedSubstitution>>` in `run/substitution.rs`, with `ResolvedSubstitution` carrying the freshly fetched original metadata, optional effective `FetchedPatch`, and an optional existing `Skip`. Add `PlannedPatch.substitution: Option<Substitution>` for saved provenance. The existing `PlannedPatch.commit` remains the effective SHA, including after a successful rebase.

- [ ] Add `build_reuses_the_substitute_and_checks_the_original_slot` using `pull_request`, `upstream_moves`, conflicting `base.txt`, and the existing harness fixture. Add a second patch after #74 and a patch acceptance check that verifies the integration tree. Assert that the first build advances the substitute to a descendant of upstream while keeping the original PR ref at its old SHA. Assert that the second build merges the same effective SHA without invoking conflict resolution again and still runs the original acceptance check.
- [ ] Add `stale_pr_stops_build_and_rebase_before_branch_updates`, `failed_pr_fetch_cannot_use_the_cached_head`, `upstream_merge_skips_a_missing_substitute`, and `resume_uses_the_planned_substitute_after_the_pr_moves`. Move `refs/pull/74/head` in the upstream bare repo or delete the advertised ref while preserving the local cache. Compare ordinary own branch, substitute, and integration SHAs before and after the failed fresh commands. For the merge case supply `MERGED` with a reachable squash commit. For the resume case stop on a later patch, advance #74, finish the saved run with `continue`, and check that a new build rejects the stale source. Cover a matching `CLOSED` PR by asserting the existing warning and successful use of the substitute.
- [ ] Run `cargo test -p debaser --features slow-tests --test integration substitution::`. Expect the first fresh build to fetch the original conflicting PR and the stale-head assertions to fail.
- [ ] Implement `resolve` with the original PR's Git ref fetch and metadata. Evaluate upstream containment of the original fresh head or an upstream merge commit before requiring the fork branch. Otherwise require a fresh exact match with `original_head` and validate the recorded fork, then resolve the branch through `plugins/sources/branch.rs`. Have `fetch_all` preflight configured substitutes once against the just-fetched upstream, then pass their inputs to the coordinator. Keep release and error order and the ordinary single-source batch path. Have `fetch_patch` use the same resolver for `move --propose --fetch`. Use original PR metadata for links, skips, and warnings and the branch data for commit, ref, divergence, and older-copy handling.
- [ ] In `rebase_command`, preflight registered substitutes after fetching upstream and before moving any branch. Supply skipped PR display IDs to the existing selector and save the selected inputs before a possible standalone rebase stop. Use the effective branch in `select`, `plan_own_branches`, the rebase-off path, and `known_commits`. Keep the original display ID on rebase results. For an offline order proposal use the effective input for conflicts and the original PR head and metadata for PR merge detection. Resume keeps the saved selection.
- [ ] Run the substitution module, then `cargo test -p debaser --features slow-tests --test integration rebase::` and the `origin_copy::` and `order::` modules. Expect success. Commit with `feat(build): use verified external PR substitutes`.

### Task 3. Report effective inputs and bind pushes to the fork

**Files** — `crates/debaser/src/cli/commands/{list,status,push}.rs`, `views/{list,status}.rs`, `core/runstate.rs`, `rebase/{select,push}.rs`, `report/{report,manifest}.rs`, and `tests/integration/substitution.rs`.

**Interfaces** — Add `substitution` only to affected `list --json`, `status --json`, build-result, and manifest rows. The list exposes the saved metadata. Status adds `freshness` as `current`, `stale`, or `unknown`, and `fetched` for observation during this status call. Build results and manifests expose `branch`, `originalHead`, and `effectiveCommit`; skipped results use a null effective commit. Save standalone rebase evidence in its report using the original display ID, branch, successful target SHA, and `upstream.tip`.

- [ ] Add `status_distinguishes_cached_and_fetched_pr_heads`, `reported_source_and_effective_commit_are_both_available`, and `pending_push_cannot_follow_a_changed_origin`. Assert `fetched: false` for an ordinary status and a stale row with an actionable hint after `--fetch`, with no branch-tip change. A failed refresh must show unknown even if the cached PR head matches. Check for the PR URL and substitute branch in the human output and compare the reported effective SHA to the installed build manifest and actual merge input. Configure separate fetch and push URLs, advance or repoint the push destination after the rebase, and assert that the lease or destination check refuses. Also verify that the pending snapshot can still be pushed to the original fork after the PR source changes.
- [ ] Run the substitution module. Expect the new status, manifest, and push guards to fail their assertions.
- [ ] In status, refresh configured PR refs on `--fetch`, carry the per-ref success into rendering, and keep `status` read-only with respect to current branches and run state. Expose the branch in list and status while retaining the original PR link. In `report.rs` and `manifest.rs`, read the saved run provenance and final effective SHA. Keep branch and original and effective SHA in the textual build report. Freeze the fork destination for selected rebase results and pending pushes, and compare it with the destination used by `push_each` just before the push. Use the existing lease and review gates, including an explicit lease on an absent destination. Keep the existing behavior for ordinary branches.
- [ ] Run the substitution module and the `status::`, `push::`, `patchlist::`, and `publish::` integration modules. Expect success. Commit with `feat(cli): report substitutes and protect their fork pushes`.

### Task 4. Generate the handoff and verify the stacked workflow

**Files** — `crates/debaser/src/{cli/args.rs,cli/commands/substitute.rs,cli/usage.rs,report/mod.rs,report/substitution.rs}`, `crates/debaser/tests/{integration/substitution.rs,support/mask.rs}`, `README.md`, and `docs/guide/content/modules/ROOT/pages/{user/patch-list.adoc,user/status.adoc,reference/commands.adoc,reference/patches-json.adoc,reference/files-and-codes.adoc,reference/manifest-json.adoc}`.

**Interfaces** — Add `render(ctx: &Context, patch: &Patch) -> Result<Vec<String>>` to `report/substitution.rs`. Dispatch it from `debaser substitute <pr> --handoff`; the resulting Markdown goes to stdout. The command uses the recorded substitution, the existing Git source resolver, and retained reports.

- [ ] Add `handoff_uses_the_current_published_sha_and_matching_checks`. Assert refusal for unpublished, stale, and older fork tips. After push, assert that the output links to the original PR and branch, contains the exact original/candidate SHAs and comparison bases, shows the range-diff, and explains the explicit original-head lease. After a manual branch edit, publish its new tip and assert that the older candidate's passing checks are not attributed to it. Check for the label `comparison base` when inferring the base for a manual update.
- [ ] Add `stacked_pr_builds_after_restacking_on_the_substitute`. Model #198 by creating its head on top of the original #74 head. After a conflicting rewrite of #74, use `git rebase --onto <candidate> <old-stack-base> <dependent>` in the fixture, then assert that the next build uses the two patch slots in order and includes both changes. On adoption of the substitute upstream, clear or retire the substitution as appropriate and verify another build.
- [ ] Run the substitution module. Expect the handoff CLI assertion to fail before the new flag exists.
- [ ] Implement the handoff. Require a live exact original head match, resolve the effective branch and independently verify the fork's advertised tip, then compute the commit ranges specified in the design. Run `git range-diff` with each range as a separate argument. Prefer a recorded rebase base tied to the exact candidate and identify an inferred comparison base when needed. Report successful or failed checks only when the retained evidence identifies the exact SHA and check type; otherwise mark them unverified. Keep the full SHA beside a credential-free branch link. The text explains how the maintainer can apply the candidate with an explicit lease on the original SHA.
- [ ] Document preparation, building, recovery on stale head, handoff review, and manual restacking. Use #74 and #198 as an example shape, and show how to determine the old stack base before using `git rebase --onto`. Update the format references for each optional field and the usage mask for the final command form.
- [ ] Run `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked --features debaser/slow-tests,xtask/slow-tests -- -D warnings`, `cargo test-all`, `cargo xtask schema --check`, `cargo xtask schema check-guide`, `cargo xtask inventory check`, and `git diff --check`. Expect success, including parity for existing lists and commands. Commit with `feat(cli): write maintainer handoffs for rebased PRs`.
