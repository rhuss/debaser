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
    HarnessTask, Phase, PushOutcome, RebaseOutcome, RebaseResult, RebaseStop, Replaced, RunState, Start, Stop,
    UpstreamTip, clear_run, load_run,
};
use crate::git::git::{current_branch, fetch_remote, head, must, require_version};
use crate::git::merge::unmerged_files;
use crate::harness::invoke::call_files;
use crate::harness::select::{Task, configured, harness_for};
use crate::harness::verify::HARNESS_DOWN;
use crate::live::events::{BeginCommand, ItemState, RunEvent, Stage, StageState};
use crate::live::state::{rebase_item, rebase_summary};
use crate::proc::interrupt::on_interrupt;
use crate::publish::target::published_own_branch;
use crate::rebase::origin_copy::{move_line, take_planned, take_selected, unmoved_note};
use crate::rebase::own_block::{self, RunKind};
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
use crate::run::harness_common::{Broken, failed_tries, harness_cause, last_call};
use crate::run::live;
use crate::run::preflight::publish_preflight;
use crate::run::stop::rerun;
use crate::run::stop_view::{ByHand, Command as StopCommand, Detail, StopView};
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
        // Every patch was fetched: older copies move now, before the reset (FR-006).
        return take_planned(ctx, run);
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
    let mut chosen = select(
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
    // Older copies move to origin's copy before anything is rebased (spec 008).
    take_selected(ctx, &mut chosen);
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
    plan_own_branches(run, &rebased);
    Ok(())
}

/// What the merge phase takes for an own branch after the rebase phase.
enum Choice {
    /// The branch's new tip: rebased in this run, or in an earlier one and not
    /// pushed yet, or moved to origin's copy (and with which move).
    Moved(String, Option<Replaced>),
    /// Origin's commit, for an older copy left where it is (spec 008, FR-003).
    Origin(String),
    /// The local commit of a real divergence.
    Local(String),
}

