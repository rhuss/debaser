//! `build` (port of `src/run/build.ts`; FR-005 to FR-011): preflight, fetch
//! everything, rebase own branches, reset the integration branch to upstream,
//! merge, verify, accept and finish; `proceed` runs the phases from where a
//! run is, for `build` and `continue` alike.

use crate::cli::outcome::Outcome;
use crate::core::clock::now_iso;
use crate::core::context::Context;
use crate::core::errors::{Error, Result};
use crate::core::patchlist::RebaseMode;
use crate::core::paths::Paths;
use crate::core::runstate::{Phase, PublishRun, RunState, Start, UpstreamTip, clear_run, load_run};
use crate::core::tree::prepare;
use crate::git::git::{current_branch, head, must, require_version, rev_parse, valid_branch_name};
use crate::recipes::load::load_recipe;
use crate::report::order_note::order_changed;
use crate::run::accept::{Accepted, accept_loop};
use crate::run::common::{install_path, ms, new_report_dir, save, short, work};
use crate::run::fetch::{end_fetch_stage, fetch_all, jobs as fetch_jobs, publish_start_check};
use crate::run::finish::finish;
use crate::run::live;
use crate::run::mergeloop::merge_loop;
use crate::run::preflight::preflight;
use crate::run::rebase_phase::before_build;
use crate::run::taken_over;
use crate::run::verifyloop::verify_loop;
use crate::run::r#where::in_progress;
use crate::timings::{self, Command};

/// How `build` was asked to run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildOptions {
    pub push: bool,
    pub rebase: Option<RebaseMode>,
    pub in_worktree: bool,
    /// Publish the build to the publish target without asking (spec 009).
    pub publish: bool,
    /// Consent to replace what debaser did not publish, as the start check finds it.
    pub adopt: bool,
    /// `--accept-fixes`: the agent's fixes of the branches the run pushes
    /// count as accepted (spec 013, FR-017).
    pub accept_fixes: bool,
}

