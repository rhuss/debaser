//! Handing a merge conflict to the harness (port of `src/run/harness-merge.ts`).

use crate::cli::outcome::Outcome;
use crate::core::clock::monotonic_ms;
use crate::core::context::Context;
use crate::core::errors::{Exit, Result};
use crate::core::runstate::{ConflictBy, HarnessCall, HarnessTask, HarnessUse, RunState};
use crate::git::git::head;
use crate::git::merge::{commit_merge, remerge};
use crate::git::snapshot::snapshot;
use crate::harness::invoke::{Invoke, invoke, since};
use crate::harness::select::{Task, harness_for};
use crate::harness::verify::{accept_conflict, discard, judge};
use crate::live::events::{HarnessRef, ItemState, Stage};
use crate::run::common::{excluded, merge_message, save};
use crate::run::harness_common::{
    Broken, activity, failed_tries, harness_cause, harness_end, harness_start, record_use,
};
use crate::run::mergeloop::{advance, conflict_patch, merge_item, resolved};
use crate::run::stop::{agent_route, conflict_hint, conflict_prompt, conflict_prompt_file, rerun, stop};
use crate::run::stop_view::{ByHand, Command, Detail, StopView};

/// What the conflict harness made of a conflict.
#[derive(Debug)]
pub enum Resolution {
    /// Accepted and committed; the merge phase goes on.
    Resolved,
    /// The run stopped (exit 5).
    Stopped(Box<Outcome>),
    /// There is no conflict harness.
    NoHarness,
}

/// Commits a harness resolution the checks accepted, and moves on (FR-019).
pub fn commit_agent_merge(ctx: &Context, run: &mut RunState, index: usize) -> Result<()> {
    let p = &run.plan[index];
    let message = merge_message(&p.display, &p.description);
    let display = p.display.clone();
    resolved(run, &display, ConflictBy::Harness);
    commit_merge(&ctx.repo, &format!("{message}\n\nResolved-By: harness"))?;
    run.harness.current = None;
    advance(ctx, run, index, "agent-resolved")
}

/// Hands the conflict of `run.plan[index]` in `files` to the conflict harness.
/// The merge phase keeps no attempt count in the run state (0.1.2 reset it on
/// `continue` anyway), so the attempts start at 0 here.
pub fn resolve_conflict(ctx: &Context, run: &mut RunState, index: usize, files: &[String]) -> Result<Resolution> {
    let Some(h) = harness_for(ctx, Task::Conflict)? else {
        return Ok(Resolution::NoHarness);
    };
    let repo = ctx.repo.clone();
    let limit = h.attempts;
    let patch = conflict_patch(run, index);
    let commit = run.plan[index].commit.clone().unwrap_or_default();
    let message = merge_message(&patch.display, &patch.description);
    let exclude = excluded(ctx);
    let mut attempts = 0;
    let mut broken: Option<Broken> = None;
    while attempts < limit {
        attempts += 1;
        run.harness.calls += 1;
        save(ctx, run)?;
        let at = head(&repo)?;
        let before = snapshot(&repo);
        let text = conflict_prompt(ctx, run, &patch, files)?;
        run.harness.current = Some(HarnessCall {
            kind: HarnessTask::Conflict,
            patch: Some(patch.display.clone()),
            step: None,
            attempt: attempts,
            head: at.clone(),
            snapshot: before.clone(),
            files: Some(files.to_vec()),
            log: None,
        });
        save(ctx, run)?;
        ctx.progress(&format!(
            "asking the harness to resolve {} (attempt {attempts} of {limit})",
            patch.display
        ));
        let live = HarnessRef {
            stage: Stage::Merge,
            id: patch.display.clone(),
            attempt: attempts,
            limit,
        };
        harness_start(ctx, &live, Some(files.to_vec()));
        let started = monotonic_ms();
        let echo = |b: &[u8]| ctx.echo(b);
        let on_activity = activity(ctx, &live);
        let call = invoke(
            &h,
            HarnessTask::Conflict,
            &text,
            &Invoke {
                cwd: &repo,
                repo: &repo,
                report_dir: &run.report_dir,
                number: run.harness.calls,
                env: &ctx.env,
                echo: Some(&echo),
                on_activity: on_activity.as_deref(),
            },
        )?;
        let verdict = judge(&call, h.timeout, || {
            accept_conflict(&repo, files, &at, &before, &exclude)
        })?;
        harness_end(ctx, &live, call.usage, &verdict);
        let (ok, reason) = verdict.outcome();
        record_use(
            run,
            HarnessUse {
                call: run.harness.calls,
                kind: HarnessTask::Conflict,
                patch: Some(patch.display.clone()),
                step: None,
                branch: None,
                attempt: attempts,
                ok,
                reason,
                seconds: since(started),
                usage: call.usage,
            },
        );
        if ok {
            commit_agent_merge(ctx, run, index)?;
            return Ok(Resolution::Resolved);
        }
        ctx.progress(&format!("rejected the harness's resolution: {}", verdict.reason()));
        discard(&repo, &at, &before, &exclude)?;
        remerge(&repo, &commit, &message, files);
        run.harness.current = None;
        save(ctx, run)?;
        if verdict.broken() {
            broken = Some(Broken {
                reason: verdict.reason().to_string(),
                log: call.log.clone(),
            });
            break;
        }
    }
    let what = match &broken {
        Some(b) => format!(
            "the harness failed to run on the conflict in {}: {}",
            patch.display, b.reason
        ),
        None => format!(
            "the harness could not resolve the conflict in {} in {attempts} attempts",
            patch.display
        ),
    };
    merge_item(
        ctx,
        &patch.display,
        ItemState::Failed,
        Some("stopped"),
        Some(what.clone()),
    );
    let mut lines = vec![what, format!("files: {}", files.join(", "))];
    if let Some(b) = &broken {
        lines.push(format!("harness log: {}", b.log));
    }
    let hint = conflict_hint(ctx, run, &patch, files)?;
    let mut view = StopView::new(match &broken {
        Some(_) => format!("the harness could not resolve the conflict in {}", patch.display),
        None => format!(
            "the harness could not resolve the conflict in {} in {attempts} attempts",
            patch.display
        ),
    });
    view.details.push(Detail::new(
        "Conflicts",
        format!("{}: {}", patch.display, files.join(", ")),
    ));
    let tries = failed_tries(run, HarnessTask::Conflict, &patch.display);
    let by_hand = rerun(
        ctx,
        HarnessTask::Conflict.as_str(),
        &repo,
        &h,
        &conflict_prompt_file(run),
    );
    harness_cause(ctx, &mut view, &h, &tries, broken.as_ref(), Some(&by_hand));
    view.by_hand = Some(ByHand::new(
        format!(
            "{} the conflicts yourself in the build directory, git add the files, then:",
            if view.fix.is_empty() { "Resolve" } else { "Or resolve" }
        ),
        vec![Command::resume(None)],
    ));
    if view.fix.is_empty() {
        view.alternatives.push(agent_route(hint));
    }
    Ok(Resolution::Stopped(Box::new(stop(
        ctx,
        run,
        Exit::Harness,
        view,
        &lines,
        None,
    )?)))
}
