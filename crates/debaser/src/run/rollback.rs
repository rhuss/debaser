//! `rollback` (port of `src/run/rollback.ts`; FR-016, FR-047): back to the
//! start of a stopped run, else to the last successful build's backups. The
//! rollback checklist on a terminal (`live::task_view`) reads the tasks through
//! `Context::task`; plain progress goes through the context's output.

use std::path::Path;

use crate::cli::outcome::Outcome;
use crate::core::context::{Context, TaskState};
use crate::core::errors::{Error, Exit, Result};
use crate::core::paths::{Paths, relative};
use crate::core::runstate::{Phase, RunState, clear_run, load_run};
use crate::core::tree::{prepare, refuse_rollback_in, run_tree, tree_path};
use crate::git::git::{branch_exists, current_branch, git, is_clean, must, rev_parse};
use crate::git::merge::merge_in_progress;
use crate::git::worktree::{remove_worktree, worktree_at};
use crate::publish::record::{load as load_record, set_built};
use crate::recipes::load::load_recipe;
use crate::report::report::prune;
use crate::run::common::{install_path, new_report_dir, replace_file, save, short, step_vars};
use crate::run::rebase_phase::rollback_rebase;
use crate::run::taken_over;
use crate::steps::commands::{expand, word};
use crate::steps::install::mark_installed;
use crate::steps::run::{StepRun, run_step};
use crate::timings::Command;

/// Reruns the recipe's install step after the checkout moved (FR-016).
fn restore_dependencies(ctx: &Context, log: &Path) -> Result<()> {
    let recipe = ctx.recipe_of()?;
    let step = recipe
        .dependencies
        .as_ref()
        .and_then(|d| recipe.steps.iter().find(|s| s.name == d.step));
    let Some(step) = step else {
        ctx.task("install", TaskState::Skipped, Some("no install step"));
        return Ok(());
    };
    ctx.progress("restoring dependencies after rollback");
    ctx.task("install", TaskState::Running, Some("restoring dependencies"));
    let echo = |b: &[u8]| ctx.echo(b);
    let command = expand(&step.run, &step_vars(ctx, &ctx.repo, None)?, step.tests.as_deref());
    let ok = run_step(
        &command,
        &StepRun {
            cwd: &ctx.repo,
            log,
            env: &ctx.env,
            echo: Some(&echo),
            timeout: step.timeout,
        },
    )?;
    let shown = log.display();
    if !ok {
        ctx.task("install", TaskState::Failed, Some(&format!("failed; see {shown}")));
        return Err(Error::explained(
            format!("dependency restore failed after rollback; see {shown}"),
            vec!["  fix it, then run `debaser continue` to finish the rollback".into()],
        ));
    }
    mark_installed(&ctx.repo)?;
    ctx.task("install", TaskState::Done, Some("dependencies restored"));
    Ok(())
}

/// Puts back the artifact saved as `from` (moved away unless `keep`); without
/// one, the run's artifact goes since there was none before.
fn restore_artifact(ctx: &Context, from: Option<&Path>, keep: bool) -> Result<()> {
    let Some(target) = install_path(ctx, &ctx.repo)? else {
        return Ok(());
    };
    let shown = relative(&ctx.repo, &target);
    ctx.task("artifact", TaskState::Running, None);
    match from {
        Some(from) if from.exists() => {
            replace_file(from, &target)?;
            if !keep {
                let _ = std::fs::remove_file(from);
            }
            ctx.task("artifact", TaskState::Done, Some(&format!("{shown} restored")));
        }
        None if target.exists() => {
            let _ = std::fs::remove_file(&target);
            ctx.task(
                "artifact",
                TaskState::Done,
                Some(&format!("{shown} removed; there was none before")),
            );
        }
        _ => ctx.task("artifact", TaskState::Skipped, Some("no saved artifact")),
    }
    Ok(())
}

