//! Running a step away from the checkout (port of `src/steps/isolated.ts`).

use std::path::{Path, PathBuf};

use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::paths::Env;
use crate::core::runstate::RunState;
use crate::git::git::git;
use crate::git::worktree::{add_worktree, remove_worktree};
use crate::proc::interrupt::on_interrupt;
use crate::recipes::format::Step;
use crate::recipes::resolve::EffectiveRecipe;
use crate::report::manifest::step_env;
use crate::run::common::{step_vars, work};
use crate::steps::commands::expand;
use crate::steps::run::{StepRun, run_step};

/// How an isolated step came out; `Conflict`: the merges don't apply on the
/// base, so the step never ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Isolated {
    Passed,
    Failed,
    Conflict,
}

/// Runs `step_name` in a throwaway worktree of `base` with `refs` merged in,
/// never touching the checkout (the plain-upstream rerun). The dependency step
/// and every step before `step_name` run first, and the first of them that
/// fails decides; logs go to `isolated/<name>-<step>.log`.
pub fn run_isolated(
    ctx: &Context,
    run: &RunState,
    name: &str,
    base: &str,
    refs: &[String],
    step_name: &str,
) -> Result<Isolated> {
    in_worktree(ctx, name, base, |path| {
        if !merge_all(path, refs) {
            return Ok(Isolated::Conflict);
        }
        let env = step_env(ctx, run, path)?;
        for step in steps_before(ctx.recipe_of()?, step_name) {
            if !run_one(ctx, run, name, path, &env, step, None)?.0 {
                return Ok(Isolated::Failed);
            }
        }
        // A step the recipe doesn't have counts as failing.
        let Some(step) = ctx.recipe_of()?.steps.iter().find(|s| s.name == step_name) else {
            return Ok(Isolated::Failed);
        };
        Ok(outcome(run_one(ctx, run, name, path, &env, step, None)?.0))
    })
}

/// A step run by [`run_selected`]: how it came out, its log, and the tree it
/// ran in, which the failure parser needs as its root (the worktree is gone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selected {
    pub outcome: Isolated,
    pub log: PathBuf,
    pub tree: PathBuf,
}

/// Runs `step` for attribution, as [`run_isolated`] does, but only on `tests`
/// when given, and judged by `step` alone: the steps before it run for what
/// they leave behind (dependencies, a native build), whatever they return
/// (spec 016, FR-010).
pub fn run_selected(
    ctx: &Context,
    run: &RunState,
    name: &str,
    base: &str,
    refs: &[String],
    step: &Step,
    tests: Option<&[String]>,
) -> Result<Selected> {
    in_worktree(ctx, name, base, |path| {
        let selected = |outcome, log| Selected {
            outcome,
            log,
            tree: path.to_path_buf(),
        };
        if !merge_all(path, refs) {
            return Ok(selected(Isolated::Conflict, log_of(run, name, &step.name)));
        }
        let env = step_env(ctx, run, path)?;
        for before in steps_before(ctx.recipe_of()?, &step.name) {
            run_one(ctx, run, name, path, &env, before, None)?;
        }
        let (passed, log) = run_one(ctx, run, name, path, &env, step, tests)?;
        Ok(selected(outcome(passed), log))
    })
}

/// Runs `f` in a throwaway worktree of `base`, which is gone afterwards.
fn in_worktree<T>(ctx: &Context, name: &str, base: &str, f: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    let path = work(ctx).join(format!("isolated-{name}"));
    let drop_tree = {
        let repo = ctx.repo.clone();
        let path = path.clone();
        move || {
            let _ = remove_worktree(&repo, &path);
            let _ = std::fs::remove_dir_all(&path);
        }
    };
    drop_tree.clone()();
    std::fs::create_dir_all(work(ctx))?;
    add_worktree(&ctx.repo, &path, base)?;
    // An interrupted run ends the process before the worktree is dropped below,
    // so the handler drops it. A leftover one of the same name went above.
    let forget = on_interrupt(Box::new(drop_tree.clone()));
    let result = f(&path);
    drop(forget);
    drop_tree();
    result
}

