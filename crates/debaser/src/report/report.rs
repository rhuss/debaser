//! Reports (port of `src/report/report.ts`): `report.md`, `result.json`, the
//! handoffs beside them, the `reports/latest` link and the pruning of old
//! reports, and reading back the results of earlier builds, which `move
//! --propose` and `status` need.
//!
//! `result.json` is the v2 envelope `{version: 2, result: <0.1.2's result
//! document>}` (data-model.md "Report result"); the inner document is what
//! `build --json` and `rebase --json` print, in 0.1.2's shape (FR-003).

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::core::context::Context;
use crate::core::errors::{Exit, Result};
use crate::core::json::js_number_string;
use crate::core::json::{JsNumber, value_to_pretty, write_atomic};
use crate::core::patchlist::Source;
use crate::core::paths::Paths;
use crate::core::runstate::{
    AcceptanceOutcome, Attribution, AttributionKind, Fix, FixBy, HarnessTask, HarnessUse, Phase, PlannedPatch,
    Publication, PushOutcome, RebaseOutcome, RebaseResult, RunState, Skip, unattributed_words,
};
use crate::core::text::to_fixed;
use crate::git::git::{must, rev_parse};
use crate::git::merge::{files_touched_by_merge, merge_tree_check};
use crate::live::events::{Stage, StageState};
use crate::plugins::harness::Usage;
use crate::plugins::sources::parse::{display, source_key};
use crate::rebase::own_block::{RunKind, run_markdown};
use crate::rebase::push::{lines as rebase_lines, push_reason, retry_command};
use crate::run::common::{end_item, merged_patches, save, short, stage, start_item};
use crate::steps::attribute::{attribute, attribute_live, clash_groups};
use crate::timings::Command;
use crate::views::names::{NameMode, Names};

use crate::report::handoff::write_handoffs;
pub use crate::report::handoff::{Handoff, MergeCheck};

/// The envelope version this debaser writes and reads.
pub const RESULT_VERSION: u64 = 2;

/// What a finished build installed: the artifact and its `.prev` copy, each
/// `None` when there is none (`result.json`'s `artifact`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstalledArtifact {
    pub installed: Option<String>,
    pub previous: Option<String>,
}

/// A report section: its heading, its lines (or `empty` without any), a blank line.
fn section(title: &str, lines: Vec<String>, empty: &str) -> Vec<String> {
    let mut out = vec![format!("## {title}"), String::new()];
    if lines.is_empty() {
        out.push(empty.to_string());
    } else {
        out.extend(lines);
    }
    out.push(String::new());
    out
}

/// Clash notes (FR-026): conflicts during the run on patches that are clean
/// against upstream alone, naming the patches merged before it that touch the
/// same files.
pub fn clashes(repo: &Path, run: &RunState, check: &[MergeCheck]) -> Vec<String> {
    run.conflicts
        .iter()
        .filter(|c| check.iter().find(|r| r.display == c.patch).and_then(|r| r.clean) == Some(true))
        .map(|c| {
            let at = run.plan.iter().position(|p| p.display == c.patch).unwrap_or(0);
            let others: Vec<&str> = run.plan[..at]
                .iter()
                .filter(|p| {
                    p.merge
                        .as_deref()
                        .is_some_and(|m| files_touched_by_merge(repo, m).iter().any(|f| c.files.contains(f)))
                })
                .map(|p| p.display.as_str())
                .collect();
            let files = if c.files.is_empty() {
                "some files".to_string()
            } else {
                c.files.join(", ")
            };
            let by = match c.by {
                Some(crate::core::runstate::ConflictBy::User) => "user",
                Some(crate::core::runstate::ConflictBy::Harness) => "harness",
                Some(crate::core::runstate::ConflictBy::Rerere) => "rerere",
                None => "nobody yet",
            };
            format!(
                "- {} conflicted with {} in {files} (resolved by {by}); it merges cleanly onto upstream alone",
                c.patch,
                if others.is_empty() {
                    "patches merged before it".to_string()
                } else {
                    others.join(", ")
                }
            )
        })
        .collect()
}

/// A token count: `51.0k` from 1000 on, the plain number below.
pub fn tokens(n: f64) -> String {
    if n >= 1000.0 {
        format!("{}k", to_fixed(n / 1000.0, 1))
    } else {
        js_number_string(n)
    }
}

fn in_out(u: &Usage) -> String {
    format!("{} in / {} out", tokens(u.input), tokens(u.output))
}

fn kind_word(kind: HarnessTask) -> &'static str {
    match kind {
        HarnessTask::Conflict => "conflict",
        HarnessTask::Check => "fix",
        HarnessTask::Acceptance => "acceptance fix",
        HarnessTask::RebaseConflict => "rebase conflict",
        HarnessTask::RebaseCheck => "rebased-branch fix",
    }
}

/// The token counts the calls reported, summed; `None` when none did.
fn known_total(uses: &[HarnessUse]) -> Option<Usage> {
    let known: Vec<&Usage> = uses.iter().filter_map(|u| u.usage.as_ref()).collect();
    (!known.is_empty()).then(|| Usage {
        input: known.iter().map(|u| u.input).sum(),
        output: known.iter().map(|u| u.output).sum(),
    })
}

/// The harness calls: a totals line, then one line per call.
pub fn harness_lines(uses: &[HarnessUse]) -> Vec<String> {
    let unknown = uses.iter().filter(|u| u.usage.is_none()).count();
    let accepted = uses.iter().filter(|u| u.ok).count();
    let totals = match known_total(uses) {
        None => "tokens unknown".to_string(),
        Some(total) => {
            let note = match unknown {
                0 => String::new(),
                1 => " (1 call unknown)".into(),
                n => format!(" ({n} calls unknown)"),
            };
            format!("tokens {}{note}", in_out(&total))
        }
    };
    let calls = if uses.len() == 1 { "call" } else { "calls" };
    let mut lines = vec![format!("- {} {calls}, {accepted} accepted, {totals}", uses.len())];
    lines.extend(uses.iter().map(|u| {
        let what = match u.kind {
            HarnessTask::Check => u.step.clone().unwrap_or_default(),
            HarnessTask::RebaseConflict => u.branch.clone().unwrap_or_default(),
            HarnessTask::RebaseCheck => format!(
                "{} {}",
                u.branch.as_deref().unwrap_or_default(),
                u.step.as_deref().unwrap_or_default()
            ),
            _ => u.patch.clone().unwrap_or_default(),
        };
        let verdict = if u.ok {
            "accepted".to_string()
        } else {
            format!("rejected: {}", u.reason.as_deref().unwrap_or_default())
        };
        let used = u.usage.as_ref().map_or_else(|| "tokens unknown".to_string(), in_out);
        format!("- {what} {} try {}: {verdict}, {used}", kind_word(u.kind), u.attempt)
    }));
    lines
}

/// The harness calls' totals for `result.json`: `{calls, tokens}`.
pub fn harness_totals(uses: &[HarnessUse]) -> Value {
    json!({
        "calls": uses.len(),
        "tokens": known_total(uses).map(|t| json!({"input": JsNumber(t.input), "output": JsNumber(t.output)})),
    })
}

/// How a recipe step came out in a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepResult {
    Pass,
    Flaky,
    Fixed,
    Fail,
    Skipped,
    NotRun,
    UpstreamBroken,
}

impl StepResult {
    /// The result as `result.json` spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            StepResult::Pass => "pass",
            StepResult::Flaky => "flaky",
            StepResult::Fixed => "fixed",
            StepResult::Fail => "fail",
            StepResult::Skipped => "skipped",
            StepResult::NotRun => "not run",
            StepResult::UpstreamBroken => "upstream-broken",
        }
    }

    /// The result in the report's words.
    pub fn words(self) -> &'static str {
        match self {
            StepResult::Pass | StepResult::Flaky => "passed",
            StepResult::Fixed => "passed after a fix",
            StepResult::Fail => "failed",
            StepResult::Skipped => "not needed",
            StepResult::NotRun => "not run",
            StepResult::UpstreamBroken => "fails on plain upstream too",
        }
    }
}

/// One recipe step's result in a run, and its log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRow {
    pub name: String,
    pub result: StepResult,
    pub log: String,
}

/// Each recipe step's result in this run.
pub fn step_results(ctx: &Context, run: &RunState, code: Exit) -> Result<Vec<StepRow>> {
    Ok(ctx
        .recipe_of()?
        .steps
        .iter()
        .map(|s| {
            let events: Vec<_> = run
                .events
                .iter()
                .filter(|e| e.step.as_deref() == Some(s.name.as_str()) && e.patch.is_none())
                .collect();
            let last = events.last().map(|e| e.kind.as_str());
            let log = Path::new(&run.report_dir)
                .join("steps")
                .join(format!("{}.log", s.name))
                .display()
                .to_string();
            let failing =
                run.step() == Some(s.name.as_str()) && code != Exit::Ok && matches!(run.phase, Phase::Verify { .. });
            let result = if last == Some("upstream-broken") {
                StepResult::UpstreamBroken
            } else if failing {
                StepResult::Fail
            } else if last == Some("passed") {
                if run.fixes.iter().any(|f| f.step == s.name && f.acceptance.is_none()) {
                    StepResult::Fixed
                } else if events.iter().any(|e| e.kind == "flaky") {
                    StepResult::Flaky
                } else {
                    StepResult::Pass
                }
            } else if last == Some("not-needed") {
                StepResult::Skipped
            } else {
                StepResult::NotRun
            };
            StepRow {
                name: s.name.clone(),
                result,
                log,
            }
        })
        .collect())
}

