# Research: Attribute Stage in the Live View

## Decision: Add a live-only stage after report attribution starts

**Rationale**: The candidate work is unknown at run start and the live view already supports a stage appearing when publish is confirmed. The finished-build path writes the report after push and publish, so the new row can be appended at that point.

**Alternatives considered**: Plan the stage after the first agent fix lands, which requires changing the plan as the run progresses; keep the push/publish row active, which misattributes its duration and skews stage history.

## Decision: Instrument the finished-build attribution path, not the stop path

**Rationale**: `run/finish.rs` calls `write_report` after a successful build, and report writing attributes agent fixes. `run/stop.rs` also attributes, but it does so while verify remains active. Keeping that path unchanged preserves the view's active stop state.

**Alternatives considered**: Add a stage to all `write_report` calls; that would make failure runs look complete or duplicate verify-stage work.

## Decision: Use per-fix candidate progress

**Rationale**: `steps/attribute.rs` discovers candidates and reruns them for one fix at a time. The existing progress text names the fix step and reports `i of n`; the live row can mirror that sequence without pre-scanning candidates or changing attribution order.

**Alternatives considered**: Combine candidate counts across fixes, which requires collecting every fix's candidates before executing the existing sequential attribution work.

## Decision: Estimate only from comparable recorded reruns

**Rationale**: A patch rerun's actual elapsed time is the most relevant estimate. Use the latest recorded per-patch attribution rerun when the current run has no plain-upstream rerun duration. With no comparable history, avoid inventing a duration. Ahead/behind comparisons already sum shared timing keys, so historical runs without an attribute key contribute no fabricated zero duration.

**Alternatives considered**: Use verification step durations, which are not guaranteed to match isolated patch reruns; assign a fixed default, which would be unsupported by measured history.

## Decision: Keep output and decisions stable

**Rationale**: Attribution determines whether a fix is drift or clash and affects reports and handoffs, but does not affect the installed or pushed artifact. Structured live events and timing instrumentation can expose the work while preserving the existing algorithm and plain text.

**Alternatives considered**: Move attribution before push or change the candidate selection algorithm; both alter behavior outside the requested live-view feature.
