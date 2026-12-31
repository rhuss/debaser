//! Handing a failing step to the harness (port of `src/run/harness-fix.ts`).

use std::path::{Path, PathBuf};

use crate::cli::outcome::Outcome;
use crate::core::clock::monotonic_ms;
use crate::core::context::Context;
use crate::core::errors::{Exit, Result};
use crate::core::runstate::{Fix, FixBy, HarnessCall, HarnessTask, HarnessUse, RunState};
use crate::git::git::{head, must};
use crate::git::snapshot::snapshot;
use crate::harness::invoke::{Invoke, invoke, since};
use crate::harness::prompts::{Var, fill, template};
use crate::harness::select::{Harness, Task, harness_for};
use crate::harness::verify::{HARNESS_DOWN, accept_fix, discard, judge};
use crate::live::events::{HarnessRef, ItemState, Stage};
use crate::recipes::format::{PromptName, Step};
use crate::report::manifest::step_env;
use crate::run::common::{end_item, event, excluded, save, start_item};
use crate::run::harness_common::{
    Broken, activity, failed_tries, harness_cause, harness_end, harness_start, record_use,
};
use crate::run::leftover::Leftovers;
use crate::run::stop::{StepFailure, fix_prompt, log_excerpt, merged_lines, rerun, stop, summary_of};
use crate::run::stop_view::{ByHand, Command, Detail, StopView};
use crate::run::verifyloop::{attempts, set_attempts, step_command, step_log, verify_item};
use crate::steps::install::install_needed;
use crate::steps::run::{StepRun, run_step};

/// Commits an accepted harness fix as its own commit (FR-020). `acceptance`
/// names the patch whose acceptance check the fix answered.
pub fn commit_agent_fix(
    ctx: &Context,
    run: &mut RunState,
    step: &str,
    files: &[String],
    log: &str,
    acceptance: Option<&str>,
) -> Result<()> {
    let repo = &ctx.repo;
    let mut add = vec!["add", "-A", "--"];
    add.extend(files.iter().map(String::as_str));
    must(repo, &add)?;
    let what = match acceptance {
        Some(patch) => format!("acceptance {patch}"),
        None => step.to_string(),
    };
    let message = format!("debaser: fix {what} (agent)\n\nFixed-By: harness");
    must(repo, &["commit", "--no-verify", "-q", "-m", &message])?;
    let sha = head(repo)?;
    run.fixes.push(Fix {
        step: step.to_string(),
        commit: sha.clone(),
        by: FixBy::Agent,
        files: files.to_vec(),
        log: Some(log.to_string()),
        acceptance: acceptance.map(String::from),
        attribution: None,
        unattributed: None,
    });
    event(&mut run.events, "agent-fix", acceptance, Some(step), Some(sha));
    run.harness.current = None;
    save(ctx, run)
}

/// The total number of fixes the harness may make before the run stops
/// (FR-021): attempts × (steps + acceptance checks).
pub fn fix_bound(ctx: &Context, run: &RunState, h: &Harness) -> Result<usize> {
    let checks = run
        .plan
        .iter()
        .filter(|p| p.skip.is_none() && p.acceptance.is_some())
        .count();
    Ok(h.attempts as usize * (ctx.recipe_of()?.steps.len() + checks))
}

/// The harness's fixes so far, acceptance fixes included.
pub fn agent_fixes(run: &RunState) -> usize {
    run.fixes.iter().filter(|f| f.by == FixBy::Agent).count()
}

/// Whether the fix bound is reached.
pub fn bound_reached(ctx: &Context, run: &RunState, h: &Harness) -> Result<bool> {
    Ok(agent_fixes(run) >= fix_bound(ctx, run, h)?)
}

/// What the check harness made of a failing step.
#[derive(Debug)]
pub enum Fixed {
    /// A fix was accepted and the step passes.
    Fixed,
    /// The run stopped (exit 5).
    Stopped(Box<Outcome>),
    /// There is no check harness.
    NoHarness,
}

/// How the harness's attempts at a step ended.
enum Attempts {
    Passed,
    Broken(Broken),
    /// The attempts ran out, or the fix bound ended them.
    Exhausted,
}

