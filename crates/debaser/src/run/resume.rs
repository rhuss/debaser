//! `continue` (port of `src/run/resume.ts`; FR-015): resuming a stopped run in
//! the phase it stopped in, once the user resolved the conflict or fixed the
//! step, with the user's fix committed and recorded.

use std::collections::BTreeSet;

use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::core::runstate::{Fix, FixBy, Phase, RunState, load_run};
use crate::core::tree::run_tree;
use crate::git::git::{current_branch, git, head, is_ancestor, must, rev_parse};
use crate::git::merge::{commit_merge, merge_in_progress, unmerged_files};
use crate::git::snapshot::changed_since;
use crate::harness::select::{Task, harness_for};
use crate::live::events::{BeginCommand, ItemState};
use crate::recipes::load::load_recipe;
use crate::run::build::proceed;
use crate::run::common::{event, excluded, merge_message, ms, save, short};
use crate::run::end::end_run;
use crate::run::harness_merge::{Resolution, resolve_conflict};
use crate::run::harness_resume::resume_harness_call;
use crate::run::leftover::Leftovers;
use crate::run::live;
use crate::run::mergeloop::{advance, merge_item, resolved};
use crate::run::preflight::publish_preflight;
use crate::run::rebase_phase::resume_rebase;
use crate::run::rollback::rollback;
use crate::run::stop_view::{ByHand, Command as StopCommand, Detail, StopView};
use crate::run::verifyloop::attempts;
use crate::timings::{self, Command};

/// The step 0.1.2's `run.step` names: the step running or failed in the verify
/// phase, and in the acceptance phase the last step the verify phase ran (the
/// recipe's last), which 0.1.2 kept there.
fn run_step(ctx: &Context, run: &RunState) -> Result<Option<String>> {
    Ok(match &run.phase {
        Phase::Verify { step, .. } => step.clone(),
        Phase::Accept { .. } => ctx.recipe_of()?.steps.last().map(|s| s.name.clone()),
        _ => None,
    })
}

