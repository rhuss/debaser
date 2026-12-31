//! The verify phase (port of `src/run/verifyloop.ts`).

use std::path::{Path, PathBuf};

use crate::cli::outcome::Outcome;
use crate::core::context::{Context, signal};
use crate::core::errors::{Exit, Result};
use crate::core::runstate::{FixBy, Phase, RunState};
use crate::git::git::head;
use crate::live::events::{ItemState, RetryWhy, RunEvent, Stage, StageState};
use crate::plugins::parsers::registry::for_step;
use crate::recipes::format::Step;
use crate::report::manifest::write_manifest;
use crate::run::common::{end_item, event, save, short, start_item, step_vars};
use crate::run::harness_fix::{Fixed, fix_by_hand, fix_step, step_details};
use crate::run::live::{send_estimate, step_links};
use crate::run::stop::{StepFailure, stop, summary_of};
use crate::run::stop_view::{ByHand, Command, StopView};
use crate::steps::commands::{expand, narrowed};
use crate::steps::install::{install_needed, mark_installed};
use crate::steps::isolated::{Isolated, run_isolated};
use crate::steps::run::{StepRun, run_with_retry};

/// The command a step runs in the checkout, with the tests to rerun when narrowed.
pub fn step_command(ctx: &Context, step: &Step, tests: Option<Vec<String>>) -> Result<Vec<String>> {
    Ok(expand(
        &step.run,
        &step_vars(ctx, &ctx.repo, tests)?,
        step.tests.as_deref(),
    ))
}

/// A step's log in the run's report.
pub fn step_log(run: &RunState, step: &str) -> PathBuf {
    Path::new(&run.report_dir).join("steps").join(format!("{step}.log"))
}

/// Sends a verify item's state.
pub fn verify_item(ctx: &Context, id: &str, state: ItemState, outcome: Option<&str>, detail: Option<String>) {
    signal(
        ctx,
        RunEvent::Item {
            stage: Stage::Verify,
            id: id.to_string(),
            state,
            outcome: outcome.map(String::from),
            detail,
            ms: None,
        },
    )
}

/// The harness tries at the current step (0.1.2's `run.attempts` in the verify phase).
pub fn attempts(run: &RunState) -> u32 {
    match run.phase {
        Phase::Verify { attempts, .. } => attempts,
        _ => 0,
    }
}

/// Sets the harness tries at the current step.
pub fn set_attempts(run: &mut RunState, n: u32) {
    if let Phase::Verify { attempts, .. } = &mut run.phase {
        *attempts = n;
    }
}

/// Sets the step the verify phase runs, keeping its tries.
fn set_step(run: &mut RunState, name: &str) {
    let attempts = attempts(run);
    run.phase = Phase::Verify {
        step: Some(name.to_string()),
        attempts,
    };
}

/// The step environment with the manifest written for the checkout's commit.
fn manifest_env(ctx: &Context, run: &RunState) -> Result<crate::core::paths::Env> {
    let mut env = ctx.env.clone();
    env.extend(write_manifest(ctx, run, &head(&ctx.repo)?)?);
    Ok(env)
}