/// A commit pulled from upstream since the last build.
struct Pulled {
    sha: String,
    subject: String,
}

/// Writes `report.md` and `result.json` into the run's directory, the handoffs
/// beside them, points `latest` at it and prunes old runs; returns the handoff
/// paths. A fix by the harness that no stop attributed yet is attributed first
/// (and saved in the run state). `artifact` is what a finished build installed;
/// `names` name patches, branches and commits.
pub fn write_report(
    ctx: &Context,
    run: &mut RunState,
    code: Exit,
    reason: &[String],
    artifact: Option<&InstalledArtifact>,
    names: &Names,
) -> Result<Vec<String>> {
    let repo = ctx.repo.clone();
    // The commits this run built, not the refs: a patch branch may have moved on during a stop.
    let mut merge_check = Vec::new();
    for p in run.plan.iter().filter(|p| p.skip.is_none()) {
        let check = match p.commit.as_deref().filter(|c| rev_parse(&repo, c).is_some()) {
            None => MergeCheck {
                display: p.display.clone(),
                clean: None,
                files: Vec::new(),
            },
            Some(commit) => {
                let c = merge_tree_check(&repo, &run.upstream.tip, commit)?;
                MergeCheck {
                    display: p.display.clone(),
                    clean: Some(c.clean),
                    files: c.files,
                }
            }
        };
        merge_check.push(check);
    }
    let pulled: Vec<Pulled> = match &run.start.tip {
        Some(start) => must(
            &repo,
            &[
                "log",
                "--no-merges",
                "--format=%H %s",
                &format!("{start}..{}", run.upstream.tip),
            ],
        )?
        .split('\n')
        .filter(|l| !l.is_empty())
        .map(|line| Pulled {
            sha: line.chars().take(40).collect(),
            subject: line.chars().skip(41).collect(),
        })
        .collect(),
        None => Vec::new(),
    };
    let live_attribute = artifact.is_some() && run.command == Command::Build && run.stop.is_none();
    let has_pending_attribution = run
        .fixes
        .iter()
        .any(|fix| fix.by == FixBy::Agent && fix.attribution.is_none() && fix.acceptance.is_none());
    let attribute_open = run.timing.open.contains_key("attribute");
    let attribute_started = live_attribute && (has_pending_attribution || attribute_open);
    if attribute_started {
        if !attribute_open {
            start_item(run, "attribute");
        }
        stage(ctx, Stage::Attribute, StageState::Start, None);
    }
    for i in 0..run.fixes.len() {
        let fix = &run.fixes[i];
        if fix.by != FixBy::Agent || fix.attribution.is_some() || fix.acceptance.is_some() {
            continue;
        }
        let step = fix.step.clone();
        // The tree the fix found failing, not the finished one.
        let before = format!("{}^", fix.commit);
        let log = fix.log.clone().unwrap_or_default();
        ctx.progress(&format!("working out which patches the {step} fix answered"));
        let merged = merged_patches(run);
        let found = if attribute_started {
            attribute_live(ctx, run, i + 1, &step, &merged, &before, Path::new(&log))?
        } else {
            attribute(ctx, run, Some(i + 1), &step, &merged, &before, Path::new(&log))?
        };
        run.fixes[i].attribution = Some(found.found);
        run.fixes[i].unattributed = found.unattributed;
        save(ctx, run)?;
    }
    if attribute_started {
        let summary = attribution_summary_for_fixes(&run.fixes);
        end_item(run, "attribute", 0);
        stage(ctx, Stage::Attribute, StageState::Done, Some(&summary));
        crate::run::live::send_estimate(ctx, run)?;
    }
    let handoffs = if run.command == Command::Rebase || !run.report_dir.is_empty() {
        write_handoffs(ctx, run, &merge_check)?
    } else {
        Vec::new()
    };
    let dir = Path::new(&run.report_dir);
    std::fs::create_dir_all(dir)?;
    // `report.md` is read anywhere: names are Markdown links (FR-019).
    let markdown = names.with_mode(NameMode::Markdown);
    let text = report_text(ctx, run, code, reason, &pulled, &merge_check, &handoffs, &markdown)?;
    std::fs::write(dir.join("report.md"), text)?;
    let result = result(ctx, run, code, pulled.len(), &merge_check, &handoffs, artifact)?;
    let envelope = json!({ "version": RESULT_VERSION, "result": result });
    write_atomic(&dir.join("result.json"), value_to_pretty(&envelope).as_bytes())?;
    let reports = Paths::new(&ctx.dir).reports();
    link_latest(&reports, dir)?;
    prune(&reports, 10);
    Ok(handoffs)
}

fn attribution_summary_for_fixes(fixes: &[Fix]) -> String {
    let groups: Vec<Vec<Attribution>> = fixes
        .iter()
        .filter(|fix| fix.by == FixBy::Agent && fix.acceptance.is_none())
        .filter_map(|fix| fix.attribution.clone())
        .collect();
    let had_not_attributed_fix = groups.iter().any(Vec::is_empty);
    attribution_summary(&groups, had_not_attributed_fix)
}

fn attribution_summary(groups: &[Vec<Attribution>], had_not_attributed_fix: bool) -> String {
    let drift: BTreeSet<&str> = groups
        .iter()
        .flatten()
        .filter(|a| a.kind == AttributionKind::BuildDrift)
        .map(|a| a.patch.as_str())
        .collect();
    let clashes = clash_groups(&groups.concat());
    let mut parts = Vec::new();
    if !drift.is_empty() {
        parts.push(if drift.len() == 1 {
            format!("drift: {}", drift.into_iter().next().unwrap())
        } else {
            format!("drift: {} patches", drift.len())
        });
    }
    match clashes.as_slice() {
        [] => {}
        [clash] => parts.push(format!("clash between {} patches", clash.members.len())),
        groups => parts.push(format!("clashes: {} groups", groups.len())),
    }
    if had_not_attributed_fix {
        parts.push("not attributed".to_string());
    }
    if parts.is_empty() {
        "not attributed".to_string()
    } else {
        parts.join(" · ")
    }
}

/// The run's outcome word, shared by report.md's result line and result.json:
/// exit 1 after a finished run (a failed push) is "failed".
fn outcome_of(code: Exit) -> &'static str {
    match code {
        Exit::Ok => "success",
        Exit::Usage => "failed",
        _ => "stopped",
    }
}