/// Resumes a stopped run once the user resolved the conflict or fixed the step (FR-015).
pub fn resume(ctx: &mut Context, skip_branch: bool) -> Result<Outcome> {
    let list = ctx.list_of()?.clone();
    let Some(mut run) = load_run(&ctx.dir)? else {
        return Err(Error::explained("there is no stopped run to continue", Vec::new()));
    };
    let rebase_stopped = matches!(&run.phase, Phase::Rebase { stop: Some(_), .. });
    if skip_branch && (run.command != Command::Rebase || !rebase_stopped) {
        return Err(Error::explained(
            "--skip-branch only goes with a rebase run stopped at a branch",
            Vec::new(),
        ));
    }
    if run.phase == Phase::Rollback {
        return rollback(ctx);
    }
    publish_preflight(ctx)?;
    // The time the run sat stopped isn't its time: counting starts again here.
    timings::resume(&mut run.timing, ms());
    if run.command == Command::Rebase {
        return resume_rebase(ctx, run, skip_branch);
    }
    // The run goes on in its build directory, wherever continue is started (FR-012).
    let Some(at) = run_tree(ctx, &run)? else {
        return Err(Error::explained(
            format!(
                "the build directory {} is gone; undo the run with `debaser rollback`",
                run.start.tree.as_deref().unwrap_or("undefined")
            ),
            Vec::new(),
        ));
    };
    ctx.repo = at;
    let tip = run.upstream.tip.clone();
    load_recipe(ctx, Some(&tip), false)?;
    live::replay(ctx, &run, BeginCommand::Continue)?;
    let ctx: &Context = ctx;
    let repo = ctx.repo.clone();
    // Merging or committing onto any other branch would change a branch the run doesn't own.
    if current_branch(&repo).as_deref() != Some(list.branch.as_str()) || !is_ancestor(&repo, &tip, "HEAD") {
        return Err(Error::explained(
            format!(
                "{} is not checked out at this run's upstream {}; check it out to continue, or undo the run with `debaser rollback`",
                list.branch,
                short(Some(&tip))
            ),
            Vec::new(),
        ));
    }
    if let Some(call) = run.harness.current.clone() {
        if let Some(outcome) = resume_harness_call(ctx, &mut run, &call)? {
            return Ok(outcome);
        }
    } else if let Phase::Merge { cursor } = run.phase {
        let at = run.plan.get(cursor).cloned();
        if let Some(p) = at.as_ref().filter(|_| merge_in_progress(&repo)) {
            let left = unmerged_files(&repo);
            // A run stopped because the conflict harness kept failing asks it again (US3-5).
            if !left.is_empty()
                && run.stop.as_ref().is_some_and(|s| s.code == Exit::Harness.code())
                && harness_for(ctx, Task::Conflict)?.is_some()
            {
                run.stop = None;
                match resolve_conflict(ctx, &mut run, cursor, &left)? {
                    Resolution::Stopped(outcome) => return Ok(*outcome),
                    Resolution::Resolved => {
                        save(ctx, &mut run)?;
                        return proceed(ctx, run);
                    }
                    Resolution::NoHarness => {}
                }
            }
            if !left.is_empty() {
                merge_item(
                    ctx,
                    &p.display,
                    ItemState::Failed,
                    Some("stopped"),
                    Some(format!("unmerged files: {}", left.join(", "))),
                );
                let view = StopView {
                    by_hand: Some(ByHand::new(
                        "Resolve them in the build directory, git add the files, then:",
                        vec![StopCommand::resume(None)],
                    )),
                    details: vec![
                        Detail::new("Conflicts", format!("{}: {}", p.display, left.join(", "))),
                        Detail::new("Build dir", repo.display().to_string()),
                    ],
                    ..StopView::new(format!("{} still has unmerged files", p.display))
                };
                return Ok(end_run(ctx, &mut run, Outcome::stopped(Exit::Conflict, view)));
            }
            commit_merge(&repo, &merge_message(&p.display, &p.description))?;
            resolved(&mut run, &p.display, crate::core::runstate::ConflictBy::User);
            advance(ctx, &mut run, cursor, "user-resolved")?;
        } else if let Some(p) = at.filter(|p| rev_parse(&repo, "HEAD^2") == p.commit) {
            resolved(&mut run, &p.display, crate::core::runstate::ConflictBy::User);
            advance(ctx, &mut run, cursor, "user-resolved")?;
        }
    } else if matches!(run.phase, Phase::Verify { .. } | Phase::Accept { .. })
        && (run_step(ctx, &run)?.is_some() || run.stop_failure.is_some())
    {
        commit_user_fix(ctx, &mut run)?;
    }
    // An acceptance check whose harness ran out of attempts gets a fresh set on
    // continue, as conflicts and steps do (US3-5).
    let stopped_check = run.stop_failure.as_ref().and_then(|f| f.acceptance.clone());
    if run.stop.as_ref().is_some_and(|s| s.code == Exit::Harness.code())
        && let Some(check) = stopped_check
    {
        run.accept_attempts.remove(&check);
    }
    // A fix may break a step that passed before it: verify from the first step again.
    if matches!(run.phase, Phase::Verify { .. } | Phase::Accept { .. }) {
        run.phase = Phase::Verify {
            step: None,
            attempts: attempts(&run),
        };
    }
    run.stop = None;
    save(ctx, &mut run)?;
    proceed(ctx, run)
}

