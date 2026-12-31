//! Finishing a successful run (port of `src/run/finish.ts`; FR-008a, FR-010,
//! FR-011): installing the artifact with its `.prev` copy, the
//! `<branch>-prev` backup, the after-install command, the pushes, the report,
//! the timings and the summary.

use std::path::Path;

use crate::cli::outcome::Outcome;
use crate::core::clock::now_iso;
use crate::core::context::Context;
use crate::core::errors::{Exit, Result};
use crate::core::patchlist::PublishTarget;
use crate::core::paths::{relative, resolve};
use crate::core::runstate::{FixBy, Publication, PublishOutcome, PublishRun, RunState, Seen, clear_run};
use crate::git::git::{branch_exists, must, rev_parse};
use crate::live::events::{Stage, StageState};
use crate::publish::record::{self, BuildRecord};
use crate::publish::{Adopt, Consent};
use crate::rebase::fix_block;
use crate::rebase::own_block::{self, RunKind};
use crate::rebase::push::{push_build, record_build_push, retry_command};
use crate::report::report::{InstalledArtifact, write_report};
use crate::run::common::{
    ask, end_item, install_path, ms, replace_file, run_name_mode, run_names, short, stage, start_item,
};
use crate::run::end::end_run;
use crate::run::ending::{self, Extra};
use crate::run::rebase_phase::offer_push;
use crate::run::taken_over;
use crate::steps::run::{StepRun, run_step};
use crate::timings::{self, history_run};
use crate::views::names::Names;

/// Adds a finished run to the timings history; a history that can't be
/// written is a warning, the run's outcome stands (FR-048).
pub fn record_timings(ctx: &Context, run: &mut RunState) {
    timings::tick(&mut run.timing, ms());
    let finished = history_run(&run.timing, run.command, false, now_iso());
    if let Err(e) = timings::record(&ctx.dir, finished) {
        ctx.progress(&format!("warning: could not record timings: {e}"));
    }
}

