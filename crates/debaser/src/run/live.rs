//! The live events a run sends beyond its items (port of `src/run/live.ts`):
//! its begin with the plan and estimate, the end of the fetch with the
//! upstream as fetched, new estimates as it goes, and the replay of a stopped
//! run for `continue`. Each does nothing without a sink.
//!
//! The timing history the estimates read is loaded once per command and kept
//! on the context (0.1.2 kept it per run state in a `WeakMap`); its planning
//! options stay empty, as 0.1.2's did.

use std::collections::BTreeMap;
use std::path::Path;

use crate::core::context::{Context, signal};
use crate::core::errors::Result;
use crate::core::paths::file_url;
use crate::core::runstate::RunState;
use crate::git::git::{git, rev_parse};
use crate::live::events::{BeginCommand, Links, RunEvent, Stage, StageState, Upstream};
use crate::live::state::{FromRun, Planning, from_run, live_estimate, stages_of};
use crate::plugins::harness::HarnessKind;
use crate::plugins::sources::parse::display;
use crate::run::common::ms;
use crate::timings::{self, Command, History};
use crate::views::list::patch_link;

/// The timing history, loaded the first time a live event needs it.
fn history(ctx: &Context) -> &History {
    ctx.live_history.get_or_init(|| timings::load_history(&ctx.dir))
}

fn step_names(ctx: &Context) -> Vec<String> {
    ctx.recipe
        .as_ref()
        .map(|r| r.steps.iter().map(|s| s.name.clone()).collect())
        .unwrap_or_default()
}

fn harness_kind(ctx: &Context) -> Result<Option<HarnessKind>> {
    Ok(ctx
        .list_of()?
        .harness
        .as_ref()
        .and_then(|h| h.command.kind.as_deref())
        .and_then(HarnessKind::from_name))
}

/// Whether the effective recipe has an after-build command (0.1.2's `afterBuildOf`).
fn after_build(ctx: &Context) -> bool {
    ctx.recipe.as_ref().is_some_and(|r| r.after_install().is_some())
}

fn begin_command(command: Command) -> BeginCommand {
    match command {
        Command::Build => BeginCommand::Build,
        Command::Rebase => BeginCommand::Rebase,
    }
}

/// Sends the run's estimate as it stands now.
pub fn send_estimate(ctx: &Context, run: &mut RunState) -> Result<()> {
    if ctx.sink.is_none() {
        return Ok(());
    }
    timings::tick(&mut run.timing, ms());
    let estimate = live_estimate(
        run,
        ctx.list_of()?,
        &step_names(ctx),
        history(ctx),
        &Planning::default(),
    );
    signal(ctx, RunEvent::Estimate { estimate });
    Ok(())
}

/// Sends fix-level attribution progress and grows the estimate for the
/// remaining candidate reruns when comparable history is available.
pub fn attribute_progress(
    ctx: &Context,
    run: &RunState,
    step: &str,
    patch: Option<String>,
    index: Option<usize>,
    total: Option<usize>,
) {
    if ctx.sink.is_none() {
        return;
    }
    signal(
        ctx,
        RunEvent::AttributeProgress {
            step: step.to_string(),
            patch,
            index,
            total,
        },
    );
    let history = history(ctx);
    let Ok(list) = ctx.list_of() else {
        return;
    };
    let mut estimate = live_estimate(run, list, &step_names(ctx), history, &Planning::default());
    let Some(total) = total else {
        signal(ctx, RunEvent::Estimate { estimate });
        return;
    };
    let remaining = match index {
        Some(index) => total.saturating_sub(index).saturating_add(1),
        None => total,
    };
    let upstream_prefix = format!("step:{step}:upstream:");
    let current_rerun = run
        .timing
        .items
        .iter()
        .filter(|(key, _)| key.starts_with(&upstream_prefix))
        .next_back()
        .map(|(_, duration)| *duration as f64);
    let per_patch = current_rerun.or_else(|| timings::attribute_rerun_latest(history, run.command));
    let stage_estimate = if run.timing.open.contains_key("attribute") {
        let keys = ["attribute".to_string()];
        timings::estimate(history, run.command, &keys, &timings::Items::new(), 0).total_ms
    } else {
        None
    };
    if run.timing.open.contains_key("attribute") {
        let prior_left = (estimate.left_ms.unwrap_or(0.0) - stage_estimate.unwrap_or(0.0)).max(0.0);
        let remaining_ms = if remaining > 0 {
            per_patch.map_or(0.0, |duration| duration * remaining as f64)
        } else {
            0.0
        };
        let left_ms = prior_left + remaining_ms;
        if estimate.total_ms.is_some() || remaining_ms > 0.0 {
            estimate.total_ms = Some(run.timing.active_ms as f64 + left_ms);
            estimate.left_ms = Some(left_ms);
        }
    }
    signal(ctx, RunEvent::Estimate { estimate });
}