/// Sets every patch naming an own branch to what the branch now holds
/// (research R9): its new tip, or origin's commit for an older copy that was
/// not moved; a pinned patch keeps its commit (FR-053). A patch the fetch found
/// to be an older copy keeps origin's commit unless the rebase phase found a
/// divergence since, and gets a note when the rebase phase did not look at it.
fn plan_own_branches(run: &mut RunState, rebased: &[RebaseResult]) {
    let choice = |branch: &str| -> Option<Choice> {
        let of = |m: &&RebaseResult| m.branch == branch;
        if let Some(m) = rebased
            .iter()
            .filter(of)
            .find(|m| m.to.is_some() && (m.outcome == RebaseOutcome::Rebased || m.pending == Some(true)))
        {
            return Some(Choice::Moved(m.to.clone().unwrap_or_default(), m.replaced.clone()));
        }
        if let Some(m) = rebased.iter().filter(of).find(|m| m.replaced.is_some()) {
            return Some(Choice::Moved(m.from.clone(), m.replaced.clone()));
        }
        if let Some(m) = rebased.iter().filter(of).find(|m| m.stale == Some(true)) {
            return Some(Choice::Origin(m.from.clone()));
        }
        rebased
            .iter()
            .filter(of)
            .find(|m| m.diverged == Some(true))
            .map(|m| Choice::Local(m.from.clone()))
    };
    let mut notes: Vec<(String, String)> = Vec::new();
    for p in &mut run.plan {
        if p.pin.is_some() {
            continue;
        }
        // A patch with a result of its own (an own PR among them), or a branch patch by its name.
        let by_result = rebased.iter().find(|r| r.patch == p.display).map(|r| r.branch.clone());
        let by_name = match &p.source {
            Source::Branch { name } => Some(name.clone()),
            _ => None,
        };
        let Some(branch) = by_result.clone().or(by_name) else {
            continue;
        };
        let heads = format!("refs/heads/{branch}");
        match choice(&branch) {
            Some(Choice::Moved(to, replaced)) => {
                p.commit = Some(to);
                if by_result.is_some() || replaced.is_some() {
                    p.r#ref = heads;
                }
                p.replaced = replaced;
            }
            Some(Choice::Origin(origin)) => p.commit = Some(origin),
            // Origin moved on since the fetch took its copy: the local branch is merged, as for any divergence.
            Some(Choice::Local(local)) if p.older.is_some() => {
                p.commit = Some(local);
                p.r#ref = heads;
            }
            // Every other patch of a diverged branch keeps the fetch's choice (a PR its head).
            Some(Choice::Local(_)) => {}
            None if p.older.is_some() => notes.push((p.display.clone(), branch)),
            None => {}
        }
    }
    for (patch, branch) in notes {
        event(&mut run.events, "note", Some(&patch), None, Some(unmoved_note(&branch)));
    }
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
    let list = ctx.list_of()?;
    let published = published_own_branch(&ctx.repo, list);
    let pushed_lines = push(&ctx.repo, &report_dir, &mut targets, published)?;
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
    publish_preflight(ctx)?;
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
    let mut chosen = select(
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
    // The moves belong to the rebase stage, and happen before the run is first
    // saved, so `continue` never moves a branch again (FR-006).
    stage(ctx, Stage::Rebase, StageState::Start, None);
    take_selected(ctx, &mut chosen);
    if let Some(note) = &chosen.note {
        event(&mut run.events, "rebase-note", None, None, Some(note.clone()));
    }
    run.rebased = Some(chosen.results.clone());
    *rebase_parts(&mut run).0 = chosen.targets.clone();
    save(ctx, &mut run)?;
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
    let block = own_block::run_lines(ctx, &run, RunKind::Rebase);
    let (out, brief) = rebase_run_lines(&run, &pushed, &handoffs, &block);
    let outcome = Outcome {
        brief: Some(brief),
        handoffs: Some(handoffs.len() as u32),
        ..Outcome::new(code, out)
    };
    Ok(end_run(ctx, &mut run, outcome))
}

/// The summary of a finished rebase run and the card's brief: what happened
/// to each own branch, the notes and pushes, then the own-branch `block`
/// (spec 011, FR-013) right before the report path; the brief ends in the
/// same block.
fn rebase_run_lines(
    run: &RunState,
    pushed: &Pushed,
    handoffs: &[String],
    block: &[String],
) -> (Vec<String>, Vec<String>) {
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
    out.extend(block.iter().cloned());
    out.push(format!(
        "  report: {}",
        Path::new(&run.report_dir).join("report.md").display()
    ));
    let mut brief = attention(&rebased);
    brief.extend(notes);
    brief.extend(pushed.lines.iter().filter(|l| l.starts_with("  push: ")).cloned());
    brief.extend(block.iter().cloned());
    (out, brief)
}

/// What ending a rebase run prints: each own branch's line, the moves of
/// targets it did not reach, the pushes still due, then the own-branch
/// `block` with the moves' undo commands (spec 011, FR-013a).
fn ended_lines(
    rebased: &[RebaseResult],
    undone: Option<String>,
    unfinished: Vec<String>,
    block: &[String],
) -> Vec<String> {
    let mut out = vec![
        "debaser: ended the rebase run; branches rebased before the stop keep their new tips and backups".to_string(),
    ];
    if let Some(undone) = undone {
        out.push(format!("  {undone}"));
    }
    out.extend(lines(rebased, false).iter().map(|l| format!("  {l}")));
    out.extend(unfinished);
    out.extend(
        rebased
            .iter()
            .filter(|r| {
                (r.outcome == RebaseOutcome::Rebased || r.pending == Some(true)) && r.to.is_some() && r.push.is_none()
            })
            .map(|r| format!("  push: {}", push_command(r))),
    );
    out.extend(block.iter().cloned());
    out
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
    let mut view = StopView {
        undo: Some(END_REBASE.into()),
        details: vec![
            Detail::new(
                "Conflicts",
                if stop.files.is_empty() {
                    "none unmerged".to_string()
                } else {
                    stop.files.join(", ")
                },
            ),
            Detail::new("Worktree", stop.worktree.clone()),
        ],
        ..StopView::new(what.clone())
    };
    view.by_hand = Some(ByHand::new(
        "Resolve the conflicts in the worktree, git add the files, then:",
        vec![StopCommand::resume(None)],
    ));
    view.alternatives.push(skip_branch());
    rebase_cause(ctx, &run, &stop, exhausted, &mut view);
    let branch = stop.target.branch.clone();
    *rebase_parts(&mut run).2 = Some(Box::new(stop));
    run.stop = Some(Stop {
        code: code.code(),
        snapshot: Default::default(),
    });
    save(ctx, &mut run)?;
    rebase_event(ctx, &branch, ItemState::Failed, Some(what.clone()));
    let handoffs = write_report(ctx, &mut run, code, std::slice::from_ref(&what), None)?;
    view.details.push(Detail::new(
        "Report",
        Path::new(&run.report_dir).join("report.md").display().to_string(),
    ));
    if let Some(folder) = handoffs.first().and_then(|h| Path::new(h).parent()) {
        view.details.push(Detail {
            count: Some(handoffs.len()),
            ..Detail::new("Handoffs", format!("{}/", folder.display()))
        });
    }
    view.sort_details();
    Ok(end_run(ctx, &mut run, Outcome::stopped(code, view)))
}

const END_REBASE: &str = "End the rebase run: debaser rollback";

/// Giving up the branch a rebase run stopped at.
fn skip_branch() -> ByHand {
    ByHand::new(
        "Or skip this branch:",
        vec![StopCommand::new("debaser continue --skip-branch")],
    )
}

/// Why a rebase stopped (spec 007): what the rebase reported, or what went
/// wrong with the harness.
fn rebase_cause(ctx: &Context, run: &RunState, stop: &RebaseStop, exhausted: bool, view: &mut StopView) {
    let branch = &stop.target.branch;
    let harness = configured(ctx.list.as_ref().and_then(|l| l.harness.as_ref()), Task::Rebase);
    // The harness's own reason, as its try recorded it.
    let down = stop.problem.as_deref().and_then(|p| p.strip_prefix(HARNESS_DOWN));
    if let Some(problem) = stop.problem.as_deref().filter(|_| down.is_none()) {
        // Git's own words, on one line.
        let words: Vec<&str> = problem.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect();
        view.cause = Some(format!("problem: {}", words.join(" ")));
        return;
    }
    let (Some(h), true) = (harness, exhausted) else {
        return;
    };
    let tries = failed_tries(run, HarnessTask::RebaseConflict, branch);
    // The last call at this branch: its log holds the harness's whole output.
    let files =
        last_call(run, HarnessTask::RebaseConflict, branch).map(|u| call_files(&run.report_dir, u.call, u.kind));
    let broken = down.map(|reason| Broken {
        reason: reason.to_string(),
        log: files.as_ref().map(|f| f.log.display().to_string()).unwrap_or_default(),
    });
    let by_hand = files.map(|f| rerun(ctx, Path::new(&stop.worktree), &h, &f.prompt));
    harness_cause(ctx, view, &h, &tries, broken.as_ref(), by_hand.as_deref());
    // `continue` doesn't ask the harness again at a rebase conflict: it needs the
    // files resolved. Fixing the harness is for the next run.
    if view.fix.pop_if(|c| c.run == "debaser continue").is_some() && !view.fix.is_empty() {
        view.alternatives.push(ByHand::new(
            "Fix the harness for the next run:",
            std::mem::take(&mut view.fix),
        ));
    }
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
            let view = StopView {
                by_hand: Some(ByHand::new(
                    "Resolve them in the worktree, git add the files, then:",
                    vec![StopCommand::resume(None)],
                )),
                alternatives: vec![skip_branch()],
                undo: Some(END_REBASE.into()),
                details: vec![
                    Detail::new("Conflicts", left.join(", ")),
                    Detail::new("Worktree", stop.worktree.clone()),
                ],
                ..StopView::new(format!("{branch} still has unmerged files"))
            };
            return Ok(end_run(ctx, &mut run, Outcome::stopped(Exit::Conflict, view)));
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
    // Branches moved to origin's copy whose rebase never finished: no other
    // output names their move (spec 008, research R7); their undo is in the block.
    let unfinished: Vec<String> = targets
        .iter()
        .skip(*cursor)
        .filter_map(|t| t.replaced.as_ref().map(|r| format!("  {}", move_line(&t.branch, r))))
        .collect();
    if let Some(stop) = &stop {
        abandon(&ctx.repo, stop);
    }
    clean_leftovers(&ctx.repo, &work(ctx));
    let done = match &stop {
        Some(s) => format!("{}'s rebase abandoned", s.target.branch),
        None => "rebase run ended".into(),
    };
    ctx.task("undo", TaskState::Done, Some(&done));
    let block = own_block::run_lines(ctx, &run, RunKind::Rebase);
    clear_run(&ctx.dir)?;
    // A stopped run offers no push; the branches it moved still need one.
    let rebased = run.rebased.clone().unwrap_or_default();
    Ok(Outcome::new(
        Exit::Ok,
        ended_lines(&rebased, undone, unfinished, &block),
    ))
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
            replaced: None,
        };
        result_of(&t, outcome, None)
    }

    /// Spec 011, FR-013: a rebase run ends with the own-branch block right
    /// before `report:`, and its brief with the same block, once.
    #[test]
    fn a_rebase_runs_summary_and_brief_end_in_the_block_once() {
        let mut run = RunState::new(
            Command::Rebase,
            "t".into(),
            Start::default(),
            UpstreamTip {
                r#ref: "refs/remotes/upstream/main".into(),
                tip: "c".repeat(40),
            },
            Phase::Report,
        );
        run.report_dir = "/r".into();
        let mut diverged = result(RebaseOutcome::Skipped);
        diverged.reason = Some("the local branch and origin/mine have diverged".into());
        diverged.diverged = Some(true);
        diverged.divergence = Some(crate::core::runstate::Divergence {
            local_only: vec!["4c5d6e7 Fix it".into()],
            more: 0,
            error: None,
            worktree: None,
            origin: "9".repeat(40),
        });
        run.rebased = Some(vec![diverged]);
        let block = vec![
            "  own branches:".to_string(),
            "    mine: diverged, a build uses your local copy".into(),
            "      local only: 4c5d6e7 Fix it".into(),
        ];
        let (out, brief) = rebase_run_lines(&run, &Pushed::default(), &[], &block);
        assert_eq!(
            out,
            [
                "debaser: rebased own branches onto upstream ccccccc".to_string(),
                "  mine: skipped: the local branch and origin/mine have diverged".into(),
                block[0].clone(),
                block[1].clone(),
                block[2].clone(),
                "  report: /r/report.md".into(),
            ]
        );
        assert_eq!(brief, block);
    }

    /// Ending a rebase run: the moves' undo commands come from the block,
    /// not from the move lines.
    #[test]
    fn an_ended_rebase_run_lists_its_moves_without_undo_and_then_the_block() {
        use crate::core::runstate::Replaced;
        let mut moved = result(RebaseOutcome::Current);
        moved.replaced = Some(Replaced {
            local: "1".repeat(40),
            origin: "2".repeat(40),
            worktree: None,
        });
        let block = vec![
            "  own branches:".to_string(),
            "    mine: took origin's copy (1111111 to 2222222)".into(),
            "      undo:".into(),
            format!("        git branch -f mine {}", "1".repeat(7)),
        ];
        let out = ended_lines(
            &[moved],
            None,
            vec!["  took origin's copy of two (3333333 to 4444444)".into()],
            &block,
        );
        assert_eq!(
            out[0],
            "debaser: ended the rebase run; branches rebased before the stop keep their new tips and backups"
        );
        assert_eq!(out[1], "  took origin's copy of mine (1111111 to 2222222)");
        assert_eq!(out[2], "  took origin's copy of two (3333333 to 4444444)");
        assert_eq!(out[3..], block);
        assert_eq!(out.iter().filter(|l| l.contains("git branch -f")).count(), 1);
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