/// Ends a fully successful run (FR-008a, FR-010, FR-011): installs the build
/// output with the replaced copy kept as `.prev`, moves `<branch>-prev` to the
/// run's start, runs the after-install command and pushes when asked.
pub fn finish(ctx: &Context, run: &mut RunState) -> Result<Outcome> {
    let repo = ctx.repo.clone();
    let list = ctx.list_of()?.clone();
    let recipe = ctx.recipe_of()?;
    let target = install_path(ctx, &repo)?;
    let output = recipe
        .artifact
        .as_ref()
        .and_then(|a| a.path.as_deref())
        .filter(|p| !p.is_empty())
        .map(|p| resolve(&repo, Path::new(p)));
    let after_install = recipe.after_install().map(<[String]>::to_vec);
    // The build every step and check passed: what a publish publishes, even
    // if the after-build command commits on the integration branch (SC-002).
    let verified = run
        .verified
        .clone()
        .or_else(|| rev_parse(&repo, &format!("refs/heads/{}", list.branch)))
        .unwrap_or_default();
    let mut warnings: Vec<String> = Vec::new();
    let pushed = offer_push(ctx, run)?;
    // The installed copy changes only now, after every check passed.
    let mut installed: Option<String> = None;
    let mut previous: Option<String> = None;
    if let (Some(target), Some(output)) = (&target, &output) {
        if output.exists() {
            replace_file(output, target)?;
            installed = Some(target.display().to_string());
            let prev = format!("{}.prev", target.display());
            match run.start.artifact.as_deref().filter(|a| Path::new(a).exists()) {
                Some(start) => {
                    replace_file(Path::new(start), Path::new(&prev))?;
                    previous = Some(prev);
                }
                None => {
                    let _ = std::fs::remove_file(&prev);
                }
            }
        } else {
            warnings.push(format!(
                "warning: the build output {} does not exist; nothing was installed",
                relative(&repo, output)
            ));
        }
    }
    for w in &warnings {
        ctx.progress(w);
    }
    // The backups are the run's start, both halves, so a rollback never mixes builds.
    let prev_branch = format!("{}-prev", list.branch);
    match &run.start.tip {
        Some(tip) => {
            must(&repo, &["branch", "-f", &prev_branch, tip])?;
        }
        None if branch_exists(&repo, &prev_branch) => {
            must(&repo, &["branch", "-D", &prev_branch])?;
        }
        None => {}
    }
    taken_over::settle(&repo, &list.branch);
    let built = match &installed {
        Some(path) => relative(&repo, Path::new(path)),
        None => list.branch.clone(),
    };
    let names = run_names(ctx, run_name_mode(ctx));
    // The agent fixes to review (spec 013, FR-013), then what is left to do
    // for own branches, with copyable commands (spec 011, FR-013).
    let mut block = fix_block::run_lines(ctx, run, &names);
    block.extend(own_block::run_lines(ctx, run, RunKind::Build, &names));
    let mut lines = summary(run, &built, &block, &names);
    lines.extend(warnings.iter().map(|w| format!("  {w}")));
    lines.extend(pushed.lines.iter().cloned());
    let mut after_build_failed = false;
    let mut reason: Vec<String> = Vec::new();
    let mut code = if pushed.refused { Exit::Usage } else { Exit::Ok };
    if pushed.refused {
        reason.push("a push of a rebased branch was refused".into());
    }
    if let Some(command) = &after_install {
        start_item(run, "after-build");
        stage(ctx, Stage::AfterBuild, StageState::Start, None);
        ctx.progress(&format!("running after-build command: {}", command.join(" ")));
        let echo = |b: &[u8]| ctx.echo(b);
        let log = Path::new(&run.report_dir).join("steps").join("after-build.log");
        let ok = run_step(
            command,
            &StepRun {
                cwd: &repo,
                log: &log,
                env: &ctx.env,
                echo: Some(&echo),
                timeout: None,
            },
        )?;
        end_item(run, "after-build", 0);
        stage(
            ctx,
            Stage::AfterBuild,
            StageState::Done,
            Some(if ok { "passed" } else { "failed" }),
        );
        lines.push(if ok {
            "after-build command: passed".into()
        } else {
            "warning: the after-build command failed; the build itself succeeded".into()
        });
        after_build_failed = !ok;
    }
    run.branch_push = None;
    if run.push {
        start_item(run, "push");
        stage(ctx, Stage::Push, StageState::Start, None);
        ctx.progress(&format!("pushing {} to origin", list.branch));
        let log = Path::new(&run.report_dir).join("push.log");
        let pushed = push_build(&repo, &list.branch, None, &log);
        end_item(run, "push", 0);
        let done = if pushed.pushed {
            format!("pushed {}", list.branch)
        } else {
            format!("push of {} failed", list.branch)
        };
        stage(ctx, Stage::Push, StageState::Done, Some(&done));
        if pushed.pushed {
            lines.push(format!("pushed {} to origin", names.build_branch()));
        } else {
            // The reason once, git's whole output in the log (spec 013, FR-008).
            let why = pushed.reason.clone().unwrap_or_default();
            let log = pushed.log.clone().unwrap_or_else(|| "see the report".into());
            lines.push(format!(
                "push of {} to origin failed: {why} ({log})",
                names.build_branch()
            ));
            lines.push(format!("  retry: {}", retry_command(&list.branch)));
            reason.push(format!("the push of {} to origin failed", list.branch));
            code = Exit::Usage;
        }
        run.branch_push = Some(pushed);
    }
    // The build branch waits for a push only after a failed one (research R6).
    record_build_push(&repo, run.branch_push.as_ref());
    // Publishing comes last, after the build is installed and pushed (FR-005, FR-017).
    if let Some(publish_to) = list.publish.clone() {
        // A recipe that names an artifact must have installed it: only then is the run fully successful.
        let not_installed = target.is_some() && output.is_some() && installed.is_none();
        let publication = publish_step(ctx, run, &verified, &publish_to, not_installed)?;
        let line = publication.line();
        if publication.exit() != Exit::Ok {
            reason.push(if publication.outcome == PublishOutcome::Refused {
                format!(
                    "the publish to {} was refused: it has commits debaser did not publish",
                    publish_to.display()
                )
            } else {
                format!("the publish to {} failed", publish_to.display())
            });
            code = publication.exit();
        }
        lines.push(line);
        run.publication = Some(publication);
    }
    // The report and result.json carry the final exit code, push included.
    let artifact = InstalledArtifact {
        installed: installed.clone(),
        previous,
    };
    let handoffs = write_report(ctx, run, code, &reason, Some(&artifact), &names)?;
    lines.extend(handoffs.iter().map(|p| format!("  handoff: {p}")));
    clear_run(&ctx.dir)?;
    if let Some(start) = &run.start.artifact {
        let _ = std::fs::remove_file(start);
    }
    record_timings(ctx, run);
    // What the card shows of the details: what needs the user, briefly (spec 013).
    let extra = Extra {
        failed: (code != Exit::Ok).then(|| reason.join("; ")),
        after_build_failed,
        report: Path::new(&run.report_dir).join("report.md").display().to_string(),
        handoffs: handoffs.len() as u32,
        published: None,
    };
    let ending = ending::of_run(ctx, run, RunKind::Build, &extra, &names);
    let outcome = Outcome {
        ending: Some(ending),
        handoffs: Some(handoffs.len() as u32),
        artifact: installed,
        ..Outcome::new(code, lines)
    };
    Ok(end_run(ctx, run, outcome))
}

