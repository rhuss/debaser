//! The rebase phase of `build`, the `rebase` command, and continuing and
//! ending a `rebase` run (port of `src/run/rebase-phase.ts`; FR-031 to
//! FR-035a).
//!
//! A `rebase` run keeps its targets, cursor and stop in `Phase::Rebase`. A
//! build's rebase phase runs before the run state is first saved, as in
//! 0.1.2, so a build never sits in `Phase::Rebase`.

use std::collections::BTreeSet;
use std::path::Path;

use crate::ask::{Answer, Question};
use crate::cli::outcome::Outcome;
use crate::core::clock::now_iso;
use crate::core::context::{Context, signal};
use crate::core::errors::{Error, Exit, Result};
use crate::core::patchlist::{RebaseMode, Source};
use crate::core::runstate::{
    Phase, PushOutcome, RebaseOutcome, RebaseResult, RebaseStop, RunState, Start, Stop, UpstreamTip, clear_run,
    load_run,
};
use crate::git::git::{current_branch, fetch_remote, head, must, require_version};
use crate::git::merge::unmerged_files;
use crate::harness::select::{Task, harness_for};
use crate::live::events::{BeginCommand, ItemState, RunEvent, Stage, StageState};
use crate::live::state::{rebase_item, rebase_summary};
use crate::proc::interrupt::on_interrupt;
use crate::rebase::push::{attention, lines, push, push_command};
use crate::rebase::rebase::{
    Driven, Env, abandon, clean_leftovers, rebase_target, result_of, resume_target, undo_interrupted,
};
use crate::rebase::select::{SelectEnv, SelectOpts, select};
use crate::recipes::load::load_recipe;
use crate::report::report::write_report;
use crate::run::common::{
    end_item, event, load_run_recipe, ms, new_report_dir, plural, save, short, stage, start_item, work,
};
use crate::run::end::end_run;
use crate::run::finish::record_timings;
use crate::run::live;
use crate::run::r#where::in_progress;
use crate::timings::{self, Command};

/// What rebasing needs from the run.
fn env_of<'a>(ctx: &'a Context, run: &RunState) -> Result<Env<'a>> {
    Ok(Env {
        ctx,
        repo: ctx.repo.clone(),
        work_dir: work(ctx),
        upstream: run.upstream.tip.clone(),
        report_dir: run.report_dir.clone(),
        harness: harness_for(ctx, Task::Rebase)?,
    })
}

fn rebase_event(ctx: &Context, branch: &str, state: ItemState, detail: Option<String>) {
    signal(
        ctx,
        RunEvent::Item {
            stage: Stage::Rebase,
            id: branch.to_string(),
            state,
            outcome: (state == ItemState::Failed).then(|| "stopped".to_string()),
            detail,
            ms: None,
        },
    )
}

