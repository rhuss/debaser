//! What the harness phases share (port of `src/run/harness-common.ts`).

use crate::core::context::{Context, signal};
use crate::core::runstate::{HarnessUse, RunState};
use crate::core::text::js_round;
use crate::harness::verify::Verdict;
use crate::live::events::{HarnessRef, HarnessState, RetryWhy, RunEvent};
use crate::plugins::harness::Usage;
use crate::timings;

/// Sends a harness call's activity lines.
pub type Activity<'a> = Box<dyn Fn(&str) + 'a>;

/// A harness call that failed to run: why, and its log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken {
    pub reason: String,
    pub log: String,
}

/// Keeps a finished harness call in the run state, for `continue` and the report.
pub fn record_use(run: &mut RunState, used: HarnessUse) {
    // A rejected call, like one that failed to start, says nothing about how long a fix takes.
    if used.ok {
        timings::harness_call(&mut run.timing, js_round(used.seconds * 1000.0).max(0) as u64);
    }
    run.harness.uses.push(used);
}

/// Sends a harness call's start.
pub fn harness_start(ctx: &Context, call: &HarnessRef, files: Option<Vec<String>>) {
    signal(
        ctx,
        RunEvent::Harness {
            state: HarnessState::Start,
            stage: call.stage,
            id: call.id.clone(),
            attempt: call.attempt,
            limit: call.limit,
            files,
            text: None,
            usage: None,
            ok: None,
            reason: None,
        },
    )
}

/// Sends a harness call's end, and a rejected one as a retry.
pub fn harness_end(ctx: &Context, call: &HarnessRef, usage: Option<Usage>, verdict: &Verdict) {
    let (ok, reason) = verdict.outcome();
    signal(
        ctx,
        RunEvent::Harness {
            state: HarnessState::End,
            stage: call.stage,
            id: call.id.clone(),
            attempt: call.attempt,
            limit: call.limit,
            files: None,
            text: None,
            usage,
            ok: Some(ok),
            reason: reason.clone(),
        },
    );
    if !ok {
        signal(
            ctx,
            RunEvent::Retry {
                stage: call.stage,
                id: call.id.clone(),
                why: RetryWhy::Harness,
                detail: reason.unwrap_or_default(),
            },
        );
    }
}

/// An `on_activity` that sends the harness's lines as live events; `None`
/// without a sink. Unlike `live::events::activity`, these are signalled, so
/// each moves the test clock, as 0.1.2's run code did.
pub fn activity<'a>(ctx: &'a Context, call: &HarnessRef) -> Option<Activity<'a>> {
    ctx.sink.as_ref()?;
    let call = call.clone();
    Some(Box::new(move |line: &str| {
        signal(
            ctx,
            RunEvent::Harness {
                state: HarnessState::Activity,
                stage: call.stage,
                id: call.id.clone(),
                attempt: call.attempt,
                limit: call.limit,
                files: None,
                text: Some(line.to_string()),
                usage: None,
                ok: None,
                reason: None,
            },
        )
    }))
}
