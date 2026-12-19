//! Rebasing one own branch onto upstream (port of `rebaseTarget` and what it
//! uses in `src/rebase/rebase.ts`; FR-031 to FR-035a): in a throwaway worktree
//! under `work/rebase-<slug>/`, or with `--in-worktree` in the branch's own
//! worktree; conflicts go to rerere and the harness, the rebased tip runs the
//! recipe's checks alone, and the branch moves only when they pass.
//!
//! 0.1.2's `Env` held closures over the run (`nextCall`, `onUse`, `stepEnv`);
//! here the functions take the run itself.

use std::path::{Path, PathBuf};

use crate::core::clock::monotonic_ms;
use crate::core::context::{Context, signal};
use crate::core::errors::{Error, Result};
use crate::core::runstate::{
    FlakyStep, HarnessTask, HarnessUse, RebaseHow, RebaseOutcome, RebaseResult, RebaseStop, RebaseTarget, RunState,
};
use crate::git::git::{
    GitOpts, current_branch, delete_ref, git, git_with, is_ancestor, is_clean, matches_head, must, rev_parse,
};
use crate::git::merge::unmerged_files;
use crate::git::rebase::{
    rebase, rebase_abort, rebase_continue, rebase_in_progress, rebase_keeping_todo, rebase_onto, rebase_stopped_at,
    rebasing_branch,
};
use crate::git::refs::{self, Old, RefUpdate, update_refs};
use crate::git::snapshot::snapshot;
use crate::git::worktree::{add_worktree, checked_out_in, remove_worktree};
use crate::harness::invoke::{Invoke, invoke, since};
use crate::harness::prompts::{Var, fill, template};
use crate::harness::select::Harness;
use crate::harness::verify::{CHANGED_NOTHING, HARNESS_DOWN, Verdict, accept_conflict, accept_fix, discard, judge};
use crate::live::events::{HarnessRef, RetryWhy, RunEvent, Stage};
use crate::plugins::parsers::registry::for_step;
use crate::plugins::sources::github::slug;
use crate::plugins::sources::parse::display;
use crate::recipes::format::PromptName;
use crate::report::manifest::step_env;
use crate::run::common::{plural, step_vars};
use crate::run::harness_common::{activity, harness_end, harness_start, record_use};
use crate::run::leftover::Leftovers;
use crate::steps::commands::expand;
use crate::steps::run::{StepRun, run_with_retry};

/// What rebasing needs from a run: the checkout, debaser's work directory, the
/// upstream commit to rebase onto, the report directory for logs and prompts,
/// and the rebase harness.
pub struct Env<'a> {
    pub ctx: &'a Context,
    pub repo: PathBuf,
    pub work_dir: PathBuf,
    pub upstream: String,
    /// The tracked branch tip when the list is pinned (`upstream` is the
    /// pin): own branches replay only their own commits (spec 014, R3).
    pub tracked: Option<String>,
    pub report_dir: String,
    pub harness: Option<Harness>,
}

impl Env<'_> {
    /// Where the own commits of a branch at `tip` start: `upstream`, or
    /// under a pin the branch's cut point (spec 014, research R3).
    pub fn cut(&self, tip: &str) -> String {
        match &self.tracked {
            Some(tracked) => crate::rebase::cut::cut_point(&self.repo, tip, &self.upstream, tracked),
            None => self.upstream.clone(),
        }
    }

    /// Starts rebasing the checkout `tree`, at the branch tip `tip`, onto
    /// upstream: under a pin with `--onto <pin> <cut>`.
    fn start_rebase(&self, tree: &Path, tip: &str) -> crate::proc::ProcOutput {
        match &self.tracked {
            Some(_) => rebase_onto(tree, &self.upstream, &self.cut(tip)),
            None => rebase(tree, &self.upstream),
        }
    }
}

/// How a branch's rebase ended: a result, or (only with `stop_on_conflict`)
/// a stop at a conflict, `exhausted` when the harness ran out or failed to run.
#[derive(Debug, Clone, PartialEq)]
pub enum Driven {
    Done(Box<RebaseResult>),
    Stopped { stop: Box<RebaseStop>, exhausted: bool },
}

/// While an in-worktree rebase's checks run: the tip the rebase produced, so an
/// undo after an interruption touches that tip and nothing committed since.
fn checking_ref(branch: &str) -> String {
    refs::rebase_checking(branch)
}

/// The throwaway worktree a branch is rebased in.
fn worktree_of(e: &Env, branch: &str) -> PathBuf {
    e.work_dir.join(format!("rebase-{}", slug(branch)))
}

/// Removes rebase worktrees an interrupted run left behind.
pub fn clean_leftovers(repo: &Path, work_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(work_dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("rebase-"))
        .collect();
    names.sort();
    for name in names {
        remove(repo, &work_dir.join(name));
    }
}

fn remove(repo: &Path, path: &Path) {
    // Only inside a worktree of its own: elsewhere git would find the user's checkout above it.
    if path.join(".git").exists() {
        rebase_abort(path);
    }
    let _ = remove_worktree(repo, path);
    let _ = std::fs::remove_dir_all(path);
}

/// A result for `t` with nothing moved.
pub fn result_of(t: &RebaseTarget, outcome: RebaseOutcome, reason: Option<String>) -> RebaseResult {
    RebaseResult {
        patch: t.patch.clone(),
        branch: t.branch.clone(),
        from: t.from.clone(),
        to: None,
        lease: t.lease.clone(),
        outcome,
        how: None,
        reason,
        step: None,
        log: None,
        fixes: None,
        flaky: None,
        pending: None,
        worktree: None,
        rebasable_there: None,
        diverged: None,
        created: None,
        push: None,
        push_detail: None,
        // The move to origin's copy the target was planned with happened before it ran.
        replaced: t.replaced.clone(),
        stale: None,
        divergence: None,
        held: None,
        review: None,
    }
}