/// The file name of a path, as `basename` gives it.
fn basename(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The items of report.md's "Rebased branches": each own patch's line (a
/// move to origin's copy is in "Own branches" only, spec 013, FR-008); a
/// divergence's block (entries that start with a space) stays under its item.
fn rebased_items(results: &[RebaseResult], names: &Names) -> Vec<String> {
    rebase_lines(results, true, names)
        .into_iter()
        .map(|l| if l.starts_with(' ') { l } else { format!("- {l}") })
        .collect()
}

/// A note or warning of several lines as report items: the first after
/// `head`, each further line two spaces in, under it.
fn spread(head: &str, detail: &str) -> Vec<String> {
    let mut lines = detail.split('\n');
    let mut out = vec![format!("{head}{}", lines.next().unwrap_or(""))];
    out.extend(lines.map(|l| format!("  {l}")));
    out
}

/// The items of report.md's "Pushes" (spec 013, research R5): each own
/// branch pushed, refused, held for review or left waiting, then the build
/// branch's push; none when nothing was pushed or waits.
fn pushes_items(run: &RunState, names: &Names, published: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // The published branch is never pushed (spec 009): it waits for nothing.
    for r in run
        .rebased
        .iter()
        .flatten()
        .filter(|r| published != Some(r.branch.as_str()))
    {
        let b = names.branch(&r.branch);
        let retry = retry_command(&r.branch);
        let unaccepted = r.unaccepted_fixes().is_some();
        let due = (r.outcome == RebaseOutcome::Rebased || r.pending == Some(true)) && r.to.is_some();
        match r.push {
            Some(PushOutcome::Pushed) => out.push(format!("- pushed {b} to origin")),
            Some(PushOutcome::Refused) => out.push(format!(
                "- push of {b} refused: {} (log: {}); retry: `{retry}`",
                push_reason(r).unwrap_or_else(|| "see the log".into()),
                basename(r.push_detail.as_deref().unwrap_or(""))
            )),
            _ if due && unaccepted => out.push(format!(
                "- {b} is held for review of its agent fixes (see \"Agent fixes to review\")"
            )),
            Some(PushOutcome::Held) => {}
            None if due => out.push(format!("- {b} waits for a push: `{retry}`")),
            None => {}
        }
    }
    if let Some(p) = &run.branch_push {
        let b = names.build_branch();
        if p.pushed {
            out.push(format!("- pushed {b} to origin"));
        } else {
            out.push(format!(
                "- push of {b} to origin failed: {} (log: {}); retry: `{}`",
                p.reason.as_deref().unwrap_or("see the log"),
                basename(p.log.as_deref().unwrap_or("")),
                retry_command(names.build_name())
            ));
        }
    }
    out
}

/// The "Pushes" section, only with an item, so every other report keeps its text.
fn pushes_section(run: &RunState, names: &Names, published: Option<&str>) -> Vec<String> {
    let items = pushes_items(run, names, published);
    if items.is_empty() {
        return Vec::new();
    }
    section("Pushes", items, "")
}

/// The "Agent fixes to review" section (spec 013, research R5): the held
/// branches with the commands to look at, accept and reject their fixes;
/// left out without one, so every other report keeps its text.
fn fixes_section(body: Vec<String>) -> Vec<String> {
    if body.is_empty() {
        return Vec::new();
    }
    section("Agent fixes to review", body, "")
}

/// The "Own branches" section (spec 011, FR-013, FR-014): what is left to do
/// for own branches, worktrees by absolute paths; left out entirely without
/// an entry, so every other report keeps its text (SC-006).
fn own_section(body: Vec<String>) -> Vec<String> {
    if body.is_empty() {
        return Vec::new();
    }
    section("Own branches", body, "")
}

/// The items of a build report's "Warnings and notes": warnings and notes.
/// A move to origin's copy is stated once, in "Own branches" with its undo
/// (spec 011; spec 013, FR-008).
fn notes_items(run: &RunState) -> Vec<String> {
    let of = |kind: &'static str| run.events.iter().filter(move |e| e.kind == kind);
    let patch_of = |e: &crate::core::runstate::Event| e.patch.clone().unwrap_or_default();
    let detail_of = |e: &crate::core::runstate::Event| e.detail.clone().unwrap_or_default();
    let mut notes: Vec<String> = Vec::new();
    notes.extend(of("closed-warning").map(|e| format!("- {}: {}", patch_of(e), detail_of(e))));
    notes.extend(of("base-warning").map(|e| format!("- warning: {}", detail_of(e))));
    notes.extend(of("warning").flat_map(|e| spread(&format!("- warning: {}: ", patch_of(e)), &detail_of(e))));
    notes.extend(of("note").flat_map(|e| spread(&format!("- {}: ", patch_of(e)), &detail_of(e))));
    notes.extend(of("rebase-note").map(|e| format!("- {}", detail_of(e))));
    notes.extend(of("flaky").map(|e| {
        let what = match &e.patch {
            Some(patch) => format!("acceptance check of {patch}"),
            None => e.step.clone().unwrap_or_default(),
        };
        format!(
            "- {what} failed once and passed when run again; it may be flaky (log: {})",
            basename(&detail_of(e))
        )
    }));
    notes
}

#[allow(clippy::too_many_arguments)]
fn report_text(
    ctx: &Context,
    run: &RunState,
    code: Exit,
    reason: &[String],
    pulled: &[Pulled],
    merge_check: &[MergeCheck],
    handoffs: &[String],
    names: &Names,
) -> Result<String> {
    let of = |kind: &'static str| run.events.iter().filter(move |e| e.kind == kind);
    let patch_of = |e: &crate::core::runstate::Event| e.patch.clone().unwrap_or_default();
    let detail_of = |e: &crate::core::runstate::Event| e.detail.clone().unwrap_or_default();
    let recipe = ctx.recipe_of()?;
    let built = recipe
        .artifact
        .as_ref()
        .and_then(|a| a.install_to.clone())
        .unwrap_or_else(|| ctx.list.as_ref().map(|l| l.branch.clone()).unwrap_or_default());
    let not_done = format!(
        "Result: {} (exit {}): {}",
        outcome_of(code),
        code.code(),
        reason.join("; ")
    );
    let rebased = match &run.rebased {
        Some(results) => {
            let items = rebased_items(results, names);
            section("Rebased branches", items, "no own branch needed a rebase")
        }
        None => Vec::new(),
    };
    // A stopped run pushes its branches when it ends; until then
    // `debaser push` is refused (FR-009a), so a stop's report names none.
    let stopped = run.stop.is_some();
    let published = ctx
        .list
        .as_ref()
        .and_then(|list| crate::publish::target::published_own_branch(&ctx.repo, list));
    let pushes = if stopped {
        Vec::new()
    } else {
        pushes_section(run, names, published)
    };
    let harness = if run.harness.uses.is_empty() {
        Vec::new()
    } else {
        section("Harness", harness_lines(&run.harness.uses), "none")
    };
    let handoff_section = section(
        "Handoffs",
        handoffs.iter().map(|p| format!("- handoffs/{}", basename(p))).collect(),
        "none",
    );
    let tip = run.upstream.named();
    let kind = if run.command == Command::Rebase {
        RunKind::Rebase
    } else {
        RunKind::Build
    };
    let own = own_section(run_markdown(ctx, run, kind, names));
    let held = if stopped {
        Vec::new()
    } else {
        fixes_section(crate::rebase::fix_block::run_markdown(ctx, run, names))
    };
    let substitutes: Vec<String> = run
        .plan
        .iter()
        .filter_map(|p| {
            let copy = p.substituted_commit()?;
            let effective = copy.effective_commit.as_deref().unwrap_or("skipped");
            Some(format!(
                "- {}: `{}` at `{effective}` (from PR head `{}`)",
                names.patch(&p.display),
                copy.branch,
                copy.original_head
            ))
        })
        .collect();
    let mut out: Vec<String> = Vec::new();
    if run.command == Command::Rebase {
        out.push(format!("# debaser rebase report, {}", run.started_at));
        out.push(String::new());
        out.push(if code == Exit::Ok {
            format!("Result: rebased own branches onto upstream {tip}.")
        } else {
            not_done
        });
        out.push(String::new());
        out.extend(rebased);
        if !substitutes.is_empty() {
            out.extend(section("PR substitutes", substitutes, "none"));
        }
        out.extend(pushes);
        out.extend(harness);
        out.extend(section(
            "Notes",
            of("rebase-note").map(|e| format!("- {}", detail_of(e))).collect(),
            "none",
        ));
        out.extend(held);
        out.extend(own);
        out.extend(handoff_section);
        return Ok(out.join("\n"));
    }
    let merged: Vec<String> = run
        .merged
        .iter()
        .map(|p| {
            let how = run
                .events
                .iter()
                .find(|e| {
                    e.patch.as_deref() == Some(p.source.as_str())
                        && !matches!(e.kind.as_str(), "note" | "warning" | "closed-warning")
                })
                .map(|e| e.kind.as_str());
            let how = match how {
                Some(h) if h != "merged" => format!(" ({h})"),
                _ => String::new(),
            };
            format!(
                "- {} {} {}{how}",
                names.patch(&p.source),
                short(Some(&p.commit)),
                p.description
            )
        })
        .collect();
    // Only patches with an acceptance check are listed; the others have nothing to report.
    let checked: Vec<(String, String)> = acceptance_rows(run)
        .into_iter()
        .filter(|(patch, _)| {
            run.plan
                .iter()
                .find(|p| &p.display == patch)
                .is_some_and(|p| p.acceptance.is_some())
        })
        .collect();
    out.push(format!("# debaser report, {}", run.started_at));
    out.push(String::new());
    out.push(if code == Exit::Ok {
        let n = run.merged.len();
        format!(
            "Result: built {built} with {n} {}.",
            if n == 1 { "patch" } else { "patches" }
        )
    } else {
        not_done
    });
    out.push(String::new());
    let mut upstream = vec![format!(
        "Reset to {tip}{}.",
        if run.start.tip.is_some() {
            format!("; {} new upstream commits since the last build", pulled.len())
        } else {
            String::new()
        }
    )];
    upstream.extend(
        pulled
            .iter()
            .take(20)
            .map(|c| format!("- {} {}", short(Some(&c.sha)), c.subject)),
    );
    if pulled.len() > 20 {
        upstream.push(format!("- and {} more", pulled.len() - 20));
    }
    out.extend(section("Upstream", upstream, "none"));
    out.extend(rebased);
    out.extend(pushes);
    out.extend(section("Merged patches", merged, "none"));
    if !substitutes.is_empty() {
        out.extend(section("PR substitutes", substitutes, "none"));
    }
    let mut skipped: Vec<String> = of("skipped-merged")
        .map(|e| format!("- {}: merged upstream; remove it from the list", patch_of(e)))
        .collect();
    skipped.extend(of("skipped-contained").map(|e| format!("- {}: already contained in the branch", patch_of(e))));
    out.extend(section("Skipped", skipped, "none"));
    out.extend(section("Warnings and notes", notes_items(run), "none"));
    out.extend(held);
    out.extend(own);
    out.extend(section(
        "Agent-resolved merges",
        of("agent-resolved")
            .map(|e| {
                let files = run
                    .conflicts
                    .iter()
                    .rev()
                    .find(|c| c.patch == patch_of(e))
                    .map_or_else(|| "undefined".to_string(), |c| c.files.join(", "));
                format!("- {}: {files}", patch_of(e))
            })
            .collect(),
        "none",
    ));
    out.extend(section(
        "Fix commits",
        run.fixes
            .iter()
            .map(|f| {
                let what = match &f.acceptance {
                    Some(patch) => format!("acceptance {patch}"),
                    None => f.step.clone(),
                };
                let by = if f.by == FixBy::Agent { "agent" } else { "user" };
                let why_not = f
                    .attribution
                    .as_ref()
                    .filter(|_| f.by == FixBy::Agent)
                    .and_then(|a| unattributed_words(a, f.unattributed));
                format!(
                    "- {} {what} ({by}): {}{}",
                    short(Some(&f.commit)),
                    f.files.join(", "),
                    why_not
                        .map(|words| format!(" ({words}; no handoff)"))
                        .unwrap_or_default()
                )
            })
            .collect(),
        "none",
    ));
    out.extend(harness);
    out.extend(section(
        "Verification",
        step_results(ctx, run, code)?
            .iter()
            .map(|s| format!("- {}: {}", s.name, s.result.words()))
            .collect(),
        "none",
    ));
    if !checked.is_empty() {
        out.extend(section(
            "Acceptance checks",
            checked.iter().map(|(p, r)| format!("- {p}: {r}")).collect(),
            "none",
        ));
    }
    out.extend(section(
        "Needs a rebase onto upstream",
        merge_check
            .iter()
            .filter(|p| p.clean == Some(false))
            .map(|p| format!("- {}: {}", p.display, p.files.join(", ")))
            .collect(),
        "none",
    ));
    out.extend(section(
        "Clashes between patches",
        clashes(&ctx.repo, run, merge_check),
        "none",
    ));
    out.extend(handoff_section);
    if let Some(p) = &run.publication {
        out.extend(section("Publish", publish_lines(p), "none"));
    }
    out.extend(section(
        "Rollback",
        vec![if code == Exit::Ok {
            "`debaser rollback` returns to the previous build (`<branch>-prev` and the installed artifact's `.prev` copy).".into()
        } else {
            "`debaser rollback` returns to the branch and artifact this run started from.".into()
        }],
        "none",
    ));
    Ok(out.join("\n"))
}

/// The report's `Publish` section: what the run did about publishing (FR-020).
fn publish_lines(p: &Publication) -> Vec<String> {
    let mut out = vec![
        format!("- Target: {}/{}", p.remote, p.branch),
        format!("- Outcome: {}", p.outcome.as_str()),
        format!("- Build: {}", short(Some(&p.build))),
        format!(
            "- Published head before: {}",
            p.head.as_deref().map_or("none".to_string(), |h| short(Some(h)))
        ),
    ];
    if let Some(commit) = &p.commit {
        out.push(format!("- Publish commit: {}", short(Some(commit))));
    }
    if p.foreign > 0 {
        out.push(format!("- Commits debaser did not publish: {}", p.foreign));
    }
    if let Some(reason) = &p.reason {
        out.push(format!("- Reason: {reason}"));
    }
    out
}

fn acceptance_word(o: AcceptanceOutcome) -> &'static str {
    match o {
        AcceptanceOutcome::Pass => "pass",
        AcceptanceOutcome::Fail => "fail",
        AcceptanceOutcome::Flaky => "flaky",
        AcceptanceOutcome::None => "none",
        AcceptanceOutcome::Skipped => "skipped",
        AcceptanceOutcome::Fixed => "fixed",
    }
}

/// Each patch's acceptance result: its check's, `none` without one, `skipped`
/// when not merged, `not run` before its check ran.
pub fn acceptance_rows(run: &RunState) -> Vec<(String, String)> {
    run.plan
        .iter()
        .map(|p| {
            let known = run.acceptance.iter().rev().find(|a| a.patch == p.display);
            let result = if p.skip.is_some() {
                "skipped"
            } else if let Some(known) = known {
                acceptance_word(known.result)
            } else if p.acceptance.is_some() {
                "not run"
            } else {
                "none"
            };
            (p.display.clone(), result.to_string())
        })
        .collect()
}

fn rebase_word(o: RebaseOutcome) -> &'static str {
    match o {
        RebaseOutcome::Rebased => "rebased",
        RebaseOutcome::Current => "current",
        RebaseOutcome::Skipped => "skipped",
        RebaseOutcome::Failed => "failed",
    }
}

