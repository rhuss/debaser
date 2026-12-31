# Brainstorm Overview

Last updated: 2026-12-18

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
| 10 | 2026-12-12 | older-copy-worktrees | spec-created | 011 | - |
| 11 | 2026-12-13 | attribute-stage | active | - | - |
| 12 | 2026-12-13 | clear-build-ending | spec-created | 013 | - |
| 13 | 2026-12-17 | pin-and-share-patchlist | active | - | [#20](https://github.com/rhuss/debaser/issues/20) |
| 14 | 2026-12-18 | config-cli | active | - | - |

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
- Does the `attribute` stage appear when no patch is implicated and attribution returns at once? (from #11)
- Several unattributed agent fixes: one combined "i of n" or a counter per fix? (from #11)
- Per-patch time for the estimate when the run had no plain-upstream rerun? (from #11)
- How does the "last" bar compare runs with and without an `attribute` stage? (from #11)
- Which parity scenarios and expected live-view recordings change? (from #11)
- What refs does `debaser pin` accept, and what happens when a tag moved since the export: build the recorded SHA and warn, or stop? (from #13)
- How does `status` report upstream drift under a pin, where new commits are expected, and does `move --propose`'s merged-upstream lookup change? (from #13)
- Export format: its own schema or an extension of `patches-2.json`, file naming, stdout versus a file argument, and which list settings travel? (from #13)
- Import edges: a target repository with an existing list, `--into` naming, integration branch name conflicts, own branches whose fork is unreachable? (from #13)
- Does the receiver need anything beyond a clone and the file, for example `debaser trust` for the committed project recipe? (from #13)

- Should `debaser config` replace the header `list` and `status` print today? (from #14)
- How is `harness.command` typed on the command line: a shell-split string or also a JSON array? (from #14)
- Does `config` list the effective command for each task when `harness.tasks` sets its own agent? (from #14)
- Which duration spellings are in scope besides `s`, `m`, `h` and combinations? (from #14)
- Should the profile list show which flags debaser appends for each agent? (from #14)
- Is a `debaser config edit` (open `$EDITOR`) wanted at all? (from #14)
## Parked Ideas