fn done(r: RebaseResult) -> Driven {
    Driven::Done(Box::new(r))
}

/// Rebases `t` onto upstream in a throwaway worktree and, once its checks
/// pass, moves it. A conflict the harness can't resolve stops there when
/// `stop_on_conflict` (the worktree stays for the user); otherwise, or on any
/// error, the branch keeps its old tip. A branch with a worktree of its own
/// (`--in-worktree`) is rebased right there instead.
pub fn rebase_target(e: &Env, run: &mut RunState, t: &RebaseTarget, stop_on_conflict: bool) -> Result<Driven> {
    if let Some(own) = &t.worktree {
        return Ok(in_own_worktree(e, run, t, Path::new(own), stop_on_conflict));
    }
    let tree = worktree_of(e, &t.branch);
    let attempt = (|| -> Result<Driven> {
        remove(&e.repo, &tree);
        std::fs::create_dir_all(&e.work_dir)?;
        add_worktree(&e.repo, &tree, &t.from)?;
        e.ctx
            .progress(&format!("rebasing {} onto upstream ({})", t.branch, short7(&t.from)));
        let out = e.start_rebase(&tree, &t.from);
        if !out.success() && !rebase_in_progress(&tree) {
            return Ok(failed(e, t, &tree, format!("git rebase failed: {}", output_text(&out))));
        }
        drive(e, run, t, &tree, RebaseHow::Clean, stop_on_conflict)
    })();
    Ok(attempt.unwrap_or_else(|err| failed(e, t, &tree, err.to_string())))
}

/// stderr, else stdout, trimmed.
fn output_text(out: &crate::proc::ProcOutput) -> String {
    let err = out.stderr_text();
    let text = if err.is_empty() { out.stdout_text() } else { err };
    text.trim().to_string()
}