/// `build`'s rebase phase (FR-031): rebases the own branches before the reset
/// and merges their new tips; a branch that can't be rebased keeps its old tip
/// and gets a handoff, and the run goes on (FR-035).
pub fn before_build(ctx: &Context, run: &mut RunState, mode: RebaseMode, in_worktree: bool) -> Result<()> {
    // A rebase never stops a build, and an interrupted one leaves each branch at a checked tip.
    clean_leftovers(&ctx.repo, &work(ctx));
    if mode == RebaseMode::Off {
        return Ok(());
    }
    let e = env_of(ctx, run)?;
    stage(ctx, Stage::Rebase, StageState::Start, None);
    let skip: BTreeSet<String> = run
        .plan
        .iter()
        .filter(|p| p.skip.is_some())
        .map(|p| p.display.clone())
        .collect();
    let remote = ctx.upstream_remote()?;
    let snap = ctx.snapshot()?.fresh();
    let chosen = select(
        &SelectEnv {
            repo: &ctx.repo,
            snap: &snap,
            config: ctx.list_of()?,
            env: &ctx.env,
            upstream: &run.upstream.tip,
            upstream_remote: &remote,
        },
        mode,
        &SelectOpts {
            skip,
            fetch: true,
            in_worktree,
        },
    )?;
    if let Some(note) = &chosen.note {
        event(&mut run.events, "rebase-note", None, None, Some(note.clone()));
    }
    run.rebased = Some(chosen.results.clone());
    for r in &chosen.results {
        signal(ctx, rebase_item(r, None));
    }
    for t in &chosen.targets {
        let key = format!("rebase:{}", t.branch);
        start_item(run, &key);
        rebase_event(ctx, &t.branch, ItemState::Start, None);
        // No run state exists yet: an interruption puts a branch rebased in its own
        // worktree back at its checked tip itself (FR-013), as rollback would.
        let target = t.clone();
        let out = ctx.output.clone();
        let forget = on_interrupt(Box::new(move || {
            if let Some(undone) = undo_interrupted(&target) {
                out.err(format!("debaser: {undone}\n").as_bytes());
            }
        }));
        let driven = rebase_target(&e, run, t, false);
        drop(forget);
        end_item(run, &key, 0);
        let r = match driven? {
            Driven::Done(r) => *r,
            Driven::Stopped { .. } => {
                return Err(Error::msg(format!(
                    "the rebase of {} stopped inside build, which never stops",
                    t.branch
                )));
            }
        };
        signal(ctx, rebase_item(&r, None));
        run.rebased.get_or_insert_with(Vec::new).push(r);
    }
    let rebased = run.rebased.clone().unwrap_or_default();
    stage(ctx, Stage::Rebase, StageState::Done, Some(&rebase_summary(&rebased)));
    // Build what the own branches now hold: rebased in this run, or in an earlier
    // one and not pushed yet; every patch naming the branch gets its new tip.
    let moved_tip = |branch: &str| {
        rebased
            .iter()
            .find(|m| {
                m.branch == branch && m.to.is_some() && (m.outcome == RebaseOutcome::Rebased || m.pending == Some(true))
            })
            .and_then(|m| m.to.clone())
    };
    for r in &rebased {
        if let (Some(p), Some(to)) = (run.plan.iter_mut().find(|p| p.display == r.patch), moved_tip(&r.branch)) {
            p.commit = Some(to);
            p.r#ref = format!("refs/heads/{}", r.branch);
        }
    }
    // A patch naming the same branch as another one gets its new tip too; a
    // pinned one keeps its commit (FR-053).
    for p in &mut run.plan {
        let name = match &p.source {
            Source::Branch { name } if p.pin.is_none() => Some(name.clone()),
            _ => None,
        };
        if let Some(to) = name.and_then(|n| moved_tip(&n)) {
            p.commit = Some(to);
        }
    }
    Ok(())
}

/// The lines a push offer adds to the summary, and whether a push was refused.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pushed {
    pub lines: Vec<String>,
    pub refused: bool,
}

