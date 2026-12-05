//! Running a step away from the checkout (port of `src/steps/isolated.ts`).

use std::path::{Path, PathBuf};

use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::runstate::RunState;
use crate::git::git::git;
use crate::git::worktree::{add_worktree, remove_worktree};
use crate::proc::interrupt::on_interrupt;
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
/// never touching the checkout (the plain-upstream rerun and attribution). The
/// dependency step and every step before `step_name` run first; logs go to
/// `isolated/<name>-<step>.log`.
pub fn run_isolated(
    ctx: &Context,
    run: &RunState,
    name: &str,
    base: &str,
    refs: &[String],
    step_name: &str,
) -> Result<Isolated> {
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
    // An interrupted run ends the process before the worktree is dropped below;
    // its throwaway worktree (named per merge, so never reused) goes with it.
    let forget = on_interrupt(Box::new(drop_tree.clone()));
    let result = run_in(ctx, run, name, &path, refs, step_name);
    drop(forget);
    drop_tree();
    result
}

fn run_in(
    ctx: &Context,
    run: &RunState,
    name: &str,
    path: &Path,
    refs: &[String],
    step_name: &str,
) -> Result<Isolated> {
    let recipe = ctx.recipe_of()?;
    let log_dir = PathBuf::from(&run.report_dir).join("isolated");
    for r in refs {
        let message = format!("debaser: isolated merge {r}");
        if !git(path, &["merge", "--no-ff", "--no-edit", "-m", &message, r]).success() {
            return Ok(Isolated::Conflict);
        }
    }
    let env = step_env(ctx, run, path)?;
    let echo = |b: &[u8]| ctx.echo(b);
    let once = |s: &str| -> Result<bool> {
        let Some(step) = recipe.steps.iter().find(|x| x.name == s) else {
            return Ok(false);
        };
        let cmd = expand(&step.run, &step_vars(ctx, path, None)?, step.tests.as_deref());
        run_step(
            &cmd,
            &StepRun {
                cwd: path,
                log: &log_dir.join(format!("{name}-{s}.log")),
                env: &env,
                echo: Some(&echo),
                timeout: step.timeout,
            },
        )
    };
    // Every step before `step_name` runs first, as on the patched tree, so a
    // step that needs an earlier one's output (a native build before the
    // tests) isn't taken for broken on upstream. The dependency step runs
    // first even when the recipe lists it later.
    let index = recipe.steps.iter().position(|x| x.name == step_name).unwrap_or(0);
    let before: Vec<&str> = recipe.steps[..index].iter().map(|x| x.name.as_str()).collect();
    let install = recipe.dependencies.as_ref().map(|d| d.step.as_str());
    let mut order = Vec::new();
    if let Some(install) = install
        && install != step_name
        && !before.contains(&install)
    {
        order.push(install);
    }
    order.extend(before);
    for s in order {
        if !once(s)? {
            return Ok(Isolated::Failed);
        }
    }
    Ok(if once(step_name)? {
        Isolated::Passed
    } else {
        Isolated::Failed
    })
}
