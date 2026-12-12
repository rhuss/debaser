# Brainstorm: Publishing builds to an append-only branch

**Date:** 2026-12-10
**Status:** spec-created (specs/009-append-only-publish, merged in 2ff43dd)

## Problem Framing

debaser treats the integration branch as a build product. Every `build` recreates it from the upstream tip (`checkout -B <branch> <upstream tip>`, `crates/debaser/src/run/build.rs:110`), merges the patches in order, and `--push` sends it to origin with `--force-with-lease` (`crates/debaser/src/run/finish.rs:140`). For one person running a patched build that is the point: the patch list is the source of truth, and the branch can be thrown away and rebuilt at any time.

Teams that ship a downstream fork see it the other way round. Their downstream `main` is permanent. CI systems build images from its commits and record those SHAs in their provenance (Konflux does, for example), release branches are cut from it, contributors open PRs against it and pull it into their clones, and branch protection forbids force-pushes. Every push has to be a fast-forward. Such teams typically run a nightly job that merges upstream into downstream `main`, while downstream-only changes are committed straight onto `main` (often prefixed `CARRY:`). That job fails on every content conflict and leaves it to a person, runs no checks before it pushes, and buries the carried changes in hundreds of commits, so nobody can say what downstream carries without `git diff upstream...main`.

debaser already covers the hard parts: an agent resolves conflicts, checks run before anything lands, "upstream is broken" is told apart from "a patch is broken", and the carried changes form an explicit list. Its output just can't feed an append-only branch.

Success: a build can publish to a branch whose consumers only ever see fast-forwards. The published tree is exactly the tree debaser built and checked. `git log --first-parent` on that branch reads as a list of builds, each naming its upstream commit and patch set. Nothing that was on the branch disappears without the user seeing it first.

Non-goals:
- debaser does not switch to accumulating history (merging upstream into the previous build). The rebuild model, with its patch boundaries, per-patch checks and per-patch blame, stays as it is.
- No revert commit per dropped patch. Dropping a patch is a tree change in the next publish.
- No change to how patches are fetched, ordered or merged, or to how conflicts are resolved.
- No team features around the patch list (shared editing, ownership). debaser stays a tool one maintainer runs, locally or in CI.

Anti-goals (a failure even if it technically works):
- A publish that rewrites the published branch.
- A publish that silently drops commits someone else pushed to the branch, or content the branch held before debaser took it over.
- Publishing a build whose steps or acceptance checks failed.

## Approaches Considered

### A: Snapshot commit on top of the published branch (chosen)
After a successful build, create one commit whose tree is the build's tree and whose parents are the published head (first) and the integration branch tip (second), then push it without force:

```bash
git commit-tree <build>^{tree} -p <published head> -p <build> -m "..."
git push origin <publish commit>:refs/heads/<published branch>
```

- Pros: always a fast-forward. The tree equals the checked build exactly. Old SHAs stay reachable. The build's merge commits stay reachable through the second parent, so `git blame` and `git log <file>` still lead to the patch that introduced a line. A dropped patch simply disappears from the next tree. It works on top of an existing history, so taking over a branch needs no rewrite.
- Cons: each publish adds the publish commit plus the build's new merge commits (about one per patch, more when own branches were rebased). A full `git log` without `--first-parent` shows every build's merges.

### B: Squash snapshot with a single parent
Same tree, but the publish commit's only parent is the published head.
- Pros: strictly linear history, smallest growth.
- Cons: the patch commits never become reachable from the branch, so blame points at publish commits and consumers can't trace a line to its patch. Rejected for now; it could return as a setting if history size turns out to matter.

### C: Merge the build into the published branch
`git merge <build>` on the published branch.
- Pros: an ordinary merge commit.
- Cons: it merges two histories whose trees already differ by the previous publish, can conflict again on what the build just resolved, and its result is not guaranteed to equal the checked tree. Rejected.