/// The handoff of the patch shown as `shown`: the first whose file name starts
/// with its slug.
fn handoff_of<'h>(handoffs: &'h [String], shown: &str) -> Option<&'h String> {
    let mut slug = String::new();
    for c in shown.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.ends_with('-') || slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.strip_prefix('-').unwrap_or(&slug);
    let slug = slug.strip_suffix('-').unwrap_or(slug);
    handoffs.iter().find(|h| basename(h).starts_with(slug))
}

/// One planned patch's entry in the result's `patches`: `rebase` for an own
/// patch of the rebase phase, then `replacedLocal` when the run moved its
/// branch to origin's copy (spec 008), before `merges`.
fn plan_entry(
    p: &PlannedPatch,
    rebased: Option<&RebaseResult>,
    clean: Option<bool>,
    checks: Option<&str>,
    acceptance: &str,
    handoff: Option<&str>,
) -> Value {
    let mut o = Map::new();
    o.insert("source".into(), serde_json::to_value(&p.source).unwrap_or(Value::Null));
    o.insert("display".into(), json!(p.display));
    let state = match p.skip {
        Some(Skip::Merged) => "skipped-merged",
        Some(Skip::Contained) => "skipped-contained",
        None if p.merge.is_some() => "merged",
        None => "not-merged",
    };
    o.insert("state".into(), json!(state));
    if let Some(link) = p.pr_link.as_ref().filter(|l| !l.is_empty()) {
        if matches!(p.source, Source::Pr { .. }) {
            let state = p.pr_state.map_or("UNKNOWN", |s| s.as_str());
            o.insert("pr".into(), json!({ "state": state, "url": link }));
        } else {
            o.insert("link".into(), json!(link));
        }
    }
    if let Some(r) = rebased {
        o.insert("rebase".into(), json!(rebase_word(r.outcome)));
    }
    if let Some(copy) = p.substituted_commit() {
        o.insert("substitution".into(), json!(copy));
        if let Some(r) = rebased.filter(|r| r.outcome == RebaseOutcome::Rebased) {
            o.insert("checkedRebaseCommit".into(), json!(r.to));
        }
    }
    if let Some(r) = &p.replaced {
        o.insert("replacedLocal".into(), json!(r.local));
    }
    // Agent fixes on the branch not pushed before this run (spec 013, contracts/json.md).
    if let Some(v) = rebased.and_then(|r| r.review.as_ref()) {
        o.insert("fixes".into(), json!(v.fixes));
        o.insert("fixesAccepted".into(), json!(v.accepted));
    }
    if let Some(clean) = clean {
        o.insert("merges".into(), json!(clean));
    }
    if let Some(checks) = checks {
        o.insert("checks".into(), json!(checks));
    }
    o.insert("acceptance".into(), json!(acceptance));
    if let Some(h) = handoff {
        o.insert("handoff".into(), json!(h));
    }
    Value::Object(o)
}