/// Returns to the last successful build: the start of a stopped run, else the
/// backups (FR-016). A rebase run is ended instead.
pub fn rollback(ctx: &mut Context) -> Result<Outcome> {
    let list = ctx.list_of()?.clone();
    let Some(mut run) = load_run(&ctx.dir)? else {
        return restore_previous(ctx);
    };
    if run.command == Command::Rebase {
        return rollback_rebase(ctx, run);
    }
    // A run is undone in its build directory, never in the checkout rollback
    // was started from (FR-013); its changes there are the run's own.
    let Some(at) = run_tree(ctx, &run)? else {
        return without_tree(ctx, run);
    };
    ctx.repo = at;
    let repo = ctx.repo.clone();
    // The forced checkout below discards the run's half-done work, which lives
    // only on the integration branch; edits on any other branch someone switched
    // the build directory to are not the run's.
    let current = current_branch(&repo);
    if current.as_deref() != Some(list.branch.as_str()) && !is_clean(&repo)? {
        return Err(Error::explained(
            format!(
                "{} has uncommitted changes, and rollback would discard them; commit or stash them first",
                current.as_deref().unwrap_or("the detached HEAD")
            ),
            Vec::new(),
        ));
    }
    refuse_rollback_in(ctx, &repo)?;
    let tip = run.upstream.tip.clone();
    load_recipe(ctx, Some(&tip), false)?;
    let ctx: &Context = ctx;
    run.phase = Phase::Rollback;
    save(ctx, &mut run)?;
    ctx.task("undo", TaskState::Running, None);
    if merge_in_progress(&repo) {
        git(&repo, &["merge", "--abort"]);
    }
    match &run.start.tip {
        Some(start) => {
            must(&repo, &["checkout", "--quiet", "-f", "-B", &list.branch, start])?;
            ctx.task(
                "undo",
                TaskState::Done,
                Some(&format!("{} back at {}", list.branch, short(Some(start)))),
            );
        }
        None => {
            let back = run.start.branch.clone().unwrap_or_else(|| run.start.head.clone());
            must(&repo, &["checkout", "--quiet", "-f", &back])?;
            let drop = run.start.branch.as_deref() != Some(list.branch.as_str()) && branch_exists(&repo, &list.branch);
            if drop {
                must(&repo, &["branch", "-D", &list.branch])?;
            }
            let shown = run.start.branch.clone().unwrap_or_else(|| short(Some(&run.start.head)));
            let deleted = if drop {
                format!(", {} deleted", list.branch)
            } else {
                String::new()
            };
            ctx.task("undo", TaskState::Done, Some(&format!("{shown} checked out{deleted}")));
        }
    }
    match run.start.artifact.as_deref() {
        Some(saved) if Path::new(saved).exists() => restore_artifact(ctx, Some(Path::new(saved)), false)?,
        Some(_) => {}
        None => restore_artifact(ctx, None, false)?,
    }
    restore_dependencies(
        ctx,
        &Path::new(&run.report_dir).join("steps").join("rollback-install.log"),
    )?;
    clear_run(&ctx.dir)?;
    let line = match &run.start.tip {
        Some(start) => format!(
            "debaser: rolled back to {} at {}, as before the run",
            list.branch,
            short(Some(start))
        ),
        None => format!(
            "debaser: rolled back to {}; there was no build before the run",
            run.start.branch.clone().unwrap_or_else(|| short(Some(&run.start.head)))
        ),
    };
    Ok(Outcome::new(Exit::Ok, vec![line]))
}

/// Undoes a stopped run whose build directory is gone: only the refs move back,
/// and the next build recreates the directory (FR-012, spec edge case).
fn without_tree(ctx: &Context, mut run: RunState) -> Result<Outcome> {
    let list = ctx.list_of()?.clone();
    let home = ctx.home.clone();
    let tree = run.start.tree.clone().unwrap_or_default();
    // git refuses to move or delete a branch a registered worktree holds, even one whose directory is gone.
    // A locked registration is away on purpose (an unmounted volume) and is never dropped (FR-008).
    if worktree_at(&home, Path::new(&tree)).is_some_and(|w| w.locked) {
        return Err(Error::explained(
            format!(
                "the build directory {tree} is a locked worktree that is not there; bring it back, or unlock it: git worktree unlock {}",
                word(&tree)
            ),
            Vec::new(),
        ));
    }
    run.phase = Phase::Rollback;
    save(ctx, &mut run)?;
    ctx.task("undo", TaskState::Running, None);
    remove_worktree(&home, Path::new(&tree))?;
    match &run.start.tip {
        Some(start) => {
            must(&home, &["branch", "-f", &list.branch, start])?;
            ctx.task(
                "undo",
                TaskState::Done,
                Some(&format!("{} back at {}", list.branch, short(Some(start)))),
            );
        }
        None if branch_exists(&home, &list.branch) => {
            must(&home, &["branch", "-D", &list.branch])?;
            ctx.task("undo", TaskState::Done, Some(&format!("{} deleted", list.branch)));
        }
        None => {}
    }
    // The artifact saved at the run's start belonged to the directory that is gone.
    if let Some(saved) = &run.start.artifact {
        let _ = std::fs::remove_file(saved);
    }
    clear_run(&ctx.dir)?;
    let first = match &run.start.tip {
        Some(start) => format!(
            "debaser: rolled back to {} at {}, as before the run",
            list.branch,
            short(Some(start))
        ),
        None => format!(
            "debaser: rolled back; {} is deleted, there was no build before the run",
            list.branch
        ),
    };
    Ok(Outcome::new(
        Exit::Ok,
        vec![
            first,
            format!("  the build directory {tree} is gone; the next build creates it again"),
        ],
    ))
}