/// Pushes the branches this run rebased when `--push` or a yes on the
/// terminal says so, otherwise prints how (FR-033).
pub fn offer_push(ctx: &Context, run: &mut RunState) -> Result<Pushed> {
    let due = |r: &RebaseResult| {
        (r.outcome == RebaseOutcome::Rebased || r.pending == Some(true)) && r.to.is_some() && r.push.is_none()
    };
    let moved: Vec<RebaseResult> = run.rebased.iter().flatten().filter(|r| due(r)).cloned().collect();
    if moved.is_empty() {
        return Ok(Pushed::default());
    }
    // Harness fixes on rebased branches are shown before any push (FR-031a).
    for r in &moved {
        if let Some(fixes) = r.fixes.as_ref().filter(|f| !f.is_empty()) {
            ctx.progress(&format!(
                "review {} before pushing: the harness fixed its checks in {} (git show {})",
                r.branch,
                fixes.iter().map(|c| short(Some(c))).collect::<Vec<_>>().join(", "),
                short(Some(&fixes[0]))
            ));
        }
    }
    let branches: Vec<String> = moved.iter().map(|r| r.branch.clone()).collect();
    let names = branches.join(", ");
    let yes = run.push || crate::run::common::ask(ctx, run, &Question::ForcePush { branches })? == Answer::Yes;
    if !yes {
        return Ok(Pushed {
            lines: moved.iter().map(|r| format!("  push: {}", push_command(r))).collect(),
            refused: false,
        });
    }
    start_item(run, "push");
    stage(ctx, Stage::Push, StageState::Start, None);
    ctx.progress(&format!("pushing {names} to origin"));
    let report_dir = run.report_dir.clone();
    let mut targets: Vec<&mut RebaseResult> = run.rebased.iter_mut().flatten().filter(|r| due(r)).collect();
    let pushed_lines = push(&ctx.repo, &report_dir, &mut targets)?;
    let pushed = targets.iter().filter(|r| r.push == Some(PushOutcome::Pushed)).count();
    let refused = targets.iter().any(|r| r.push == Some(PushOutcome::Refused));
    end_item(run, "push", 0);
    stage(
        ctx,
        Stage::Push,
        StageState::Done,
        Some(&format!("{} pushed", plural(pushed, "branch", Some("branches")))),
    );
    Ok(Pushed {
        lines: pushed_lines,
        refused,
    })
}

/// The rebase phase's targets, cursor and stop.
fn rebase_parts(
    run: &mut RunState,
) -> (
    &mut Vec<crate::core::runstate::RebaseTarget>,
    &mut usize,
    &mut Option<Box<RebaseStop>>,
) {
    if !matches!(run.phase, Phase::Rebase { .. }) {
        run.phase = Phase::Rebase {
            targets: Vec::new(),
            cursor: 0,
            stop: None,
        };
    }
    match &mut run.phase {
        Phase::Rebase { targets, cursor, stop } => (targets, cursor, stop),
        _ => unreachable!(),
    }
}

/// `debaser rebase` (FR-031 to FR-035a): rebases the own branches onto upstream
/// and nothing else; stops at a conflict the harness can't resolve.
pub fn rebase_command(ctx: &mut Context, mode: Option<RebaseMode>, push: bool, in_worktree: bool) -> Result<Outcome> {
    let repo = ctx.repo.clone();
    let list = ctx.list_of()?.clone();
    require_version(&repo)?;
    if let Some(busy) = load_run(&ctx.dir)? {
        return Err(in_progress(&busy));
    }
    let remote = ctx.upstream_remote()?;
    if !ctx.snapshot()?.has_remote(&remote) {
        return Err(Error::explained(
            format!("no {remote} remote to fetch upstream from"),
            Vec::new(),
        ));
    }
    let mut run = RunState::new(
        Command::Rebase,
        now_iso(),
        Start {
            tip: None,
            head: head(&repo)?,
            branch: current_branch(&repo),
            artifact: None,
            tree: None,
        },
        UpstreamTip {
            r#ref: format!("refs/remotes/{remote}/{}", list.upstream.branch),
            tip: String::new(),
        },
        Phase::Rebase {
            targets: Vec::new(),
            cursor: 0,
            stop: None,
        },
    );
    run.push = push;
    run.rebased = Some(Vec::new());
    timings::resume(&mut run.timing, ms());
    // The view's plan comes from the recipe as last known; the run resolves it again after the fetch.
    let _ = load_recipe(ctx, None, true);
    live::begin(ctx, &run, live::stages_for(ctx, &run, true))?;
    start_item(&mut run, "fetch");
    ctx.progress(&format!("fetching {remote} {}", list.upstream.branch));
    run.upstream.tip = fetch_remote(&repo, &remote, &list.upstream.branch)?;
    let tip = run.upstream.tip.clone();
    load_run_recipe(ctx, &mut run, &tip)?;
    run.report_dir = new_report_dir(ctx, "")?;
    let e = env_of(ctx, &run)?;
    clean_leftovers(&e.repo, &e.work_dir);
    let snap = ctx.snapshot()?.fresh();
    let chosen = select(
        &SelectEnv {
            repo: &repo,
            snap: &snap,
            config: &list,
            env: &ctx.env,
            upstream: &tip,
            upstream_remote: &remote,
        },
        mode.or(list.rebase).unwrap_or(RebaseMode::All),
        &SelectOpts {
            skip: BTreeSet::new(),
            fetch: true,
            in_worktree,
        },
    )?;
    end_item(&mut run, "fetch", 0);
    live::fetched(ctx, &mut run, None)?;
    if let Some(note) = &chosen.note {
        event(&mut run.events, "rebase-note", None, None, Some(note.clone()));
    }
    run.rebased = Some(chosen.results.clone());
    *rebase_parts(&mut run).0 = chosen.targets.clone();
    save(ctx, &mut run)?;
    stage(ctx, Stage::Rebase, StageState::Start, None);
    for r in &chosen.results {
        signal(ctx, rebase_item(r, None));
    }
    rebase_loop(ctx, run)
}