fn short7(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// Rebases a branch that is checked out in `t.worktree` right there, so the
/// checkout and the branch move together; the worktree is never removed. Its
/// tracked files must be committed; a rebase or check that fails, and a rebase
/// that leaves nothing, put the branch back at the tip it started from.
fn in_own_worktree(e: &Env, run: &mut RunState, t: &RebaseTarget, tree: &Path, stop_on_conflict: bool) -> Driven {
    let skipped = |reason: String| done(result_of(t, RebaseOutcome::Skipped, Some(reason)));
    let attempt = (|| -> Result<Driven> {
        let shown = tree.display();
        // Targets are chosen before any branch runs; the worktree may have moved on since.
        if !tree.exists() {
            return Ok(skipped(format!("the worktree {shown} is gone")));
        }
        if current_branch(tree).as_deref() != Some(t.branch.as_str())
            || rev_parse(tree, "HEAD").as_deref() != Some(t.from.as_str())
        {
            return Ok(skipped(format!(
                "{shown} no longer has {} at {} checked out",
                t.branch,
                short7(&t.from)
            )));
        }
        if !is_clean(tree)? {
            return Ok(skipped(format!(
                "uncommitted changes in {shown}; commit or stash them first"
            )));
        }
        e.ctx.progress(&format!(
            "rebasing {} onto upstream in {shown} ({})",
            t.branch,
            short7(&t.from)
        ));
        // The rebase itself moves the branch, so the backup is kept from its start:
        // an interruption during the checks finds it and undoes like any other
        // rebase. A push still pending keeps the backup its run left behind.
        if t.pending != Some(true) {
            update_refs(
                &e.repo,
                &[RefUpdate {
                    name: refs::rebase_backup(&t.branch),
                    value: t.from.clone(),
                    old: Old::Any,
                }],
            );
        }
        let out = e.start_rebase(tree, &t.from);
        if !out.success() && !rebase_in_progress(tree) {
            return Ok(failed(e, t, tree, format!("git rebase failed: {}", output_text(&out))));
        }
        drive(e, run, t, tree, RebaseHow::Clean, stop_on_conflict)
    })();
    attempt.unwrap_or_else(|err| failed(e, t, tree, err.to_string()))
}

/// Goes on with a `rebase` run's stopped branch once the user resolved the conflict in its worktree.
pub fn resume_target(e: &Env, run: &mut RunState, stop: &RebaseStop) -> Result<Driven> {
    let tree = PathBuf::from(&stop.worktree);
    if let Some(problem) = continue_or_skip(&tree) {
        let mut stop = stop.clone();
        stop.files = unmerged_files(&tree);
        stop.problem = Some(problem);
        return Ok(Driven::Stopped {
            stop: Box::new(stop),
            exhausted: false,
        });
    }
    drive(e, run, &stop.target, &tree, RebaseHow::User, true)
}

/// Gives up a `rebase` run's stopped branch: its rebase is aborted; a throwaway
/// worktree is removed, the branch's own stays, back at its old tip.
pub fn abandon(repo: &Path, stop: &RebaseStop) {
    if stop.target.worktree.is_some() {
        restore(&stop.target, Path::new(&stop.worktree), None);
    } else {
        remove(repo, Path::new(&stop.worktree));
    }
}

/// Puts a branch checked out in its worktree back at the tip its rebase
/// started from: abort what is in progress, then reset, which a clean tree
/// (the rebase's precondition) makes safe. A worktree that has another branch
/// checked out, or is rebasing one, is left alone; the branch then moves back
/// by itself unless some other checkout holds it. With `expected` (the tip the
/// finished rebase produced), a branch that has moved on from it since, say by
/// a commit of the user's, is left alone too, and so is a checkout whose
/// tracked files changed meanwhile: the reset would erase those edits.
fn restore(t: &RebaseTarget, tree: &Path, expected: Option<&str>) {
    if !tree.exists() {
        return;
    }
    let here = current_branch(tree).as_deref() == Some(t.branch.as_str());
    if rebase_in_progress(tree) {
        if rebasing_branch(tree).as_deref() != Some(t.branch.as_str()) {
            return;
        }
        rebase_abort(tree);
    } else if let Some(expected) = expected {
        if rev_parse(tree, &format!("refs/heads/{}", t.branch)).as_deref() != Some(expected) {
            return;
        }
        if here && !is_clean(tree).unwrap_or(false) {
            return;
        }
    }
    if current_branch(tree).as_deref() == Some(t.branch.as_str()) {
        git(tree, &["reset", "--hard", "--quiet", &t.from]);
    } else if checked_out_in(tree, &t.branch).is_none() {
        git(tree, &["update-ref", &format!("refs/heads/{}", t.branch), &t.from]);
    }
}

/// Where a branch `restore` could not put back was left, for a result's reason; "" when it is back.
fn left_at(repo: &Path, t: &RebaseTarget, tree: &Path) -> String {
    match rev_parse(repo, &format!("refs/heads/{}", t.branch)) {
        Some(now) if now != t.from => format!(
            "; {} stays at {} in {}, which changed during the checks; its tip before the rebase is {}",
            t.branch,
            short7(&now),
            tree.display(),
            refs::rebase_backup(&t.branch)
        ),
        _ => String::new(),
    }
}

/// Undoes the in-worktree rebase a `rebase` run was interrupted in, before it
/// recorded a result: the branch already moved but its checks never finished.
/// Only a rebase still in progress, or the very tip it produced, is undone; a
/// branch that moved on since keeps its commits. A line saying what was done,
/// or `None` when there was nothing to undo.
pub fn undo_interrupted(t: &RebaseTarget) -> Option<String> {
    let tree = Path::new(t.worktree.as_deref()?);
    if !tree.exists() {
        return None;
    }
    let shown = tree.display();
    let tip = rev_parse(tree, &format!("refs/heads/{}", t.branch));
    let checking = rev_parse(tree, &checking_ref(&t.branch));
    let rebasing = rebase_in_progress(tree);
    delete_ref(tree, &checking_ref(&t.branch));
    let tip7 = tip.as_deref().map_or_else(|| "undefined".to_string(), short7);
    if tip.as_deref() == Some(t.from.as_str()) && !rebasing {
        return None;
    }
    let backup = refs::rebase_backup(&t.branch);
    if !rebasing && tip != checking {
        return Some(format!(
            "left {} at {tip7} in {shown}: it moved since the interrupted rebase; its tip before the rebase is {backup}",
            t.branch
        ));
    }
    if !rebasing && current_branch(tree).as_deref() == Some(t.branch.as_str()) && !is_clean(tree).unwrap_or(false) {
        return Some(format!(
            "left {} at {tip7} in {shown}: it has uncommitted changes; its tip before the rebase is {backup}",
            t.branch
        ));
    }
    restore(t, tree, checking.as_deref());
    let now = rev_parse(tree, &format!("refs/heads/{}", t.branch));
    Some(if now.as_deref() == Some(t.from.as_str()) {
        format!(
            "put {} back at {} in {shown} (it was at {tip7}, unchecked)",
            t.branch,
            short7(&t.from)
        )
    } else {
        format!(
            "left {} at {}: {shown} has another checkout; its tip before the rebase is {backup}",
            t.branch,
            now.as_deref().map_or_else(|| "undefined".to_string(), short7)
        )
    })
}

/// The branch keeps its old tip: a failed result with `reason`, after putting
/// an in-worktree rebase back or removing the throwaway worktree.
fn failed(e: &Env, t: &RebaseTarget, tree: &Path, mut reason: String) -> Driven {
    if t.worktree.is_some() {
        // Failing during the checks, the branch goes back only from the tip the rebase produced.
        let checking = rev_parse(&e.repo, &checking_ref(&t.branch));
        restore(t, tree, checking.as_deref());
        delete_ref(&e.repo, &checking_ref(&t.branch));
        if checking.is_some() {
            reason += &left_at(&e.repo, t, tree);
        }
    } else {
        remove(&e.repo, tree);
    }
    done(result_of(t, RebaseOutcome::Failed, Some(reason)))
}

/// Continues a stopped rebase whose paths are all resolved; a commit that
/// became empty (upstream has its change) is dropped. The reason when it
/// can't go on, else `None`.
fn continue_or_skip(tree: &Path) -> Option<String> {
    let left = unmerged_files(tree);
    if !left.is_empty() {
        return Some(format!("still unmerged: {}", left.join(", ")));
    }
    let at = rev_parse(tree, "REBASE_HEAD");
    let out = rebase_continue(tree);
    if out.success() || !rebase_in_progress(tree) {
        return None;
    }
    // It stopped at the next commit's conflict.
    if rev_parse(tree, "REBASE_HEAD") != at || !unmerged_files(tree).is_empty() {
        return None;
    }
    // Only a commit with nothing left to apply is skipped; anything else is the user's to fix.
    if !matches_head(tree) {
        let text = output_text(&out);
        return Some(if text.is_empty() {
            "git rebase --continue failed".into()
        } else {
            text
        });
    }
    let skip = git_with(
        tree,
        &["rebase", "--skip"],
        &GitOpts {
            rerere: true,
            ..GitOpts::default()
        },
    );
    if skip.success() || !rebase_in_progress(tree) {
        None
    } else {
        Some(output_text(&skip))
    }
}

/// Numbers the next harness call and saves nothing: the run saves at its next step.
fn next_call(run: &mut RunState) -> u32 {
    run.harness.calls += 1;
    run.harness.calls
}

fn drive(
    e: &Env,
    run: &mut RunState,
    t: &RebaseTarget,
    tree: &Path,
    start: RebaseHow,
    stop_on_conflict: bool,
) -> Result<Driven> {
    let ctx = e.ctx;
    let mut how = start;
    let mut tries: Vec<(String, u32)> = Vec::new();
    let limit = e.harness.as_ref().map_or(3, |h| h.attempts);
    // Set once the harness failed to start: it would fail the same way again.
    let mut down: Option<String> = None;
    while rebase_in_progress(tree) {
        let at = rebase_stopped_at(tree)?;
        let files = unmerged_files(tree);
        let Some((commit, line)) = at else {
            return Ok(failed(e, t, tree, "the rebase stopped without a conflict".into()));
        };
        let stop = |problem: Option<String>, harness_down: bool| Driven::Stopped {
            exhausted: harness_down || (e.harness.is_some() && problem.is_none()),
            stop: Box::new(RebaseStop {
                target: t.clone(),
                worktree: tree.display().to_string(),
                commit: commit.clone(),
                files: files.clone(),
                problem,
            }),
        };
        if files.is_empty() {
            // rerere replayed a recorded resolution for every path.
            if how == RebaseHow::Clean {
                how = RebaseHow::Rerere;
            }
            let Some(problem) = continue_or_skip(tree) else {
                continue;
            };
            return Ok(if stop_on_conflict {
                stop(Some(problem), false)
            } else {
                failed(e, t, tree, format!("the rebase can't go on at {line}: {problem}"))
            });
        }
        let used = tries.iter().find(|(c, _)| *c == commit).map_or(0, |(_, n)| *n);
        if let Some(down) = &down {
            let problem = format!("{HARNESS_DOWN}{down}");
            // The attempts ended at once, which reads as exit 5 everywhere else.
            return Ok(if stop_on_conflict {
                stop(Some(problem), true)
            } else {
                failed(
                    e,
                    t,
                    tree,
                    format!("rebase conflict at {line} in {}; {problem}", files.join(", ")),
                )
            });
        }
        let Some(h) = e.harness.as_ref().filter(|_| used < limit) else {
            return Ok(if stop_on_conflict {
                stop(None, false)
            } else {
                failed(e, t, tree, format!("rebase conflict at {line} in {}", files.join(", ")))
            });
        };
        match tries.iter_mut().find(|(c, _)| *c == commit) {
            Some(entry) => entry.1 = used + 1,
            None => tries.push((commit.clone(), used + 1)),
        }
        let head = must(tree, &["rev-parse", "HEAD"])?;
        let before = snapshot(tree);
        let recipe = ctx.recipe_of()?;
        let description = ctx
            .list_of()?
            .patches
            .iter()
            .find(|p| display(&p.source) == t.patch)
            .map(|p| p.description.clone())
            .unwrap_or_default();
        let text = fill(
            template(PromptName::RebaseConflict, &recipe.prompts),
            &[
                ("project", Var::from(&recipe.project)),
                ("patch", Var::from(&t.patch)),
                ("description", Var::from(description)),
                ("branch", Var::from(&t.branch)),
                ("commit", Var::from(&line)),
                (
                    "upstream",
                    Var::from(must(&e.repo, &["log", "-1", "--format=%h %s", &e.upstream])?),
                ),
                ("files", Var::from(files.clone())),
            ],
        );
        ctx.progress(&format!(
            "asking the harness to resolve rebasing {} at {line} (attempt {} of {limit})",
            t.branch,
            used + 1
        ));
        let live = HarnessRef {
            stage: Stage::Rebase,
            id: t.branch.clone(),
            attempt: used + 1,
            limit,
        };
        harness_start(ctx, &live, Some(files.clone()));
        let started = monotonic_ms();
        let number = next_call(run);
        let echo = |b: &[u8]| ctx.echo(b);
        let on_activity = activity(ctx, &live);
        let call = invoke(
            h,
            HarnessTask::RebaseConflict,
            &text,
            &Invoke {
                cwd: tree,
                repo: &e.repo,
                report_dir: &e.report_dir,
                number,
                env: &ctx.env,
                echo: Some(&echo),
                on_activity: on_activity.as_deref(),
            },
        )?;
        let verdict = judge(&call, h.timeout_seconds, || {
            accept_conflict(tree, &files, &head, &before, &[])
        })?;
        if verdict.broken() {
            down = Some(verdict.reason().to_string());
        }
        let problem = if verdict.ok() {
            continue_or_skip(tree)
        } else {
            Some(verdict.reason().to_string())
        };
        let judged = match &problem {
            Some(reason) => Verdict::Rejected {
                reason: reason.clone(),
                broken: false,
            },
            None => Verdict::Ok { files: Vec::new() },
        };
        harness_end(ctx, &live, call.usage, &judged);
        record_use(
            run,
            HarnessUse {
                call: number,
                kind: HarnessTask::RebaseConflict,
                patch: Some(t.patch.clone()),
                step: None,
                branch: Some(t.branch.clone()),
                attempt: used + 1,
                ok: problem.is_none(),
                reason: problem.clone(),
                seconds: since(started),
                usage: call.usage,
            },
        );
        let Some(problem) = problem else {
            how = RebaseHow::Harness;
            continue;
        };
        // Replay from this commit again, onto what was already replayed, so earlier
        // resolutions stay: the same commits git chose first, minus those before it.
        ctx.progress(&format!("rejected the harness's resolution: {problem}"));
        rebase_abort(tree);
        // Only a throwaway worktree is cleaned: a branch's own worktree holds the
        // user's untracked files, which are not the harness's to remove.
        if t.worktree.is_none() {
            git(tree, &["clean", "-fdq"]);
        }
        let drop: Vec<String> = git(
            &e.repo,
            &["rev-list", "--no-merges", &format!("{}..{commit}^", e.cut(&t.from))],
        )
        .stdout_text()
        .split('\n')
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
        let again = if drop.is_empty() {
            e.start_rebase(tree, &t.from)
        } else {
            // A branch's own worktree rebases the branch itself, so it moves
            // with the checkout; a throwaway worktree rebases its detached tip.
            let branch = if t.worktree.is_some() { &t.branch } else { &t.from };
            rebase_keeping_todo(tree, &head, &e.cut(&t.from), branch, &drop, &todo_editor(&e.work_dir)?)
        };
        if !again.success() && !rebase_in_progress(tree) {
            return Ok(failed(
                e,
                t,
                tree,
                format!("git rebase failed: {}", output_text(&again)),
            ));
        }
    }
    finish(e, run, t, tree, how)
}

/// A todo-list editor that leaves out the `pick`s of the commits in `$DEBASER_DROP`.
fn todo_editor(work_dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(work_dir)?;
    let path = work_dir.join("todo-editor.sh");
    // Matched picks become drops, so git's own checks see every commit accounted for.
    std::fs::write(
        &path,
        "awk -v drop=\"$DEBASER_DROP\" 'BEGIN { n = split(drop, d, \" \") } ($1 == \"pick\" || $1 == \"p\") { for (i = 1; i <= n; i++) if (index(d[i], $2) == 1) { $1 = \"drop\"; break } } { print }' \"$1\" > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"\n",
    )?;
    Ok(path)
}

/// Ends a branch's rebase with `r`: an in-worktree rebase is put back first
/// when `back` (and its reason says where it stayed when it could not be);
/// a throwaway worktree is removed.
fn conclude(e: &Env, t: &RebaseTarget, tree: &Path, to: &str, mut r: RebaseResult, back: bool) -> Driven {
    if t.worktree.is_some() {
        // A commit or an edit made in the worktree during the checks stays.
        if back {
            restore(t, tree, Some(to));
            let left = left_at(&e.repo, t, tree);
            if !left.is_empty() {
                r.reason = Some(format!("{}{left}", r.reason.as_deref().unwrap_or("undefined")));
            }
        }
        delete_ref(&e.repo, &checking_ref(&t.branch));
    } else {
        remove(&e.repo, tree);
    }
    done(r)
}

/// Names this run's agent `fixes` of a branch rebased in its own worktree in
/// the record as soon as the harness commits one at `to`, with the fixes
/// its entry had (as the bridge in [`finish`] does): the branch holds them
/// from that moment. Later writes replace the entry; a branch put back at
/// its start keeps an entry that holds nothing and goes at the next push.
fn record_fixes_now(e: &Env, t: &RebaseTarget, fixes: &[String], to: &str) -> Result<()> {
    if t.worktree.is_none() || fixes.is_empty() {
        return Ok(());
    }
    let dir = &e.ctx.dir;
    let mut record =
        crate::rebase::fixes::load(dir).map_err(|err| Error::msg(crate::rebase::fixes::unreadable(dir, &err)))?;
    let mut all = record
        .branches
        .get(&t.branch)
        .map(|old| old.fixes.clone())
        .unwrap_or_default();
    for f in crate::rebase::fixes::described(&e.repo, fixes)? {
        if !all.iter().any(|x| x.commit == f.commit) {
            all.push(f);
        }
    }
    let commits = crate::rebase::fixes::log_commits(&e.repo, &e.upstream, to)?;
    let found = crate::rebase::fixes::matched(&all, &commits);
    let Some(review) = crate::rebase::fixes::review_of(&found, &commits, false, t.worktree.clone()) else {
        return Ok(());
    };
    record.branches.insert(
        t.branch.clone(),
        crate::rebase::fixes::BranchFixes {
            base: review.base,
            // The old entry's fixes stay too: the branch may yet go back to them.
            fixes: all,
            accepted: false,
        },
    );
    crate::rebase::fixes::save(dir, &record)
}

/// The review of the fixes a branch rebased in its own worktree kept after
/// its checks failed (its worktree changed, so it was not put back), read
/// from the record and the tip it has; `None` when it is back at its start
/// or nothing can be read. It never fails: it runs after `conclude`.
fn kept_review(e: &Env, t: &RebaseTarget, fixes: &[String]) -> Option<crate::core::runstate::Review> {
    if t.worktree.is_none() || fixes.is_empty() {
        return None;
    }
    let tip = rev_parse(&e.repo, &format!("refs/heads/{}", t.branch)).filter(|tip| *tip != t.from)?;
    let record = crate::rebase::fixes::load(&e.ctx.dir).ok()?;
    let entry = record.branches.get(&t.branch)?;
    let commits = crate::rebase::fixes::log_commits(&e.repo, &e.upstream, &tip).ok()?;
    let found = crate::rebase::fixes::matched(&entry.fixes, &commits);
    crate::rebase::fixes::review_of(&found, &commits, entry.accepted, t.worktree.clone())
}

/// Checks the rebased tip alone and moves the branch to it.
fn finish(e: &Env, run: &mut RunState, t: &RebaseTarget, tree: &Path, how: RebaseHow) -> Result<Driven> {
    let ctx = e.ctx;
    // A harness fix moves the rebased tip on.
    let mut to = must(tree, &["rev-parse", "HEAD"])?;
    // An aborted or failed rebase leaves the old tip, which is no rebase at
    // all. Under a pin an old tip on a newer upstream already descends from
    // the pin: done only when its own commits start right at the pin (FR-004).
    let rebased = match &e.tracked {
        Some(_) => e.cut(&to) == e.upstream,
        None => is_ancestor(&e.repo, &e.upstream, &to),
    };
    if !rebased {
        return Ok(failed(e, t, tree, "the rebase did not complete".into()));
    }
    let mark_checking = |to: &str| {
        if t.worktree.is_some() {
            update_refs(
                &e.repo,
                &[RefUpdate {
                    name: checking_ref(&t.branch),
                    value: to.to_string(),
                    old: Old::Any,
                }],
            );
        }
    };
    mark_checking(&to);
    if must(&e.repo, &["rev-list", "--count", &format!("{}..{to}", e.upstream)])? == "0" {
        let r = result_of(
            t,
            RebaseOutcome::Skipped,
            Some("no commits left on top of upstream; remove the patch".into()),
        );
        return Ok(conclude(e, t, tree, &to, r, true));
    }
    let recipe = ctx.recipe_of()?;
    let logs = Path::new(&e.report_dir).join("rebase");
    let env = step_env(ctx, run, tree)?;
    let echo = |b: &[u8]| ctx.echo(b);
    let mut flaky: Vec<FlakyStep> = Vec::new();
    let mut fixes: Vec<String> = Vec::new();
    let limit = e.harness.as_ref().map_or(3, |h| h.attempts);
    // Harness tries for this branch, over all its checks; `down` once it failed to start.
    let mut tries = 0;
    let mut down: Option<String> = None;
    let mut i = 0;
    while i < recipe.steps.len() {
        let check = &recipe.steps[i];
        let step = check.name.as_str();
        let parser = for_step(check.parser.map(|p| p.as_str()));
        ctx.progress(&format!("running {step} on {} rebased", t.branch));
        let log = logs.join(format!("{}-{step}.log", slug(&t.branch)));
        let keep = logs.join(format!("{}-{step}-flaky.log", slug(&t.branch)));
        let root = tree.display().to_string();
        let command = |tests: Option<Vec<String>>| -> Result<Vec<String>> {
            Ok(expand(
                &check.run,
                &step_vars(ctx, tree, tests)?,
                check.tests.as_deref(),
            ))
        };
        let again = |failed_log: &str| -> Result<Option<Vec<String>>> {
            match parser.parse(failed_log, &root).narrowed_args {
                Some(narrowed) if !narrowed.is_empty() && check.run.iter().any(|a| a == "{tests}") => {
                    command(Some(narrowed)).map(Some)
                }
                _ => Ok(None),
            }
        };
        let on_retry = || {
            ctx.progress(&format!(
                "{step} failed on {}; running what failed once more in case it is flaky",
                t.branch
            ));
            signal(
                ctx,
                RunEvent::Retry {
                    stage: Stage::Rebase,
                    id: t.branch.clone(),
                    why: RetryWhy::Flaky,
                    detail: format!("{step} failed once"),
                },
            );
        };
        let tried = run_with_retry(
            &command(None)?,
            &StepRun {
                cwd: tree,
                log: &log,
                env: &env,
                echo: Some(&echo),
                timeout: check.timeout,
            },
            &keep,
            Some(&on_retry),
            Some(&again),
        )?;
        if tried.ok {
            if tried.flaky {
                flaky.push(FlakyStep {
                    step: step.to_string(),
                    log: keep.display().to_string(),
                });
            }
            i += 1;
            continue;
        }
        let summary = parser
            .parse(&String::from_utf8_lossy(&std::fs::read(&log)?), &root)
            .summary;
        let failing = (!summary.is_empty()).then_some(summary);
        // The harness's fix would run in the branch's own worktree; edits made
        // there meanwhile are the user's, and a rejected attempt must not erase
        // them, so the harness is not asked while any are there.
        let dirty = t.worktree.is_some() && !is_clean(tree)?;
        // The harness adapts the branch to upstream; each accepted fix is a commit
        // on the branch, and every check runs again from the first.
        let mut fixed: Option<String> = None;
        while let Some(h) = e
            .harness
            .as_ref()
            .filter(|_| down.is_none() && fixed.is_none() && tries < limit && !dirty)
        {
            tries += 1;
            let f = FixInput {
                step,
                command: command(None)?.join(" "),
                log: &log,
                failing: failing.as_deref(),
                attempt: tries,
                limit,
            };
            match fix_branch(e, run, h, t, tree, &f)? {
                Ok(commit) => fixed = Some(commit),
                Err((reason, broken)) => {
                    if broken {
                        down = Some(reason);
                    }
                }
            }
        }
        if let Some(commit) = fixed {
            fixes.push(commit.clone());
            to = commit;
            mark_checking(&to);
            // A branch rebased in its own worktree holds the fix from now on:
            // the record names it at once, so no interruption, error or
            // change in the worktree leaves it unnamed (SC-003).
            record_fixes_now(e, t, &fixes, &to)?;
            i = 0;
            continue;
        }
        let note = if let Some(down) = &down {
            format!("; the harness failed to run: {down}")
        } else if dirty {
            format!(
                "; {} changed during the checks; its edits are kept and the harness was not asked",
                tree.display()
            )
        } else if tries > 0 {
            format!(
                "; the harness could not fix it in {}",
                plural(tries as usize, "try", Some("tries"))
            )
        } else {
            String::new()
        };
        let mut r = result_of(
            t,
            RebaseOutcome::Failed,
            Some(format!(
                "{step} fails on the rebased branch{}{note}",
                failing.as_deref().map(|f| format!(": {f}")).unwrap_or_default()
            )),
        );
        r.step = Some(step.to_string());
        r.log = Some(log.display().to_string());
        if !fixes.is_empty() {
            r.fixes = Some(fixes.clone());
        }
        let mut driven = conclude(e, t, tree, &to, r, true);
        // The run names the fixes the branch kept, for review (FR-013);
        // nothing after `conclude` may fail, or the worktree would be reset.
        if let (Some(review), Driven::Done(r)) = (kept_review(e, t, &fixes), &mut driven) {
            r.review = Some(review);
        }
        return Ok(driven);
    }
    let with_extra = |mut r: RebaseResult| {
        if !flaky.is_empty() {
            r.flaky = Some(flaky.clone());
        }
        if !fixes.is_empty() {
            r.fixes = Some(fixes.clone());
        }
        r
    };
    // A checkout or a commit made meanwhile keeps the branch where it is; a
    // branch rebased in its own worktree is checked out there by design.
    if t.worktree.is_none()
        && let Some(busy) = checked_out_in(&e.repo, &t.branch)
    {
        let r = with_extra(result_of(
            t,
            RebaseOutcome::Skipped,
            Some(format!("checked out in {busy}")),
        ));
        return Ok(conclude(e, t, tree, &to, r, false));
    }
    // The agent's fixes wait for review across runs (spec 013, FR-012a): a
    // branch rebased again keeps its recorded fixes, found again by subject
    // and author time, and this run's come after them.
    let record = crate::rebase::fixes::load(&ctx.dir)
        .map_err(|err| Error::msg(crate::rebase::fixes::unreadable(&ctx.dir, &err)))?;
    let had = record.branches.contains_key(&t.branch);
    let fix_entry = if fixes.is_empty() && !had {
        None
    } else {
        let commits = crate::rebase::fixes::log_commits(&e.repo, &e.upstream, &to)?;
        let worktree = t.worktree.clone().or_else(|| checked_out_in(&e.repo, &t.branch));
        crate::rebase::fixes::after_rebase(&record, &t.branch, &fixes, &commits, worktree)
    };
    let bridge = fix_entry.as_ref().map(|(entry, _)| {
        let mut bridge = record.clone();
        let mut both = entry.clone();
        for f in record.branches.get(&t.branch).iter().flat_map(|old| old.fixes.iter()) {
            if !both.fixes.iter().any(|x| x.commit == f.commit) {
                both.fixes.push(f.clone());
            }
        }
        bridge.branches.insert(t.branch.clone(), both);
        bridge
    });
    // Before the refs move, the record names the fixes of the old tip and
    // the new one, so whatever stops the run between the two writes, every
    // agent fix on the branch is in it (SC-003); the entry of the new tip
    // follows once the refs moved. A branch rebased in its own worktree
    // holds this run's fixes already.
    if let Some(bridge) = &bridge {
        crate::rebase::fixes::save(&ctx.dir, bridge)?;
    }
    // The checks approved the worktree's files as they were while they ran; a
    // commit or an edit made meanwhile means they did not check `to`. The
    // worktree keeps what it has, but its tip is not recorded as checked.
    // The bridge stays: the branch keeps this run's fixes, and the run names
    // them for review.
    if t.worktree.is_some() && (rev_parse(tree, "HEAD").as_deref() != Some(to.as_str()) || !is_clean(tree)?) {
        let mut r = with_extra(result_of(
            t,
            RebaseOutcome::Skipped,
            Some(format!(
                "{} changed during the checks; {} keeps its rebased tip, unchecked",
                tree.display(),
                t.branch
            )),
        ));
        // Read from the tip the branch has now: a commit made after the fix
        // is the user's, so the reject command must keep it (FR-015).
        let tip = rev_parse(&e.repo, &format!("refs/heads/{}", t.branch)).unwrap_or_else(|| to.clone());
        r.review = fix_entry.as_ref().and_then(|(entry, _)| {
            let commits = crate::rebase::fixes::log_commits(&e.repo, &e.upstream, &tip).ok()?;
            let found = crate::rebase::fixes::matched(&entry.fixes, &commits);
            crate::rebase::fixes::review_of(&found, &commits, entry.accepted, t.worktree.clone())
        });
        return Ok(conclude(e, t, tree, &to, r, false));
    }
    // The rebase without its fixes: a rejected fix leaves the branch a pending push (FR-015).
    let rebased_at = fix_entry.as_ref().map_or(to.clone(), |(entry, _)| entry.base.clone());
    // The backup, the record of this rebase and the move happen together; the
    // rebase itself already moved a branch rebased in its own worktree.
    let mut records = vec![
        RefUpdate {
            name: refs::rebase_backup(&t.branch),
            value: t.from.clone(),
            old: Old::Any,
        },
        RefUpdate {
            name: refs::rebased(&t.branch),
            value: rebased_at,
            old: Old::Any,
        },
    ];
    if !t.lease.is_empty() {
        records.push(RefUpdate {
            name: refs::rebase_lease(&t.branch),
            value: t.lease.clone(),
            old: Old::Any,
        });
    }
    if t.worktree.is_none() {
        records.push(RefUpdate {
            name: format!("refs/heads/{}", t.branch),
            value: to.clone(),
            old: t.local.clone().map_or(Old::Absent, Old::Is),
        });
    }
    let moved = update_refs(&e.repo, &records);
    if moved && t.lease.is_empty() {
        delete_ref(&e.repo, &refs::rebase_lease(&t.branch));
    }
    if !moved {
        // The refs stay as they were, and so does the record; a branch
        // rebased in its own worktree has moved already, with this run's
        // fixes on it, so the bridge that names them stays.
        if fix_entry.is_some() && t.worktree.is_none() {
            crate::rebase::fixes::save(&ctx.dir, &record)?;
        }
        let r = with_extra(result_of(
            t,
            RebaseOutcome::Skipped,
            Some("the branch moved while it was rebased".into()),
        ));
        return Ok(conclude(e, t, tree, &to, r, false));
    }
    // The entry of the new tip now that the refs moved (research R7). The
    // bridge already holds every fix of the branch, so a failed write only
    // leaves ids that are no longer on it: a warning, not a failed rebase.
    if fix_entry.is_some() || had {
        let mut record = record;
        match &fix_entry {
            Some((entry, _)) => {
                record.branches.insert(t.branch.clone(), entry.clone());
            }
            None => crate::rebase::fixes::forget(&mut record, &t.branch),
        }
        if let Err(err) = crate::rebase::fixes::save(&ctx.dir, &record) {
            ctx.progress(&format!(
                "warning: cannot update {}: {err}",
                crate::core::paths::Paths::new(&ctx.dir).fixes().display()
            ));
        }
    }
    let mut r = with_extra(result_of(t, RebaseOutcome::Rebased, None));
    r.to = Some(to.clone());
    r.how = Some(how);
    r.review = fix_entry.map(|(_, review)| review);
    if t.local.is_none() {
        r.created = Some(true);
    }
    Ok(conclude(e, t, tree, &to, r, false))
}

/// What a harness fix of a check on a rebased branch is about.
struct FixInput<'a> {
    step: &'a str,
    command: String,
    log: &'a Path,
    failing: Option<&'a str>,
    attempt: u32,
    limit: u32,
}

