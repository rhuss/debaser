# Brainstorm: An `attribute` stage in the live view

**Date:** 2026-12-13
**Status:** active

## Problem Framing

On the corgi run of 2026-12-12 (`debaser build --rebase all --in-worktree --push`, report `20261212-193534`), the live view showed every stage done after push: all rows ticked, the bar full, `~0s left`. The process then kept working for about 15 minutes. Only the echoed child output below the rows kept changing (`Building native code for darwin-arm64…`), and nothing said what debaser was doing or how long it would take.

The work was attribution. `finish.rs` calls `write_report` after push and publish, and `write_report` attributes every agent fix that has no attribution yet (`report/report.rs`, the loop over `run.fixes`). For the `test` fix (changed `src/controller.test.ts` and `src/sidebar.test.ts`), five of the eleven merged patches touch those files. Each was merged alone onto upstream in a throwaway worktree, and install, typecheck, native and the whole test step ran there (`steps/attribute.rs`, `steps/isolated.rs`), about 3 minutes per patch.

Attribution decides which patch a fix belongs to and whether the cause is `build-drift` (the patch fails alone on upstream) or `build-clash` (the patches fail only together). That decides which handoff gets written and what its prompt asks for, so a fix made on the integration branch can land in the patch's own branch and not be needed again. It changes nothing that is installed or pushed.

Success: while debaser is still working, the live view says so. A finished bar, every row ticked and no time left appear only when the process is about to exit.

Non-goals: changing how attribution works, what it reruns, or when it runs relative to install and push. Its cost and time are a separate topic, captured in the idea inbox (`attribution-cost`).

## Approaches Considered

### A: A new `attribute` stage, added when it starts (chosen)
- The row appears after the last stage (push or publish) when attribution begins, the same way a publish confirmed at the terminal adds its stage (`live/state.rs`, `stages_of`).
- Pros: matches the agreed behavior; the machinery for a stage that is not planned up front exists; a run with nothing to attribute looks as it does today.
- Cons: the extra time becomes visible only when it starts; the bar grows at that point.

### B: Plan the stage as soon as the first agent fix lands in `verify`
- Pros: the longer run shows earlier.
- Cons: the stage plan changes mid-run and a resumed run has to rebuild it; the number of patches is only known at the end anyway.

### C: No new stage; keep the last row running until the report is written
- Show "attributing 3 of 5" on the push (or publish) row.
- Pros: smallest change.
- Cons: files the work under the wrong name and inflates the push timing by the attribution time, which skews the ahead/behind history.

### Dropped
- **Moving attribution before push, inside `verify`.** It would keep the verify row busy, but install and push would wait for it, and attribution cannot change what is installed or pushed (it runs in throwaway worktrees and only writes the report and handoffs).

## Decision

Approach A: a new `attribute` stage, added when attribution starts after a finished build.

## Key Requirements

1. **The stage appears only when there is work.** A run gets the `attribute` stage only when `write_report` at the end of a finished build has an agent fix with no attribution yet. Runs without such a fix look exactly as today. *(Agreed.)*
2. **It is added when it starts, after the last stage** (push or publish), like a publish confirmed at the terminal. *(My proposal, agreed: whether the agent fixes anything is unknown when the run starts.)*
3. **While it runs, the row says where it is:** which step is being attributed, "patch i of n" and the patch being run alone. The echoed child output keeps showing below, as for other steps. *(Agreed.)*
4. **When done, the row carries a short result** matching what the report says, for example "drift: #231", "clash between 5 patches" or "not attributed". *(My proposal, agreed.)*
5. **The estimate and timings include it.** When the stage starts, the estimate grows by the number of implicated patches times the time of the last plain-upstream rerun (about 2:30 on the corgi run). The stage's time is recorded with the other stages' timings, so "ahead/behind" stays honest. *(My proposal, agreed.)*
6. **The stop path is out of scope.** When a run stops on a failing step, attribution runs while the verify row is still running (`run/stop.rs`, `blame`), so the view does not claim the run is done. *(My proposal, agreed.)*
7. **Plain output does not change.** Its progress lines (`working out which patches the <step> fix answered`, `running <step> with <patch> alone on upstream (i of n, k left)`) already say what happens. *(Agreed.)*
8. Attribution itself (candidates, reruns, order relative to install and push, report and handoffs) stays unchanged. *(User decision.)*

## Open Questions

- When an unattributed agent fix has no implicated patch (attribution returns at once with "not attributed"), does the stage still appear briefly, or only when at least one patch is rerun?
- Several unattributed agent fixes in one run: one row with a combined "i of n" across fixes, or one counter per fix?
- Which time does the estimate use per patch when the run had no plain-upstream rerun: the last recorded `attribute` timing, the verify step times of this run, or none?
- How does the "last" bar compare a run with an `attribute` stage against a previous run without one?
- Which parity scenarios and expected recordings of the live view change?