/// The publish step of a finished run (spec 009): publishes the build `built`
/// with the run's choices, then records it as the last one debaser finished
/// (an interrupted publish leaves the record of the build before). The record
/// and `refs/debaser/last_build` go by the integration branch tip as it is now,
/// after the after-build command, so `debaser publish` accepts that tip and
/// publishes `built` (FR-008, SC-002). What goes wrong here is the
/// publication's outcome: the build is installed already and the run must
/// still end cleanly (FR-017). Only a question that cannot be answered is an
/// error, as the push question's is.
fn publish_step(
    ctx: &Context,
    run: &mut RunState,
    built: &str,
    target: &PublishTarget,
    not_installed: bool,
) -> Result<Publication> {
    let asked = run.publish.clone().unwrap_or(PublishRun {
        requested: false,
        adopt: false,
        seen: None,
    });
    let repo = ctx.repo.as_path();
    let built = built.to_string();
    let unpublished = |outcome: PublishOutcome, why: String| Publication {
        outcome,
        remote: target.remote().to_string(),
        branch: target.branch.clone(),
        build: built.clone(),
        head: None,
        commit: None,
        foreign: 0,
        reason: Some(why),
        no_terminal: false,
    };
    // A publish that cannot even start: failed when the run asked for it,
    // with its stage shown as failed (FR-021); not requested otherwise.
    let cannot = |run: &mut RunState, why: String| {
        if !asked.requested {
            return unpublished(PublishOutcome::NotRequested, why);
        }
        start_item(run, "publish");
        stage(ctx, Stage::Publish, StageState::Start, None);
        stage(ctx, Stage::Publish, StageState::Done, Some("failed"));
        end_item(run, "publish", 0);
        unpublished(PublishOutcome::Failed, why)
    };
    // Not fully successful: nothing is recorded as publishable, nothing is published (FR-005).
    if not_installed {
        return Ok(cannot(
            run,
            "the build output was not installed, so the build is not published".to_string(),
        ));
    }
    let build = match BuildRecord::of_run(ctx, run, &built) {
        Ok(build) => build,
        Err(e) => return Ok(cannot(run, format!("cannot record the build: {e}"))),
    };
    let branch = ctx.list_of().map(|l| l.branch.clone()).unwrap_or_default();
    let tip = rev_parse(repo, &format!("refs/heads/{branch}")).unwrap_or_else(|| built.clone());
    if let Err(e) = record::save(&ctx.dir, &tip, &build) {
        ctx.progress(&format!("warning: cannot record the build for debaser publish: {e}"));
    }
    let prev = run.start.tip.clone().unwrap_or_default();
    record::prune(&ctx.dir, record::KEEP, &[&tip, &prev]);
    let consent = Consent {
        requested: asked.requested,
        adopt: if asked.adopt {
            Adopt::Seen(asked.seen.clone().unwrap_or(Seen::Absent))
        } else {
            Adopt::No
        },
        terminal: ctx.asker.terminal(),
    };
    let publication = crate::publish::publish(ctx, &build, target, &consent, &mut RunHooks { ctx, run })?;
    if !record::set_built(repo, &tip) {
        ctx.progress(&format!(
            "warning: cannot record the build for debaser publish: {} was not updated",
            crate::git::refs::built()
        ));
    }
    Ok(publication)
}

