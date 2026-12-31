//! What the harness phases share (port of `src/run/harness-common.ts`).

use std::path::Path;

use crate::core::context::{Context, signal};
use crate::core::paths::{Paths, resolve};
use crate::core::runstate::{HarnessTask, HarnessUse, RunState};
use crate::core::text::js_round;
use crate::harness::failure::{HarnessFailure, fix_commands, from_reason};
use crate::harness::select::Harness;
use crate::harness::verify::Verdict;
use crate::live::events::{HarnessRef, HarnessState, RetryWhy, RunEvent};
use crate::plugins::harness::Usage;
use crate::run::stop_view::{Detail, StopView, Tried};
use crate::steps::commands::word;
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

/// Whether `u` is a call of `kind` at `id` (a patch, step or branch).
fn call_at(u: &HarnessUse, kind: HarnessTask, id: &str) -> bool {
    let at = match kind {
        HarnessTask::Check => u.step.as_deref(),
        HarnessTask::RebaseConflict => u.branch.as_deref(),
        _ => u.patch.as_deref(),
    };
    u.kind == kind && at == Some(id)
}

/// The last harness call of `kind` at `id`.
pub fn last_call<'a>(run: &'a RunState, kind: HarnessTask, id: &str) -> Option<&'a HarnessUse> {
    run.harness.uses.iter().rev().find(|u| call_at(u, kind, id))
}

/// The reasons of the tries that led to this stop at `id`, oldest first: its
/// last calls of `kind`, back to its first attempt (an earlier stop's tries
/// are not this one's). An accepted try that didn't end the failure counts
/// with an empty reason, so it is not mistaken for a timeout.
pub fn failed_tries(run: &RunState, kind: HarnessTask, id: &str) -> Vec<String> {
    let mut reasons = Vec::new();
    for u in run.harness.uses.iter().rev().filter(|u| call_at(u, kind, id)) {
        reasons.push(u.reason.clone().unwrap_or_default());
        if u.attempt <= 1 {
            break;
        }
    }
    reasons.reverse();
    reasons
}

/// The harness program as the user typed it into a shell: a path resolved
/// against the build directory, as debaser runs it, and quoted.
pub fn harness_program(ctx: &Context, h: &Harness) -> String {
    match h.command.first().filter(|c| !c.is_empty()) {
        None => "claude".into(),
        Some(c) if c.contains('/') => word(&resolve(&ctx.repo, Path::new(c)).display().to_string()),
        Some(c) => word(c),
    }
}