### D: Accumulate inside debaser
Start each build from the published head instead of the upstream tip and merge upstream and new patches into it, as nightly merge jobs do.
- Pros: matches the teams' current model. A conflict resolved once never comes back.
- Cons: patch boundaries dissolve after the first build, so the patch list, acceptance checks, `move --propose` and per-patch blame lose their meaning, and dropping a patch needs a revert. This is the other philosophy, not a feature. Rejected.

### E: Leave it to the recipe's `after_build` command
Users script `commit-tree` and the push themselves.
- Pros: works today without new code.
- Cons: `after_build` runs without `DEBASER_*` variables or placeholders, so the script has to rediscover the build. Every user reimplements the foreign-commit check, adoption and the commit message. A failure there is only a warning, and the build still counts as successful. Kept as the workaround until A exists.

## Decision

Approach A. debaser keeps rebuilding from upstream and publishes each successful build as a snapshot commit on top of the published branch. That keeps debaser's model (the patch list is the truth) and gives consumers the append-only branch they rely on.

## Key Requirements

User decisions (asked for this document after the publish-mode sketch):
- Publishing is a mode on top of the existing rebuild, not a change to how builds are made.
- The publish commit has the build's tree and two parents: the published head and the build.
- Every publish is a fast-forward. debaser never force-pushes the published branch.

Calls by Claude, with reasons:
- Opt-in per patch list: a `publish` setting naming the remote and branch (for example `origin` and `main`), off by default. `--push` of the integration branch stays as it is. Reason: single-user setups see no change.
- Publish only at the end of a fully successful run, where `--push` happens today (`run/finish.rs`), after all steps and acceptance checks passed. A stopped run publishes when `continue` finishes it. Reason: the anti-goal of publishing unchecked builds.
- Each run publishes with `build --publish` or a yes on the terminal, like `--push`. Reason: consistent with `--push`; CI passes the flag.
- No publish when the build's tree equals the published head's tree. Reason: nightly runs without upstream or patch changes would otherwise add an empty commit every night.
- The push is a plain push. When it is rejected (someone pushed in between), the run ends with exit 1 and says so, as a failed `--push` does today; the next build tries again. Reason: a plain push already acts as the lease.
- Foreign commits: before publishing, debaser checks that the published head is its own last publish commit. Every publish commit carries a trailer (for example `Debaser-Build: <build sha>`), so the check needs no local state and works from a fresh CI checkout. When the head is not a debaser publish commit, the run stops before pushing, lists the foreign commits and hints at adding them as a patch. Reason: the snapshot replaces the tree, so the anti-goal of silently dropping someone's change would otherwise happen.
- Adoption: the first publish onto a branch without a debaser publish commit needs explicit consent (a flag, or a question on a terminal) and first shows `git diff --stat <published head> <build>`, so the user sees what the build would remove or change. Reason: carries that are on the old branch but not yet in the patch list would vanish.
- Publish commit message: a one-line summary, the upstream commit, and each patch with its source and merged commit, taken from the build manifest. Reason: `git log --first-parent` then answers "what do we carry, and since when".
- `rollback` never touches the published branch. It says the published branch still holds the rolled-back build and how to publish the previous one. Reason: append-only; undoing a publish is a new publish.
- `status` shows the published head, whether it holds the last build, and whether foreign commits sit on top. `--json` and `result.json` record the publish commit. Reason: CI and people need the publication state without reading git.

## Open Questions
- Is a standalone `debaser publish` needed, to publish the current build without rebuilding (after a rejected push or a rollback), or is rerunning `build` enough at first?
- Should the `publish` setting alone make every build publish, instead of needing `--publish` or a yes each run?
- Foreign commits: stop only, or offer to add the published branch's new commits as a patch?
- Gradual adoption: may the published branch itself be the only patch at first (merged onto upstream, then published back to the same branch), and how does the foreign-commit check treat debaser's own publish commits inside that patch?
- Branches that accept changes only through pull requests: publish to a side branch and open a PR, or leave that to the user?
- Do publish commits need signing (`commit-tree -S`) for branches that require signed commits?
- How fast does history grow for a long patch list, and is approach B worth offering later as a setting?