/// Starts a full run: preflight, fetch everything, reset the integration
/// branch to upstream, merge, verify, accept and finish (FR-005 to FR-011).
pub fn build(ctx: &mut Context, o: &BuildOptions) -> Result<Outcome> {
    let list = ctx.list_of()?.clone();
    require_version(&ctx.home)?;
    if let Some(busy) = load_run(&ctx.dir)? {
        return Err(in_progress(&busy));
    }
    if list.branch == list.upstream.branch || !valid_branch_name(&ctx.home, &list.branch) {
        return Err(Error::explained(
            format!("{} can't be the integration branch", list.branch),
            Vec::new(),
        ));
    }
    let remote = preflight(ctx, o.push)?;
    taken_over::check(ctx, &remote, &list)?;
    // Recorded resolutions were made for the last successful build's order (FR-024).
    if order_changed(ctx)? {
        ctx.progress(
            "note: the merge order changed since the last successful build; recorded conflict resolutions may not apply",
        );
    }
    // The publish start check refuses before anything is written, the build directory included (FR-013).
    let requested = o.publish || o.adopt;
    let seen = match &list.publish {
        Some(target) if requested => Some(publish_start_check(ctx, target, &remote, o.adopt)?),
        _ => None,
    };
    // The run works in the build directory, never in the checkout it was started
    // from (FR-001, FR-005): checked, and created when missing, after the
    // preflight refusals and the publish start check. The upstream fetch and the
    // recipe trust check come later and can still refuse, leaving a newly
    // created directory behind.
    ctx.repo = prepare(ctx)?;
    let repo = ctx.repo.clone();
    ctx.progress(&format!(
        "build directory {}; patch list {}",
        repo.display(),
        Paths::new(&ctx.dir).patch_list().display()
    ));
    let mut run = RunState::new(
        Command::Build,
        now_iso(),
        Start {
            tip: rev_parse(&repo, &format!("refs/heads/{}", list.branch)),
            head: head(&repo)?,
            branch: current_branch(&repo),
            artifact: None,
            tree: Some(repo.display().to_string()),
        },
        UpstreamTip {
            r#ref: format!("refs/remotes/{remote}/{}", list.upstream.branch),
            tip: String::new(),
            tracked: None,
            pin: None,
        },
        Phase::Merge { cursor: 0 },
    );
    run.push = o.push;
    // Kept for `continue`, as `push` is (FR-017).
    run.accept_fixes = o.accept_fixes;
    // The publish choices go with the run, so `continue` honors them (FR-006).
    if list.publish.is_some() {
        run.publish = Some(PublishRun {
            requested,
            adopt: o.adopt,
            seen,
        });
    }
    let mode = o.rebase.or(list.rebase).unwrap_or(RebaseMode::All);
    timings::resume(&mut run.timing, ms());
    // The view's plan comes from the recipe as last known; the run resolves it again after the fetch.
    let _ = load_recipe(ctx, None, true);
    live::begin(ctx, &run, live::stages_for(ctx, &run, mode != RebaseMode::Off))?;
    // The fetch pool's size: 8, or DEBASER_TEST_FETCH_JOBS (R15).
    let jobs = fetch_jobs(&ctx.env);
    fetch_all(ctx, &mut run, jobs)?;
    // Before the rebase phase or the reset below changes a ref.
    taken_over::recheck(ctx, &run, &list)?;
    let ctx: &Context = ctx;
    // With rebasing off, the moves to origin's copy below still belong to the fetch stage.
    let off = mode == RebaseMode::Off;
    if !off {
        end_fetch_stage(ctx, &mut run)?;
    }
    std::fs::create_dir_all(work(ctx))?;
    if let Some(installed) = install_path(ctx, &repo)?.filter(|p| p.exists()) {
        let start = Paths::new(&ctx.dir).start_artifact();
        std::fs::copy(&installed, &start)?;
        run.start.artifact = Some(start.display().to_string());
    }
    run.report_dir = new_report_dir(ctx, "")?;
    before_build(ctx, &mut run, mode, o.in_worktree)?;
    if off {
        end_fetch_stage(ctx, &mut run)?;
    }
    save(ctx, &mut run)?;
    let remote_branch = match &run.upstream.pin {
        Some(pin) => format!("upstream {}", pin.named()),
        None => format!("{remote}/{} ({})", list.upstream.branch, short(Some(&run.upstream.tip))),
    };
    ctx.progress(&format!("resetting {} to {remote_branch}", list.branch));
    if let Err(e) = must(&repo, &["checkout", "--quiet", "-B", &list.branch, &run.upstream.tip]) {
        // Nothing was reset: forget the run so the checkout is as it was.
        if let Some(start) = &run.start.artifact {
            let _ = std::fs::remove_file(start);
        }
        clear_run(&ctx.dir)?;
        return Err(e);
    }
    proceed(ctx, run)
}

/// Runs the phases from where the run is.
pub fn proceed(ctx: &Context, mut run: RunState) -> Result<Outcome> {
    if matches!(run.phase, Phase::Merge { .. }) {
        if let Some(stopped) = merge_loop(ctx, &mut run)? {
            return Ok(stopped);
        }
        run.phase = Phase::Verify {
            step: None,
            attempts: 0,
        };
        save(ctx, &mut run)?;
    }
    while matches!(run.phase, Phase::Verify { .. } | Phase::Accept { .. }) {
        if matches!(run.phase, Phase::Verify { .. }) {
            if let Some(stopped) = verify_loop(ctx, &mut run)? {
                return Ok(stopped);
            }
            run.phase = Phase::Accept { cursor: 0 };
            save(ctx, &mut run)?;
        }
        match accept_loop(ctx, &mut run)? {
            Accepted::Again => {
                // An acceptance fix reruns every step, builds and reruns the checks.
                run.phase = Phase::Verify {
                    step: None,
                    attempts: 0,
                };
                save(ctx, &mut run)?;
                continue;
            }
            Accepted::Stopped(outcome) => return Ok(*outcome),
            Accepted::Passed => {}
        }
        run.phase = Phase::Report;
        if ctx.list_of()?.publish.is_some() {
            run.verified = rev_parse(&ctx.repo, &format!("refs/heads/{}", ctx.list_of()?.branch));
        }
        save(ctx, &mut run)?;
    }
    finish(ctx, &mut run)
}