fn rebase_loop(ctx: &Context, mut run: RunState) -> Result<Outcome> {
    let e = env_of(ctx, &run)?;
    loop {
        let (targets, cursor, _) = rebase_parts(&mut run);
        let Some(t) = targets.get(*cursor).cloned() else {
            break;
        };
        start_item(&mut run, &format!("rebase:{}", t.branch));
        rebase_event(ctx, &t.branch, ItemState::Start, None);
        match rebase_target(&e, &mut run, &t, true)? {
            Driven::Stopped { stop, exhausted } => return rebase_stopped(ctx, run, *stop, exhausted),
            Driven::Done(r) => record_rebase(ctx, &mut run, *r)?,
        }
    }
    let rebased = run.rebased.clone().unwrap_or_default();
    stage(ctx, Stage::Rebase, StageState::Done, Some(&rebase_summary(&rebased)));
    let pushed = offer_push(ctx, &mut run)?;
    let code = if pushed.refused { Exit::Usage } else { Exit::Ok };
    let reason = if pushed.refused {
        vec!["a push of a rebased branch was refused".to_string()]
    } else {
        Vec::new()
    };
    let handoffs = write_report(ctx, &mut run, code, &reason, None)?;
    clear_run(&ctx.dir)?;
    record_timings(ctx, &mut run);
    let rebased = run.rebased.clone().unwrap_or_default();
    let shown = lines(&rebased, false);
    let notes: Vec<String> = run
        .events
        .iter()
        .filter(|e| e.kind == "rebase-note")
        .map(|e| format!("  note: {}", e.detail.as_deref().unwrap_or("undefined")))
        .collect();
    let mut out = vec![format!(
        "debaser: rebased own branches onto upstream {}",
        short(Some(&run.upstream.tip))
    )];
    if shown.is_empty() {
        out.push("  nothing to rebase".into());
    } else {
        out.extend(shown.iter().map(|l| format!("  {l}")));
    }
    out.extend(notes.iter().cloned());
    out.extend(pushed.lines.iter().cloned());
    out.extend(handoffs.iter().map(|p| format!("  handoff: {p}")));
    out.push(format!(
        "  report: {}",
        Path::new(&run.report_dir).join("report.md").display()
    ));
    let mut brief = attention(&rebased);
    brief.extend(notes);
    brief.extend(pushed.lines.iter().filter(|l| l.starts_with("  push: ")).cloned());
    let outcome = Outcome {
        brief: Some(brief),
        handoffs: Some(handoffs.len() as u32),
        ..Outcome::new(code, out)
    };
    Ok(end_run(ctx, &mut run, outcome))
}