/// With no run, restores the backups in the build directory: `<branch>-prev`
/// and the installed artifact's `.prev` copy.
fn restore_previous(ctx: &mut Context) -> Result<Outcome> {
    let list = ctx.list_of()?.clone();
    taken_over::refuse_rollback(&ctx.home, &list.branch)?;
    load_recipe(ctx, None, false)?;
    // Where the artifact would be, before anything is checked or created.
    let planned = install_path(ctx, &tree_path(ctx, &ctx.snapshot()?.fresh())?.0)?;
    let prev = rev_parse(&ctx.home, &format!("refs/heads/{}-prev", list.branch));
    let prev_artifact = planned.map(|p| {
        let mut name = p.into_os_string();
        name.push(".prev");
        std::path::PathBuf::from(name)
    });
    let artifact_there = || prev_artifact.as_ref().is_some_and(|p| p.exists());
    if prev.is_none() && !artifact_there() {
        return Err(Error::explained(
            "nothing to roll back to: no stopped run and no earlier build",
            Vec::new(),
        ));
    }
    // The same refusals as a build, the clean check included (FR-007).
    ctx.repo = prepare(ctx)?;
    let ctx: &Context = ctx;
    let repo = ctx.repo.clone();
    if let Some(prev) = &prev {
        ctx.task("undo", TaskState::Running, None);
        must(&repo, &["checkout", "--quiet", "-B", &list.branch, prev])?;
        ctx.task(
            "undo",
            TaskState::Done,
            Some(&format!("{0} back at {0}-prev ({1})", list.branch, short(Some(prev)))),
        );
    }
    if let Some(saved) = prev_artifact.as_ref().filter(|p| p.exists()) {
        restore_artifact(ctx, Some(saved), true)?;
    }
    if prev.is_some() {
        let dir = new_report_dir(ctx, "rollback-")?;
        restore_dependencies(ctx, &Path::new(&dir).join("steps").join("install.log"))?;
        prune(&Paths::new(&ctx.dir).reports(), 10);
    }
    // With a publish target, the restored build is the one `debaser publish`
    // publishes (FR-018), once everything is restored: when it finished with a
    // publish target, so its record is there.
    let recorded = match (&list.publish, &prev) {
        (Some(_), Some(prev)) => set_built(&repo, prev),
        _ => false,
    };
    let publishable = recorded && prev.as_deref().is_some_and(|p| load_record(&ctx.dir, p).is_some());
    let also = match prev_artifact.as_ref().filter(|p| p.exists()) {
        Some(p) => format!(" and {}", relative(&repo, p)),
        None => String::new(),
    };
    let mut lines = vec![format!(
        "debaser: rolled back to {}-prev ({}){also}",
        list.branch,
        short(prev.as_deref())
    )];
    // The published branch is never touched (FR-018); `debaser publish` is
    // suggested only when it would take the restored build.
    if let (Some(target), Some(_)) = (list.publish.as_ref(), prev.as_deref()) {
        lines.push(if publishable {
            format!(
                "  the published branch {} still holds the build it had; run debaser publish to publish this one",
                target.display()
            )
        } else if recorded {
            format!(
                "  the published branch {} still holds the build it had; the restored build cannot be published with debaser publish (build again to publish)",
                target.display()
            )
        } else {
            format!(
                "  warning: the published branch {} still holds the build it had, and the restored build could not be recorded for debaser publish",
                target.display()
            )
        });
    }
    Ok(Outcome::new(Exit::Ok, lines))
}
