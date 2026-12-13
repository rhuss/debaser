---
runbook_version: 1
feature: 011-attribute-stage
status: drafted
mode: light
steps_total: 1
step_results: pending
drafted_at: f6ab11d
drafted_fingerprint: 970c1eb97a588e92ddd83922ec64d35df0e50fd4def24e1844b2fb39950b5245
tested_at:
tested_fingerprint:
updated: 2026-12-13
---

# Try it: Attribute Stage in the Live View

<!-- runbook-status -->
> **Status:** drafted · 0 of 1 steps · Mode: light · Drafted at f6ab11d · 2026-12-13
<!-- /runbook-status -->

## What you're testing

This journey exercises the live `attribute` stage after a finished build. It checks that a pending agent fix keeps the run visibly active while candidate patches are tested alone, and that the row's final summary agrees with the report.

## Test environment

No fixtures are started by this runbook. Use a disposable debaser checkout with a configured patch list and recipe. The recipe and harness must be able to produce an agent fix during verification, then pass the build after the fix. Keep the checkout disposable because the build can update its worktree and installed artifact.

## Steps

### Step 1 of 1: Observe pending attribution after a build (US1)

**Why this step:** It demonstrates that attribution remains visible after the planned build stages finish.

**Needs:** A terminal in the disposable checkout described above, with at least one merged patch that overlaps the files changed or named by the agent fix.

**Run:**

```sh
debaser build --rebase all --in-worktree
```

**What you should see:** After the last planned stage, an `attribute` row starts while the report attributes the agent fix. The row first names the fix step, then shows the candidate patch position and the patch being tested alone. The process remains visibly active until attribution completes. The completed row shows a concise drift, clash-group, or not-attributed result that agrees with `report.md`.

**If you see something else:** If the row never appears, check `report.md` for an agent fix without attribution; this scenario requires one. If the row appears but the result differs from the report, record the displayed result and report section for investigation.

**Result:**

## Not covered here

- A fix with no implicated candidate patches, the stop-path behavior, and plain-output parity are covered by automated regression tests rather than this manual journey.

## Coverage

- **US1 — See attribution as active work:** covered.
- **US2 — Understand the result and elapsed time:** the row result and timing are observed; estimate behavior across different histories is covered by automated tests.
- **US3 — Keep existing run behavior intact:** not exercised by this live-view journey; automated tests cover attribution output and stop-path behavior.

## Results