fn record_rebase(ctx: &Context, run: &mut RunState, result: RebaseResult) -> Result<()> {
    // A branch the run stopped at counts the active time on both sides of the stop.
    end_item(run, &format!("rebase:{}", result.branch), 0);
    let item = rebase_item(&result, None);
    run.rebased.get_or_insert_with(Vec::new).push(result);
    let (_, cursor, stop) = rebase_parts(run);
    *cursor += 1;
    *stop = None;
    run.stop = None;
    save(ctx, run)?;
    signal(ctx, item);
    Ok(())
}

fn rebase_stopped(ctx: &Context, mut run: RunState, stop: RebaseStop, exhausted: bool) -> Result<Outcome> {
    let code = if exhausted { Exit::Harness } else { Exit::Conflict };
    let at = must(
        Path::new(&stop.worktree),
        &["log", "-1", "--format=%h %s", &stop.commit],
    )?;
    let what = format!(
        "{} in {} at {at}",
        if exhausted {
            "the harness could not resolve the rebase conflict"
        } else {
            "rebase conflict"
        },
        stop.target.branch
    );
    let mut lines = vec![format!("debaser stopped: {what}")];
    if let Some(problem) = &stop.problem {
        lines.push(format!("  problem: {problem}"));
    }
    lines.push(format!(
        "  files: {}",
        if stop.files.is_empty() {
            "none unmerged".to_string()
        } else {
            stop.files.join(", ")
        }
    ));
    lines.push(format!("  worktree: {}", stop.worktree));
    let branch = stop.target.branch.clone();
    *rebase_parts(&mut run).2 = Some(Box::new(stop));
    run.stop = Some(Stop {
        code: code.code(),
        snapshot: Default::default(),
    });
    save(ctx, &mut run)?;
    rebase_event(ctx, &branch, ItemState::Failed, Some(what.clone()));
    write_report(ctx, &mut run, code, std::slice::from_ref(&what), None)?;
    lines.push(format!(
        "  report: {}",
        Path::new(&run.report_dir).join("report.md").display()
    ));
    lines.push("  resolve the conflicts in the worktree and `git add` the files, then: debaser continue".into());
    lines.push("  skip this branch: debaser continue --skip-branch".into());
    lines.push("  end the rebase run: debaser rollback".into());
    Ok(end_run(ctx, &mut run, Outcome::new(code, lines)))
}

/// Continues a stopped rebase run; `skip` gives up the branch it stopped at.
pub fn resume_rebase(ctx: &mut Context, mut run: RunState, skip: bool) -> Result<Outcome> {
    let tip = run.upstream.tip.clone();
    load_recipe(ctx, Some(&tip), false)?;
    live::replay(
        ctx,
        &run,
        if skip {
            BeginCommand::Rebase
        } else {
            BeginCommand::Continue
        },
    )?;
    let ctx: &Context = ctx;
    let stop = rebase_parts(&mut run).2.clone();
    if skip && let Some(stop) = &stop {
        env_of(ctx, &run)?;
        abandon(&ctx.repo, stop);
        let skipped = result_of(
            &stop.target,
            RebaseOutcome::Skipped,
            Some("skipped with --skip-branch".into()),
        );
        record_rebase(ctx, &mut run, skipped)?;
        return rebase_loop(ctx, run);
    }
    if let Some(stop) = stop {
        let tree = Path::new(&stop.worktree);
        let branch = &stop.target.branch;
        if !tree.exists() {
            rebase_event(
                ctx,
                branch,
                ItemState::Failed,
                Some(format!("the worktree {} is gone", stop.worktree)),
            );
            let lines = vec![
                format!("debaser: the worktree {} for {branch} is gone", stop.worktree),
                "  skip the branch: debaser continue --skip-branch, or end the run: debaser rollback".into(),
            ];
            return Ok(end_run(ctx, &mut run, Outcome::new(Exit::Conflict, lines)));
        }
        let left = unmerged_files(tree);
        if !left.is_empty() {
            rebase_event(
                ctx,
                branch,
                ItemState::Failed,
                Some(format!("unmerged files: {}", left.join(", "))),
            );
            let lines = vec![
                format!("debaser: {branch} still has unmerged files: {}", left.join(", ")),
                format!("  resolve them in {} and `git add` them, then continue", stop.worktree),
            ];
            return Ok(end_run(ctx, &mut run, Outcome::new(Exit::Conflict, lines)));
        }
        let e = env_of(ctx, &run)?;
        match resume_target(&e, &mut run, &stop)? {
            Driven::Stopped { stop, exhausted } => return rebase_stopped(ctx, run, *stop, exhausted),
            Driven::Done(r) => record_rebase(ctx, &mut run, *r)?,
        }
    } else {
        // Interrupted before it recorded a result, the branch at the cursor may have
        // moved in its own worktree without passing its checks: put it back first.
        let (targets, cursor, _) = rebase_parts(&mut run);
        if let Some(undone) = targets.get(*cursor).and_then(undo_interrupted) {
            ctx.progress(&undone);
        }
    }
    rebase_loop(ctx, run)
}