/// Commits what the user changed since the stop as their fix; without a stop
/// (an interrupted run), only tracked changes count.
fn commit_user_fix(ctx: &Context, run: &mut RunState) -> Result<()> {
    let repo = &ctx.repo;
    let current = run_step(ctx, run)?;
    let known = run
        .stop_failure
        .clone()
        .filter(|f| f.acceptance.is_some() || Some(&f.step) == current.as_ref());
    let step = known.as_ref().map(|k| k.step.clone()).or(current).unwrap_or_default();
    let leftovers = Leftovers::of(ctx);
    let candidates: Vec<String> = match &run.stop {
        Some(stop) => changed_since(repo, &stop.snapshot, &excluded(ctx)),
        None => must(repo, &["diff", "--name-only", "HEAD"])?
            .split('\n')
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect(),
    };
    let changed: Vec<String> = candidates
        .into_iter()
        .filter(|p| !leftovers.matches(p))
        .filter(|p| repo.join(p).exists() || git(repo, &["cat-file", "-e", &format!("HEAD:{p}")]).success())
        .collect();
    // A fix the user committed before `continue` leaves the tree clean: the
    // commits since the stop are theirs too, and answer what it stopped on.
    let committed: Vec<String> = match &known {
        Some(k) if run.stop.is_some() && rev_parse(repo, "HEAD").as_deref() != Some(k.head.as_str()) => {
            must(repo, &["diff", "--name-only", &k.head, "HEAD"])?
                .split('\n')
                .filter(|l| !l.is_empty() && !leftovers.matches(l))
                .map(String::from)
                .collect()
        }
        _ => Vec::new(),
    };
    if !changed.is_empty() {
        let mut args = vec!["add", "-A", "--"];
        args.extend(changed.iter().map(String::as_str));
        must(repo, &args)?;
        let message = match known.as_ref().and_then(|k| k.acceptance.as_ref()) {
            Some(patch) => format!("debaser: fix acceptance {patch} (user)"),
            None => format!("debaser: fix {step} (user)"),
        };
        must(repo, &["commit", "--no-verify", "-q", "-m", &message])?;
    }
    let mut seen = BTreeSet::new();
    let files: Vec<String> = changed
        .into_iter()
        .chain(committed)
        .filter(|f| seen.insert(f.clone()))
        .collect();
    if !files.is_empty() {
        run.fixes.push(Fix {
            step: step.clone(),
            commit: head(repo)?,
            by: FixBy::User,
            files,
            log: known.as_ref().map(|k| k.log.clone()),
            acceptance: known.as_ref().and_then(|k| k.acceptance.clone()),
            attribution: known.as_ref().map(|k| k.attribution.clone()),
            unattributed: known.as_ref().and_then(|k| k.unattributed),
        });
        event(&mut run.events, "user-fix", None, Some(&step), None);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::verifyloop::tests::merged;
    use crate::run::verifyloop::verify_loop;

    /// A step that fails while `b.txt` (the `adds-b` patch's file) exists.
    const NO_B: &str = "test ! -e b.txt || { echo 'b.txt must not exist'; exit 1; }";

    #[test]
    fn a_fix_the_user_committed_before_continue_is_theirs_without_a_new_commit() {
        let mut w = merged("resume-committed", None, &[("test", NO_B)]);
        assert_eq!(verify_loop(&w.ctx, &mut w.run).unwrap().unwrap().code, Exit::Step);
        let failure = w.run.stop_failure.clone().unwrap();
        w.repo.run(&["rm", "-q", "b.txt"]);
        w.repo.run(&["commit", "-q", "-m", "drop b"]);
        let committed = w.repo.run(&["rev-parse", "HEAD"]);
        commit_user_fix(&w.ctx, &mut w.run).unwrap();
        assert_eq!(w.repo.run(&["rev-parse", "HEAD"]), committed);
        assert_eq!(
            w.run.fixes.last(),
            Some(&Fix {
                step: "test".into(),
                commit: committed,
                by: FixBy::User,
                files: vec!["b.txt".into()],
                log: Some(failure.log.clone()),
                acceptance: None,
                attribution: Some(failure.attribution.clone()),
                unattributed: failure.unattributed,
            })
        );
        assert_eq!(w.run.events.last().map(|e| e.kind.as_str()), Some("user-fix"));
    }

    #[test]
    fn a_users_fix_keeps_why_the_stop_was_not_attributed() {
        let odd = "case $PWD in */isolated-*) ;; *) exit 1;; esac";
        let mut w = merged("resume-unattributed", None, &[("test", odd)]);
        assert_eq!(verify_loop(&w.ctx, &mut w.run).unwrap().unwrap().code, Exit::Step);
        w.repo.write("b.txt", "fixed\n");
        commit_user_fix(&w.ctx, &mut w.run).unwrap();
        let fix = w.run.fixes.last().unwrap();
        assert_eq!(fix.attribution, Some(Vec::new()));
        assert_eq!(
            fix.unattributed,
            Some(crate::core::runstate::Unattributed::NotReproduced)
        );
    }

    #[test]
    fn an_interrupted_acceptance_phase_commits_tracked_changes_as_a_fix_of_the_last_step() {
        let mut w = merged("resume-accept", None, &[("build", "true"), ("test", "true")]);
        w.run.phase = Phase::Accept { cursor: 0 };
        w.run.stop = None;
        w.run.stop_failure = None;
        w.repo.write("b.txt", "fixed\n");
        w.repo.write("new.txt", "not tracked\n");
        let before = w.repo.run(&["rev-parse", "HEAD"]);
        commit_user_fix(&w.ctx, &mut w.run).unwrap();
        assert_eq!(w.repo.run(&["log", "-1", "--format=%s"]), "debaser: fix test (user)");
        assert_eq!(w.repo.run(&["rev-parse", "HEAD^"]), before);
        assert_eq!(w.repo.run(&["show", "--name-only", "--format=", "HEAD"]), "b.txt");
        assert_eq!(w.repo.run(&["ls-files", "--others", "--exclude-standard"]), "new.txt");
        let fix = w.run.fixes.last().unwrap();
        assert_eq!((fix.step.as_str(), fix.by), ("test", FixBy::User));
        assert_eq!(fix.files, vec!["b.txt".to_string()]);
        assert_eq!((fix.log.as_ref(), fix.attribution.as_ref()), (None, None));
    }
}