/// Merges `refs` in turn; false when one of them conflicts.
fn merge_all(path: &Path, refs: &[String]) -> bool {
    refs.iter().all(|r| {
        let message = format!("debaser: isolated merge {r}");
        git(path, &["merge", "--no-ff", "--no-edit", "-m", &message, r]).success()
    })
}

fn outcome(passed: bool) -> Isolated {
    if passed { Isolated::Passed } else { Isolated::Failed }
}

fn log_of(run: &RunState, name: &str, step: &str) -> PathBuf {
    PathBuf::from(&run.report_dir)
        .join("isolated")
        .join(format!("{name}-{step}.log"))
}

/// Runs one step in the worktree at `path`: whether it passed, and its log.
fn run_one(
    ctx: &Context,
    run: &RunState,
    name: &str,
    path: &Path,
    env: &Env,
    step: &Step,
    tests: Option<&[String]>,
) -> Result<(bool, PathBuf)> {
    let vars = step_vars(ctx, path, tests.map(<[String]>::to_vec))?;
    let log = log_of(run, name, &step.name);
    let passed = run_step(
        &expand(&step.run, &vars, step.tests.as_deref()),
        &StepRun {
            cwd: path,
            log: &log,
            env,
            echo: Some(&|b: &[u8]| ctx.echo(b)),
            timeout: step.timeout,
        },
    )?;
    Ok((passed, log))
}