/// Runs the recipe's steps in order on the merged tree (FR-008, FR-012): a
/// failure reruns once (flaky), then on plain upstream (exit 4 when it fails
/// there too); a step failing only on the patched tree goes to the check
/// harness, else stops with exit 3. A fix restarts from the first step.
pub fn verify_loop(ctx: &Context, run: &mut RunState) -> Result<Option<Outcome>> {
    let recipe = ctx.recipe_of()?;
    let steps = &recipe.steps;
    signal(
        ctx,
        RunEvent::Stage {
            stage: Stage::Verify,
            state: StageState::Start,
            summary: None,
            upstream: None,
            ms: None,
            links: Some(step_links(ctx, run)),
            tones: None,
        },
    );
    let failed = |step: &str, detail: String| verify_item(ctx, step, ItemState::Failed, Some("failed"), Some(detail));
    let echo = |b: &[u8]| ctx.echo(b);
    let mut env = manifest_env(ctx, run)?;
    let mut i = run
        .step()
        .and_then(|name| steps.iter().position(|s| s.name == name))
        .unwrap_or(0);
    while i < steps.len() {
        let step = &steps[i];
        let name = step.name.as_str();
        if i == 0 {
            env = manifest_env(ctx, run)?;
        }
        set_step(run, name);
        save(ctx, run)?;
        let install = recipe.dependencies.as_ref().is_some_and(|d| d.step == name);
        if install && !install_needed(&ctx.repo, recipe, &run.start.head)? {
            event(&mut run.events, "not-needed", None, Some(name), None);
            verify_item(
                ctx,
                name,
                ItemState::Skipped,
                Some("skipped"),
                Some("dependencies unchanged".into()),
            );
            i += 1;
            continue;
        }
        ctx.progress(&format!("running {name}"));
        let log = step_log(run, name);
        let parser = for_step(step.parser.map(|p| p.as_str()));
        start_item(run, &format!("step:{name}"));
        verify_item(ctx, name, ItemState::Start, None, None);
        // A flaky failure would otherwise cost an upstream run and an agent fix.
        let flaky_count = run.events.iter().filter(|e| e.kind == "flaky").count();
        let keep = Path::new(&run.report_dir)
            .join("steps")
            .join(format!("{name}-flaky-{}.log", flaky_count + 1));
        let root = ctx.repo.display().to_string();
        let again = |failed_log: &str| -> Result<Option<Vec<String>>> {
            let files = parser.parse(failed_log, &root).narrowed_args;
            files
                .and_then(|files| narrowed(step, files))
                .map(|files| step_command(ctx, step, Some(files)))
                .transpose()
        };
        let on_retry = || {
            ctx.progress(&format!(
                "{name} failed; running what failed once more in case it is flaky"
            ));
            signal(
                ctx,
                RunEvent::Retry {
                    stage: Stage::Verify,
                    id: name.to_string(),
                    why: RetryWhy::Flaky,
                    detail: format!("{name} failed once"),
                },
            );
        };
        let tried = run_with_retry(
            &step_command(ctx, step, None)?,
            &StepRun {
                cwd: &ctx.repo,
                log: &log,
                env: &env,
                echo: Some(&echo),
                timeout: step.timeout,
            },
            &keep,
            Some(&on_retry),
            Some(&again),
        )?;
        end_item(run, &format!("step:{name}"), 0);
        if tried.ok {
            // This worktree has its dependencies now (FR-010).
            if install {
                mark_installed(&ctx.repo)?;
            }
            if tried.flaky {
                event(
                    &mut run.events,
                    "flaky",
                    None,
                    Some(name),
                    Some(keep.display().to_string()),
                );
            }
            event(&mut run.events, "passed", None, Some(name), None);
            save(ctx, run)?;
            let fixed = run.fixes.iter().any(|f| f.step == name && f.by == FixBy::Agent);
            let outcome = if tried.flaky {
                "flaky"
            } else if fixed {
                "fixed"
            } else {
                "passed"
            };
            verify_item(ctx, name, ItemState::Done, Some(outcome), None);
            send_estimate(ctx, run)?;
            i += 1;
            continue;
        }
        ctx.progress(&format!("{name} failed again; trying it on plain upstream"));
        signal(
            ctx,
            RunEvent::Retry {
                stage: Stage::Verify,
                id: name.to_string(),
                why: RetryWhy::Upstream,
                detail: format!("{name} failed twice"),
            },
        );
        let tip = run.upstream.tip.clone();
        let timing_prefix = format!("step:{name}:upstream:");
        let sequence = run
            .timing
            .items
            .keys()
            .filter(|key| key.starts_with(&timing_prefix))
            .count();
        let timing_key = format!("{timing_prefix}{sequence:06}");
        start_item(run, &timing_key);
        let isolated = run_isolated(ctx, run, "upstream", &tip, &[], name);
        end_item(run, &timing_key, 0);
        let alone = isolated?;
        let log_text = log.display().to_string();
        let failure = StepFailure {
            step: name.to_string(),
            command: step_command(ctx, step, None)?.join(" "),
            log: log_text.clone(),
            acceptance: None,
        };
        if alone != Isolated::Passed {
            event(&mut run.events, "upstream-broken", None, Some(name), None);
            save(ctx, run)?;
            let short_tip = short(Some(&tip));
            failed(name, format!("fails on plain upstream {short_tip} too"));
            let headline = format!("{name} fails on plain upstream {short_tip} too: upstream is broken");
            let view = StopView {
                cause: summary_of(ctx, name, &log)?.map(|f| format!("failing: {f}")),
                // Continuing the pinned run doesn't fix upstream.
                by_hand: Some(ByHand::new(
                    "Roll back, then build again once upstream is fixed:",
                    vec![Command::new("debaser rollback")],
                )),
                undo: None,
                details: step_details(name, &failure),
                ..StopView::new(headline.clone())
            };
            let what = [headline, format!("log: {log_text}")];
            return stop(ctx, run, Exit::Upstream, view, &what, None).map(Some);
        }
        match fix_step(ctx, run, step, &failure)? {
            // A fix can break a step that passed before it, so everything runs again.
            Fixed::Fixed => {
                i = 0;
                continue;
            }
            Fixed::Stopped(outcome) => return Ok(Some(*outcome)),
            Fixed::NoHarness => {}
        }
        failed(name, "it passes on plain upstream: a patch breaks it".into());
        let what = [
            format!("{name} failed"),
            format!("command: {}", failure.command),
            format!("log: {log_text}"),
        ];
        let view = StopView {
            by_hand: Some(fix_by_hand(false)),
            details: step_details(name, &failure),
            ..StopView::new(format!("{name} failed"))
        };
        return stop(ctx, run, Exit::Step, view, &what, Some(&failure)).map(Some);
    }
    signal(
        ctx,
        RunEvent::Stage {
            stage: Stage::Verify,
            state: StageState::Done,
            summary: None,
            upstream: None,
            ms: None,
            links: None,
            tones: None,
        },
    );
    Ok(None)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::core::runstate::{AttributionKind, Fix, Unattributed};
    use crate::recipes::resolve::EffectiveDependencies;
    use crate::run::mergeloop::merge_loop;
    use crate::run::mergeloop::tests::{World, plan, world};

    pub(crate) fn step(name: &str, script: &str) -> Step {
        Step {
            name: name.into(),
            run: vec!["sh".into(), "-c".into(), script.into()],
            parser: None,
            timeout: None,
            before: None,
            after: None,
            tests: None,
        }
    }

    /// The merge world with `adds-b` merged and the given steps.
    pub(crate) fn merged(tag: &str, harness: Option<&str>, steps: &[(&str, &str)]) -> World {
        let mut w = world(tag, harness);
        w.run.plan = vec![plan(&w.repo, "adds-b", None)];
        assert!(merge_loop(&w.ctx, &mut w.run).unwrap().is_none());
        w.run.phase = Phase::Verify {
            step: None,
            attempts: 0,
        };
        w.run.start.head = w.run.upstream.tip.clone();
        w.ctx.recipe.as_mut().unwrap().steps = steps.iter().map(|(n, s)| step(n, s)).collect();
        w.out.lock().unwrap().stderr.clear();
        w
    }

    fn kinds(run: &RunState) -> Vec<String> {
        run.events.iter().map(|e| e.kind.clone()).collect()
    }

    fn err(w: &World) -> String {
        w.out.lock().unwrap().stderr_text()
    }

    #[test]
    fn passing_steps_run_in_order_with_the_manifest_in_their_environment() {
        let mut w = merged(
            "verify-pass",
            None,
            &[("build", "echo building"), ("test", "echo \"testing $DEBASER_COMMIT\"")],
        );
        assert!(verify_loop(&w.ctx, &mut w.run).unwrap().is_none());
        let head = w.repo.run(&["rev-parse", "HEAD"]);
        assert_eq!(
            err(&w),
            format!("debaser: running build\nbuilding\ndebaser: running test\ntesting {head}\n")
        );
        assert_eq!(kinds(&w.run)[1..], ["passed", "passed"]);
        assert_eq!(w.run.step(), Some("test"));
        assert!(w.ctx.dir.join("manifest.json").is_file());
        let log = std::fs::read_to_string(step_log(&w.run, "test")).unwrap();
        assert_eq!(
            log,
            format!("$ sh -c echo \"testing $DEBASER_COMMIT\"\ntesting {head}\n")
        );
        assert!(w.run.timing.items.contains_key("step:build"));
    }

    #[test]
    fn a_step_that_passes_the_second_time_is_flaky_and_its_first_failure_kept() {
        let mut w = merged(
            "verify-flaky",
            None,
            &[(
                "test",
                "if [ -e .ran ]; then echo second; else touch .ran; echo first; exit 1; fi",
            )],
        );
        assert!(verify_loop(&w.ctx, &mut w.run).unwrap().is_none());
        assert_eq!(
            err(&w),
            "debaser: running test\nfirst\ndebaser: test failed; running what failed once more in case it is flaky\nsecond\n"
        );
        let flaky = &w.run.events[1];
        assert_eq!(flaky.kind, "flaky");
        let keep = flaky.detail.clone().unwrap();
        assert!(keep.ends_with("/steps/test-flaky-1.log"));
        assert!(std::fs::read_to_string(keep).unwrap().ends_with("first\n"));
    }

    #[test]
    fn only_test_files_inside_the_tree_narrow_the_rerun_of_a_failing_step() {
        for (printed, rerun) in [
            ("src/a.test.ts", "src/a.test.ts"),
            ("--preload=/x.test.ts", ""),
            ("/x.test.ts", ""),
            ("src/../../x.test.ts", ""),
        ] {
            let mut w = merged("verify-names", None, &[("test", "")]);
            let step = &mut w.ctx.recipe.as_mut().unwrap().steps[0];
            step.parser = Some(crate::recipes::format::ParserName::BunTest);
            step.run[2] = format!(
                "[ -e .ran ] && {{ echo \"$*\" > .ran; exit; }}; touch .ran; echo '{printed}:'; echo '(fail) x [1.00ms]'; exit 1"
            );
            step.run.extend(["sh".into(), "{tests}".into()]);
            assert!(verify_loop(&w.ctx, &mut w.run).unwrap().is_none());
            let args = std::fs::read_to_string(w.repo.dir.join(".ran")).unwrap();
            assert_eq!(args.trim(), rerun, "{printed}");
        }
    }

    #[test]
    fn a_step_failing_on_plain_upstream_too_stops_with_exit_4_and_offers_only_rollback() {
        let mut w = merged("verify-upstream", None, &[("test", "exit 1")]);
        let outcome = verify_loop(&w.ctx, &mut w.run).unwrap().unwrap();
        assert_eq!(outcome.code, Exit::Upstream);
        let tip = short(Some(&w.run.upstream.tip));
        let log = step_log(&w.run, "test").display().to_string();
        assert_eq!(
            outcome.lines[..5],
            [
                format!("debaser stopped: test fails on plain upstream {tip} too: upstream is broken"),
                String::new(),
                // Continuing doesn't fix upstream: no `debaser continue`, and rollback once.
                "  Roll back, then build again once upstream is fixed:".into(),
                "    debaser rollback".into(),
                String::new(),
            ]
        );
        assert!(outcome.lines.contains(&format!("  Log          {log}")));
        assert!(!outcome.lines.iter().any(|l| l.contains("continue")));
        assert_eq!(outcome.lines.iter().filter(|l| l.contains("rollback")).count(), 1);
        assert_eq!(kinds(&w.run).last().unwrap(), "upstream-broken");
        assert!(err(&w).ends_with("debaser: test failed again; trying it on plain upstream\n"));
    }

    #[test]
    fn a_step_failing_only_on_the_patched_tree_stops_with_exit_3_and_names_the_patch() {
        let mut w = merged(
            "verify-patched",
            None,
            &[("test", "test ! -e b.txt || { echo 'b.txt must not exist'; exit 1; }")],
        );
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = seen.clone();
        w.ctx.sink = Some(Box::new(move |event| {
            captured.lock().unwrap().push(event);
        }));
        let outcome = verify_loop(&w.ctx, &mut w.run).unwrap().unwrap();
        let events = seen.lock().unwrap();
        assert!(events.iter().any(|event| matches!(
            event,
            RunEvent::Stage {
                stage: Stage::Verify,
                state: StageState::Start,
                ..
            }
        )));
        assert!(!events.iter().any(|event| matches!(
            event,
            RunEvent::Stage {
                stage: Stage::Verify,
                state: StageState::Done,
                ..
            } | RunEvent::Stage {
                stage: Stage::Attribute,
                ..
            }
        )));
        assert_eq!(outcome.code, Exit::Step);
        assert_eq!(outcome.lines[0], "debaser stopped: test failed");
        assert!(
            outcome
                .lines
                .contains(&"  Caused by    adds-b fails alone on upstream".to_string()),
            "{:?}",
            outcome.lines
        );
        let report = &w.run.report_dir;
        let tree = w.repo.dir.display().to_string();
        assert!(
            outcome
                .lines
                .contains(&format!("    cd {tree} && claude \"$(cat {report}/fix-test.md)\"")),
            "{:?}",
            outcome.lines
        );
        // The report keeps 0.1.2's account of the stop (FR-012).
        let md = std::fs::read_to_string(format!("{report}/report.md")).unwrap();
        assert!(
            md.contains(
                "\nResult: stopped (exit 3): test failed; caused by: adds-b fails alone on upstream; command: "
            ),
            "{md}"
        );
        let prompt = std::fs::read_to_string(format!("{report}/fix-test.md")).unwrap();
        assert!(prompt.contains("- Cause: adds-b fails alone on upstream"), "{prompt}");
        let stop = w.run.stop.as_ref().unwrap();
        assert_eq!(stop.code, 3);
        let failure = w.run.stop_failure.as_ref().unwrap();
        assert_eq!(failure.attribution[0].kind, AttributionKind::BuildDrift);
        assert!(failure.log.ends_with("/steps/test-failed-1.log"));
        assert!(err(&w).contains("debaser: working out which patches test fails on\n"));
    }

    #[test]
    fn a_stop_nothing_is_attributed_for_says_why() {
        // Fails in the checkout only, so not on the stopped tree elsewhere.
        let mut w = merged(
            "verify-unattributed",
            None,
            &[(
                "test",
                "case $PWD in */isolated-*) ;; *) echo 'b.txt is odd'; exit 1;; esac",
            )],
        );
        let outcome = verify_loop(&w.ctx, &mut w.run).unwrap().unwrap();
        let failure = w.run.stop_failure.clone().unwrap();
        assert_eq!(failure.attribution, []);
        assert_eq!(failure.unattributed, Some(Unattributed::NotReproduced));
        assert!(
            err(&w).ends_with(
                "debaser: running test on the stopped tree\ndebaser: the test failure did not reproduce; not attributed\n"
            ),
            "{}",
            err(&w)
        );
        assert!(
            outcome
                .lines
                .contains(&"  Caused by    not attributed: the failure did not reproduce".to_string()),
            "{:?}",
            outcome.lines
        );
        let report = w.run.report_dir.clone();
        let md = std::fs::read_to_string(format!("{report}/report.md")).unwrap();
        assert!(
            md.contains("test failed; not attributed: the failure did not reproduce; command: "),
            "{md}"
        );
        let prompt = std::fs::read_to_string(format!("{report}/fix-test.md")).unwrap();
        assert!(
            prompt.contains("- Cause: not worked out: the failure did not reproduce"),
            "{prompt}"
        );
    }

    #[test]
    fn a_stop_after_a_fix_is_attributed_on_the_tree_with_the_fix() {
        // Only the fix makes it fail: on the last merge it would not reproduce.
        let mut w = merged("verify-stop-after-fix", None, &[("test", "[ ! -e fix.txt ]")]);
        w.repo.write("fix.txt", "fixed\n");
        w.repo.run(&["add", "."]);
        w.repo.run(&["commit", "-q", "-m", "fix"]);
        assert_eq!(verify_loop(&w.ctx, &mut w.run).unwrap().unwrap().code, Exit::Step);
        let failure = w.run.stop_failure.clone().unwrap();
        assert_eq!(failure.attribution, []);
        assert_eq!(failure.unattributed, Some(Unattributed::NoPatchNamed));
    }

    #[test]
    fn the_harness_fixes_a_step_and_every_step_runs_again_after_its_fix() {
        let mut w = merged(
            "verify-harness",
            Some("rm b.txt; echo removed it"),
            &[
                ("build", "echo building"),
                ("test", "test ! -e b.txt || { echo 'b.txt must not exist'; exit 1; }"),
            ],
        );
        assert!(verify_loop(&w.ctx, &mut w.run).unwrap().is_none());
        assert_eq!(w.run.fixes.len(), 1);
        let Fix {
            step, by, files, log, ..
        } = &w.run.fixes[0];
        assert_eq!(
            (step.as_str(), *by, files.clone()),
            ("test", FixBy::Agent, vec!["b.txt".to_string()])
        );
        assert!(log.as_deref().unwrap().ends_with("/steps/test-failed-1.log"));
        assert!(
            w.run
                .timing
                .items
                .keys()
                .any(|key| key.starts_with("step:test:upstream:")),
            "{}",
            w.run
                .timing
                .items
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        );
        assert_eq!(
            w.repo.run(&["log", "-1", "--format=%B"]),
            "debaser: fix test (agent)\n\nFixed-By: harness"
        );
        assert_eq!(
            kinds(&w.run)[1..],
            ["passed", "agent-fix", "passed", "passed", "passed"]
        );
        let out = err(&w);
        assert!(
            out.contains(
                "debaser: asking the harness to fix test (attempt 1 of 2)\nremoved it\ndebaser: running build again before test\nbuilding\ndebaser: running test again\n"
            ),
            "{out}"
        );
        assert!(w.run.harness.current.is_none());
    }

    #[test]
    fn the_dependency_step_runs_until_it_passed_once_then_only_when_its_files_change() {
        let mut w = merged(
            "verify-install",
            None,
            &[("install", "echo installing"), ("test", "true")],
        );
        w.ctx.recipe.as_mut().unwrap().dependencies = Some(EffectiveDependencies {
            step: "install".into(),
            when_changed: vec!["a.txt".into()],
            marker: None,
        });
        assert!(verify_loop(&w.ctx, &mut w.run).unwrap().is_none());
        assert!(err(&w).starts_with("debaser: running install\ninstalling\n"));
        w.run.events.clear();
        w.run.start.head = w.repo.run(&["rev-parse", "HEAD"]);
        w.run.phase = Phase::Verify {
            step: None,
            attempts: 0,
        };
        assert!(verify_loop(&w.ctx, &mut w.run).unwrap().is_none());
        assert_eq!(kinds(&w.run), ["not-needed", "passed"]);
    }
}
