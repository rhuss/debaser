//! Picking up a harness call an interruption cut short (port of
//! `src/run/harness-resume.ts`).

use std::path::Path;

use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Exit, Result};
use crate::core::runstate::{HarnessCall, HarnessTask, RunState};
use crate::harness::verify::{Verdict, accept_conflict, accept_fix};
use crate::live::events::ItemState;
use crate::run::common::excluded;
use crate::run::harness_fix::{commit_agent_fix, fix_by_hand};
use crate::run::harness_merge::commit_agent_merge;
use crate::run::leftover::Leftovers;
use crate::run::mergeloop::merge_item;
use crate::run::stop::{StepFailure, stop};
use crate::run::stop_view::{ByHand, Command, Detail, StopView};
use crate::run::verifyloop::{step_command, verify_item};

/// A run interrupted during a harness call: what the harness left is checked
/// like a finished result. Accepted, it is committed as the agent's; rejected,
/// the run stops with the conflict or failing step in place. `None` when the
/// run goes on.
pub fn resume_harness_call(ctx: &Context, run: &mut RunState, call: &HarnessCall) -> Result<Option<Outcome>> {
    let repo = ctx.repo.clone();
    let exclude = excluded(ctx);
    ctx.progress(&format!(
        "checking what the interrupted harness call (attempt {}) left",
        call.attempt
    ));
    if call.kind == HarnessTask::Conflict {
        let index = run.merge_cursor();
        let display = run.plan[index].display.clone();
        let files = call.files.clone().unwrap_or_default();
        let verdict = accept_conflict(&repo, &files, &call.head, &call.snapshot, &exclude)?;
        if verdict.ok() {
            commit_agent_merge(ctx, run, index)?;
            return Ok(None);
        }
        run.harness.current = None;
        let what = format!(
            "the interrupted harness resolution of {display} was rejected: {}",
            verdict.reason()
        );
        merge_item(ctx, &display, ItemState::Failed, Some("stopped"), Some(what.clone()));
        let view = StopView {
            cause: Some(verdict.reason().to_string()),
            by_hand: Some(ByHand::new(
                "Resolve the conflicts yourself in the build directory, git add the files, then:",
                vec![Command::resume(None)],
            )),
            details: vec![Detail::new("Conflicts", format!("{display}: {}", files.join(", ")))],
            ..StopView::new(format!("the interrupted harness resolution of {display} was rejected"))
        };
        let lines = [what, format!("files: {}", files.join(", "))];
        return stop(ctx, run, Exit::Conflict, view, &lines, None).map(Some);
    }
    let step = call
        .step
        .clone()
        .or_else(|| run.step().map(String::from))
        .unwrap_or_default();
    let acceptance = call.kind == HarnessTask::Acceptance;
    let verdict = accept_fix(&repo, &call.head, &call.snapshot, &exclude, &Leftovers::of(ctx))?;
    if let Verdict::Ok { files } = &verdict {
        let patch = if acceptance { call.patch.as_deref() } else { None };
        commit_agent_fix(ctx, run, &step, files, call.log.as_deref().unwrap_or(""), patch)?;
        return Ok(None);
    }
    run.harness.current = None;
    let fixing = if acceptance {
        format!(
            "the acceptance check of {}",
            call.patch.as_deref().unwrap_or("undefined")
        )
    } else {
        step.clone()
    };
    let what = format!(
        "the interrupted harness fix for {fixing} was rejected: {}",
        verdict.reason()
    );
    verify_item(ctx, &step, ItemState::Failed, Some("failed"), Some(what.clone()));
    let command = match ctx.recipe_of()?.steps.iter().find(|s| s.name == step) {
        Some(s) => step_command(ctx, s, None)?.join(" "),
        None => step.clone(),
    };
    let failure = StepFailure {
        step: step.clone(),
        command,
        log: call.log.clone().unwrap_or_else(|| {
            Path::new(&run.report_dir)
                .join("steps")
                .join(format!("{step}.log"))
                .display()
                .to_string()
        }),
        acceptance: if acceptance { call.patch.clone() } else { None },
    };
    let code = if acceptance { Exit::Acceptance } else { Exit::Step };
    let view = StopView {
        cause: Some(verdict.reason().to_string()),
        by_hand: Some(fix_by_hand(false)),
        details: vec![
            Detail::new(
                if acceptance { "Checks" } else { "Step" },
                if acceptance {
                    call.patch.clone().unwrap_or_default()
                } else {
                    step.clone()
                },
            ),
            Detail::new("Command", failure.command.clone()),
            Detail::new("Log", failure.log.clone()),
        ],
        ..StopView::new(format!("the interrupted harness fix for {fixing} was rejected"))
    };
    stop(ctx, run, code, view, &[what], Some(&failure)).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::runstate::{Conflict, ConflictBy, FixBy};
    use crate::git::git::head;
    use crate::git::merge::merge_no_ff;
    use crate::git::snapshot::snapshot;
    use crate::run::mergeloop::tests::{plan, world};
    use crate::run::verifyloop::tests::merged;

    fn call(kind: HarnessTask, repo: &std::path::Path, step: Option<&str>, files: Option<Vec<String>>) -> HarnessCall {
        HarnessCall {
            kind,
            patch: None,
            step: step.map(String::from),
            attempt: 2,
            head: head(repo).unwrap(),
            snapshot: snapshot(repo),
            files,
            log: None,
        }
    }

    #[test]
    fn a_resolution_the_interrupted_harness_left_is_committed_as_the_agents() {
        let mut w = world("resume-conflict", None);
        w.run.plan = vec![plan(&w.repo, "clash", None)];
        merge_no_ff(
            &w.repo.dir,
            w.run.plan[0].commit.as_deref().unwrap(),
            "Merge clash: the clash patch",
        );
        w.run.conflicts.push(Conflict {
            patch: "clash".into(),
            files: vec!["a.txt".into()],
            by: None,
        });
        let c = call(HarnessTask::Conflict, &w.repo.dir, None, Some(vec!["a.txt".into()]));
        w.repo.write("a.txt", "both\n");
        assert!(resume_harness_call(&w.ctx, &mut w.run, &c).unwrap().is_none());
        assert_eq!(w.run.conflicts[0].by, Some(ConflictBy::Harness));
        assert_eq!(w.run.events.last().unwrap().kind, "agent-resolved");
        assert_eq!(w.run.merge_cursor(), 1);
        assert_eq!(
            w.out.lock().unwrap().stderr_text(),
            "debaser: checking what the interrupted harness call (attempt 2) left\n"
        );
    }

    #[test]
    fn a_rejected_interrupted_resolution_stops_at_the_conflict() {
        let mut w = world("resume-conflict-rejected", None);
        w.run.plan = vec![plan(&w.repo, "clash", None)];
        merge_no_ff(&w.repo.dir, w.run.plan[0].commit.as_deref().unwrap(), "Merge clash");
        let c = call(HarnessTask::Conflict, &w.repo.dir, None, Some(vec!["a.txt".into()]));
        let outcome = resume_harness_call(&w.ctx, &mut w.run, &c).unwrap().unwrap();
        assert_eq!(outcome.code, Exit::Conflict);
        assert_eq!(
            outcome.lines[..2],
            [
                "debaser stopped: the interrupted harness resolution of clash was rejected".to_string(),
                "  conflict markers remain in a.txt".into(),
            ]
        );
        assert!(outcome.lines.contains(&"  Conflicts    clash: a.txt".to_string()));
    }

    #[test]
    fn an_interrupted_fix_is_committed_when_it_changed_something_else_the_run_stops_with_exit_3() {
        let mut w = merged("resume-fix", None, &[("test", "true")]);
        let c = call(HarnessTask::Check, &w.repo.dir, Some("test"), None);
        let outcome = resume_harness_call(&w.ctx, &mut w.run, &c).unwrap().unwrap();
        assert_eq!(outcome.code, Exit::Step);
        assert_eq!(
            outcome.lines[..2],
            [
                "debaser stopped: the interrupted harness fix for test was rejected",
                "  it changed nothing"
            ]
        );
        assert!(w.run.harness.current.is_none());

        let c = call(HarnessTask::Check, &w.repo.dir, Some("test"), None);
        w.repo.write("a.txt", "fixed\n");
        assert!(resume_harness_call(&w.ctx, &mut w.run, &c).unwrap().is_none());
        let fix = w.run.fixes.last().unwrap();
        assert_eq!(
            (fix.step.as_str(), fix.by, fix.log.as_deref()),
            ("test", FixBy::Agent, Some(""))
        );
    }

    #[test]
    fn a_rejected_interrupted_acceptance_fix_stops_with_exit_6() {
        let mut w = merged("resume-acceptance", None, &[("test", "true")]);
        let mut c = call(HarnessTask::Acceptance, &w.repo.dir, Some("acceptance"), None);
        c.patch = Some("adds-b".into());
        let outcome = resume_harness_call(&w.ctx, &mut w.run, &c).unwrap().unwrap();
        assert_eq!(outcome.code, Exit::Acceptance);
        assert_eq!(
            outcome.lines[..2],
            [
                "debaser stopped: the interrupted harness fix for the acceptance check of adds-b was rejected",
                "  it changed nothing"
            ]
        );
        assert!(outcome.lines.contains(&"  Checks       adds-b".to_string()));
    }
}
