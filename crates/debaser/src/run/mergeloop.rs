//! The merge phase (port of `src/run/mergeloop.ts`).

use crate::cli::outcome::Outcome;
use crate::core::context::{Context, signal};
use crate::core::errors::{Error, Exit, Result};
use crate::core::runstate::{BuildPatch, Conflict, ConflictBy, HarnessTask, Phase, RunState, Skip};
use crate::core::text::{js_round, js_trim};
use crate::git::git::{head, is_ancestor};
use crate::git::merge::{commit_merge, merge_in_progress, merge_no_ff, merge_tree_check, unmerged_files};
use crate::live::events::{ItemState, RunEvent, Stage, StageState};
use crate::run::common::{end_item, event, merge_message, save, stage, start_item};
use crate::run::harness_merge::{Resolution, resolve_conflict};
use crate::run::live::send_estimate;
use crate::run::stop::{ConflictPatch, agent_route, conflict_hint, stop};
use crate::run::stop_view::{ByHand, Command, Detail, StopView};

/// The merge phase's cursor: the plan entry merged next.
fn cursor(run: &RunState) -> usize {
    run.merge_cursor()
}

/// Sends a merge item's state.
pub fn merge_item(ctx: &Context, id: &str, state: ItemState, outcome: Option<&str>, detail: Option<String>) {
    signal(
        ctx,
        RunEvent::Item {
            stage: Stage::Merge,
            id: id.to_string(),
            state,
            outcome: outcome.map(String::from),
            detail,
            ms: None,
        },
    )
}

/// Records the merge (or skip) of `run.plan[index]` and moves on.
pub fn advance(ctx: &Context, run: &mut RunState, index: usize, kind: &str) -> Result<()> {
    let display = run.plan[index].display.clone();
    // The merge's own time: the harness calls resolving its conflict are timed apart.
    let harness_ms: f64 = run
        .harness
        .uses
        .iter()
        .filter(|u| u.kind == HarnessTask::Conflict && u.patch.as_deref() == Some(&display))
        .map(|u| u.seconds * 1000.0)
        .sum();
    end_item(run, &format!("merge:{display}"), js_round(harness_ms).max(0) as u64);
    let skipped = kind == "skipped-merged" || kind == "skipped-contained";
    if !skipped {
        let p = &run.plan[index];
        run.merged.push(BuildPatch {
            source: display.clone(),
            commit: p.commit.clone().unwrap_or_default(),
            description: p.description.clone(),
        });
        run.plan[index].merge = Some(head(&ctx.repo)?);
    }
    event(&mut run.events, kind, Some(&display), None, None);
    run.phase = Phase::Merge { cursor: index + 1 };
    save(ctx, run)?;
    let state = if skipped { ItemState::Skipped } else { ItemState::Done };
    merge_item(ctx, &display, state, Some(kind), None);
    send_estimate(ctx, run)
}

/// Marks the last conflict of `display` as resolved by `by`.
pub fn resolved(run: &mut RunState, display: &str, by: ConflictBy) {
    if let Some(c) = run.conflicts.iter_mut().rev().find(|c| c.patch == display) {
        c.by = Some(by);
    }
}

/// The patch of `run.plan[index]` as the conflict prompt names it.
pub fn conflict_patch(run: &RunState, index: usize) -> ConflictPatch {
    let p = &run.plan[index];
    ConflictPatch {
        display: p.display.clone(),
        description: p.description.clone(),
        pr_link: p.pr_link.clone(),
        pr_body: p.pr_body.clone(),
    }
}