/// What a stop says about the harness (spec 007, FR-001 to FR-004): the cause
/// in plain words, its last line, the commands that fix it, and its log.
/// `broken` is the call that failed to run; without one, the cause is the
/// last rejected try, unless every try timed out. `rerun` is the failed
/// harness's call on its prompt, ready to run by hand.
pub fn harness_cause(
    ctx: &Context,
    view: &mut StopView,
    h: &Harness,
    tries: &[String],
    broken: Option<&Broken>,
    rerun: Option<&str>,
) {
    let Some(last) = broken.map(|b| b.reason.clone()).or_else(|| tries.last().cloned()) else {
        return;
    };
    if broken.is_none() && !tries.iter().all(|r| HarnessFailure::is_timeout(r)) {
        view.cause = Some(format!("the harness's last attempt was rejected: {last}"));
        view.tried = Some(Tried {
            reason: last,
            short: "rejected".into(),
        });
        return;
    }
    let mut failure = from_reason(&last);
    if let Some(b) = broken {
        failure = failure.with_full_quote(Path::new(&b.log));
        if !b.log.is_empty() {
            view.details.push(Detail::new("Harness log", b.log.clone()));
        }
    }
    // The command the user configured names the cause, so a wrapper keeps working.
    let cmd = h
        .command
        .first()
        .filter(|c| !c.is_empty())
        .map_or("claude", String::as_str);
    let list = Paths::new(&ctx.dir).patch_list().display().to_string();
    view.cause = Some(failure.cause(cmd));
    view.quote = failure.quote().map(String::from);
    view.fix = fix_commands(&failure, &h.kind, &harness_program(ctx, h), &list, rerun);
    view.tried = Some(Tried {
        reason: last,
        short: failure.short().into(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::mergeloop::tests::world;

    fn used(kind: HarnessTask, at: &str, attempt: u32, ok: bool, reason: &str) -> HarnessUse {
        HarnessUse {
            call: 0,
            kind,
            patch: (kind != HarnessTask::Check).then(|| at.to_string()),
            step: (kind == HarnessTask::Check).then(|| at.to_string()),
            branch: None,
            attempt,
            ok,
            reason: (!ok).then(|| reason.to_string()),
            seconds: 1.0,
            usage: None,
        }
    }

    fn run_with(uses: Vec<HarnessUse>) -> RunState {
        let mut run = world("harness-common-tries", None).run;
        run.harness.uses = uses;
        run
    }

    #[test]
    fn the_tries_are_this_stops_back_to_its_first_attempt_or_an_accepted_call() {
        use HarnessTask::{Check, Conflict};
        let run = run_with(vec![
            // An earlier stop at the same patch, before `continue`.
            used(Conflict, "p", 1, false, "it exited 1: Not logged in"),
            used(Conflict, "p", 1, false, "it timed out after 9s"),
            used(Check, "p", 2, false, "it changed nothing"),
            used(Conflict, "other", 2, false, "conflict markers remain in a.txt"),
            used(Conflict, "p", 2, false, "it timed out after 9s"),
        ]);
        assert_eq!(
            failed_tries(&run, Conflict, "p"),
            ["it timed out after 9s", "it timed out after 9s"]
        );
        assert_eq!(failed_tries(&run, Check, "p"), ["it changed nothing"]);
        // An accepted fix that left the step failing is one of the attempts.
        let run = run_with(vec![
            used(Check, "test", 1, false, "it changed nothing"),
            used(Check, "test", 2, true, ""),
            used(Check, "test", 3, false, "it timed out after 9s"),
        ]);
        assert_eq!(
            failed_tries(&run, Check, "test"),
            ["it changed nothing", "", "it timed out after 9s"]
        );
        assert!(failed_tries(&run, Conflict, "test").is_empty());
    }

    fn harness(command: &[&str], kind: &str) -> Harness {
        Harness {
            command: command.iter().map(|s| s.to_string()).collect(),
            kind: kind.into(),
            env: crate::core::paths::Env::new(),
            timeout: 9.0,
            attempts: 2,
        }
    }

    #[test]
    fn every_try_timed_out_is_a_timeout_and_anything_else_a_rejection() {
        let w = world("harness-common-cause", None);
        let h = harness(&["claude"], "claude");
        let timeouts = ["it timed out after 9s".to_string(), "it timed out after 9s".to_string()];
        let mut view = StopView::new("x");
        harness_cause(&w.ctx, &mut view, &h, &timeouts, None, Some("cd /b && claude"));
        assert_eq!(
            view.cause.as_deref(),
            Some("the harness timed out after 9s in every attempt")
        );
        assert!(view.fix[0].run.starts_with("harness.timeout in /"));
        assert_eq!(view.tried.as_ref().map(|t| t.short.as_str()), Some("timed out"));
        for mixed in [
            ["it changed nothing".to_string(), "it timed out after 9s".to_string()],
            ["it timed out after 9s".to_string(), "it changed nothing".to_string()],
            // An accepted try between the timeouts: not every attempt timed out.
            [String::new(), "it timed out after 9s".to_string()],
        ] {
            let mut view = StopView::new("x");
            harness_cause(&w.ctx, &mut view, &h, &mixed, None, None);
            let last = &mixed[1];
            assert_eq!(
                view.cause,
                Some(format!("the harness's last attempt was rejected: {last}"))
            );
            assert!(view.fix.is_empty());
            assert_eq!(view.tried.as_ref().map(|t| t.short.as_str()), Some("rejected"));
        }
    }

    #[test]
    fn a_broken_call_names_the_failed_harness_quoted_and_resolved() {
        let w = world("harness-common-broken", None);
        let h = harness(&["./my agent", "-p"], "claude");
        let broken = Broken {
            reason: "it exited 1: Not logged in".into(),
            log: "/r/prompts/01-conflict.log".into(),
        };
        let mut view = StopView::new("x");
        harness_cause(&w.ctx, &mut view, &h, &[], Some(&broken), None);
        assert_eq!(view.cause.as_deref(), Some("./my agent is not logged in"));
        let program = word(&w.ctx.repo.join("my agent").display().to_string());
        assert_eq!(view.fix[0].run, format!("{program} auth status"));
        assert!(program.starts_with('\''), "{program}");
        assert!(
            view.details
                .contains(&Detail::new("Harness log", "/r/prompts/01-conflict.log"))
        );
    }
}
