//! The acceptance phase (port of `src/run/accept.ts`).

use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cli::outcome::Outcome;
use crate::core::clock::monotonic_ms;
use crate::core::context::{Context, signal};
use crate::core::errors::{Error, Exit, Result};
use crate::core::json::js_number_string;
use crate::core::patchlist::AcceptanceCheck;
use crate::core::paths::{Env, resolve};
use crate::core::runstate::{
    AcceptanceOutcome, AcceptanceResult, FixBy, HarnessCall, HarnessTask, HarnessUse, Phase, RunState,
};
use crate::core::text::Utf8Stream;
use crate::git::git::head;
use crate::git::snapshot::snapshot;
use crate::harness::invoke::{Invoke, call_files, invoke, since};
use crate::harness::prompts::{Var, fill, template};
use crate::harness::select::{Task, harness_for};
use crate::harness::verify::{Verdict, accept_fix, discard, judge};
use crate::live::events::{HarnessRef, ItemState, RetryWhy, RunEvent, Stage, StageState};
use crate::plugins::sources::github::slug;
use crate::proc::{Cmd, Drain, Stream, spawn_group};
use crate::recipes::format::PromptName;
use crate::report::manifest::step_env;
use crate::run::common::{end_item, event, excluded, save, stage, start_item, step_vars};
use crate::run::harness_common::{
    Broken, activity, failed_tries, harness_cause, harness_end, harness_start, last_call, record_use,
};
use crate::run::harness_fix::{agent_fixes, bound_reached, commit_agent_fix, fix_by_hand};
use crate::run::leftover::Leftovers;
use crate::run::stop::{StepFailure, log_excerpt, rerun, stop};
use crate::run::stop_view::{Detail, StopView};
use crate::steps::commands::expand;

/// One run of an acceptance check: whether it passed, its log, its exit and
/// whether its pattern was found (`None` without a pattern).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptanceRun {
    pub pass: bool,
    pub log: String,
    pub exit: i32,
    pub matched: Option<bool>,
}

fn append(log: &Path, bytes: &[u8]) {
    if let Ok(mut f) = OpenOptions::new().append(true).create(true).open(log) {
        let _ = f.write_all(bytes);
    }
}

/// Runs one acceptance check (FR-028): from the tree root, with
/// `DEBASER_ARTIFACT` in `env` set to the build output (unset without an
/// artifact). Pass is the expected exit code and, with `match`, the pattern
/// found in the combined output. A check past its timeout (default 300 s) fails.
pub fn run_acceptance(ctx: &Context, check: &AcceptanceCheck, env: &Env, log: &Path) -> Result<AcceptanceRun> {
    // The patch list kept 0.1.2's `{output}` for the artifact (`AcceptanceCheck::run`);
    // recipes call it `{artifact}`, and a check may use either.
    let run: Vec<String> = check.run.iter().map(|a| a.replace("{output}", "{artifact}")).collect();
    let cmd = expand(&run, &step_vars(ctx, &ctx.repo, None)?, None);
    let timeout = check.timeout.unwrap_or(300.0);
    let expected = check.exit.unwrap_or(0);
    let log_text = log.display().to_string();
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(log, format!("$ {}\n", cmd.join(" ")))?;
    let fail = |exit: i32| AcceptanceRun {
        pass: false,
        log: log_text.clone(),
        exit,
        matched: None,
    };
    let Some(program) = cmd.first() else {
        return Ok(fail(-1));
    };
    let spawned = spawn_group(&Cmd::new(program).args(&cmd[1..]).cwd(&ctx.repo).env_clear().envs(env));
    let mut child = match spawned {
        Ok(child) => child,
        Err(e) => {
            append(log, format!("{e}\n").as_bytes());
            return Ok(fail(-1));
        }
    };
    let mut output = String::new();
    // One decoder per stream, as 0.1.2's: a character split across chunks stays whole.
    let (mut out_decoder, mut err_decoder) = (Utf8Stream::default(), Utf8Stream::default());
    let mut file = OpenOptions::new().append(true).open(log)?;
    let drain = Drain {
        timeout: Duration::try_from_secs_f64(timeout).ok(),
        kill_after_exit: false,
        grace: Duration::from_secs(2),
        grace_timed_out: Duration::from_millis(200),
    };
    let end = child.drain(&drain, |chunk| {
        let _ = file.write_all(&chunk.bytes);
        match chunk.stream {
            Stream::Stdout => output.push_str(&out_decoder.decode(&chunk.bytes)),
            Stream::Stderr => output.push_str(&err_decoder.decode(&chunk.bytes)),
        }
        ctx.echo(&chunk.bytes);
    })?;
    let exit = end.exited();
    let matched = match &check.r#match {
        None => None,
        Some(pattern) => Some(
            regex_lite::Regex::new(&format!("(?m){pattern}"))
                .map_err(|e| Error::msg(format!("acceptance match {pattern}: {e}")))?
                .is_match(&output),
        ),
    };
    append(
        log,
        if end.timed_out {
            format!("\n(killed after {}s: the check timed out)\n", js_number_string(timeout))
        } else {
            let pattern = match (matched, &check.r#match) {
                (Some(found), Some(p)) => {
                    format!("; pattern {}: {p}", if found { "found" } else { "not found" })
                }
                _ => String::new(),
            };
            format!("\n(exit {exit}, expected {expected}{pattern})\n")
        }
        .as_bytes(),
    );
    Ok(AcceptanceRun {
        pass: !end.timed_out && i64::from(exit) == expected && matched != Some(false),
        log: log_text,
        exit,
        matched,
    })
}

