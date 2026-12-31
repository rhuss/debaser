---
runbook_version: 1
feature: 016-attribution-precision
status: drafted
mode: light
steps_total: 5
step_results: pending,pending,pending,pending,pending
drafted_at: 95b33ea
drafted_fingerprint: bed886e015991faaa68ad939e78aaa257555926f759f45ea226a93fc6e420995
tested_at:
tested_fingerprint:
updated: 2026-12-22
---

# Try it: Precise and Cheaper Attribution

<!-- runbook-status -->
> **Status:** drafted · 0 of 5 steps · Mode: light · Drafted at 95b33ea · 2026-12-22
<!-- /runbook-status -->

## What you're testing

Four small patches all touch the same test file, and two of them (`red` and `blue`) break its test only together. You build them with debaser, watch it find the pair, and check that only those two get a handoff. Before this change all four got one.

## Test environment

No fixtures. Everything happens in `~/debaser-demo`, which Step 1 creates. No network, no agent and no bun are needed: the test runner is a small shell script that prints bun's format.

## Steps

### Step 1 of 5: Build debaser and create the playground (US1)

**Why this step:** You need the binary of this branch and four patches with a known clash.

**Needs:** A shell in the checkout of the branch `016-attribution-precision`.

**Run:**

```sh
cargo build --locked -p debaser
cat > /tmp/debaser-demo-setup.sh <<'EOF'
set -e
mkdir -p "$1"
git init -q -b main "$1/upstream"
cd "$1/upstream"
git config user.name demo
git config user.email demo@example.com
seq -f '// line %g' 1 80 > sidebar.test.ts
echo '// other tests' > other.test.ts
cat > fake-bun.sh <<'SH'
[ $# -gt 0 ] || set -- sidebar.test.ts other.test.ts
status=0
for file in "$@"; do
  echo "$file:"
  if [ "$file" = sidebar.test.ts ] && [ -f red.txt ] && [ -f blue.txt ]; then
    echo "(fail) the sidebar keeps its tint [0.10ms]"
    status=1
  else
    echo "(pass) $file works [0.10ms]"
  fi
done
exit $status
SH
git add .
git commit -q -m base
git clone -q -o upstream "$1/upstream" "$1/clone"
cd "$1/clone"
git config user.name demo
git config user.email demo@example.com
line=10
for name in green red yellow blue; do
  git checkout -q -b "$name" upstream/main
  echo "$name" > "$name.txt"
  sed "${line}s/.*/\/\/ changed by $name/" sidebar.test.ts > new.ts
  mv new.ts sidebar.test.ts
  git add .
  git commit -q -m "$name"
  line=$((line + 20))
done
git checkout -q main
EOF
sh /tmp/debaser-demo-setup.sh "$HOME/debaser-demo"
cp "${CARGO_TARGET_DIR:-target}/debug/debaser" "$HOME/debaser-demo/debaser"
```

**What you should see:** The build ends with `Finished`, and `~/debaser-demo` holds `upstream`, `clone` and `debaser`.

**If you see something else:** If `~/debaser-demo` exists from an earlier try, remove it first.

**Result:**

### Step 2 of 5: List the patches and describe the test step (US1)

**Why this step:** debaser needs to know which patches to merge and how to run the tests. `{tests}` lets it run only some files.

**Needs:** Step 1.

**Run:**

```sh
cd "$HOME/debaser-demo/clone"
for name in green red yellow blue; do ../debaser add "$name" --description "about $name"; done
cat > .git/debaser/recipe.toml <<'EOF'
version = 2

[[steps]]
name = "test"
run = ["sh", "fake-bun.sh", "{tests}"]
parser = "bun-test"
EOF
```

**What you should see:** Four lines, from `added green: about green` to `added blue: about blue`.

**If you see something else:** `unknown key` in a later step means the recipe has a typo.

**Result:**

### Step 3 of 5: Build and watch the search (US2, US3)

**Why this step:** This is the feature: find the merge that brought the failure in, then the other side.

**Needs:** Step 2.

**Run:**

```sh
cd "$HOME/debaser-demo/clone"
../debaser build
```

**What you should see:** After `working out which patches test fails on`, these lines in this order: `on the stopped tree, only the failing files`, `at the merge of green (1 of 4)` up to `at the merge of blue (4 of 4)`, `with blue alone on upstream`, `with blue and green on upstream (1 of 3)`, `with blue and red on upstream (2 of 3)`. `other.test.ts` does not run any more in this part. The stop block says `Caused by    red and blue only together`.

**If you see something else:** On a terminal the live view replaces the plain lines. Run `../debaser build 2>&1 | cat` to see them.

**Result:**

### Step 4 of 5: Check who got a handoff (US1)

**Why this step:** A handoff should go only to the patches that cause the failure.

**Needs:** Step 3.

**Run:**

```sh
cd "$HOME/debaser-demo/clone"
ls .git/debaser/reports/latest/handoffs
grep -h "clashes with" .git/debaser/reports/latest/handoffs/*.md
```

**What you should see:** `blue.md` and `red.md`, then `clashes with: red` and `clashes with: blue`. Nothing for `green` and `yellow`.

**If you see something else:** Four files mean that no pair was confirmed.

**Result:**

### Step 5 of 5: Clean up (US1)

**Why this step:** It removes the playground, including the build directory beside the clone.

**Run:**

```sh
cd "$HOME"
rm -rf "$HOME/debaser-demo" /tmp/debaser-demo-setup.sh
```

**What you should see:** No output.

**If you see something else:** Nothing else is left behind.

**Result:**

## Not covered here

- The `attribute` row of the live view needs a finished build with an agent fix, so a configured agent. Automated tests cover it.
- The bisection for steps without `{tests}` is covered by automated tests and timed in `quickstart.md`.
- The time on the real corgi runs (SC-006) needs the corgi checkout. See `quickstart.md`.

## Coverage

- **US1, only the patches that cause the failure:** covered.
- **US2, only the failing tests run:** covered for a step that can be narrowed.
- **US3, see what attribution does:** plain output covered, the live row not.

## Results