/// Asks the harness once to make the failing check pass on the rebased branch;
/// an accepted change is committed on it. `Err((reason, broken))` for a
/// rejected fix, `broken` when the harness failed to start.
fn fix_branch(
    e: &Env,
    run: &mut RunState,
    h: &Harness,
    t: &RebaseTarget,
    tree: &Path,
    f: &FixInput,
) -> Result<std::result::Result<String, (String, bool)>> {
    let ctx = e.ctx;
    let head = must(tree, &["rev-parse", "HEAD"])?;
    let before = snapshot(tree);
    let upstream = must(&e.repo, &["log", "-1", "--format=%h %s", &e.upstream])?;
    let recipe = ctx.recipe_of()?;
    let description = ctx
        .list_of()?
        .patches
        .iter()
        .find(|p| display(&p.source) == t.patch)
        .map(|p| p.description.clone())
        .unwrap_or_default();
    let excerpt = {
        let text = String::from_utf8_lossy(&std::fs::read(f.log)?).into_owned();
        let lines: Vec<&str> = text.split('\n').collect();
        lines[lines.len().saturating_sub(200)..].join("\n")
    };
    let base: String = git(&e.repo, &["merge-base", &t.from, &e.cut(&t.from)])
        .stdout_text()
        .trim()
        .chars()
        .take(12)
        .collect();
    let from = if base.is_empty() {
        t.from.chars().take(12).collect()
    } else {
        base
    };
    let text = fill(
        template(PromptName::RebaseCheck, &recipe.prompts),
        &[
            ("project", Var::from(&recipe.project)),
            ("patch", Var::from(&t.patch)),
            ("description", Var::from(description)),
            ("branch", Var::from(&t.branch)),
            ("upstream", Var::from(&upstream)),
            ("step", Var::from(f.step)),
            ("command", Var::from(&f.command)),
            ("failing", Var::from(f.failing.unwrap_or("see the output below"))),
            ("attempt", Var::from(format!("{} of {}", f.attempt, f.limit))),
            ("logExcerpt", Var::from(excerpt)),
            ("base", Var::from(e.upstream.chars().take(12).collect::<String>())),
            ("from", Var::from(from)),
        ],
    );
    ctx.progress(&format!(
        "asking the harness to fix {} on {} (attempt {} of {})",
        f.step, t.branch, f.attempt, f.limit
    ));
    let live = HarnessRef {
        stage: Stage::Rebase,
        id: t.branch.clone(),
        attempt: f.attempt,
        limit: f.limit,
    };
    harness_start(ctx, &live, None);
    let started = monotonic_ms();
    let number = next_call(run);
    let echo = |b: &[u8]| ctx.echo(b);
    let on_activity = activity(ctx, &live);
    let call = invoke(
        h,
        HarnessTask::RebaseCheck,
        &text,
        &Invoke {
            cwd: tree,
            repo: &e.repo,
            report_dir: &e.report_dir,
            number,
            env: &ctx.env,
            echo: Some(&echo),
            on_activity: on_activity.as_deref(),
        },
    )?;
    let leftovers = Leftovers::of(ctx);
    let verdict = judge(&call, h.timeout_seconds, || {
        accept_fix(tree, &head, &before, &[], &leftovers)
    })?;
    harness_end(ctx, &live, call.usage, &verdict);
    let (ok, reason) = verdict.outcome();
    record_use(
        run,
        HarnessUse {
            call: number,
            kind: HarnessTask::RebaseCheck,
            patch: Some(t.patch.clone()),
            step: Some(f.step.to_string()),
            branch: Some(t.branch.clone()),
            attempt: f.attempt,
            ok,
            reason,
            seconds: since(started),
            usage: call.usage,
        },
    );
    let files = match verdict {
        Verdict::Ok { files } => files,
        Verdict::Rejected { reason, broken } => {
            ctx.progress(&format!("rejected the harness's fix: {reason}"));
            // A fix that changed nothing leaves nothing to undo; the reset would
            // only erase edits the user made in the worktree meanwhile.
            if reason != CHANGED_NOTHING {
                discard(tree, &head, &before, &[])?;
            }
            return Ok(Err((reason, broken)));
        }
    };
    let mut args = vec!["add", "-A", "--"];
    args.extend(files.iter().map(String::as_str));
    must(tree, &args)?;
    must(
        tree,
        &[
            "commit",
            "--no-verify",
            "-q",
            "-m",
            &format!(
                "fix: pass {} on upstream {}\n\nMade by debaser's harness after rebasing onto {upstream}.\n\nFixed-By: harness",
                f.step,
                short7(&e.upstream)
            ),
        ],
    )?;
    Ok(Ok(must(tree, &["rev-parse", "HEAD"])?))
}
