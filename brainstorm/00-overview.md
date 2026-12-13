# Brainstorm Overview

Last updated: 2026-12-13

## Sessions

| # | Date | Topic | Status | Spec | Issue |
|---|------|-------|--------|------|-------|
| 01 | 2026-11-22 | build-worktree | spec-created | 002 | - |
| 02 | 2026-11-23 | acceptance-labels | approved | - | - |
| 03 | 2026-11-23 | remote-test-runner | idea | - | - |
| 04 | 2026-11-26 | patch-ordering | spec-created | 003 | - |
| 05 | 2026-11-26 | propose-merged-state | merged | 010 | - |
| 06 | 2026-11-27 | release-pipeline | active | - | [#12](https://github.com/rhuss/debaser/issues/12), [#13](https://github.com/rhuss/debaser/issues/13) |
| 07 | 2026-11-29 | remove-by-index | approved | - | - |
| 08 | 2026-11-30 | rust-port | spec-created | 006 | - |
| 09 | 2026-12-10 | append-only-publish | spec-created | 009 | - |
| 10 | 2026-12-12 | older-copy-worktrees | active | - | - |
| 11 | 2026-12-13 | attribute-stage | active | - | - |

## Open Threads
- Which host runs the remote suite, and may the script install Bun there? (from #03)
- Refuse concurrent remote runs from one checkout, or give each its own directory? (from #03)
- Cost of syncing `.git` per remote run versus `git bundle` or a remote fetch (from #03)
- Measure one integration file on the remote before building the script? (from #03)
- Does `move --propose` fetch first, or use the last fetched refs with an optional `--fetch`? (from #04)
- How is a stacked patch detected: contained commits, one-order-only merge result, or the PR's base branch? (from #04)
- Should `status` hint when another order would avoid conflicts? (from #04)
- How does the proposal treat pinned patches and patches with acceptance checks? (from #04)
- Is a run in progress detected from the lock as well as the stopped run state? (from #04)
- Where do the apt repository and its signing key live? (from #06)
- Which tokens write to the tap, COPR and AUR, and how are they held? (from #06)
- Which runner serves x64 macOS now that `macos-13` is retired? (from #06)
- Is `brew install` on Linux in scope, or macOS only? (from #06)
- Does the arm64 Linux build use `ubuntu-24.04-arm` like the other targets run natively? (from #06)
- First release version: tag `0.1.0`, or bump before the first tag? (from #06)
- Which license do the Fedora spec and the formula declare, given there is no LICENSE file? (from #06)
- Static Linux builds (musl) or glibc for the Rust binary? (from #08)
- Do COPR and AUR build from the release binary or from source (needing a Rust toolchain)? (from #08)
- How are built-in recipe TOML files embedded in the Rust binary? (from #08)
- New file schemas: shape, and a version field from day one? (from #08)
- Output comparison rules: what is masked, how the live view is captured? (from #08)
- How is parallel fetching bounded, and how are concurrent fetch failures reported? (from #08)
- Rust test layout and replacements for the fake `gh` and stub harnesses? (from #08)
- Minimum Rust version and edition? (from #08)
- Standalone `debaser publish`, or is rerunning `build` enough at first? (from #09)
- Should the `publish` setting alone make every build publish? (from #09)
- Foreign commits on the published branch: stop only, or offer to add them as a patch? (from #09)
- Gradual adoption with the published branch as the only patch, and how its own publish commits are treated (from #09)
- Publishing to PR-only branches: side branch plus PR, or left to the user? (from #09)
- Signed publish commits (`commit-tree -S`)? (from #09)
- History growth per publish for long patch lists; offer the single-parent squash later? (from #09)
- With `--in-worktree`, move a worktree holding an older copy to origin's copy even when no rebase follows? (from #10)
- After an in-worktree move plus a rebase that stops on a conflict, what does `rollback` restore? (from #10)
- How is "same added and removed lines" computed in one git call per branch? (from #10)
- Short hash length for the printed commands: seven characters or longer? (from #10)
- Fall back to the absolute worktree path when a relative one would be longer or unclear? (from #10)
- Does an older copy left alone in a rebase-only run still count as a problem for the end card? (from #10)
- Which parity scenarios and expected-v2 recordings change with the new wording? (from #10)
- Does the `attribute` stage appear when no patch is implicated and attribution returns at once? (from #11)
- Several unattributed agent fixes: one combined "i of n" or a counter per fix? (from #11)
- Per-patch time for the estimate when the run had no plain-upstream rerun? (from #11)
- How does the "last" bar compare runs with and without an `attribute` stage? (from #11)
- Which parity scenarios and expected live-view recordings change? (from #11)

## Parked Ideas