/// How the acceptance phase ended.
#[derive(Debug)]
pub enum Accepted {
    /// Every check passed.
    Passed,
    /// The harness's fix was accepted: the run goes back to verify from the first step.
    Again,
    /// The run stopped (exit 6, or 5 for the harness).
    Stopped(Box<Outcome>),
}

fn accept_item(ctx: &Context, id: &str, state: ItemState, outcome: Option<&str>) {
    signal(
        ctx,
        RunEvent::Item {
            stage: Stage::Accept,
            id: id.to_string(),
            state,
            outcome: outcome.map(String::from),
            detail: None,
            ms: None,
        },
    )
}

fn outcome_name(o: AcceptanceOutcome) -> &'static str {
    match o {
        AcceptanceOutcome::Pass => "pass",
        AcceptanceOutcome::Fail => "fail",
        AcceptanceOutcome::Flaky => "flaky",
        AcceptanceOutcome::None => "none",
        AcceptanceOutcome::Skipped => "skipped",
        AcceptanceOutcome::Fixed => "fixed",
    }
}

/// The acceptance phase (FR-028 to FR-030), between verify and finish: every
/// live patch's check runs (one flaky rerun each) before results count.
pub fn accept_loop(ctx: &Context, run: &mut RunState) -> Result<Accepted> {
    let merged: Vec<usize> = (0..run.plan.len())
        .filter(|i| run.plan[*i].skip.is_none() && run.plan[*i].merge.is_some())
        .collect();
    stage(ctx, Stage::Accept, StageState::Start, None);
    let fixed_before: BTreeSet<String> = run
        .fixes
        .iter()
        .filter(|f| f.by == FixBy::Agent)
        .filter_map(|f| f.acceptance.clone())
        .collect();
    // Results are those of this pass; a later pass after a fix replaces them.
    run.acceptance = Vec::new();
    let mut env = step_env(ctx, run, &ctx.repo)?;
    match ctx.recipe_of()?.artifact.as_ref().and_then(|a| a.path.as_deref()) {
        Some(path) => {
            env.insert(
                "DEBASER_ARTIFACT".into(),
                resolve(&ctx.repo, Path::new(path)).display().to_string(),
            );
        }
        None => {
            env.remove("DEBASER_ARTIFACT");
        }
    }
    let mut failing: Vec<(usize, String)> = Vec::new();
    for &i in &merged {
        let display = run.plan[i].display.clone();
        let Some(check) = run.plan[i].acceptance.clone() else {
            run.acceptance.push(AcceptanceResult {
                patch: display,
                result: AcceptanceOutcome::None,
                log: None,
                exit: None,
            });
            continue;
        };
        ctx.progress(&format!("running the acceptance check of {display}"));
        start_item(run, &format!("accept:{display}"));
        accept_item(ctx, &display, ItemState::Start, None);
        let dir = PathBuf::from(&run.report_dir).join("acceptance");
        let log = dir.join(format!("{}.log", slug(&display)));
        let mut tried = run_acceptance(ctx, &check, &env, &log)?;
        let mut flaky = false;
        if !tried.pass {
            let keep = dir.join(format!("{}-flaky.log", slug(&display)));
            std::fs::copy(&log, &keep)?;
            ctx.progress(&format!(
                "the acceptance check of {display} failed; running it once more in case it is flaky"
            ));
            signal(
                ctx,
                RunEvent::Retry {
                    stage: Stage::Accept,
                    id: display.clone(),
                    why: RetryWhy::Flaky,
                    detail: "failed once".into(),
                },
            );
            tried = run_acceptance(ctx, &check, &env, &log)?;
            flaky = tried.pass;
            if flaky {
                event(
                    &mut run.events,
                    "flaky",
                    Some(&display),
                    None,
                    Some(keep.display().to_string()),
                );
            }
        }
        end_item(run, &format!("accept:{display}"), 0);
        let result = if !tried.pass {
            AcceptanceOutcome::Fail
        } else if flaky {
            AcceptanceOutcome::Flaky
        } else if fixed_before.contains(&display) {
            AcceptanceOutcome::Fixed
        } else {
            AcceptanceOutcome::Pass
        };
        run.acceptance.push(AcceptanceResult {
            patch: display.clone(),
            result,
            log: Some(tried.log.clone()),
            exit: Some(tried.exit),
        });
        if tried.pass {
            run.accept_attempts.remove(&display);
        }
        let state = if tried.pass { ItemState::Done } else { ItemState::Failed };
        accept_item(ctx, &display, state, Some(outcome_name(result)));
        if !tried.pass {
            failing.push((i, tried.log));
        }
        save(ctx, run)?;
    }
    let Some((index, log)) = failing.first().cloned() else {
        stage(ctx, Stage::Accept, StageState::Done, None);
        return Ok(Accepted::Passed);
    };
    // The first failing check goes to the acceptance harness, scoped to its patch.
    let names = failing
        .iter()
        .map(|(i, _)| run.plan[*i].display.clone())
        .collect::<Vec<_>>()
        .join(", ");
    let p = run.plan[index].clone();
    let check = p.acceptance.clone().unwrap_or_else(|| AcceptanceCheck {
        run: Vec::new(),
        exit: None,
        r#match: None,
        timeout: None,
    });
    run.phase = Phase::Accept { cursor: index };
    let command = check.run.join(" ");
    let failure = StepFailure {
        step: "acceptance".into(),
        command: command.clone(),
        log: log.clone(),
        acceptance: Some(p.display.clone()),
    };
    let details = || {
        vec![
            Detail::new("Checks", names.clone()),
            Detail::new("Command", command.clone()),
            Detail::new("Log", log.clone()),
        ]
    };
    let Some(h) = harness_for(ctx, Task::Acceptance)? else {
        let what = [
            format!("the acceptance check of {} fails", p.display),
            format!("failing acceptance checks: {names}"),
            format!("command: {command}"),
            format!("log: {log}"),
        ];
        let view = StopView {
            by_hand: Some(fix_by_hand(false)),
            details: details(),
            ..StopView::new(what[0].clone())
        };
        return Ok(Accepted::Stopped(Box::new(stop(
            ctx,
            run,
            Exit::Acceptance,
            view,
            &what,
            Some(&failure),
        )?)));
    };
    if bound_reached(ctx, run, &h)? {
        let n = agent_fixes(run);
        let what = [
            format!(
                "the acceptance check of {} fails again after the harness's {n} fixes",
                p.display
            ),
            format!("log: {log}"),
        ];
        let view = StopView {
            by_hand: Some(fix_by_hand(false)),
            details: details(),
            ..StopView::new(what[0].clone())
        };
        return Ok(Accepted::Stopped(Box::new(stop(
            ctx,
            run,
            Exit::Harness,
            view,
            &what,
            Some(&failure),
        )?)));
    }
    let repo = ctx.repo.clone();
    let limit = h.attempts;
    let exclude = excluded(ctx);
    let leftovers = Leftovers::of(ctx);
    let recipe = ctx.recipe_of()?;
    // The tries count per check until it passes: a fix that leaves it failing uses one up.
    let mut attempts = run.accept_attempts.get(&p.display).copied().unwrap_or(0);
    let mut broken: Option<Broken> = None;
    while attempts < limit {
        attempts += 1;
        run.accept_attempts.insert(p.display.clone(), attempts);
        run.harness.calls += 1;
        save(ctx, run)?;
        let at = head(&repo)?;
        let before = snapshot(&repo);
        let expected = match &check.r#match {
            Some(m) => format!("exit {}, output matching /{m}/", check.exit.unwrap_or(0)),
            None => format!("exit {}", check.exit.unwrap_or(0)),
        };
        let text = fill(
            template(PromptName::Acceptance, &recipe.prompts),
            &[
                ("project", Var::from(&recipe.project)),
                ("tree", Var::from(repo.display().to_string())),
                ("patch", Var::from(&p.display)),
                ("description", Var::from(&p.description)),
                ("prLink", Var::from(p.pr_link.clone())),
                ("command", Var::from(&command)),
                ("expected", Var::from(expected)),
                (
                    "artifact",
                    Var::from(
                        env.get("DEBASER_ARTIFACT")
                            .cloned()
                            .unwrap_or_else(|| "none (the check runs against the tree)".into()),
                    ),
                ),
                ("attempt", Var::from(format!("{attempts} of {limit}"))),
                ("logExcerpt", Var::from(log_excerpt(Path::new(&log)))),
            ],
        );
        run.harness.current = Some(HarnessCall {
            kind: HarnessTask::Acceptance,
            patch: Some(p.display.clone()),
            step: Some("acceptance".into()),
            attempt: attempts,
            head: at.clone(),
            snapshot: before.clone(),
            files: None,
            log: Some(log.clone()),
        });
        save(ctx, run)?;
        ctx.progress(&format!(
            "asking the harness to fix the acceptance check of {} (attempt {attempts} of {limit})",
            p.display
        ));
        let live = HarnessRef {
            stage: Stage::Accept,
            id: p.display.clone(),
            attempt: attempts,
            limit,
        };
        harness_start(ctx, &live, None);
        let started = monotonic_ms();
        let echo = |b: &[u8]| ctx.echo(b);
        let on_activity = activity(ctx, &live);
        let call = invoke(
            &h,
            HarnessTask::Acceptance,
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
                kind: HarnessTask::Acceptance,
                patch: Some(p.display.clone()),
                step: None,
                branch: None,
                attempt: attempts,
                ok,
                reason,
                seconds: since(started),
                usage: call.usage,
            },
        );
        if let Verdict::Ok { files } = &verdict {
            commit_agent_fix(ctx, run, "acceptance", files, &log, Some(&p.display))?;
            stage(
                ctx,
                Stage::Accept,
                StageState::Done,
                Some("fixed; checking everything again"),
            );
            return Ok(Accepted::Again);
        }
        ctx.progress(&format!("rejected the harness's fix: {}", verdict.reason()));
        if call.timed_out || verdict.broken() {
            discard(&repo, &at, &before, &exclude)?;
        }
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
    let mut what = vec![
        match &broken {
            Some(b) => format!(
                "the harness failed to run on the acceptance check of {}: {}",
                p.display, b.reason
            ),
            None => format!(
                "the harness could not fix the acceptance check of {} in {attempts} attempts",
                p.display
            ),
        },
        format!("failing acceptance checks: {names}"),
        format!("log: {log}"),
    ];
    if let Some(b) = &broken {
        what.push(format!("harness log: {}", b.log));
    }
    let mut view = StopView::new(match &broken {
        Some(_) => format!("the harness could not fix the acceptance check of {}", p.display),
        None => format!(
            "the harness could not fix the acceptance check of {} in {attempts} attempts",
            p.display
        ),
    });
    view.details = details();
    // No fix prompt is written for an acceptance check: the harness's own prompt is run by hand.
    let by_hand = last_call(run, HarnessTask::Acceptance, &p.display).map(|u| {
        rerun(
            ctx,
            HarnessTask::Acceptance.as_str(),
            &ctx.repo,
            &h,
            &call_files(&run.report_dir, u.call, u.kind).prompt,
        )
    });
    let tries = failed_tries(run, HarnessTask::Acceptance, &p.display);
    harness_cause(ctx, &mut view, &h, &tries, broken.as_ref(), by_hand.as_deref());
    view.by_hand = Some(fix_by_hand(!view.fix.is_empty()));
    Ok(Accepted::Stopped(Box::new(stop(
        ctx,
        run,
        Exit::Harness,
        view,
        &what,
        Some(&failure),
    )?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipes::format::Artifact;
    use crate::run::mergeloop::tests::World;
    use crate::run::verifyloop::tests::merged;

    fn check(script: &str) -> AcceptanceCheck {
        AcceptanceCheck {
            run: vec!["sh".into(), "-c".into(), script.into()],
            exit: None,
            r#match: None,
            timeout: None,
        }
    }

    /// The merged world with an acceptance check on `adds-b`.
    fn accepting(tag: &str, harness: Option<&str>, c: AcceptanceCheck) -> World {
        let mut w = merged(tag, harness, &[("test", "true")]);
        w.run.plan[0].acceptance = Some(c);
        w.run.phase = Phase::Accept { cursor: 0 };
        w
    }

    fn results(run: &RunState) -> Vec<(String, AcceptanceOutcome, Option<i32>)> {
        run.acceptance
            .iter()
            .map(|a| (a.patch.clone(), a.result, a.exit))
            .collect()
    }

    #[test]
    fn a_check_passes_on_its_exit_code_and_pattern_with_the_artifact_in_its_environment() {
        let mut c = check("echo \"artifact $DEBASER_ARTIFACT\"; echo 'widget 2.1' >&2; exit 3");
        c.exit = Some(3);
        c.r#match = Some(r"^widget \d+\.\d+$".into());
        let mut w = accepting("accept-pass", None, c);
        w.ctx.recipe.as_mut().unwrap().artifact = Some(Artifact {
            path: Some("dist/widget".into()),
            install_to: None,
            after_install: None,
        });
        assert!(matches!(accept_loop(&w.ctx, &mut w.run).unwrap(), Accepted::Passed));
        assert_eq!(
            results(&w.run),
            vec![("adds-b".to_string(), AcceptanceOutcome::Pass, Some(3))]
        );
        let log = std::fs::read_to_string(w.run.acceptance[0].log.as_ref().unwrap()).unwrap();
        let artifact = w.repo.dir.join("dist/widget").display().to_string();
        // stdout and stderr come through separate pipes, so their lines may interleave either way.
        let (head, rest) = log.split_once('\n').unwrap();
        assert_eq!(
            head,
            "$ sh -c echo \"artifact $DEBASER_ARTIFACT\"; echo 'widget 2.1' >&2; exit 3"
        );
        let (output, end) = rest.split_once("\n\n").unwrap();
        let mut lines: Vec<&str> = output.split('\n').collect();
        lines.sort();
        assert_eq!(lines, vec![format!("artifact {artifact}").as_str(), "widget 2.1"]);
        assert_eq!(end, "(exit 3, expected 3; pattern found: ^widget \\d+\\.\\d+$)\n");
        assert!(
            w.run.acceptance[0]
                .log
                .as_ref()
                .unwrap()
                .ends_with("/acceptance/adds-b.log")
        );
        assert!(w.run.timing.items.contains_key("accept:adds-b"));
    }

    #[test]
    fn a_checks_output_placeholder_stands_for_the_artifact_as_in_the_patch_list() {
        let mut c = check("test \"$1\" = \"$2\" && echo same");
        c.run.extend(["check".into(), "{output}".into(), "{artifact}".into()]);
        c.r#match = Some("^same$".into());
        let mut w = accepting("accept-output", None, c);
        w.ctx.recipe.as_mut().unwrap().artifact = Some(Artifact {
            path: Some("dist/widget".into()),
            install_to: None,
            after_install: None,
        });
        assert!(matches!(accept_loop(&w.ctx, &mut w.run).unwrap(), Accepted::Passed));
        let log = std::fs::read_to_string(w.run.acceptance[0].log.as_ref().unwrap()).unwrap();
        let artifact = w.repo.dir.join("dist/widget").display().to_string();
        assert!(
            log.starts_with(&format!(
                "$ sh -c test \"$1\" = \"$2\" && echo same check {artifact} {artifact}\n"
            )),
            "{log}"
        );
    }

    #[test]
    fn a_patch_without_a_check_counts_as_none() {
        let mut w = merged("accept-none", None, &[("test", "true")]);
        assert!(matches!(accept_loop(&w.ctx, &mut w.run).unwrap(), Accepted::Passed));
        assert_eq!(
            results(&w.run),
            vec![("adds-b".to_string(), AcceptanceOutcome::None, None)]
        );
        assert_eq!(w.out.lock().unwrap().stderr_text(), "");
    }

    #[test]
    fn a_failing_check_without_a_harness_stops_with_exit_6() {
        let mut c = check("echo nope");
        c.r#match = Some("yes".into());
        let mut w = accepting("accept-fail", None, c);
        let Accepted::Stopped(outcome) = accept_loop(&w.ctx, &mut w.run).unwrap() else {
            panic!("expected a stop");
        };
        assert_eq!(outcome.code, Exit::Acceptance);
        let log = w.run.acceptance[0].log.clone().unwrap();
        assert_eq!(
            outcome.lines[..12],
            [
                "debaser stopped: the acceptance check of adds-b fails".to_string(),
                String::new(),
                "  Fix it in the build directory (or commit the fix), then:".into(),
                "    debaser continue".into(),
                String::new(),
                "  Undo the run: debaser rollback".into(),
                String::new(),
                "  Checks       adds-b".into(),
                // The check is the patch's own: it is what the failure points at.
                "  Caused by    adds-b fails alone on upstream".into(),
                "  Command      sh -c echo nope".into(),
                format!("  Log          {log}"),
                format!("  Build dir    {}", w.repo.dir.display()),
            ]
        );
        // No prompt for an agent for an acceptance stop; the check is the patch's.
        assert!(!outcome.lines.iter().any(|l| l.contains("agent")));
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .ends_with("\n(exit 0, expected 0; pattern not found: yes)\n")
        );
        assert!(log.replace(".log", "-flaky.log").as_str().ends_with("adds-b-flaky.log"));
        assert!(std::path::Path::new(&log.replace("adds-b.log", "adds-b-flaky.log")).is_file());
        assert_eq!(w.run.phase, Phase::Accept { cursor: 0 });
        let failure = w.run.stop_failure.clone().unwrap();
        assert_eq!(failure.acceptance.as_deref(), Some("adds-b"));
        assert_eq!(
            w.out.lock().unwrap().stderr_text(),
            "debaser: running the acceptance check of adds-b\nnope\ndebaser: the acceptance check of adds-b failed; running it once more in case it is flaky\nnope\n"
        );
    }

    #[test]
    fn a_check_that_passes_the_second_time_is_flaky() {
        let mut w = accepting(
            "accept-flaky",
            None,
            check("if [ -e .ran ]; then exit 0; else touch .ran; exit 1; fi"),
        );
        assert!(matches!(accept_loop(&w.ctx, &mut w.run).unwrap(), Accepted::Passed));
        assert_eq!(w.run.acceptance[0].result, AcceptanceOutcome::Flaky);
        assert_eq!(w.run.events.last().unwrap().kind, "flaky");
    }

    #[test]
    fn an_accepted_harness_fix_sends_the_run_back_to_verify_and_the_check_counts_as_fixed() {
        let mut w = accepting(
            "accept-harness",
            Some("echo fixed > fixed.txt"),
            check("test -e fixed.txt"),
        );
        assert!(matches!(accept_loop(&w.ctx, &mut w.run).unwrap(), Accepted::Again));
        let fix = w.run.fixes.last().unwrap();
        assert_eq!(
            (fix.step.as_str(), fix.acceptance.as_deref(), fix.files.clone()),
            ("acceptance", Some("adds-b"), vec!["fixed.txt".to_string()])
        );
        assert_eq!(w.run.accept_attempts.get("adds-b"), Some(&1));
        assert_eq!(
            w.repo.run(&["log", "-1", "--format=%B"]),
            "debaser: fix acceptance adds-b (agent)\n\nFixed-By: harness"
        );
        // The next pass finds it passing: fixed, and its tries are forgotten.
        assert!(matches!(accept_loop(&w.ctx, &mut w.run).unwrap(), Accepted::Passed));
        assert_eq!(w.run.acceptance[0].result, AcceptanceOutcome::Fixed);
        assert!(w.run.accept_attempts.is_empty());
    }

    #[test]
    fn a_harness_that_cannot_fix_the_check_uses_up_its_tries_kept_across_passes() {
        let mut w = accepting("accept-harness-out", Some("true"), check("exit 1"));
        let Accepted::Stopped(outcome) = accept_loop(&w.ctx, &mut w.run).unwrap() else {
            panic!("expected a stop");
        };
        assert_eq!(outcome.code, Exit::Harness);
        assert_eq!(
            outcome.lines[0],
            "debaser stopped: the harness could not fix the acceptance check of adds-b in 2 attempts"
        );
        assert_eq!(w.run.accept_attempts.get("adds-b"), Some(&2));
        // A later pass has no tries left and stops at once.
        w.run.stop = None;
        let Accepted::Stopped(outcome) = accept_loop(&w.ctx, &mut w.run).unwrap() else {
            panic!("expected a stop");
        };
        assert_eq!(
            outcome.lines[0],
            "debaser stopped: the harness could not fix the acceptance check of adds-b in 2 attempts"
        );
        assert_eq!(w.run.harness.calls, 2);
    }

    #[test]
    fn a_check_past_its_timeout_is_killed_and_fails() {
        let s = merged("accept-timeout", None, &[("test", "true")]);
        let mut c = check("echo started; sleep 30");
        c.timeout = Some(0.2);
        let log = s.repo.dir.join("check.log");
        let started = std::time::Instant::now();
        let tried = run_acceptance(&s.ctx, &c, &s.ctx.env, &log).unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(!tried.pass);
        assert_eq!(tried.exit, 137);
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .ends_with("started\n\n(killed after 0.2s: the check timed out)\n")
        );
    }

    #[test]
    fn a_character_split_across_chunks_stays_whole() {
        let mut d = Utf8Stream::default();
        let e = "é".as_bytes();
        let mut out = d.decode(&[b'a', e[0]]);
        assert_eq!(out, "a");
        out += &d.decode(&[e[1], 0xFF, b'b']);
        assert_eq!(out, "aé\u{FFFD}b");
        // 0.1.2 never flushed its decoder: an incomplete character at the end is dropped.
        out += &d.decode(&[0xE2, 0x82]);
        assert_eq!(out, "aé\u{FFFD}b");
    }
}
