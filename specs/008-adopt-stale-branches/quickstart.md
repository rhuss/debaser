# Quickstart: validate taking origin's copy end to end

A scratch setup with two bare repositories, `upstream` and `fork` (origin), and two clones of them: `a`, where debaser runs, and `b`, the other machine. Run from an empty directory with the feature's binary on `PATH` (`cargo build --release`, then `target/release/debaser`).

## Prerequisites

- git 2.38 or newer, with `user.name` and `user.email` set
- `jq` for the JSON checks
- the debaser binary from this branch

## Setup

```bash
set -e
mkdir gh
git init -q --bare -b main gh/upstream.git
git init -q --bare -b main gh/fork.git
git clone -q gh/upstream.git seed
(cd seed && echo one > a.txt && git add a.txt && git commit -qm base && git push -q origin main)

# Machine A: two own branches, pushed to the fork.
git clone -q -o upstream gh/upstream.git a
cd a
git remote add origin ../gh/fork.git
git push -q origin main
git switch -qc fix-one main && echo one > fix-one.txt && git add fix-one.txt && git commit -qm "fix-one: change" && git push -q origin fix-one
git switch -qc fix-two main && echo two > fix-two.txt && git add fix-two.txt && git commit -qm "fix-two: change" && git push -q origin fix-two
git switch -q main
mkdir -p .git/debaser
printf 'version = 2\nreplace_steps = true\n\n[[steps]]\nname = "check"\nrun = ["true"]\n' > .git/debaser/recipe.toml
debaser add fix-one "carry: fix one"
debaser add fix-two "carry: fix two"
cd ..

# Upstream moves on; machine B rebases both branches onto it and force-pushes them.
(cd seed && echo up > up.txt && git add up.txt && git commit -qm "upstream moves on" && git push -q origin main)
git clone -q -o upstream gh/upstream.git b
cd b
git remote add origin ../gh/fork.git
git fetch -q origin
git switch -qc fix-one origin/fix-one && git rebase -q upstream/main && git push -q -f origin fix-one
git switch -qc fix-two origin/fix-two && git rebase -q upstream/main && git push -q -f origin fix-two
cd ../a
```

The recipe is a stand-in whose one step passes; the project's own recipe works as well. Note the old commits: `git rev-parse fix-one fix-two`.

## Scenarios

1. **Status names the older copies** (US3 AS1, FR-009): `status` reads what git recorded of `origin` and never fetches it, so first `git fetch -q origin && git fetch -q upstream` in `a`. Then `debaser status` shows both rows with `! older copy of origin` and the hint `Older copies of origin: the next build or rebase takes origin's copy.`; `debaser status --json | jq '.patches[] | {display, rebase, rebaseDetail}'` shows `"rebase": "stale"` and `{"kind": "stale"}` for both. `git rev-parse fix-one fix-two` is unchanged.

2. **A build takes origin's copy** (US1 AS1, SC-001): `debaser build` prints `debaser: taking origin's copy of fix-one (<old> to <new>)` and the same for `fix-two`, and its summary has `  took origin's copy of fix-one (<old> to <new>); undo: git branch -f fix-one <old full id>` for each, with no `diverged` anywhere. Then:
   - `git rev-parse fix-one` equals `git ls-remote ../gh/fork.git refs/heads/fix-one | cut -f1`, the same for `fix-two`;
   - `git reflog -2 fix-one` shows the old commit; debaser keeps no ref of its own for it;
   - `jq '.result.patches[] | {display, replacedLocal}' .git/debaser/reports/latest/result.json` names both old commits;
   - `git log --oneline debaser` shows the merges of the pushed commits.

3. **Undo, and rollback leaves the move** (US1 AS3, SC-004): run the printed undo for `fix-one`; `git rev-parse fix-one` is the old commit again. `debaser status` shows the older copy again. Running the build again takes origin's copy again. `debaser rollback` afterwards restores the previous build and leaves `fix-one` where the build moved it.