/// The steps that run before `step_name` in a fresh worktree.
///
/// Every earlier step runs first, as on the patched tree, so a step that needs
/// an earlier one's output (a native build before the tests) isn't taken for
/// broken on upstream. The dependency step runs first even when the recipe
/// lists it later.
fn steps_before<'a>(recipe: &'a EffectiveRecipe, step_name: &str) -> Vec<&'a Step> {
    let index = recipe.steps.iter().position(|s| s.name == step_name).unwrap_or(0);
    let before = &recipe.steps[..index];
    let install = recipe
        .dependencies
        .as_ref()
        .map(|d| d.step.as_str())
        .filter(|install| *install != step_name && !before.iter().any(|s| s.name == *install))
        .and_then(|install| recipe.steps.iter().find(|s| s.name == install));
    install.into_iter().chain(before).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::{Captured, Output};
    use crate::core::errors::Exit;
    use crate::core::patchlist::{Upstream, create};
    use crate::core::runstate::{Phase, Start, UpstreamTip};
    use crate::git::git::tests::Repo;
    use crate::proc::interrupt::interrupt;
    use crate::recipes::resolve::EffectiveDependencies;
    use crate::timings::Command;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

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

    /// A build of `repo` onto its `main` as it is now, with `steps` as its recipe.
    pub(crate) fn build_of(repo: &Repo, steps: Vec<Step>) -> (Context, RunState, Arc<Mutex<Captured>>) {
        let (out, buf) = Output::capture();
        let mut env = Env::new();
        env.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
        let dir = repo.dir.join(".git/debaser");
        let mut ctx = Context::new(
            repo.dir.clone(),
            dir.clone(),
            env,
            out,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        );
        ctx.list = Some(create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        }));
        ctx.recipe = Some(EffectiveRecipe {
            steps,
            ..EffectiveRecipe::default()
        });
        let mut run = RunState::new(
            Command::Build,
            "2026-12-03T10:00:00.000Z".into(),
            Start::default(),
            UpstreamTip {
                r#ref: "refs/remotes/upstream/main".into(),
                tip: repo.run(&["rev-parse", "main"]),
                tracked: None,
                pin: None,
            },
            Phase::Verify {
                step: Some("check".into()),
                attempts: 0,
            },
        );
        run.report_dir = dir.join("reports/r").display().to_string();
        (ctx, run, buf)
    }

    fn upstream(tag: &str) -> Repo {
        let repo = Repo::new(tag);
        repo.write("a.txt", "a\n");
        repo.run(&["add", "."]);
        repo.run(&["commit", "-q", "-m", "upstream"]);
        repo
    }

    /// The registered worktrees besides the checkout.
    fn worktrees(repo: &Repo) -> usize {
        repo.run(&["worktree", "list"]).lines().count() - 1
    }

    #[test]
    fn a_failing_earlier_step_does_not_decide_a_selected_run() {
        let repo = upstream("selected-earlier");
        let (ctx, run, _) = build_of(
            &repo,
            vec![
                step("typecheck", "touch checked; exit 1"),
                step("test", "test -e checked"),
                step("later", "touch /nonexistent/x"),
            ],
        );
        let tip = run.upstream.tip.clone();
        let test = &ctx.recipe.as_ref().unwrap().steps[1];
        let selected = run_selected(&ctx, &run, "one", &tip, &[], test, None).unwrap();
        assert_eq!(selected.outcome, Isolated::Passed);
        let logs = Path::new(&run.report_dir).join("isolated");
        assert_eq!(selected.log, logs.join("one-test.log"));
        assert!(logs.join("one-typecheck.log").is_file());
        assert!(!logs.join("one-later.log").exists());
        // The plain-upstream rerun still stops at the earlier step.
        assert_eq!(
            run_isolated(&ctx, &run, "upstream", &tip, &[], "test").unwrap(),
            Isolated::Failed
        );
        assert!(!logs.join("upstream-test.log").exists());
    }

    #[test]
    fn the_dependency_step_runs_first_and_its_failure_does_not_decide_either() {
        let repo = upstream("selected-install");
        let (mut ctx, run, _) = build_of(
            &repo,
            vec![
                step("test", "test -e installed"),
                step("install", "touch installed; exit 1"),
            ],
        );
        ctx.recipe.as_mut().unwrap().dependencies = Some(EffectiveDependencies {
            step: "install".into(),
            when_changed: vec!["a.txt".into()],
            marker: None,
        });
        let test = &ctx.recipe.as_ref().unwrap().steps[0];
        let selected = run_selected(&ctx, &run, "one", &run.upstream.tip, &[], test, None).unwrap();
        assert_eq!(selected.outcome, Isolated::Passed);
    }

    #[test]
    fn the_selection_reaches_the_command_and_only_of_the_step_itself() {
        let repo = upstream("selected-tests");
        let echo = |name: &str| Step {
            run: vec!["echo".into(), "running".into(), "{tests}".into()],
            tests: Some(vec!["src".into()]),
            ..step(name, "")
        };
        let (ctx, run, _) = build_of(&repo, vec![echo("lint"), echo("test")]);
        let test = &ctx.recipe.as_ref().unwrap().steps[1];
        let tip = run.upstream.tip.clone();
        let files = ["x.test.ts".to_string(), "y.test.ts".to_string()];
        let narrowed = run_selected(&ctx, &run, "one", &tip, &[], test, Some(&files)).unwrap();
        let first = |path: &Path| {
            let text = std::fs::read_to_string(path).unwrap();
            text.lines().next().unwrap().to_string()
        };
        assert_eq!(first(&narrowed.log), "$ echo running x.test.ts y.test.ts");
        assert_eq!(
            first(&narrowed.log.with_file_name("one-lint.log")),
            "$ echo running src"
        );
        let full = run_selected(&ctx, &run, "two", &tip, &[], test, None).unwrap();
        assert_eq!(first(&full.log), "$ echo running src");
    }

    #[test]
    fn a_conflict_runs_nothing_and_the_worktree_is_gone_after_every_outcome() {
        let repo = upstream("selected-conflict");
        let (ctx, run, _) = build_of(&repo, vec![step("test", "test ! -e b.txt")]);
        let tip = run.upstream.tip.clone();
        let mut refs = Vec::new();
        for (branch, file, text) in [("one", "a.txt", "1\n"), ("two", "a.txt", "2\n"), ("b", "b.txt", "b\n")] {
            repo.run(&["checkout", "-q", "-b", branch, &tip]);
            repo.write(file, text);
            repo.run(&["add", "."]);
            repo.run(&["commit", "-q", "-m", branch]);
            refs.push(repo.run(&["rev-parse", "HEAD"]));
        }
        let test = &ctx.recipe.as_ref().unwrap().steps[0];
        let run_it = |name: &str, refs: &[String]| {
            let selected = run_selected(&ctx, &run, name, &tip, refs, test, None).unwrap();
            assert_eq!(selected.tree, work(&ctx).join(format!("isolated-{name}")));
            assert!(!selected.tree.exists());
            assert_eq!(worktrees(&repo), 0);
            (selected.outcome, selected.log.exists())
        };
        assert_eq!(run_it("conflict", &refs[..2]), (Isolated::Conflict, false));
        assert_eq!(run_it("failed", &refs[2..]), (Isolated::Failed, true));
        assert_eq!(run_it("passed", &refs[..1]), (Isolated::Passed, true));
    }

    /// Interrupts itself while its step runs, when started by the test below.
    #[test]
    fn interrupted_child() {
        let Ok(dir) = std::env::var("DEBASER_TEST_INTERRUPTED_SELECTED") else {
            return;
        };
        // Not dropped: the interruption ends the process, and the parent looks at it.
        let repo = std::mem::ManuallyDrop::new(Repo { dir: dir.into() });
        let (ctx, run, _) = build_of(&repo, vec![step("test", "touch started; exec sleep 5")]);
        let started = work(&ctx).join("isolated-one/started");
        std::thread::spawn(move || {
            while !started.exists() {
                std::thread::sleep(Duration::from_millis(10));
            }
            interrupt(Exit::Int);
        });
        let test = &ctx.recipe.as_ref().unwrap().steps[0];
        let _ = run_selected(&ctx, &run, "one", &run.upstream.tip, &[], test, None);
        std::process::exit(9);
    }

    #[test]
    fn the_worktree_of_an_interrupted_run_is_gone() {
        let repo = upstream("selected-interrupt");
        let started = Instant::now();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "steps::isolated::tests::interrupted_child"])
            .env("DEBASER_TEST_INTERRUPTED_SELECTED", &repo.dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert_eq!(out.code(), Some(Exit::Int.code()), "after {:?}", started.elapsed());
        assert!(
            Path::new(&repo.dir)
                .join(".git/debaser/reports/r/isolated/one-test.log")
                .is_file(),
            "the step ran"
        );
        assert!(!repo.dir.join(".git/debaser/work/isolated-one").exists());
        assert_eq!(worktrees(&repo), 0);
    }

    #[test]
    fn merges_that_do_not_apply_on_the_base_never_run_the_step() {
        let repo = upstream("isolated-conflict");
        let (ctx, run, _) = build_of(&repo, vec![step("check", "test -e a.txt")]);
        repo.run(&["checkout", "-q", "-b", "other", &run.upstream.tip]);
        repo.write("a.txt", "other\n");
        repo.run(&["commit", "-q", "-am", "other"]);
        let other = repo.run(&["rev-parse", "HEAD"]);
        repo.run(&["checkout", "-q", "main"]);
        repo.write("a.txt", "mine\n");
        repo.run(&["commit", "-q", "-am", "mine"]);
        let mine = repo.run(&["rev-parse", "HEAD"]);
        let tip = run.upstream.tip.clone();
        assert_eq!(
            run_isolated(&ctx, &run, "upstream", &tip, &[other.clone(), mine], "check").unwrap(),
            Isolated::Conflict
        );
        assert_eq!(
            run_isolated(&ctx, &run, "upstream", &tip, &[], "check").unwrap(),
            Isolated::Passed
        );
        assert_eq!(
            run_isolated(&ctx, &run, "upstream", &tip, &[other], "check").unwrap(),
            Isolated::Passed
        );
    }
}