/// A run's side of a publish: its questions pause the run's clock, and the
/// publish, once it begins, is timed as the run's `publish` item (FR-021).
struct RunHooks<'a> {
    ctx: &'a Context,
    run: &'a mut RunState,
}

impl crate::publish::Hooks for RunHooks<'_> {
    fn ask(&mut self, q: &crate::ask::Question) -> Result<crate::ask::Answer> {
        ask(self.ctx, self.run, q)
    }

    fn begin(&mut self) {
        start_item(self.run, "publish");
    }

    fn end(&mut self) {
        end_item(self.run, "publish", 0);
    }
}

/// The events of `kind`, as `(patch, detail)`.
fn of<'r>(run: &'r RunState, kind: &'r str) -> impl Iterator<Item = (&'r str, &'r str)> + 'r {
    run.events.iter().filter(move |e| e.kind == kind).map(|e| {
        (
            e.patch.as_deref().unwrap_or("undefined"),
            e.detail.as_deref().unwrap_or("undefined"),
        )
    })
}

/// A note or warning of several lines (a divergence's block, spec 008): its
/// first line after `head`, each further line indented under it, one entry
/// each, so no entry of a card holds a line break.
fn spread(head: &str, detail: &str) -> Vec<String> {
    let mut lines = detail.split('\n');
    let mut out = vec![format!("{head}{}", lines.next().unwrap_or(""))];
    out.extend(lines.map(|l| format!("    {l}")));
    out
}

