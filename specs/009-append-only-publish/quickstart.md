# Quickstart: validate publishing end to end

A scratch setup with three bare repositories: `upstream`, `fork` (origin) and `team` (the downstream branch others consume). Run from an empty directory with the feature's binary on `PATH` (`cargo build --release`, then `target/release/debaser`).

## Prerequisites

- git 2.38 or newer, with `user.name` and `user.email` set
- the debaser binary from this branch

## Setup

```bash
set -e
mkdir -p gh && cd gh
for r in upstream fork team; do git init -q --bare -b main "$r.git"; done
cd .. && git clone -q gh/upstream.git seed && cd seed
echo one > a.txt && git add a.txt && git commit -qm base && git push -q origin main
cd .. && git clone -q -o upstream gh/upstream.git widget && cd widget
git remote add origin ../gh/fork.git
git remote add downstream ../gh/team.git
git switch -qc my-fix && echo fix >> a.txt && git commit -qam "my fix" && git switch -q main
debaser add my-fix "carry: my fix"
```

Add the publish target to the patch list (`debaser list` shows where `patches.json` is):

```json
"publish": { "remote": "downstream", "branch": "main" }
```

Use a stub recipe or the project's own recipe so `build` has steps to run (the test world's stub steps are fine).

## Scenarios

1. **First publish creates the branch** (US1 AS2): `debaser build --publish` exits 0 and prints `published <short> to downstream/main as <short>`. `git ls-remote ../gh/team.git main` shows the publish commit; `git log -1 --format=%P downstream/main` (after `git fetch downstream`) shows one parent, the build.
2. **Nothing changed, nothing pushed** (US1 AS3, SC-004): run `debaser build --publish` again. It prints `downstream/main already holds this build; nothing to publish`, and `ls-remote` shows the same commit.
3. **Fast-forward with two parents** (US1 AS1, SC-001, SC-002): push a new commit to `gh/upstream.git` (via `seed`), run `debaser build --publish`. The new head's parents are the old head and the build; `git diff --quiet debaser downstream/main` (after a fetch) succeeds; `git merge-base --is-ancestor <old head> <new head>` succeeds.
4. **The message lists what was built** (US3, SC-005): `git log --first-parent -2 downstream/main` shows `debaser: <repo>@<short> with 1 patch`, the upstream commit, `my-fix` with its commit, and the three `Debaser-*` trailers.
5. **A foreign commit is never dropped silently** (US2, SC-003): clone `gh/team.git` elsewhere, commit and push to `main`. Then `debaser build --publish < /dev/null` exits 1 before building and lists the commit. `debaser build --adopt < /dev/null` builds, prints the commit list and the change summary, and publishes; the next `debaser build --publish` needs no consent.
6. **Status shows the state** (US4): `debaser status --fetch` shows `published <short> (<age>) · holds the last build`; `debaser status --json | jq .publish` shows `holdsLastBuild: true`, `foreignCommits: 0`.
7. **Publish later, and after rollback** (US5): `debaser build` on a terminal, answer `n`; then `debaser publish` publishes. Make a second build, publish it, run `debaser rollback`: the message names `downstream/main` and suggests `debaser publish`; `debaser publish` adds a commit whose tree equals the restored build.
8. **No target, no change** (SC-006): remove `publish` from the patch list; `debaser list`, `debaser status`, `debaser build` print exactly what they printed before this feature; `debaser build --publish` exits 1 naming the missing setting.

## Automated equivalent

`cargo test --workspace` runs these as integration tests in `crates/debaser/tests/integration/publish.rs`; `cargo test --test parity` confirms the recordings are unchanged.