/// Ends a rebase run (FR-035): branches rebased before the stop keep their new
/// tips and backups; the branch it stopped at goes back.
pub fn rollback_rebase(ctx: &Context, mut run: RunState) -> Result<Outcome> {
    use crate::core::context::TaskState;
    // Interrupted before it recorded a result, the branch at the cursor may have
    // moved in its own worktree without passing its checks.
    ctx.task("undo", TaskState::Running, None);
    let (targets, cursor, stop) = rebase_parts(&mut run);
    let stop = stop.clone();
    let undone = match &stop {
        Some(_) => None,
        None => targets.get(*cursor).and_then(undo_interrupted),
    };
    if let Some(stop) = &stop {
        abandon(&ctx.repo, stop);
    }
    clean_leftovers(&ctx.repo, &work(ctx));
    let done = match &stop {
        Some(s) => format!("{}'s rebase abandoned", s.target.branch),
        None => "rebase run ended".into(),
    };
    ctx.task("undo", TaskState::Done, Some(&done));
    clear_run(&ctx.dir)?;
    // A stopped run offers no push; the branches it moved still need one.
    let rebased = run.rebased.clone().unwrap_or_default();
    let mut out = vec![
        "debaser: ended the rebase run; branches rebased before the stop keep their new tips and backups".to_string(),
    ];
    if let Some(undone) = undone {
        out.push(format!("  {undone}"));
    }
    out.extend(lines(&rebased, false).iter().map(|l| format!("  {l}")));
    out.extend(
        rebased
            .iter()
            .filter(|r| {
                (r.outcome == RebaseOutcome::Rebased || r.pending == Some(true)) && r.to.is_some() && r.push.is_none()
            })
            .map(|r| format!("  push: {}", push_command(r))),
    );
    Ok(Outcome::new(Exit::Ok, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::runstate::RebaseTarget;

    fn result(outcome: RebaseOutcome) -> RebaseResult {
        let t = RebaseTarget {
            patch: "mine".into(),
            branch: "mine".into(),
            from: "a".repeat(40),
            lease: String::new(),
            local: None,
            conflicts: false,
            worktree: None,
            pending: None,
        };
        result_of(&t, outcome, None)
    }

    #[test]
    fn the_rebase_summary_counts_each_outcome() {
        assert_eq!(rebase_summary(&[]), "nothing to rebase");
        let all = [
            result(RebaseOutcome::Rebased),
            result(RebaseOutcome::Rebased),
            result(RebaseOutcome::Skipped),
            result(RebaseOutcome::Failed),
            result(RebaseOutcome::Failed),
        ];
        assert_eq!(rebase_summary(&all), "2 rebased · 1 left alone · 2 kept as they were");
        assert_eq!(rebase_summary(&all[3..4]), "1 kept as it was");
    }
}