/// The result document (`report.ts`'s `result`): what `build --json` and
/// `rebase --json` print, kept in 0.1.2's shape with its own `version` 1.
fn result(
    ctx: &Context,
    run: &RunState,
    code: Exit,
    pulled: usize,
    merge_check: &[MergeCheck],
    handoffs: &[String],
    artifact: Option<&InstalledArtifact>,
) -> Result<Value> {
    let list = ctx.list_of()?;
    let acceptance = acceptance_rows(run);
    // An acceptance stop comes after every project-wide step passed: no patch fails the checks.
    let failure = run.stop.as_ref().and(run.stop_failure.as_ref());
    let acceptance_stop = failure.is_some_and(|f| f.acceptance.is_some());
    let stopped_on: Vec<&str> = match failure {
        Some(f) if !acceptance_stop => f.attribution.iter().map(|a| a.patch.as_str()).collect(),
        _ => Vec::new(),
    };
    let mut patches: Vec<Value> = Vec::new();
    for p in &run.plan {
        let check = merge_check.iter().find(|c| c.display == p.display);
        let rebased = run.rebased.iter().flatten().find(|x| x.patch == p.display);
        let checks = p.merge.is_some().then(|| {
            if stopped_on.contains(&p.display.as_str()) {
                "fail"
            } else if code == Exit::Ok || acceptance_stop {
                "pass"
            } else {
                "unknown"
            }
        });
        let shown = acceptance
            .iter()
            .find(|(d, _)| *d == p.display)
            .map_or("none", |(_, r)| r.as_str());
        let handoff = handoff_of(handoffs, &p.display).map(String::as_str);
        patches.push(plan_entry(
            p,
            rebased,
            check.and_then(|c| c.clean),
            checks,
            shown,
            handoff,
        ));
    }
    for p in &list.retired {
        patches.push(json!({
            "source": serde_json::to_value(&p.patch.source).unwrap_or(Value::Null),
            "display": display(&p.patch.source),
            "state": "retired",
            "acceptance": "skipped",
        }));
    }
    let build = run.command == Command::Build;
    let mut doc = Map::new();
    doc.insert("version".into(), json!(1));
    doc.insert("command".into(), json!(run.command.as_str()));
    if build {
        let tree = run.start.tree.clone().unwrap_or_else(|| ctx.repo.display().to_string());
        doc.insert("tree".into(), json!(tree));
    }
    doc.insert("outcome".into(), json!(outcome_of(code)));
    doc.insert("exitCode".into(), json!(code.code()));
    let mut upstream = json!({ "ref": run.upstream.r#ref, "tip": run.upstream.tip, "newCommits": pulled });
    // Only when pinned (spec 014, FR-007).
    if let (Some(pin), Value::Object(up)) = (&run.upstream.pin, &mut upstream) {
        up.insert("pin".into(), json!({ "commit": pin.commit, "tag": pin.tag }));
    }
    doc.insert("upstream".into(), upstream);
    doc.insert("patches".into(), Value::Array(patches));
    let steps: Vec<Value> = if build {
        step_results(ctx, run, code)?
            .into_iter()
            .map(|s| json!({ "name": s.name, "result": s.result.as_str(), "log": s.log }))
            .collect()
    } else {
        Vec::new()
    };
    doc.insert("steps".into(), Value::Array(steps));
    doc.insert("harness".into(), harness_totals(&run.harness.uses));
    if let Some(a) = artifact {
        doc.insert(
            "artifact".into(),
            json!({ "installed": a.installed, "previous": a.previous }),
        );
    }
    // Only with a publish target, once the run finished (contracts/json.md).
    if let Some(p) = &run.publication {
        doc.insert("publication".into(), serde_json::to_value(p).unwrap_or(Value::Null));
    }
    doc.insert(
        "report".into(),
        json!(Path::new(&run.report_dir).join("report.md").display().to_string()),
    );
    Ok(Value::Object(doc))
}

/// Points `reports/latest` at the newest run: a link made under a temporary
/// name and renamed over the old one, so `latest` is never missing.
pub fn link_latest(reports: &Path, run_dir: &Path) -> Result<()> {
    let link = reports.join("latest");
    let temporary = reports.join(format!("latest.tmp-{}", std::process::id()));
    let _ = std::fs::remove_file(&temporary);
    let target = run_dir.file_name().map(Path::new).unwrap_or(run_dir);
    std::os::unix::fs::symlink(target, &temporary)?;
    if let Err(e) = std::fs::rename(&temporary, &link) {
        let _ = std::fs::remove_file(&temporary);
        return Err(e.into());
    }
    Ok(())
}

/// Deletes all but the `keep` newest run directories, all but the `keep`
/// newest logs of rollbacks made without a stopped run (FR-047), and all but
/// the `keep` newest logs of `debaser push` (spec 013).
pub fn prune(reports: &Path, keep: usize) {
    for prefix in ["", "rollback-", "push-"] {
        let dirs = report_dirs(reports, prefix);
        let excess = dirs.len().saturating_sub(keep);
        for name in &dirs[..excess] {
            let _ = std::fs::remove_dir_all(reports.join(name));
        }
    }
}

/// Whether `name` is a report directory name: `YYYYMMDD-HHMMSS[-n]` after `prefix`.
fn report_name(name: &str, prefix: &str) -> bool {
    let Some(rest) = name.strip_prefix(prefix) else {
        return false;
    };
    let b = rest.as_bytes();
    let digits = |s: &[u8]| !s.is_empty() && s.iter().all(u8::is_ascii_digit);
    b.len() >= 15
        && digits(&b[..8])
        && b[8] == b'-'
        && digits(&b[9..15])
        && (b.len() == 15 || (b[15] == b'-' && digits(&b[16..])))
}

/// Sorts `20261104-100000-2` after `20261104-100000`.
fn order(name: &str) -> f64 {
    let mut parts = name.split('-');
    let day: f64 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(f64::NAN);
    let time: f64 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(f64::NAN);
    let n: f64 = parts.next().map_or(1.0, |p| p.parse().unwrap_or(f64::NAN));
    day * 1e8 + time * 100.0 + n
}

/// The run directories under `reports` whose names start with `prefix`, oldest first.
pub fn report_dirs(reports: &Path, prefix: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(reports) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| report_name(n, prefix))
        .collect();
    names.sort_by(|a, b| {
        let (x, y) = (order(&a[prefix.len()..]), order(&b[prefix.len()..]));
        x.partial_cmp(&y).filter(|o| o.is_ne()).unwrap_or_else(|| a.cmp(b))
    });
    names
}

/// The result document of a run directory's `result.json`, unwrapped from its
/// envelope; `None` when there is none or it can't be read.
pub fn result_of(report_dir: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(report_dir.join("result.json")).ok()?;
    let mut raw: Value = serde_json::from_str(&text).ok()?;
    if raw.get("version").and_then(Value::as_u64) != Some(RESULT_VERSION) {
        return None;
    }
    raw.get_mut("result").map(Value::take).filter(Value::is_object)
}

/// The newest kept build report's result, if any.
pub fn last_build_result(reports: &Path) -> Option<Value> {
    last_build_result_where(reports, |_| true)
}

/// The newest kept build report's result that `accept` takes; an unreadable
/// report is passed over. "rebuild" is what versions before the rename wrote.
pub fn last_build_result_where(reports: &Path, accept: impl Fn(&Value) -> bool) -> Option<Value> {
    report_dirs(reports, "").into_iter().rev().find_map(|name| {
        let result = result_of(&reports.join(name))?;
        let command = result.get("command").and_then(Value::as_str);
        (matches!(command, Some("build" | "rebuild")) && accept(&result)).then_some(result)
    })
}

/// The `source_key`s of a build result's patches in `state`, in merge order;
/// malformed entries (from a hand-edited or foreign report) are left out.
pub fn result_keys(result: &Value, state: &str) -> Vec<String> {
    let Some(patches) = result.get("patches").and_then(Value::as_array) else {
        return Vec::new();
    };
    patches
        .iter()
        .filter(|p| p.get("state").and_then(Value::as_str) == Some(state))
        .filter_map(|p| serde_json::from_value::<Source>(p.get("source")?.clone()).ok())
        .map(|s| source_key(&s))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::events::RunEvent;
    use serde_json::json;

    #[test]
    fn attribute_summary_matches_drift_clash_and_empty_results() {
        assert_eq!(attribution_summary(&[], true), "not attributed");
        assert_eq!(
            attribution_summary(
                &[vec![Attribution {
                    kind: AttributionKind::BuildDrift,
                    patch: "#231".into(),
                    others: Vec::new(),
                }]],
                false
            ),
            "drift: #231"
        );
        assert_eq!(
            attribution_summary(
                &[vec![
                    Attribution {
                        kind: AttributionKind::BuildClash,
                        patch: "#231".into(),
                        others: vec!["#232".into()],
                    },
                    Attribution {
                        kind: AttributionKind::BuildClash,
                        patch: "#232".into(),
                        others: vec!["#231".into()],
                    },
                ]],
                false
            ),
            "clash between 2 patches"
        );
        assert_eq!(
            attribution_summary(
                &[vec![Attribution {
                    kind: AttributionKind::BuildDrift,
                    patch: "#231".into(),
                    others: Vec::new(),
                }]],
                true,
            ),
            "drift: #231 · not attributed"
        );
        assert_eq!(
            attribution_summary(
                &[
                    vec![Attribution {
                        kind: AttributionKind::BuildClash,
                        patch: "#231".into(),
                        others: vec!["#232".into()],
                    }],
                    vec![Attribution {
                        kind: AttributionKind::BuildClash,
                        patch: "#233".into(),
                        others: vec!["#234".into()],
                    }],
                ],
                false,
            ),
            "clashes: 2 groups"
        );
        let clash = |patch: &str, others: &[&str]| Attribution {
            kind: AttributionKind::BuildClash,
            patch: patch.into(),
            others: others.iter().map(|o| o.to_string()).collect(),
        };
        // Two pairs of one failure are two groups; the same pair of two fixes is one.
        let pairs = vec![
            clash("#1", &["#2"]),
            clash("#1", &["#3"]),
            clash("#2", &["#1"]),
            clash("#3", &["#1"]),
        ];
        assert_eq!(attribution_summary(&[pairs], false), "clashes: 2 groups");
        let pair = vec![clash("#1", &["#2"]), clash("#2", &["#1"])];
        assert_eq!(
            attribution_summary(&[pair.clone(), pair], false),
            "clash between 2 patches"
        );
        assert_eq!(
            attribution_summary(&[vec![clash("#3", &["#1", "#2"])]], false),
            "clash between 3 patches"
        );
        let fixes = vec![
            Fix {
                step: "test".into(),
                commit: String::new(),
                by: FixBy::Agent,
                files: Vec::new(),
                log: None,
                acceptance: None,
                attribution: Some(vec![Attribution {
                    kind: AttributionKind::BuildClash,
                    patch: "#231".into(),
                    others: vec!["#232".into()],
                }]),
                unattributed: None,
            },
            Fix {
                step: "test".into(),
                commit: String::new(),
                by: FixBy::Agent,
                files: Vec::new(),
                log: None,
                acceptance: None,
                attribution: Some(vec![Attribution {
                    kind: AttributionKind::BuildClash,
                    patch: "#233".into(),
                    others: vec!["#234".into()],
                }]),
                unattributed: None,
            },
        ];
        assert_eq!(attribution_summary_for_fixes(&fixes), "clashes: 2 groups");
    }

    #[test]
    fn a_fix_is_attributed_on_the_tree_before_it_and_says_why_it_has_no_handoff() {
        use crate::core::runstate::Unattributed;
        // The first fix removes b.txt, which the step refuses; the second one
        // answers a failure that its own parent no longer shows.
        let mut w = crate::run::verifyloop::tests::merged(
            "attribute-before",
            None,
            &[("test", "test ! -e b.txt || { echo 'b.txt must not exist'; exit 1; }")],
        );
        w.run.report_dir = w.repo.dir.join(".git/reports/r").display().to_string();
        let log = w.repo.dir.join(".git/test.log");
        std::fs::write(&log, "b.txt must not exist\n").unwrap();
        for args in [&["rm", "-q", "b.txt"][..], &["rm", "-q", "a.txt"]] {
            w.repo.run(args);
            w.repo.run(&["commit", "-q", "-m", "fix"]);
            w.run.fixes.push(crate::core::runstate::Fix {
                step: "test".into(),
                commit: w.repo.run(&["rev-parse", "HEAD"]),
                by: FixBy::Agent,
                files: vec![args[2].into()],
                log: Some(log.display().to_string()),
                acceptance: None,
                attribution: None,
                unattributed: None,
            });
        }
        let names = crate::run::common::run_names(&w.ctx, NameMode::Plain);
        write_report(&w.ctx, &mut w.run, Exit::Ok, &["built".into()], None, &names).unwrap();
        let [first, second] = &w.run.fixes[..] else { panic!() };
        assert_eq!(first.attribution.as_ref().unwrap()[0].patch, "adds-b");
        assert_eq!(first.unattributed, None);
        assert_eq!(second.attribution, Some(Vec::new()));
        assert_eq!(second.unattributed, Some(Unattributed::NotReproduced));
        let report = |w: &crate::run::mergeloop::tests::World| {
            std::fs::read_to_string(Path::new(&w.run.report_dir).join("report.md")).unwrap()
        };
        let md = report(&w);
        assert!(md.contains("test (agent): b.txt\n"), "{md}");
        assert!(
            md.contains("test (agent): a.txt (the failure did not reproduce; no handoff)\n"),
            "{md}"
        );
        // A state from before the reasons were kept.
        w.run.fixes[1].unattributed = None;
        write_report(&w.ctx, &mut w.run, Exit::Ok, &["built".into()], None, &names).unwrap();
        let md = report(&w);
        assert!(
            md.contains("a.txt (no merged patch touches a file the failure names; no handoff)"),
            "{md}"
        );
    }

    #[test]
    fn an_isolated_attribution_error_does_not_complete_the_live_stage() {
        let mut w = crate::run::verifyloop::tests::merged("attribute-error", None, &[("test", "true")]);
        let log = w.repo.dir.join("test.log");
        std::fs::write(&log, "failure near b.txt\n").unwrap();
        w.run.report_dir = w.repo.dir.join("reports/r").display().to_string();
        w.run.fixes.push(crate::core::runstate::Fix {
            step: "test".into(),
            commit: w.repo.run(&["rev-parse", "HEAD"]),
            by: FixBy::Agent,
            files: vec!["b.txt".into()],
            log: Some(log.display().to_string()),
            acceptance: None,
            attribution: None,
            unattributed: None,
        });
        let sink_events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = sink_events.clone();
        w.ctx.sink = Some(Box::new(move |event| captured.lock().unwrap().push(event)));

        let config_dir = w.ctx.dir.clone();
        let previous_start = w.run.timing.active_ms;
        w.run.timing.open.insert("attribute".into(), previous_start);
        std::fs::remove_dir_all(&config_dir).unwrap();
        std::fs::write(&config_dir, "block work directory creation").unwrap();
        let artifact = InstalledArtifact {
            installed: None,
            previous: None,
        };
        let result = write_report(&w.ctx, &mut w.run, Exit::Ok, &[], Some(&artifact), &Names::plain());
        assert!(result.is_err());
        assert_eq!(w.run.timing.open.get("attribute"), Some(&previous_start));
        let events = sink_events.lock().unwrap();
        assert!(events.iter().any(|event| matches!(
            event,
            RunEvent::Stage {
                stage: Stage::Attribute,
                state: StageState::Start,
                ..
            }
        )));
        let discovery = events
            .iter()
            .position(|event| matches!(event, RunEvent::AttributeProgress { total: None, .. }))
            .unwrap();
        assert!(
            events
                .iter()
                .enumerate()
                .any(|(index, event)| index > discovery && matches!(event, RunEvent::Estimate { .. }))
        );
        assert!(!events.iter().any(|event| matches!(
            event,
            RunEvent::Stage {
                stage: Stage::Attribute,
                state: StageState::Done,
                ..
            }
        )));
        drop(events);

        // A resumed report may have every fix attributed already while the
        // stage timer from the interrupted attempt remains open.
        w.run.fixes[0].attribution = Some(Vec::new());
        std::fs::remove_file(&config_dir).unwrap();
        std::fs::create_dir_all(config_dir.join("reports")).unwrap();
        sink_events.lock().unwrap().clear();
        write_report(&w.ctx, &mut w.run, Exit::Ok, &[], Some(&artifact), &Names::plain()).unwrap();
        assert!(!w.run.timing.open.contains_key("attribute"));
        assert!(w.run.timing.items.contains_key("attribute"));
        let events = sink_events.lock().unwrap();
        assert!(events.iter().any(|event| matches!(
            event,
            RunEvent::Stage {
                stage: Stage::Attribute,
                state: StageState::Done,
                summary: Some(summary),
                ..
            } if summary == "not attributed"
        )));
    }

    #[test]
    fn report_directories_sort_by_time_and_then_by_their_number() {
        let root = std::env::temp_dir().join(format!("debaser-reports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for name in [
            "20261104-100000-2",
            "20261104-100000",
            "20261103-235959",
            "latest",
            "x20261104-100000",
        ] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        assert_eq!(
            report_dirs(&root, ""),
            ["20261103-235959", "20261104-100000", "20261104-100000-2"]
        );
        let write = |name: &str, v: Value| std::fs::write(root.join(name).join("result.json"), v.to_string()).unwrap();
        write(
            "20261104-100000",
            json!({"version": 2, "result": {"command": "build", "outcome": "success", "patches": [
                {"state": "merged", "source": {"kind": "pr", "repo": "acme/widget", "number": 1}},
                {"state": "merged", "source": "broken"},
                {"state": "skipped-merged", "source": {"kind": "branch", "name": "b"}}
            ]}}),
        );
        write("20261104-100000-2", json!({"version": 1, "command": "build"}));
        let last = last_build_result(&root).unwrap();
        assert_eq!(last["outcome"], "success");
        assert_eq!(result_keys(&last, "merged").len(), 1);
        assert_eq!(result_keys(&last, "skipped-merged").len(), 1);
        assert!(last_build_result_where(&root, |r| r["outcome"] == "stopped").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn used(kind: HarnessTask, ok: bool, usage: Option<(f64, f64)>) -> HarnessUse {
        HarnessUse {
            call: 1,
            kind,
            patch: Some("acme/widget#7".into()),
            step: Some("test".into()),
            branch: Some("mine".into()),
            attempt: 2,
            ok,
            reason: (!ok).then(|| "it changed nothing".to_string()),
            seconds: 1.5,
            usage: usage.map(|(input, output)| Usage { input, output }),
        }
    }

    #[test]
    fn token_counts_show_thousands_with_one_decimal_rounded_as_javascript_does() {
        assert_eq!(tokens(999.0), "999");
        assert_eq!(tokens(1000.0), "1.0k");
        assert_eq!(tokens(1250.0), "1.3k");
        assert_eq!(tokens(51049.0), "51.0k");
    }

    #[test]
    fn the_harness_section_totals_the_calls_and_lists_each_one() {
        let uses = [
            used(HarnessTask::Conflict, true, Some((12000.0, 800.0))),
            used(HarnessTask::Check, false, None),
            used(HarnessTask::RebaseCheck, true, Some((1000.0, 200.0))),
        ];
        assert_eq!(
            harness_lines(&uses),
            vec![
                "- 3 calls, 2 accepted, tokens 13.0k in / 1.0k out (1 call unknown)",
                "- acme/widget#7 conflict try 2: accepted, 12.0k in / 800 out",
                "- test fix try 2: rejected: it changed nothing, tokens unknown",
                "- mine test rebased-branch fix try 2: accepted, 1.0k in / 200 out",
            ]
        );
        assert_eq!(harness_lines(&uses[1..2])[0], "- 1 call, 0 accepted, tokens unknown");
        assert_eq!(
            harness_totals(&uses),
            json!({"calls": 3, "tokens": {"input": 13000, "output": 1000}})
        );
        assert_eq!(harness_totals(&[]), json!({"calls": 0, "tokens": null}));
    }

    #[test]
    fn latest_points_at_the_newest_run_and_old_runs_are_pruned() {
        let root = std::env::temp_dir().join(format!("debaser-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for i in 0..12 {
            std::fs::create_dir_all(root.join(format!("20261104-1000{i:02}"))).unwrap();
            std::fs::create_dir_all(root.join(format!("rollback-20261104-1000{i:02}"))).unwrap();
            std::fs::create_dir_all(root.join(format!("push-20261104-1000{i:02}"))).unwrap();
        }
        link_latest(&root, &root.join("20261104-100011")).unwrap();
        link_latest(&root, &root.join("20261104-100010")).unwrap();
        assert_eq!(
            std::fs::read_link(root.join("latest")).unwrap(),
            std::path::PathBuf::from("20261104-100010")
        );
        prune(&root, 10);
        let runs = report_dirs(&root, "");
        assert_eq!(runs.len(), 10);
        assert_eq!(runs[0], "20261104-100002");
        assert_eq!(report_dirs(&root, "rollback-").len(), 10);
        assert_eq!(report_dirs(&root, "push-").len(), 10);
        assert_eq!(report_dirs(&root, "push-")[0], "push-20261104-100002");
        // No temporary link is left behind.
        assert!(
            std::fs::read_dir(&root)
                .unwrap()
                .flatten()
                .all(|e| !e.file_name().to_string_lossy().contains(".tmp-"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_handoff_is_found_by_the_slug_of_its_patch() {
        let handoffs = vec![
            "/r/handoffs/acme-widget-7.md".to_string(),
            "/r/handoffs/mine.md".to_string(),
        ];
        assert_eq!(handoff_of(&handoffs, "acme/widget#7"), Some(&handoffs[0]));
        assert_eq!(handoff_of(&handoffs, "Mine"), Some(&handoffs[1]));
        assert_eq!(handoff_of(&handoffs, "other"), None);
    }

    // --- spec 008: replacedLocal and the move lines ---------------------------

    use crate::core::runstate::{PlannedPatch, RebaseResult, Replaced, Start, UpstreamTip};

    fn old() -> String {
        "1".repeat(40)
    }

    fn moved() -> Replaced {
        Replaced {
            local: old(),
            origin: "2".repeat(40),
            worktree: None,
        }
    }

    fn result_for(patch: &str, outcome: &str, replaced: bool) -> RebaseResult {
        let mut r: RebaseResult = serde_json::from_value(json!({
            "patch": patch, "branch": patch, "from": "2".repeat(40), "to": null, "lease": "", "outcome": outcome,
        }))
        .unwrap();
        r.replaced = replaced.then(moved);
        r
    }

    fn planned(source: Source, display: &str, replaced: bool) -> PlannedPatch {
        PlannedPatch {
            substitution: None,
            source,
            display: display.into(),
            description: String::new(),
            commit: Some("2".repeat(40)),
            r#ref: "refs/heads/x".into(),
            pr_link: None,
            pr_body: None,
            pr_state: None,
            pin: None,
            acceptance: None,
            skip: None,
            merge: Some("3".repeat(40)),
            older: None,
            replaced: replaced.then(moved),
            held: None,
            divergence: None,
        }
    }

    fn branch(name: &str) -> Source {
        Source::Branch { name: name.into() }
    }

    fn keys_of(v: &Value) -> Vec<&str> {
        v.as_object().unwrap().keys().map(String::as_str).collect()
    }

    #[test]
    fn replaced_local_comes_right_after_rebase_or_where_rebase_would_be_and_before_merges() {
        let p = planned(branch("one"), "one", true);
        let r = result_for("one", "current", true);
        let e = plan_entry(&p, Some(&r), Some(true), Some("pass"), "none", None);
        assert_eq!(
            keys_of(&e),
            [
                "source",
                "display",
                "state",
                "rebase",
                "replacedLocal",
                "merges",
                "checks",
                "acceptance"
            ]
        );
        assert_eq!(e["replacedLocal"], json!(old()));
        // Rebasing off: no rebase key.
        let e = plan_entry(&p, None, Some(true), Some("pass"), "none", None);
        assert_eq!(
            keys_of(&e),
            [
                "source",
                "display",
                "state",
                "replacedLocal",
                "merges",
                "checks",
                "acceptance"
            ]
        );
        // A PR opened from the moved branch: after its `pr`.
        let mut pr = planned(
            Source::Pr {
                repo: "acme/widget".into(),
                number: 5,
            },
            "acme/widget#5",
            true,
        );
        pr.pr_link = Some("https://github.com/acme/widget/pull/5".into());
        let e = plan_entry(&pr, None, None, Some("pass"), "none", None);
        assert_eq!(
            keys_of(&e),
            [
                "source",
                "display",
                "state",
                "pr",
                "replacedLocal",
                "checks",
                "acceptance"
            ]
        );
        // Agent fixes (spec 013): after `rebase` and `replacedLocal`, before `merges`.
        let mut fixed = r.clone();
        fixed.review = Some(crate::core::runstate::Review {
            fixes: vec!["5".repeat(40)],
            accepted: false,
            base: "6".repeat(40),
            newest: true,
            worktree: None,
        });
        let e = plan_entry(&p, Some(&fixed), Some(true), Some("pass"), "none", None);
        assert_eq!(
            keys_of(&e),
            [
                "source",
                "display",
                "state",
                "rebase",
                "replacedLocal",
                "fixes",
                "fixesAccepted",
                "merges",
                "checks",
                "acceptance"
            ]
        );
        assert_eq!(
            (&e["fixes"], &e["fixesAccepted"]),
            (&json!(["5".repeat(40)]), &json!(false))
        );
        // Nothing moved: the entry is as it was.
        let p = planned(branch("one"), "one", false);
        let r = result_for("one", "current", false);
        let e = plan_entry(
            &p,
            Some(&r),
            Some(true),
            Some("pass"),
            "none",
            Some("/r/handoffs/one.md"),
        );
        assert_eq!(
            keys_of(&e),
            [
                "source",
                "display",
                "state",
                "rebase",
                "merges",
                "checks",
                "acceptance",
                "handoff"
            ]
        );
    }

    fn a_run(command: Command) -> RunState {
        RunState::new(
            command,
            "t".into(),
            Start::default(),
            UpstreamTip::default(),
            Phase::Report,
        )
    }

    #[test]
    fn the_report_states_a_move_only_in_own_branches_neither_in_the_rebased_branches_nor_the_notes() {
        // Spec 013, FR-008: the move is stated once, in "Own branches".
        let names = Names::plain();
        assert_eq!(
            rebased_items(&[result_for("one", "current", true)], &names),
            ["- one: current"]
        );
        assert_eq!(
            rebased_items(&[result_for("one", "current", false)], &names),
            ["- one: current"]
        );
        let mut run = a_run(Command::Build);
        run.plan = vec![
            planned(branch("one"), "one", true),
            planned(branch("two"), "two", false),
        ];
        run.events.push(crate::core::runstate::Event {
            kind: "note".into(),
            patch: Some("two".into()),
            step: None,
            detail: Some("a note".into()),
        });
        // With rebasing off too: the move is in "Own branches" only.
        assert_eq!(notes_items(&run), ["- two: a note"]);
        run.plan[0].replaced = None;
        assert_eq!(notes_items(&run), ["- two: a note"]);
        // With rebasing on: neither in the notes.
        run.plan[0].replaced = Some(moved());
        run.rebased = Some(vec![result_for("one", "current", true)]);
        assert_eq!(notes_items(&run), ["- two: a note"]);
    }

    #[test]
    fn continuation_lines_stay_under_their_item_in_the_report() {
        use crate::core::runstate::Divergence;
        let mut r = result_for("one", "skipped", false);
        r.reason = Some("the local branch and origin/one have diverged".into());
        r.diverged = Some(true);
        r.lease = "9".repeat(40);
        r.divergence = Some(Divergence {
            local_only: vec!["4c5d6e7 Fix it".into()],
            more: 0,
            error: None,
            worktree: None,
            origin: String::new(),
        });
        // The local-only commits and both ways out are in "Own branches" (spec 011).
        assert_eq!(
            rebased_items(&[r], &Names::plain()),
            ["- one: skipped: the local branch and origin/one have diverged"]
        );
        // A warning of several lines from a run state of spec 008 stays together.
        let mut run = a_run(Command::Build);
        run.events.push(crate::core::runstate::Event {
            kind: "warning".into(),
            patch: Some("one".into()),
            step: None,
            detail: Some("diverged; using the local branch\nlocal only: 4c5d6e7 Fix it\ntake: x".into()),
        });
        assert_eq!(
            notes_items(&run),
            [
                "- warning: one: diverged; using the local branch",
                "  local only: 4c5d6e7 Fix it",
                "  take: x"
            ]
        );
    }

    /// Spec 011, FR-013: "Own branches" holds the block's markdown; without
    /// an entry the section is left out, so every other report keeps its text.
    #[test]
    fn the_own_branches_section_is_there_only_with_an_entry() {
        assert!(own_section(Vec::new()).is_empty());
        let body = vec![
            "- b: older copy, the build used origin's copy".to_string(),
            "  - update the worktree:".into(),
            "    ```".into(),
            "    git -C /w/b reset --keep 2222222".into(),
            "    ```".into(),
        ];
        let mut want = vec!["## Own branches".to_string(), String::new()];
        want.extend(body.clone());
        want.push(String::new());
        assert_eq!(own_section(body), want);
    }

    /// Spec 013, FR-019: in the report a PR is a Markdown link; a name
    /// without a page stays plain.
    #[test]
    fn the_report_links_prs_and_leaves_names_without_a_page_plain() {
        let mut list = crate::core::patchlist::create(crate::core::patchlist::Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        list.patches = vec![crate::core::patchlist::Patch {
            source: Source::Pr {
                repo: "acme/widget".into(),
                number: 12,
            },
            description: String::new(),
            added: "2026-12-13".into(),
            substitution: None,
            pin: None,
            acceptance: None,
        }];
        let names = Names::of_target(NameMode::Markdown, "/tmp/fork", &list);
        let pr = result_for("acme/widget#12", "current", false);
        let own = result_for("mine", "current", false);
        assert_eq!(
            rebased_items(&[pr, own], &names),
            [
                "- [acme/widget#12](https://github.com/acme/widget/pull/12): current",
                "- mine: current"
            ]
        );
    }

    /// Spec 013, FR-019: in "Rebased branches" the new tip of a branch pushed
    /// in the run and the agent's fixes pushed with it are Markdown links to
    /// their commits on origin; a branch whose push was refused keeps its ids
    /// as text, and so does every id without an origin page.
    #[test]
    fn the_report_links_the_commits_a_run_pushed_to_origin() {
        use crate::core::runstate::{RebaseHow, Review};
        let list = crate::core::patchlist::create(crate::core::patchlist::Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        });
        let rebased = |name: &str, push: PushOutcome| {
            let mut r = result_for(name, "rebased", false);
            r.to = Some("4".repeat(40));
            r.how = Some(RebaseHow::Clean);
            r.review = Some(Review {
                fixes: vec!["5".repeat(40)],
                accepted: true,
                base: "6".repeat(40),
                newest: true,
                worktree: None,
            });
            r.push = Some(push);
            r
        };
        let results = [
            rebased("one", PushOutcome::Pushed),
            rebased("two", PushOutcome::Refused),
        ];
        let names = Names::of_target(NameMode::Markdown, "github.com/me/widget", &list);
        let (to, fix) = ("4".repeat(40), "5".repeat(40));
        assert_eq!(
            rebased_items(&results, &names),
            [
                format!(
                    "- rebased one: 2222222 to [4444444](https://github.com/me/widget/commit/{to}) (clean); the agent fixed its checks in [5555555](https://github.com/me/widget/commit/{fix}) (accepted); pushed"
                ),
                "- rebased two: 2222222 to 4444444 (clean); the agent fixed its checks in 5555555 (accepted); undo: git branch -f two refs/debaser/rebase-backup/two; push refused".to_string(),
            ]
        );
        let unlinked = Names::of_target(NameMode::Markdown, "/tmp/fork", &list);
        assert_eq!(
            rebased_items(&results[..1], &unlinked),
            ["- rebased one: 2222222 to 4444444 (clean); the agent fixed its checks in 5555555 (accepted); pushed"]
        );
    }

    /// Spec 013, research R5: "Pushes" lists each push, refusal, held
    /// branch and waiting branch once, the build branch last, with
    /// `debaser push <b>` for what waits; without any, no section.
    #[test]
    fn the_pushes_section_names_each_push_and_what_waits() {
        use crate::core::runstate::{BranchPush, Review};
        let dir = std::env::temp_dir().join(format!("debaser-report-pushes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("two-push.log");
        std::fs::write(
            &log,
            "$ git push x\nTo /f.git\n ! [remote rejected] abc -> two (pre-receive hook declined)\n",
        )
        .unwrap();
        let rebased = |name: &str| {
            let mut r = result_for(name, "rebased", false);
            r.to = Some("4".repeat(40));
            r
        };
        let mut pushed = rebased("one");
        pushed.push = Some(PushOutcome::Pushed);
        let mut refused = rebased("two");
        refused.push = Some(PushOutcome::Refused);
        refused.push_detail = Some(log.display().to_string());
        let mut held = rebased("three");
        held.push = Some(PushOutcome::Held);
        held.review = Some(Review {
            fixes: vec!["5".repeat(40)],
            accepted: false,
            base: "6".repeat(40),
            newest: true,
            worktree: None,
        });
        let waits = rebased("four");
        let current = result_for("five", "current", false);
        let mut run = a_run(Command::Build);
        let names = Names::plain();
        assert!(pushes_section(&run, &names, None).is_empty());
        run.rebased = Some(vec![current.clone()]);
        assert!(pushes_section(&run, &names, None).is_empty());
        run.rebased = Some(vec![pushed, refused, held, waits, current]);
        run.branch_push = Some(BranchPush {
            pushed: false,
            tip: "7".repeat(40),
            reason: Some("fatal: Could not read from remote repository.".into()),
            log: Some("/r/push.log".into()),
        });
        let names = Names::of_target(
            crate::views::names::NameMode::Plain,
            "",
            &crate::core::patchlist::create(crate::core::patchlist::Upstream {
                repo: "acme/widget".into(),
                remote: "upstream".into(),
                branch: "main".into(),
                pin: None,
            }),
        );
        assert_eq!(
            pushes_section(&run, &names, None),
            [
                "## Pushes",
                "",
                "- pushed one to origin",
                "- push of two refused: ! [remote rejected] abc -> two (pre-receive hook declined) (log: two-push.log); retry: `debaser push two`",
                "- three is held for review of its agent fixes (see \"Agent fixes to review\")",
                "- four waits for a push: `debaser push four`",
                "- push of debaser to origin failed: fatal: Could not read from remote repository. (log: push.log); retry: `debaser push debaser`",
                "",
            ]
        );
        // The published branch waits for nothing.
        assert!(
            !pushes_items(&run, &names, Some("four"))
                .iter()
                .any(|l| l.contains("four"))
        );
        run.rebased = None;
        run.branch_push.as_mut().unwrap().pushed = true;
        assert_eq!(pushes_items(&run, &names, None), ["- pushed debaser to origin"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stopped rebase run's report names the moves of the targets it has
    /// not rebased yet (research R7), once: in "Own branches" (spec 013, FR-008).
    #[test]
    fn a_stopped_rebase_runs_report_names_the_moves_of_targets_not_reached_yet() {
        use crate::core::runstate::RebaseTarget;
        let mut run = a_run(Command::Rebase);
        let target = |name: &str| RebaseTarget {
            patch: name.into(),
            branch: name.into(),
            from: "2".repeat(40),
            lease: String::new(),
            local: Some("2".repeat(40)),
            conflicts: true,
            worktree: None,
            pending: None,
            replaced: Some(moved()),
        };
        run.phase = Phase::Rebase {
            targets: vec![target("two")],
            cursor: 0,
            stop: None,
        };
        let moved_of = |run: &RunState| -> Vec<String> {
            crate::rebase::own_block::entries_of_run(run)
                .into_iter()
                .filter_map(|e| match e {
                    crate::rebase::own_block::Entry::Moved { branch, .. } => Some(branch),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(moved_of(&run), ["two"]);
        assert!(rebased_items(&[], &Names::plain()).is_empty());
        // Past the cursor, the target's result tells.
        run.phase = Phase::Rebase {
            targets: vec![target("two")],
            cursor: 1,
            stop: None,
        };
        assert!(moved_of(&run).is_empty());
    }
}
