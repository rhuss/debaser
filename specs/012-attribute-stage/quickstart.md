# Quickstart: Attribute Stage in the Live View

## Prerequisites

- Rust toolchain from `rust-toolchain.toml`
- Repository dependencies available to Cargo

## Automated validation

From the repository root:

```sh
cargo test -p debaser
```

For the live-state and rendering regressions, run the focused module tests as named by the implementation, then run the full crate suite.

## Manual live-view scenarios

Use a disposable repository and recipe fixture with the normal live view enabled.

1. **Pending attribution with candidates**: create a completed build with an unattributed agent fix whose changed files overlap multiple merged patches. Observe the attribute row start after the last build stage, then show the fix step and per-fix candidate counter while each patch runs alone. Confirm completion summary and recorded timing.
2. **No candidate**: create an unattributed fix with no overlapping patch. Confirm a brief attribute row ends with `not attributed` and no candidate rerun is shown.
3. **No pending fix**: complete a run without an unattributed agent fix. Confirm the original row list and estimate remain unchanged.
4. **Failure stop**: stop on a verification failure that invokes attribution. Confirm verify remains active and no separate completed-build attribute row appears.
5. **Plain output**: run the same attribution scenarios without the live view and confirm existing progress lines are unchanged.

Compare the final short result with `report.md` and the timing entry for the completed run. The report remains the source of attribution outcomes.