/// The summary of a finished build: what was built, rebased, merged, skipped
/// and fixed, warnings and notes, the own-branch `block` (spec 011) and the
/// report. A move to origin's copy is stated once, in the block (spec 013,
/// FR-008).
fn summary(run: &RunState, built: &str, block: &[String], names: &Names) -> Vec<String> {
    let n = run.merged.len();
    let mut out = vec![format!(
        "debaser: built {built} on upstream {} with {n} {}",
        run.upstream.named(),
        if n == 1 { "patch" } else { "patches" }
    )];
    out.extend(
        crate::rebase::push::lines(run.rebased.as_deref().unwrap_or_default(), false, names)
            .iter()
            .map(|l| format!("  {l}")),
    );
    out.extend(of(run, "rebase-note").map(|(_, d)| format!("  note: {d}")));
    out.extend(run.merged.iter().map(|p| {
        format!(
            "  merged {} {} {}",
            names.patch(&p.source),
            short(Some(&p.commit)),
            p.description
        )
    }));
    let named = |kind: &'static str| {
        run.events
            .iter()
            .filter(move |e| e.kind == kind)
            .map(|e| e.patch.clone().or_else(|| e.step.clone()).unwrap_or_default())
    };
    out.extend(
        named("skipped-merged").map(|p| format!("  skipped {p}: merged upstream, it can be removed from the list")),
    );
    out.extend(named("skipped-contained").map(|p| format!("  skipped {p}: already contained")));
    out.extend(named("agent-resolved").map(|p| format!("  agent resolved the conflict in {p}")));
    out.extend(run.fixes.iter().map(|f| {
        format!(
            "  {} fix {} for {}",
            if f.by == FixBy::Agent { "agent" } else { "user" },
            short(Some(&f.commit)),
            match &f.acceptance {
                Some(patch) => format!("the acceptance check of {patch}"),
                None => f.step.clone(),
            }
        )
    }));
    out.extend(run.events.iter().filter(|e| e.kind == "flaky").map(|e| {
        let what = match &e.patch {
            Some(patch) => format!("the acceptance check of {patch}"),
            None => e.step.clone().unwrap_or_else(|| "undefined".into()),
        };
        format!(
            "  warning: {what} failed once and passed when run again; it may be flaky ({})",
            e.detail.as_deref().unwrap_or("undefined")
        )
    }));
    out.extend(of(run, "closed-warning").map(|(p, d)| format!("  warning: {p} {d}")));
    out.extend(of(run, "base-warning").map(|(_, d)| format!("  warning: {d}")));
    out.extend(of(run, "warning").flat_map(|(p, d)| spread(&format!("  warning: {p}: "), d)));
    out.extend(of(run, "note").flat_map(|(p, d)| spread(&format!("  note: {p}: "), d)));
    out.extend(block.iter().cloned());
    out.push(format!(
        "  report: {}",
        Path::new(&run.report_dir).join("report.md").display()
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::runstate::{Event, Phase, Start, UpstreamTip};
    use crate::timings::Command;

    /// Spec 008: a note or warning of several lines prints its first line as
    /// before and each further line indented under it, one entry each.
    #[test]
    fn a_warning_of_several_lines_prints_each_further_line_indented_under_it() {
        let mut run = RunState::new(
            Command::Build,
            "t".into(),
            Start::default(),
            UpstreamTip::default(),
            Phase::Report,
        );
        run.report_dir = "/r".into();
        run.events.push(Event {
            kind: "warning".into(),
            patch: Some("one".into()),
            step: None,
            detail: Some("local branch and origin/one have diverged; using the local branch\nlocal only: 4c5d6e7 Fix it\ntake: x".into()),
        });
        run.events.push(Event {
            kind: "note".into(),
            patch: Some("two".into()),
            step: None,
            detail: Some("a note".into()),
        });
        let block = [
            "  warning: one: local branch and origin/one have diverged; using the local branch".to_string(),
            "    local only: 4c5d6e7 Fix it".into(),
            "    take: x".into(),
            "  note: two: a note".into(),
        ];
        let lines = summary(&run, "dist/widget", &[], &Names::plain());
        let at = lines.iter().position(|l| l == &block[0]).expect("the warning");
        assert_eq!(lines[at..at + 4], block);
        assert!(lines.iter().all(|l| !l.contains('\n')));
        // Spec 013: the short ending counts them; the details state them.
        let e = crate::run::ending::of_parts(
            &run,
            RunKind::Build,
            &Extra::default(),
            &Names::plain(),
            &[],
            &Default::default(),
        );
        let needs: Vec<&str> = e.needs.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(needs, ["2 notes and warnings in the details"]);
    }

    /// Spec 011, FR-013: the own-branch block right before `report:`; the
    /// move is stated once, in the block (spec 013, FR-008).
    #[test]
    fn the_own_branch_block_comes_right_before_the_report_and_states_the_move_once() {
        use crate::core::patchlist::Source;
        use crate::core::runstate::{PlannedPatch, Replaced};
        let mut run = RunState::new(
            Command::Build,
            "t".into(),
            Start::default(),
            UpstreamTip::default(),
            Phase::Report,
        );
        run.report_dir = "/r".into();
        run.plan.push(PlannedPatch {
            substitution: None,
            source: Source::Branch { name: "b".into() },
            display: "b".into(),
            description: String::new(),
            commit: Some("2".repeat(40)),
            r#ref: "refs/heads/b".into(),
            pr_link: None,
            pr_body: None,
            pr_state: None,
            pin: None,
            acceptance: None,
            skip: None,
            merge: None,
            older: Some("1".repeat(40)),
            replaced: Some(Replaced {
                local: "1".repeat(40),
                origin: "2".repeat(40),
                worktree: None,
            }),
            held: None,
            divergence: None,
        });
        run.events.push(Event {
            kind: "note".into(),
            patch: Some("b".into()),
            step: None,
            detail: Some("a note".into()),
        });
        let block = [
            "  own branches:".to_string(),
            "    b: took origin's copy (1111111 to 2222222)".into(),
            "      undo:".into(),
            "        git branch -f b 1111111".into(),
        ];
        let lines = summary(&run, "dist/widget", &block, &Names::plain());
        // Spec 013, FR-008: the move is stated once, in the block.
        assert!(!lines.iter().any(|l| l.contains("took origin's copy of")), "{lines:#?}");
        let n = lines.len();
        assert_eq!(lines[n - 5..n - 1], block);
        assert_eq!(lines[n - 6], "  note: b: a note");
        assert_eq!(lines[n - 1], "  report: /r/report.md");
        assert!(!lines[..n - 5].iter().any(|l| l.contains("undo")), "{lines:#?}");
        // Without an entry, the summary is as before.
        assert_eq!(summary(&run, "dist/widget", &[], &Names::plain()).len(), n - 4);
    }
}
