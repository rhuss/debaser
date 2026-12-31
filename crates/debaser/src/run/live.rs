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
use crate::live::events::{AttributePhase, BeginCommand, Links, RunEvent, Stage, StageState, Upstream};
use crate::live::state::{FromRun, Planning, from_run, live_estimate, stages_of};
use crate::live::term::Tone;
use crate::plugins::harness::HarnessKind;
use crate::plugins::sources::parse::display;
use crate::run::common::ms;
use crate::timings::{self, Command, History};
use crate::views::list::kind_tone;
use crate::views::names::{NameMode, Names};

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

/// The run an attribution is about to start (spec 016), for the `attribute` row.
#[derive(Debug, Clone, Default)]
pub struct Trying {
    /// `None` before the first run.
    pub phase: Option<AttributePhase>,
    pub patch: Option<String>,
    /// The other patch of a pair.
    pub other: Option<String>,
    /// The run's place among the most the phase can take, one-based.
    pub place: Option<(usize, usize)>,
    /// How many runs the phase can still take, this one included, when that is
    /// not what `place` leaves: some of them ran before.
    pub left: Option<usize>,
    /// Whether it runs only the failing files.
    pub narrowed: bool,
    /// How long this attribution's latest run of the same kind took.
    pub latest: Option<f64>,
}

/// Sends an attribution's progress, and the estimate with the runs still
/// possible in its phase (FR-013). Before the first full run the latest
/// plain-upstream rerun stands in for it; before the first narrowed one
/// nothing is guessed.
pub fn attribute_progress(ctx: &Context, run: &RunState, step: &str, trying: Trying) {
    if ctx.sink.is_none() {
        return;
    }
    let (index, total) = trying.place.unzip();
    signal(
        ctx,
        RunEvent::AttributeProgress {
            step: step.to_string(),
            phase: trying.phase,
            patch: trying.patch,
            other: trying.other,
            index,
            total,
        },
    );
    let history = history(ctx);
    let Ok(list) = ctx.list_of() else {
        return;
    };
    let mut estimate = live_estimate(run, list, &step_names(ctx), history, &Planning::default());
    if trying.phase.is_some() && run.timing.open.contains_key("attribute") {
        let upstream_prefix = format!("step:{step}:upstream:");
        let upstream = run
            .timing
            .items
            .iter()
            .rfind(|(key, _)| !trying.narrowed && key.starts_with(&upstream_prefix))
            .map(|(_, duration)| *duration as f64);
        let after_place = |(index, total): (usize, usize)| total.saturating_sub(index) + 1;
        let runs = trying.left.or(trying.place.map(after_place)).unwrap_or(1);
        let runs_ms = trying.latest.or(upstream).map_or(0.0, |ms| ms * runs as f64);
        // The runs stand in for what history says of the whole stage.
        let keys = ["attribute".to_string()];
        let stage_ms = timings::estimate(history, run.command, &keys, &timings::Items::new(), 0).total_ms;
        let left_ms = (estimate.left_ms.unwrap_or(0.0) - stage_ms.unwrap_or(0.0)).max(0.0) + runs_ms;
        if estimate.total_ms.is_some() || runs_ms > 0.0 {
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

/// Each patch's page, as `list` links it, origin's found as every name
/// finds it (spec 013, research R11).
pub fn patch_links(ctx: &Context) -> Result<Links> {
    let list = ctx.list_of()?;
    let names = Names::new(NameMode::Plain, list, ctx.snapshot()?);
    Ok(list
        .patches
        .iter()
        .filter_map(|p| {
            let shown = display(&p.source);
            names.patch_page(&shown).map(|url| (shown, url))
        })
        .collect())
}

/// Each patch's color by its kind, as `list` colors it (spec 013, FR-020).
pub fn patch_tones(ctx: &Context) -> Result<BTreeMap<String, Tone>> {
    Ok(ctx
        .list_of()?
        .patches
        .iter()
        .map(|p| (display(&p.source), kind_tone(&p.source)))
        .collect())
}

/// The rebase stage's own branches that are no patch display (the head
/// branch of an own PR): blue, linked to their page on origin (spec 013).
pub fn branch_marks(ctx: &Context, branches: &[String]) -> Result<()> {
    if ctx.sink.is_none() {
        return Ok(());
    }
    let (links, tones) = own_marks(ctx, branches)?;
    if tones.is_empty() {
        return Ok(());
    }
    signal(
        ctx,
        RunEvent::Stage {
            stage: Stage::Rebase,
            state: StageState::Start,
            summary: None,
            upstream: None,
            ms: None,
            links: Some(links),
            tones: Some(tones),
        },
    );
    Ok(())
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
            tones: patch_tones(ctx)?,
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
            tones: None,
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
            tones: None,
        },
    );
    send_estimate(ctx, run)
}

/// The links and colors of `branches` that are no patch display (the head
/// branch of an own PR): blue, linked to their page on origin.
fn own_marks(ctx: &Context, branches: &[String]) -> Result<(Links, BTreeMap<String, Tone>)> {
    let list = ctx.list_of()?;
    let names = Names::new(NameMode::Plain, list, ctx.snapshot()?);
    let shown: Vec<&str> = names.displays().collect();
    let others: Vec<&String> = branches.iter().filter(|b| !shown.contains(&b.as_str())).collect();
    let links: Links = others
        .iter()
        .filter_map(|b| names.branch_page(b).map(|url| ((*b).clone(), url)))
        .collect();
    let tones: BTreeMap<String, Tone> = others.iter().map(|b| ((*b).clone(), Tone::Blue)).collect();
    Ok((links, tones))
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
    // The rebase stage's own branches keep the color and link they had
    // before the stop (spec 013, FR-018).
    let mut tones = patch_tones(ctx)?;
    let mut branches: Vec<String> = run.rebased.iter().flatten().map(|r| r.branch.clone()).collect();
    if let crate::core::runstate::Phase::Rebase { targets, .. } = &run.phase {
        branches.extend(targets.iter().map(|t| t.branch.clone()));
    }
    let (own_links, own_tones) = own_marks(ctx, &branches)?;
    links.extend(own_links);
    tones.extend(own_tones);
    let events = from_run(
        run,
        ctx.list_of()?,
        &step_names(ctx),
        &FromRun {
            history: Some(history(ctx).clone()),
            command: Some(command),
            upstream: Some(upstream_of(ctx, run, &run.upstream.tip)?),
            links: Some(links),
            tones: Some(tones),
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

    /// Spec 013, research R11: the view finds origin's page as every name
    /// does (`Names`), so `ssh://` URLs and upper case resolve too; only
    /// github.com has pages.
    #[test]
    fn origins_page_is_found_from_any_url_form_and_only_on_github() {
        use crate::core::patchlist::{Upstream, create};
        use crate::git::remotes::repository_of;
        let list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        let origin = |url: &str| {
            Names::of_target(NameMode::Plain, &repository_of(url), &list)
                .origin()
                .map(String::from)
        };
        for url in [
            "git@github.com:me/widget.git",
            "https://github.com/me/widget.git",
            "http://github.com/me/widget",
            "ssh://git@github.com/Me/widget",
        ] {
            assert_eq!(origin(url).as_deref(), Some("https://github.com/me/widget"), "{url}");
        }
        assert_eq!(origin("ssh://git@host:22/me/w.git"), None);
        assert_eq!(origin("file:///tmp/me/widget.git"), None);
    }
}