4. **A checked-out older copy is never moved** (US1 AS2, FR-003): undo `fix-one` again, then `git worktree add -q ../a-fix-one fix-one` and `debaser build`. No `taking origin's copy of fix-one` line appears; the summary has `fix-one: skipped: the local branch is an older copy of origin/fix-one; a build merges origin's copy and leaves the branch and its worktree as they are: it is checked out in <path>/a-fix-one; update both with: git -C <path>/a-fix-one reset --keep <origin id>`; the `merged fix-one` line shows origin's commit; `git rev-parse fix-one` and `git -C ../a-fix-one rev-parse HEAD` are still the old commit. The same holds with `echo edit >> ../a-fix-one/fix-one.txt` and with `debaser rebase --in-worktree`. `debaser status` shows `! older copy, checked out` and the hint with the same reason and command (FR-009).

5. **The printed command updates the worktree**: `git -C ../a-fix-one checkout -- .`, then run the `update both with:` command from step 4. `git rev-parse fix-one` and `git -C ../a-fix-one rev-parse HEAD` are origin's commit, `git -C ../a-fix-one status --short` prints nothing, and the next `debaser build` prints no `older copy` line.

6. **Rebasing off** (US1 AS4, FR-006): clean up (`git worktree remove ../a-fix-one`), run the undo of step 2 for `fix-one` once more, then `debaser build --rebase off`. The move line follows the first summary line, the progress line comes before `resetting debaser to upstream/main`, `result.json` has `replacedLocal` on the entry without a `rebase` key. Then make the fetch fail for another patch (`debaser add no-such-branch "missing"`, undo `fix-one` once more) and build with `--rebase off`: the build exits 1 before resetting, and `git rev-parse fix-one` is still the old commit. Remove the patch again (`debaser remove no-such-branch --reason "quickstart"`; off a terminal, `remove` needs a reason).

7. **A real divergence says what to do** (US2 AS1 and AS2): in `a`, `git switch -q fix-two && echo local >> fix-two.txt && git commit -qam "fix-two: local" && git switch -q main`; in `b`, `git switch -q fix-two && echo remote >> fix-two.txt && git commit -qam "fix-two: remote" && git push -q origin fix-two`. Then in `a`:
   - `debaser rebase` (which also takes origin's copy of `fix-one`, left an older copy by step 6) prints `fix-two: skipped: the local branch and origin/fix-two have diverged`, `    local only: <short> fix-two: local`, and the two lines `take origin's copy (drops the local-only commits): git branch -f fix-two <origin id>` and `keep the local commits (replaces origin's): git push --force-with-lease=refs/heads/fix-two:<origin id> origin fix-two:refs/heads/fix-two`. `fix-two` does not move.
   - `debaser build` prints the same block under `warning: fix-two: local branch and origin/fix-two have diverged; using the local branch` and merges the local commit.

8. **More than five** (US2 AS3): commit six more local changes on `fix-two` in `a`; `debaser rebase` lists five `local only:` lines, newest first, then `and 2 more local-only commits`.

9. **Each way out works** (SC-003): run the printed `keep the local commits` command, then `debaser build`: no divergence lines, `fix-two` is handled like any own branch. To try the other way, diverge again: in `b`, `git fetch -q origin && git reset -q --hard origin/fix-two`, commit another change and push it; in `a`, commit another local change on `fix-two`. Run the `take origin's copy` command that `debaser rebase` prints, then build: again no divergence lines, and the local-only commit is gone from `fix-two`.

## Automated equivalent

`cargo test -p debaser --features slow-tests --test integration origin_copy::` runs these scenarios and the edge cases (the main checkout, worktrees with changes or rebasing or bisecting the branch, a failing move, a merge commit, a reworded commit, pinned and published branches, `continue` and `rollback` of a stopped rebase run). `cargo test -p debaser --features slow-tests --test parity` confirms that no recording changed.