/// Hands a step failing only on the patched tree to the check harness.
pub fn fix_step(ctx: &Context, run: &mut RunState, step: &Step, failure: &StepFailure) -> Result<Fixed> {
    let Some(h) = harness_for(ctx, Task::Check)? else {
        return Ok(Fixed::NoHarness);
    };
    let name = step.name.as_str();
    // Fixes that keep breaking each other stop the run instead of looping.
    let bound_stop = |run: &mut RunState| -> Result<Fixed> {
        let n = agent_fixes(run);
        let what = format!("{name} fails again after the harness's {n} fixes");
        verify_item(
            ctx,
            name,
            ItemState::Failed,
            Some("failed"),
            Some(format!("fails again after the harness's {n} fixes")),
        );
        let view = StopView {
            by_hand: Some(fix_by_hand(false)),
            details: vec![Detail::new("Step", name), Detail::new("Log", failure.log.clone())],
            ..StopView::new(what.clone())
        };
        let lines = [what, format!("log: {}", failure.log)];
        Ok(Fixed::Stopped(Box::new(stop(
            ctx,
            run,
            Exit::Harness,
            view,
            &lines,
            Some(failure),
        )?)))
    };
    if bound_reached(ctx, run, &h)? {
        return bound_stop(run);
    }
    let broken = match fix_with_harness(ctx, run, step, failure, &h)? {
        Attempts::Passed => return Ok(Fixed::Fixed),
        // The bound can also end the attempts early: say so, not that they ran out.
        Attempts::Exhausted if bound_reached(ctx, run, &h)? => return bound_stop(run),
        Attempts::Exhausted => None,
        Attempts::Broken(b) => Some(b),
    };
    let n = attempts(run);
    verify_item(
        ctx,
        name,
        ItemState::Failed,
        Some("failed"),
        Some(match &broken {
            Some(b) => format!("{HARNESS_DOWN}{}", b.reason),
            None => format!("the harness could not fix it in {n} attempts"),
        }),
    );
    let mut lines = vec![
        match &broken {
            Some(b) => format!("the harness failed to run on {name}: {}", b.reason),
            None => format!("the harness could not fix {name} in {n} attempts"),
        },
        format!("command: {}", failure.command),
        format!("log: {}", failure.log),
    ];
    if let Some(b) = &broken {
        lines.push(format!("harness log: {}", b.log));
    }
    let mut view = StopView::new(match &broken {
        Some(_) => format!("the harness could not fix {name}"),
        None => format!("the harness could not fix {name} in {n} attempts"),
    });
    view.details = step_details(name, failure);
    let by_hand = rerun(ctx, HarnessTask::Check.as_str(), &ctx.repo, &h, &fix_prompt(run, name));
    harness_cause(
        ctx,
        &mut view,
        &h,
        &failed_tries(run, HarnessTask::Check, name),
        broken.as_ref(),
        Some(&by_hand),
    );
    view.by_hand = Some(fix_by_hand(!view.fix.is_empty()));
    Ok(Fixed::Stopped(Box::new(stop(
        ctx,
        run,
        Exit::Harness,
        view,
        &lines,
        Some(failure),
    )?)))
}

/// Fixing a failing step yourself (FR-005); `or` when it follows the fix.
pub fn fix_by_hand(or: bool) -> ByHand {
    ByHand::new(
        if or {
            "Or fix it yourself in the build directory, then:"
        } else {
            "Fix it in the build directory (or commit the fix), then:"
        },
        vec![Command::resume(None)],
    )
}

/// A failing step's details: the step, its command and its log.
pub fn step_details(name: &str, failure: &StepFailure) -> Vec<Detail> {
    vec![
        Detail::new("Step", name),
        Detail::new("Command", failure.command.clone()),
        Detail::new("Log", failure.log.clone()),
    ]
}