/// The upstream as the view's header names it: how many commits it has beyond the last build.
pub fn upstream_of(ctx: &Context, run: &RunState, tip: &str) -> Result<Upstream> {
    let list = ctx.list_of()?;
    let base = run
        .start
        .tip
        .clone()
        .or_else(|| rev_parse(&ctx.repo, &format!("refs/heads/{}", list.branch)));
    let count = match base {
        Some(base) if !base.is_empty() && !tip.is_empty() => git(
            &ctx.repo,
            &["rev-list", "--count", "--no-merges", &format!("{base}..{tip}")],
        )
        .stdout_text(),
        _ => "0".into(),
    };
    Ok(Upstream {
        name: format!("{}/{}", ctx.upstream_remote()?, list.upstream.branch),
        tip: tip.to_string(),
        new_commits: count.trim().parse().unwrap_or(0),
    })
}

/// `origin`'s push URL as `host/owner/repo`: 0.1.2's
/// `replace(/^https?:\/\/|^git@|\.git$/g, "").replace(":", "/")`.
fn fork_path(url: &str) -> String {
    let url = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("git@"))
        .unwrap_or(url);
    url.strip_suffix(".git").unwrap_or(url).replacen(':', "/", 1)
}

/// Each patch's page, as `list` links it.
pub fn patch_links(ctx: &Context) -> Result<Links> {
    let snap = ctx.snapshot()?;
    let fork = snap
        .has_remote("origin")
        .then(|| fork_path(snap.remote_url("origin", true).unwrap_or("").trim()));
    let mut links = Links::new();
    for p in &ctx.list_of()?.patches {
        if let Some(url) = patch_link(&p.source, fork.as_deref()) {
            links.insert(display(&p.source), url);
        }
    }
    Ok(links)
}

/// Each step's log, for its name in the view.
pub fn step_links(ctx: &Context, run: &RunState) -> Links {
    if run.report_dir.is_empty() {
        return Links::new();
    }
    step_names(ctx)
        .into_iter()
        .map(|step| {
            let log = Path::new(&run.report_dir).join("steps").join(format!("{step}.log"));
            (step, file_url(&log.display().to_string()))
        })
        .collect()
}

