# Rebase an external PR for a build and maintainer handoff

## Intent

When a pull request conflicts with upstream and I lack write access to its head branch, I can resolve the conflicts on a branch in my fork, use that result in repeated builds, and offer the maintainer a tested rebase they can apply to the existing PR. The patch list keeps the original PR link, position, description, and acceptance check. Each build records which commit actually went in.

The worked example is [tals/corgi#74](https://github.com/tals/corgi/pull/74), whose head is `tals/corgi:tricks` and whose base is `main`. [tals/corgi#198](https://github.com/tals/corgi/pull/198) targets `tricks` and is a useful check on how the workflow handles dependent patches.

## Approaches

- **Carry a fork branch in the original patch slot and generate a maintainer handoff (chosen).** Builds reuse a resolved branch, and the maintainer can review the result on the original PR. Debaser must track the PR head independently of the fork branch and surface when the copy goes stale.
- **Prepare a handoff only.** A fork branch and a comparison give the maintainer the same starting point. Builds continue merging the original head and rely on Git's recorded resolutions for recurring conflicts.
- **Replace the PR entry with an ordinary own branch.** This works today and reuses the normal rebase flow. The operator has to track the PR's changes and restore the original entry by hand, including its position and check.

## Operator workflow

The proposed CLI uses a single command for the relationship and the handoff.

```text
debaser substitute tals/corgi#74 rebase/corgi-74
debaser build
debaser push rebase/corgi-74
debaser substitute tals/corgi#74 --handoff
debaser substitute tals/corgi#74 --clear
```

Starting a substitution fetches the PR head and upstream, creates a new local branch at the exact fetched PR head, and records the relationship in that patch's entry. It requires a tracked external PR without a pin and a configured fork at the destination of `origin`. It refuses an existing local or fork branch, a branch assigned to another patch, and branch names reserved by the build. The branch and configuration are updated under the existing workspace lock. A failure leaves the prior selection usable and reports any newly created ref that could not be rolled back. The command can be run again with a fresh branch after the PR changes. It preserves the previous branch for comparison and recovery.

The new branch participates in the existing own-branch rebase flow, including its rebase modes, worktree rules, standalone checks, review of agent fixes, and push leases. `build` also runs the integration recipe and the patch's acceptance check. A delayed `push` can publish an already prepared snapshot to the recorded fork using its existing lease and review flow. The handoff checks separately that the snapshot still matches the live PR head. The PR's author or a maintainer with branch access decides how to apply the result to the original branch.

Clearing the substitution returns the slot to the ordinary PR source. It leaves local and pushed copies available for review. Retiring a patch archives the relationship with the entry. Adding the PR again starts from its normal source.

## Which commit goes into a build

The patch stores an optional substitution with the branch name, the fork destination, the original PR head SHA, and the upstream SHA fetched when the copy was created. Keep the GitHub PR as the patch identity for selectors, links, metadata, ordering, and acceptance checks. Use the own branch as the effective commit source for conflict and ordering checks, rebase selection, and the integration merge. Keep the original PR's metadata and effective source together in the saved run and build records so a stopped run can resume with the inputs it selected and a report can explain what was built.

For configured substitutions, `build` and standalone `rebase` verify the original PR head from a fresh fetch before rewriting branches or resetting integration. If the original PR is now included in the fetched upstream according to the existing PR merge detection, skip the substitute. Otherwise, a changed PR head, an unverified source head, an unavailable substitute, or an `origin` whose destination differs from the recorded fork stops the run before rewrites. The message names the PR and explains how to prepare a fresh copy or clear the substitution. A PR closed without merging follows the ordinary closed-PR warning when its head still matches. Starting a new run rechecks the head. A resumed build continues with the already selected snapshot and records its original PR head and effective commit.

`list` shows the original PR with its substitute branch. `status` shows the effective branch's upstream and own-branch status and the original PR's GitHub status. `status --fetch` also checks the live PR head. Plain `status` describes substitution freshness from the last locally known refs, including when it is unknown. A stale copy has a visible action in both human and JSON output. Build reports and the manifest identify the original PR, the copied PR head, and the effective commit. A patch without a substitution follows the existing path so old lists and reports keep working.

## Maintainer handoff

`--handoff` prints Markdown to share on the original PR. It fetches the current PR head and confirms that the current effective substitute tip is also the tip published on the fork. If the original moved or the effective tip differs from the published tip, report what needs to be updated. A handoff always names the exact candidate commit alongside the fork branch URL, which can move later.

Show the recorded original PR head and a `git range-diff` of the two commit series. The original range uses the common base of the recorded original head and the upstream SHA from the time the copy was created. For the candidate range, use the base recorded by a successful Debaser rebase of that exact tip. For a manually updated tip, use its common base with fetched upstream and label it as the comparison base. The comparison lets the maintainer see any extra or changed commits. If the tip is still the original behind-upstream commit, tell the operator to rebase it first. Include any recorded standalone or integration checks that cover the exact candidate. Report missing check results as unverified.

The handoff asks a maintainer to review the comparison and take the candidate into the existing PR, provided the original head still matches. For a history rewrite, document using an explicit lease on that recorded head. The command produces text for the operator to review and share.

## Dependent patches

The substitute stays in the original slot, so a dependent patch still comes after it. Use the existing merge and acceptance checks to surface any problems caused by the rewritten history. For #198, document how to identify its old stack base and replay only its own commits onto the rebased copy of #74 when needed. Run the combined build after restacking. If the maintainer adopts a different commit series, check the dependent patch again when switching back. Automatically rewriting dependent branches is outside this version.

## Acceptance criteria

- A repository with the same shape as #74 can prepare a fork branch, resolve its upstream conflict once, and use that branch on two builds. The original PR remains addressable in the same slot, and its acceptance check still runs.
- Advancing the original PR head stops a fresh build before branch rewrites and gives an actionable status. Preparing a fresh copy or clearing the substitution restores the build path. A PR already included in upstream skips the substitute.
- A push targets the recorded fork through the existing lease and review flow. The handoff identifies the exact published candidate and attributes checks only to the commit they covered. It refuses to use an older fork tip when the effective branch tip differs.
- Verify a stacked case like #198, including the manual restack when the dependent commits need it. Exercise stopped-run provenance, a missing substitute, and unchanged behavior for a patch with no substitution.

Leave the persisted field names, report layout, and choice of existing Git helpers to the implementation plan. Reuse Debaser's own-branch resolution and merge detection so the fork copy has the same behavior in build, rebase, status, and push.