/// Asks the harness to fix a failing step, committing each accepted change as
/// its own fix commit, until the step passes or the attempts run out.
fn fix_with_harness(
    ctx: &Context,
    run: &mut RunState,
    step: &Step,
    failure: &StepFailure,
    h: &Harness,
) -> Result<Attempts> {
    let repo = ctx.repo.clone();
    let limit = h.attempts;
    let recipe = ctx.recipe_of()?;
    let name = step.name.as_str();
    let exclude = excluded(ctx);
    let leftovers = Leftovers::of(ctx);
    set_attempts(run, 0);
    // The failure each fix answers: a fix that leaves the step failing hands the
    // next attempt a new failure, which the next fix is recorded against.
    let keep_failure = |run: &RunState| -> Result<String> {
        let path = Path::new(&run.report_dir)
            .join("steps")
            .join(format!("{name}-failed-{}.log", run.fixes.len() + 1));
        std::fs::copy(&failure.log, &path)?;
        Ok(path.display().to_string())
    };
    let mut failed_log = keep_failure(run)?;
    while attempts(run) < limit {
        // A fix that left the step failing still counts toward the total bound (FR-021).
        if bound_reached(ctx, run, h)? {
            break;
        }
        let attempt = attempts(run) + 1;
        set_attempts(run, attempt);
        run.harness.calls += 1;
        save(ctx, run)?;
        let at = head(&repo)?;
        let before = snapshot(&repo);
        let failure_log = Path::new(&failure.log);
        let text = fill(
            template(PromptName::Check, &recipe.prompts),
            &[
                ("project", Var::from(&recipe.project)),
                ("tree", Var::from(repo.display().to_string())),
                ("step", Var::from(name)),
                ("command", Var::from(&failure.command)),
                (
                    "failing",
                    Var::from(summary_of(ctx, name, failure_log)?.unwrap_or_else(|| "see the output below".into())),
                ),
                (
                    "cause",
                    Var::from("a patch, or how the patches combine: it passes on plain upstream"),
                ),
                ("attempt", Var::from(format!("{attempt} of {limit}"))),
                ("patches", Var::from(merged_lines(run))),
                ("log", Var::from(&failure.log)),
                ("logExcerpt", Var::from(log_excerpt(failure_log))),
                (
                    "finish",
                    Var::from(
                        "When you are done, stop. Say briefly what was wrong and what you changed; debaser commits your change as a separate fix commit and runs every step again.",
                    ),
                ),
            ],
        );
        run.harness.current = Some(HarnessCall {
            kind: HarnessTask::Check,
            patch: None,
            step: Some(name.to_string()),
            attempt,
            head: at.clone(),
            snapshot: before.clone(),
            files: None,
            log: Some(failed_log.clone()),
        });
        save(ctx, run)?;
        ctx.progress(&format!(
            "asking the harness to fix {name} (attempt {attempt} of {limit})"
        ));
        let live = HarnessRef {
            stage: Stage::Verify,
            id: name.to_string(),
            attempt,
            limit,
        };
        harness_start(ctx, &live, None);
        let started = monotonic_ms();
        let echo = |b: &[u8]| ctx.echo(b);
        let on_activity = activity(ctx, &live);
        let call = invoke(
            h,
            HarnessTask::Check,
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
            accept_fix(&repo, &at, &before, &exclude, &leftovers)
        })?;
        harness_end(ctx, &live, call.usage, &verdict);
        let (ok, reason) = verdict.outcome();
        record_use(
            run,
            HarnessUse {
                call: run.harness.calls,
                kind: HarnessTask::Check,
                patch: None,
                step: Some(name.to_string()),
                branch: None,
                attempt,
                ok,
                reason,
                seconds: since(started),
                usage: call.usage,
            },
        );
        let files = match &verdict {
            crate::harness::verify::Verdict::Ok { files } => files.clone(),
            rejected => {
                ctx.progress(&format!("rejected the harness's fix: {}", rejected.reason()));
                if call.timed_out || rejected.broken() {
                    discard(&repo, &at, &before, &exclude)?;
                }
                run.harness.current = None;
                save(ctx, run)?;
                if rejected.broken() {
                    return Ok(Attempts::Broken(Broken {
                        reason: rejected.reason().to_string(),
                        log: call.log.clone(),
                    }));
                }
                continue;
            }
        };
        commit_agent_fix(ctx, run, name, &files, &failed_log, None)?;
        // Every step reruns from the first after a fix (FR-020): the steps before
        // this one may build what it needs. One of them failing now goes back to
        // the verify loop, which starts over and handles it.
        if !rerun_earlier(ctx, run, step)? {
            return Ok(Attempts::Passed);
        }
        ctx.progress(&format!("running {name} again"));
        start_item(run, &format!("step:{name}"));
        verify_item(ctx, name, ItemState::Start, None, None);
        let env = step_env(ctx, run, &repo)?;
        let passed = run_step(
            &step_command(ctx, step, None)?,
            &StepRun {
                cwd: &repo,
                log: Path::new(&failure.log),
                env: &env,
                echo: Some(&echo),
                timeout: step.timeout,
            },
        )?;
        end_item(run, &format!("step:{name}"), 0);
        if passed {
            event(&mut run.events, "passed", None, Some(name), None);
            save(ctx, run)?;
            verify_item(ctx, name, ItemState::Done, Some("fixed"), None);
            return Ok(Attempts::Passed);
        }
        if attempts(run) < limit {
            failed_log = keep_failure(run)?;
        }
    }
    Ok(Attempts::Exhausted)
}

/// Runs the steps before `step` again in the checkout after a fix (the
/// dependency step only when needed); false when one of them fails.
fn rerun_earlier(ctx: &Context, run: &mut RunState, step: &Step) -> Result<bool> {
    let recipe = ctx.recipe_of()?;
    let index = recipe.steps.iter().position(|s| s.name == step.name).unwrap_or(0);
    let echo = |b: &[u8]| ctx.echo(b);
    for s in &recipe.steps[..index] {
        let install = recipe.dependencies.as_ref().is_some_and(|d| d.step == s.name);
        if install && !install_needed(&ctx.repo, recipe, &run.start.head)? {
            continue;
        }
        ctx.progress(&format!("running {} again before {}", s.name, step.name));
        start_item(run, &format!("step:{}", s.name));
        let env = step_env(ctx, run, &ctx.repo)?;
        let log: PathBuf = step_log(run, &s.name);
        let ok = run_step(
            &step_command(ctx, s, None)?,
            &StepRun {
                cwd: &ctx.repo,
                log: &log,
                env: &env,
                echo: Some(&echo),
                timeout: s.timeout,
            },
        )?;
        end_item(run, &format!("step:{}", s.name), 0);
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}