/// Starts the live events of a new run, before its fetch.
pub fn begin(ctx: &Context, run: &RunState, stages: Vec<Stage>) -> Result<()> {
    if ctx.sink.is_none() {
        return Ok(());
    }
    let list = ctx.list_of()?;
    let remote = ctx.upstream_remote()?;
    let known = rev_parse(&ctx.repo, &format!("refs/remotes/{remote}/{}", list.upstream.branch)).unwrap_or_default();
    let steps = step_names(ctx);
    let mut items = BTreeMap::new();
    if run.command == Command::Build {
        items.insert(Stage::Merge, list.patches.iter().map(|p| display(&p.source)).collect());
        if !steps.is_empty() {
            items.insert(Stage::Verify, steps.clone());
        }
        items.insert(
            Stage::Accept,
            list.patches
                .iter()
                .filter(|p| p.acceptance.is_some())
                .map(|p| display(&p.source))
                .collect(),
        );
    }
    let history = history(ctx);
    signal(
        ctx,
        RunEvent::Begin {
            command: begin_command(run.command),
            rebase_run: run.command == Command::Rebase,
            branch: list.branch.clone(),
            upstream: upstream_of(ctx, run, &known)?,
            stages,
            items,
            estimate: live_estimate(run, list, &steps, history, &Planning::default()),
            links: patch_links(ctx)?,
            harness: harness_kind(ctx)?,
            harness_median_ms: timings::harness_median(history, run.command),
            elapsed_ms: 0,
        },
    );
    signal(
        ctx,
        RunEvent::Stage {
            stage: Stage::Fetch,
            state: StageState::Start,
            summary: None,
            upstream: None,
            ms: None,
            links: None,
        },
    );
    Ok(())
}

/// Ends the fetch stage with the upstream it fetched; `patches` is how many
/// patches a build fetched (`None` for a rebase run).
pub fn fetched(ctx: &Context, run: &mut RunState, patches: Option<usize>) -> Result<()> {
    if ctx.sink.is_none() {
        return Ok(());
    }
    let upstream = upstream_of(ctx, run, &run.upstream.tip.clone())?;
    let n = upstream.new_commits;
    let commits = format!("{n} upstream commit{}", if n == 1 { "" } else { "s" });
    let summary = match patches {
        None => commits,
        Some(p) => format!("{commits}, {p} {}", if p == 1 { "patch" } else { "patches" }),
    };
    signal(
        ctx,
        RunEvent::Stage {
            stage: Stage::Fetch,
            state: StageState::Done,
            summary: Some(summary),
            upstream: Some(upstream),
            ms: None,
            links: None,
        },
    );
    send_estimate(ctx, run)
}

/// Replays a stopped run's events before it goes on (`continue`, or `rebase`
/// for `continue --skip-branch` of a rebase run).
pub fn replay(ctx: &Context, run: &RunState, command: BeginCommand) -> Result<()> {
    if ctx.sink.is_none() {
        return Ok(());
    }
    let mut links = patch_links(ctx)?;
    if run.command != Command::Rebase {
        links.extend(step_links(ctx, run));
    }
    let events = from_run(
        run,
        ctx.list_of()?,
        &step_names(ctx),
        &FromRun {
            history: Some(history(ctx).clone()),
            command: Some(command),
            upstream: Some(upstream_of(ctx, run, &run.upstream.tip)?),
            links: Some(links),
            after_build: after_build(ctx),
            install: ctx
                .recipe
                .as_ref()
                .and_then(|r| r.dependencies.as_ref())
                .map(|d| d.step.clone()),
            harness: Some(harness_kind(ctx)?),
        },
    );
    for e in events {
        signal(ctx, e);
    }
    Ok(())
}

/// The stages a run shows; `rebasing` when a build rebases own branches first.
pub fn stages_for(ctx: &Context, run: &RunState, rebasing: bool) -> Vec<Stage> {
    stages_of(run, after_build(ctx), Some(rebasing))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fork_path_drops_the_scheme_and_git_suffix_and_turns_the_first_colon_into_a_slash() {
        assert_eq!(fork_path("git@github.com:me/widget.git"), "github.com/me/widget");
        assert_eq!(fork_path("https://github.com/me/widget.git"), "github.com/me/widget");
        assert_eq!(fork_path("http://github.com/me/widget"), "github.com/me/widget");
        assert_eq!(fork_path("ssh://git@host:22/me/w.git"), "ssh///git@host:22/me/w");
        assert_eq!(fork_path("file:///tmp/me/widget.git"), "file////tmp/me/widget");
    }
}