/// Merges the planned patches in order onto the reset branch (FR-006):
/// recorded resolutions replay first, then the conflict harness, else a stop
/// with exit 2. `None` when every patch is merged or skipped.
pub fn merge_loop(ctx: &Context, run: &mut RunState) -> Result<Option<Outcome>> {
    let repo = ctx.repo.clone();
    stage(ctx, Stage::Merge, StageState::Start, None);
    while cursor(run) < run.plan.len() {
        let i = cursor(run);
        let display = run.plan[i].display.clone();
        let commit = run.plan[i].commit.clone().unwrap_or_default();
        if run.plan[i].skip == Some(Skip::Merged) {
            ctx.progress(&format!("skipping {display}: merged upstream"));
            advance(ctx, run, i, "skipped-merged")?;
            continue;
        }
        if run.plan[i].skip == Some(Skip::Contained) || is_ancestor(&repo, &commit, "HEAD") {
            run.plan[i].skip = Some(Skip::Contained);
            ctx.progress(&format!("skipping {display}: already contained"));
            advance(ctx, run, i, "skipped-contained")?;
            continue;
        }
        let message = merge_message(&display, &run.plan[i].description);
        start_item(run, &format!("merge:{display}"));
        merge_item(ctx, &display, ItemState::Start, None, None);
        ctx.progress(&format!("merging {display}"));
        let out = merge_no_ff(&repo, &commit, &message);
        if out.code == Some(0) {
            advance(ctx, run, i, "merged")?;
            continue;
        }
        if !merge_in_progress(&repo) {
            let said = if out.stderr.is_empty() {
                out.stdout_text()
            } else {
                out.stderr_text()
            };
            return Err(Error::msg(format!("merging {display} failed: {}", js_trim(&said))));
        }
        // A merge the user aborted is merged again here; its unresolved clash is replaced, not listed twice.
        run.conflicts.retain(|c| c.patch != display || c.by.is_some());
        let unmerged = unmerged_files(&repo);
        if unmerged.is_empty() {
            // rerere replayed a recorded resolution for every conflict.
            run.conflicts.push(Conflict {
                patch: display.clone(),
                files: merge_tree_check(&repo, "HEAD", &commit)?.files,
                by: Some(ConflictBy::Rerere),
            });
            commit_merge(&repo, &message)?;
            advance(ctx, run, i, "replayed")?;
            continue;
        }
        run.conflicts.push(Conflict {
            patch: display.clone(),
            files: unmerged.clone(),
            by: None,
        });
        save(ctx, run)?;
        match resolve_conflict(ctx, run, i, &unmerged)? {
            Resolution::Resolved => continue,
            Resolution::Stopped(outcome) => return Ok(Some(*outcome)),
            Resolution::NoHarness => {}
        }
        let files = unmerged.join(", ");
        merge_item(
            ctx,
            &display,
            ItemState::Failed,
            Some("stopped"),
            Some(format!("merge conflict in {files}")),
        );
        let hint = conflict_hint(ctx, run, &conflict_patch(run, i), &unmerged)?;
        let what = [format!("merge conflict in {display}"), format!("files: {files}")];
        let view = StopView {
            by_hand: Some(ByHand::new(
                "Resolve the conflicts in the build directory, git add the files, then:",
                vec![Command::resume(None)],
            )),
            alternatives: vec![agent_route(hint)],
            details: vec![Detail::new("Conflicts", format!("{display}: {files}"))],
            ..StopView::new(format!("merge conflict in {display}"))
        };
        return stop(ctx, run, Exit::Conflict, view, &what, None).map(Some);
    }
    stage(ctx, Stage::Merge, StageState::Done, None);
    Ok(None)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::{Captured, Output};
    use crate::core::patchlist::{HarnessCommand, HarnessConfig, Source, Upstream, create};
    use crate::core::paths::Env;
    use crate::core::runstate::{PlannedPatch, Start, UpstreamTip};
    use crate::git::git::tests::Repo;
    use crate::recipes::resolve::EffectiveRecipe;
    use crate::timings::Command;
    use std::sync::{Arc, Mutex};

    /// A checkout on `debaser` at the upstream tip `U` (a.txt "upstream"), one
    /// commit after the base `A` (a.txt "a"), with patch branches:
    /// `old` at A, `adds-b` from U adding b.txt, `clash` from A setting a.txt.
    pub(crate) struct World {
        pub repo: Repo,
        pub ctx: Context,
        pub run: RunState,
        pub out: Arc<Mutex<Captured>>,
    }

    pub(crate) fn world(tag: &str, harness: Option<&str>) -> World {
        let repo = Repo::new(tag);
        repo.write("a.txt", "a\n");
        repo.run(&["add", "."]);
        repo.run(&["commit", "-q", "-m", "base"]);
        repo.run(&["branch", "old"]);
        repo.run(&["checkout", "-q", "-b", "clash"]);
        repo.write("a.txt", "patch\n");
        repo.run(&["commit", "-q", "-am", "clash"]);
        repo.run(&["checkout", "-q", "main"]);
        repo.write("a.txt", "upstream\n");
        repo.run(&["commit", "-q", "-am", "upstream"]);
        let tip = repo.run(&["rev-parse", "HEAD"]);
        repo.run(&["checkout", "-q", "-b", "adds-b"]);
        repo.write("b.txt", "b\n");
        repo.run(&["add", "."]);
        repo.run(&["commit", "-q", "-m", "adds b"]);
        repo.run(&["checkout", "-q", "-b", "debaser", &tip]);
        let (out, buf) = Output::capture();
        let mut env = Env::new();
        env.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
        let dir = repo.dir.join(".git/debaser");
        let mut ctx = Context::new(
            repo.dir.clone(),
            dir.clone(),
            env,
            out,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        );
        let mut list = create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        list.harness = harness.map(|script| HarnessConfig {
            command: HarnessCommand {
                command: Some(vec!["sh".into(), "-c".into(), script.into()]),
                kind: None,
            },
            timeout: None,
            attempts: Some(2),
            tasks: None,
        });
        ctx.list = Some(list);
        ctx.recipe = Some(EffectiveRecipe {
            project: "widget".into(),
            ..EffectiveRecipe::default()
        });
        let mut run = RunState::new(
            Command::Build,
            "2026-12-03T10:00:00.000Z".into(),
            Start::default(),
            UpstreamTip {
                r#ref: "refs/remotes/upstream/main".into(),
                tip,
                tracked: None,
                pin: None,
            },
            Phase::Merge { cursor: 0 },
        );
        run.report_dir = dir.join("reports/20261203-100000").display().to_string();
        std::fs::create_dir_all(&run.report_dir).unwrap();
        World {
            repo,
            ctx,
            run,
            out: buf,
        }
    }

    pub(crate) fn plan(repo: &Repo, branch: &str, skip: Option<Skip>) -> PlannedPatch {
        PlannedPatch {
            substitution: None,
            source: Source::Branch { name: branch.into() },
            display: branch.into(),
            description: format!("the {branch} patch"),
            commit: Some(repo.run(&["rev-parse", branch])),
            r#ref: format!("refs/heads/{branch}"),
            pr_link: None,
            pr_body: None,
            pr_state: None,
            pin: None,
            acceptance: None,
            skip,
            merge: None,
            older: None,
            replaced: None,
            held: None,
            divergence: None,
        }
    }

    fn kinds(run: &RunState) -> Vec<String> {
        run.events.iter().map(|e| e.kind.clone()).collect()
    }

    #[test]
    fn patches_merge_in_order_and_contained_or_merged_ones_are_skipped() {
        let mut w = world("mergeloop-clean", None);
        w.run.plan = vec![
            plan(&w.repo, "old", None),
            plan(&w.repo, "clash", Some(Skip::Merged)),
            plan(&w.repo, "adds-b", None),
        ];
        assert!(merge_loop(&w.ctx, &mut w.run).unwrap().is_none());
        assert_eq!(kinds(&w.run), ["skipped-contained", "skipped-merged", "merged"]);
        assert_eq!(w.run.plan[0].skip, Some(Skip::Contained));
        assert_eq!(w.run.merge_cursor(), 3);
        assert_eq!(w.run.merged.len(), 1);
        assert_eq!(w.run.merged[0].source, "adds-b");
        assert_eq!(w.run.plan[2].merge, Some(w.repo.run(&["rev-parse", "HEAD"])));
        assert_eq!(
            w.repo.run(&["log", "-1", "--format=%s"]),
            "Merge adds-b: the adds-b patch"
        );
        assert_eq!(
            w.out.lock().unwrap().stderr_text(),
            "debaser: skipping old: already contained\ndebaser: skipping clash: merged upstream\ndebaser: merging adds-b\n"
        );
        assert!(w.run.timing.items.contains_key("merge:adds-b"));
        // The run state was saved as it went.
        let saved = crate::core::runstate::load_run(&w.ctx.dir).unwrap().unwrap();
        assert_eq!(saved.merge_cursor(), 3);
    }

    #[test]
    fn a_conflict_without_a_harness_stops_with_exit_2_and_a_prompt_for_an_agent() {
        let mut w = world("mergeloop-conflict", None);
        w.run.plan = vec![plan(&w.repo, "clash", None)];
        let outcome = merge_loop(&w.ctx, &mut w.run).unwrap().unwrap();
        assert_eq!(outcome.code, Exit::Conflict);
        let tree = w.repo.dir.display().to_string();
        let report = &w.run.report_dir;
        assert_eq!(
            outcome.lines,
            vec![
                "debaser stopped: merge conflict in clash".to_string(),
                String::new(),
                "  Resolve the conflicts in the build directory, git add the files, then:".into(),
                "    debaser continue".into(),
                String::new(),
                "  Or let an agent do it:".into(),
                format!("    cd {tree} && claude \"$(cat {report}/fix-conflict.md)\""),
                String::new(),
                "  Undo the run: debaser rollback".into(),
                String::new(),
                "  Conflicts    clash: a.txt".into(),
                format!("  Build dir    {tree}"),
                format!("  Report       {report}/report.md"),
                // It conflicts with upstream alone too, so its author gets a handoff.
                format!("  Handoffs     {report}/handoffs/ (1 file)"),
            ]
        );
        assert_eq!(outcome.report, Some(format!("{report}/report.md")));
        // The report keeps 0.1.2's account of the stop (FR-012).
        let md = std::fs::read_to_string(format!("{report}/report.md")).unwrap();
        assert!(
            md.contains("\nResult: stopped (exit 2): merge conflict in clash; files: a.txt\n"),
            "{md}"
        );
        let prompt = std::fs::read_to_string(format!("{report}/fix-conflict.md")).unwrap();
        assert!(prompt.contains("clash"), "{prompt}");
        assert!(prompt.ends_with(&format!(
            "\nYou are working in the build directory {tree}. The run stopped at this conflict: do not run debaser yourself. The user stages your resolution and runs `debaser continue`.\n"
        )));
        assert_eq!(w.run.conflicts.len(), 1);
        assert_eq!(w.run.conflicts[0].by, None);
        assert_eq!(w.run.stop.as_ref().unwrap().code, 2);
        assert_eq!(w.run.merge_cursor(), 0);
        assert!(merge_in_progress(&w.repo.dir));
    }

    #[test]
    fn a_recorded_resolution_replays_without_asking_anyone() {
        let mut w = world("mergeloop-rerere", None);
        // Resolve the clash once with rerere on, then go back to before the merge.
        let rerere = ["-c", "rerere.enabled=true"];
        let mut args = rerere.to_vec();
        args.extend(["merge", "--no-edit", "clash"]);
        let _ = std::process::Command::new("git")
            .args(&args)
            .current_dir(&w.repo.dir)
            .output();
        w.repo.write("a.txt", "resolved\n");
        w.repo.run(&["add", "a.txt"]);
        let mut args = rerere.to_vec();
        args.extend(["commit", "-q", "--no-edit"]);
        w.repo.run(&args);
        w.repo.run(&["reset", "-q", "--hard", &w.run.upstream.tip]);
        w.run.plan = vec![plan(&w.repo, "clash", None)];
        assert!(merge_loop(&w.ctx, &mut w.run).unwrap().is_none());
        assert_eq!(kinds(&w.run), ["replayed"]);
        assert_eq!(
            w.run.conflicts,
            vec![Conflict {
                patch: "clash".into(),
                files: vec!["a.txt".into()],
                by: Some(ConflictBy::Rerere),
            }]
        );
        assert_eq!(std::fs::read_to_string(w.repo.dir.join("a.txt")).unwrap(), "resolved\n");
        assert!(!merge_in_progress(&w.repo.dir));
    }

    #[test]
    fn the_harness_resolves_a_conflict_and_its_resolution_is_committed() {
        let mut w = world("mergeloop-harness", Some("printf 'both\\n' > a.txt; echo resolved"));
        w.run.plan = vec![plan(&w.repo, "clash", None)];
        assert!(merge_loop(&w.ctx, &mut w.run).unwrap().is_none());
        assert_eq!(kinds(&w.run), ["agent-resolved"]);
        assert_eq!(w.run.conflicts[0].by, Some(ConflictBy::Harness));
        assert_eq!(w.run.harness.calls, 1);
        assert!(w.run.harness.current.is_none());
        assert_eq!(w.run.harness.uses.len(), 1);
        assert!(w.run.harness.uses[0].ok);
        assert_eq!(
            w.repo.run(&["log", "-1", "--format=%B"]),
            "Merge clash: the clash patch\n\nResolved-By: harness"
        );
        let report = &w.run.report_dir;
        assert!(std::path::Path::new(&format!("{report}/prompts/01-conflict.md")).is_file());
        let err = w.out.lock().unwrap().stderr_text();
        assert!(
            err.contains("debaser: asking the harness to resolve clash (attempt 1 of 2)\nresolved\n"),
            "{err}"
        );
    }

    #[test]
    fn a_harness_that_fails_to_run_ends_its_tries_at_once_and_stops_with_exit_5() {
        let mut w = world("mergeloop-broken", Some("echo cannot start; exit 1"));
        w.run.plan = vec![plan(&w.repo, "clash", None)];
        let outcome = merge_loop(&w.ctx, &mut w.run).unwrap().unwrap();
        assert_eq!(outcome.code, Exit::Harness);
        let report = &w.run.report_dir;
        let tree = w.repo.dir.display().to_string();
        let lines = &outcome.lines;
        assert_eq!(
            [&lines[..4], &lines[6..9]].concat(),
            [
                "debaser stopped: the harness could not resolve the conflict in clash".to_string(),
                "  the harness exited 1. It said: cannot start".into(),
                String::new(),
                "  To fix it:".into(),
                String::new(),
                "  Or resolve the conflicts yourself in the build directory, git add the files, then:".into(),
                "    debaser continue".into(),
            ]
        );
        // The unrecognized failure's fix: the harness by hand, then continue.
        let by_hand = format!(
            "    cd {tree} && ( export DEBASER_TASK=conflict DEBASER_PROMPT={report}/fix-conflict.md; \
             exec sh -c 'echo cannot start; exit 1' < {report}/fix-conflict.md )"
        );
        assert!(lines[4].starts_with(&by_hand), "{}", lines[4]);
        assert!(lines[4].ends_with("    run it by hand to see the whole output"));
        // The long command sets no column: continue's explanation follows it closely.
        assert_eq!(lines[5], "    debaser continue    ask the harness again");
        assert!(
            outcome
                .lines
                .contains(&format!("  Harness log  {report}/prompts/01-conflict.log"))
        );
        // The harness's words are quoted once (the stub's command holds them too).
        let prose: Vec<&String> = lines.iter().filter(|l| !l.starts_with("    ")).collect();
        assert_eq!(prose.iter().filter(|l| l.contains("cannot start")).count(), 1);
        let md = std::fs::read_to_string(format!("{report}/report.md")).unwrap();
        assert!(
            md.contains("Result: stopped (exit 5): the harness failed to run on the conflict in clash: it exited 1: cannot start; files: a.txt; harness log: "),
            "{md}"
        );
        assert_eq!(w.run.harness.calls, 1);
        assert_eq!(
            w.run.harness.uses[0].reason.as_deref(),
            Some("it exited 1: cannot start")
        );
        // The conflict is back as it was, markers and all, for the user.
        assert!(merge_in_progress(&w.repo.dir));
        assert_eq!(unmerged_files(&w.repo.dir), vec!["a.txt".to_string()]);
    }

    #[test]
    fn a_harness_whose_resolutions_are_rejected_uses_up_its_attempts() {
        let mut w = world("mergeloop-rejected", Some("echo extra > c.txt"));
        w.run.plan = vec![plan(&w.repo, "clash", None)];
        let outcome = merge_loop(&w.ctx, &mut w.run).unwrap().unwrap();
        assert_eq!(outcome.code, Exit::Harness);
        assert_eq!(
            outcome.lines[0],
            "debaser stopped: the harness could not resolve the conflict in clash in 2 attempts"
        );
        assert_eq!(w.run.harness.calls, 2);
        assert!(!w.repo.dir.join("c.txt").exists());
        assert_eq!(
            w.run.harness.uses[1].reason.as_deref(),
            Some("it changed files outside the conflict: c.txt")
        );
    }
}
