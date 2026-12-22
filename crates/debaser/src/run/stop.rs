//! Stopping a run (port of `src/run/stop.ts`, pulled forward from T070 because
//! the merge, verify and acceptance loops end in it).

use std::path::{Path, PathBuf};

use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Exit, Result};
use crate::core::paths::{Env, resolve};
use crate::core::runstate::{Attribution, AttributionKind, RunState, Stop, StopFailure, unattributed_words};
use crate::git::git::head;
use crate::git::snapshot::snapshot;
use crate::harness::prompts::{Var, fill, template};
use crate::harness::select::{Harness, Task, configured};
use crate::plugins::parsers::registry::for_step;
use crate::recipes::format::PromptName;
use crate::report::report::write_report;
use crate::run::common::{merged_patches, save, upstream_line};
use crate::run::end::end_run;
use crate::run::stop_view::{ByHand, Command, Detail, StopView};
use crate::steps::attribute::{attribute, clash_groups};
use crate::steps::commands::word;

/// A failing step a run stops at: what it ran and its output. `acceptance`
/// names the patch whose acceptance check it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepFailure {
    pub step: String,
    pub command: String,
    pub log: String,
    pub acceptance: Option<String>,
}

/// The patch a conflict stop is about, as the prompt names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictPatch {
    pub display: String,
    pub description: String,
    pub pr_link: Option<String>,
    pub pr_body: Option<String>,
}

/// Stops the run with `code` (FR-014). `view` is what the stop prints; this
/// adds the failing output, what caused it, the build directory, the report
/// and the handoffs to it, and the agent prompt for a failing step.
/// `report_reason` is the report's account of the stop, as 0.1.2 worded it,
/// so `report.md` stays the same (FR-012).
pub fn stop(
    ctx: &Context,
    run: &mut RunState,
    code: Exit,
    mut view: StopView,
    report_reason: &[String],
    failure: Option<&StepFailure>,
) -> Result<Outcome> {
    run.stop = Some(Stop {
        code: code.code(),
        snapshot: snapshot(&ctx.repo),
    });
    // The failure the last stop worked out (kept by `continue`), so a stop at
    // the same one doesn't run the attribution again.
    let known = run.stop_failure.take();
    let blamed = match failure {
        Some(f) => Some(blame(ctx, run, f, known)?),
        None => None,
    };
    run.stop_failure = blamed.clone();
    save(ctx, run)?;
    let why = blamed.as_ref().and_then(|b| cause(&b.attribution));
    let why_not = blamed
        .as_ref()
        .and_then(|b| unattributed_words(&b.attribution, b.unattributed))
        .map(|words| format!("not attributed: {words}"));
    let failing = match &blamed {
        Some(b) => summary_of(ctx, &b.step, Path::new(&b.log))?,
        None => None,
    };
    let mut reason = vec![report_reason.first().cloned().unwrap_or_default()];
    if let Some(failing) = &failing {
        reason.push(format!("failing: {failing}"));
    }
    if let Some(why) = &why {
        reason.push(format!("caused by: {why}"));
    } else if let Some(why_not) = &why_not {
        reason.push(why_not.clone());
    }
    reason.extend(report_reason.iter().skip(1).cloned());
    let handoffs = write_report(
        ctx,
        run,
        code,
        &reason,
        None,
        &crate::run::common::run_names(ctx, crate::run::common::run_name_mode(ctx)),
    )?;
    let agent = match (failure, &blamed) {
        (Some(f), Some(b)) if f.acceptance.is_none() => Some(agent_hint(ctx, run, f, b, why.as_deref())?),
        _ => None,
    };
    if let Some(failing) = failing {
        match view.cause {
            None => view.cause = Some(format!("failing: {failing}")),
            Some(_) => view.details.push(Detail::new("Failing", failing)),
        }
    }
    if let Some(why) = why.or(why_not) {
        view.details.push(Detail::new("Caused by", why));
    }
    add_places(ctx, run, &mut view, &handoffs);
    // Where the harness has a fix of its own, running an agent by hand is part of it.
    if view.fix.is_empty()
        && let Some(agent) = agent
    {
        view.alternatives.push(agent_route(agent));
    }
    view.sort_details();
    Ok(end_run(ctx, run, Outcome::stopped(code, view)))
}

/// The build directory (where to fix it, not the checkout debaser was started
/// from, FR-011), the report, and the handoffs folder with its file count.
pub fn add_places(ctx: &Context, run: &RunState, view: &mut StopView, handoffs: &[String]) {
    view.details
        .push(Detail::new("Build dir", ctx.repo.display().to_string()));
    view.details.push(Detail::new(
        "Report",
        Path::new(&run.report_dir).join("report.md").display().to_string(),
    ));
    if let Some(first) = handoffs.first() {
        let folder = Path::new(first)
            .parent()
            .map(|p| format!("{}/", p.display()))
            .unwrap_or_default();
        view.details.push(Detail {
            count: Some(handoffs.len()),
            ..Detail::new("Handoffs", folder)
        });
    }
}

/// The route of running an agent by hand on a prompt debaser wrote.
pub fn agent_route(command: String) -> ByHand {
    ByHand::new("Or let an agent do it:", vec![Command::new(command)])
}

/// The failing output in a few words, from the step's parser; `None` when it
/// says nothing (or the log is gone).
pub fn summary_of(ctx: &Context, step: &str, log: &Path) -> Result<Option<String>> {
    let Ok(bytes) = std::fs::read(log) else {
        return Ok(None);
    };
    let parser = ctx
        .recipe_of()?
        .steps
        .iter()
        .find(|s| s.name == step)
        .and_then(|s| s.parser);
    let summary = for_step(parser.map(|p| p.as_str()))
        .parse(&String::from_utf8_lossy(&bytes), &ctx.repo.display().to_string())
        .summary;
    Ok((!summary.is_empty()).then_some(summary))
}

/// The patches a failing step points at, worked out once per step and tree:
/// a stop that comes back to the same failure doesn't run them again.
fn blame(ctx: &Context, run: &RunState, f: &StepFailure, known: Option<StopFailure>) -> Result<StopFailure> {
    let at = head(&ctx.repo)?;
    if let Some(known) = known
        && known.step == f.step
        && known.head == at
        && known.acceptance == f.acceptance
    {
        return Ok(known);
    }
    // The step's log is written again by the next run; keep the failure this stop answers.
    let log = Path::new(&run.report_dir)
        .join("steps")
        .join(format!("{}-failed-{}.log", f.step, run.fixes.len() + 1));
    let from = Path::new(&f.log);
    if from.exists() && resolve(&ctx.repo, from) != resolve(&ctx.repo, &log) {
        if let Some(dir) = log.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::copy(from, &log)?;
    }
    let log_text = log.display().to_string();
    if let Some(patch) = &f.acceptance {
        return Ok(StopFailure {
            step: f.step.clone(),
            acceptance: Some(patch.clone()),
            head: at,
            log: log_text,
            attribution: vec![Attribution {
                kind: AttributionKind::BuildDrift,
                patch: patch.clone(),
                others: Vec::new(),
            }],
            unattributed: None,
        });
    }
    ctx.progress(&format!("working out which patches {} fails on", f.step));
    let attributed = attribute(ctx, run, None, &f.step, &merged_patches(run), &at, &log)?;
    Ok(StopFailure {
        step: f.step.clone(),
        acceptance: None,
        head: at,
        log: log_text,
        attribution: attributed.found,
        unattributed: attributed.unattributed,
    })
}

/// The patches a failure points at, in a few words, each result on its own:
/// first the drift, then every clash (spec 016, FR-017). `None` when none does.
pub fn cause(attribution: &[Attribution]) -> Option<String> {
    let drift: Vec<&str> = attribution
        .iter()
        .filter(|a| a.kind == AttributionKind::BuildDrift)
        .map(|a| a.patch.as_str())
        .collect();
    let mut parts = Vec::new();
    if !drift.is_empty() {
        let verb = if drift.len() > 1 { "fail" } else { "fails" };
        parts.push(format!("{} {verb} alone on upstream", drift.join(", ")));
    }
    parts.extend(
        clash_groups(attribution)
            .iter()
            .map(|group| match group.handed.as_slice() {
                [one] => format!("{one} together with the other patches"),
                many => format!("{} only together", many.join(" and ")),
            }),
    );
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// The last 200 lines of a log, as the prompts quote it.
pub fn log_excerpt(log: &Path) -> String {
    match std::fs::read(log) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.split('\n').collect();
            lines[lines.len().saturating_sub(200)..].join("\n")
        }
        Err(_) => String::new(),
    }
}

/// The patches merged so far, as the prompts list them.
pub fn merged_lines(run: &RunState) -> Vec<String> {
    run.merged
        .iter()
        .map(|m| format!("{}: {}", m.source, m.description))
        .collect()
}

/// Writes a prompt for fixing the failing step with an agent; returns the
/// command that runs it in the build directory.
fn agent_hint(
    ctx: &Context,
    run: &RunState,
    f: &StepFailure,
    stopped: &StopFailure,
    why: Option<&str>,
) -> Result<String> {
    let path = fix_prompt(run, &f.step);
    let recipe = ctx.recipe_of()?;
    let tree = ctx.repo.display().to_string();
    let stopped_log = Path::new(&stopped.log);
    let failing = summary_of(ctx, &stopped.step, stopped_log)?.unwrap_or_else(|| "see the output below".into());
    let cause = match unattributed_words(&stopped.attribution, stopped.unattributed) {
        Some(words) => format!("not worked out: {words}"),
        None => why.unwrap_or_default().to_string(),
    };
    let text = fill(
        template(PromptName::Check, &recipe.prompts),
        &[
            ("project", Var::from(&recipe.project)),
            ("tree", Var::from(&tree)),
            ("step", Var::from(&f.step)),
            ("command", Var::from(&f.command)),
            ("failing", Var::from(failing)),
            ("cause", Var::from(cause)),
            ("attempt", Var::from("by hand, after the run stopped")),
            ("patches", Var::from(merged_lines(run))),
            ("log", Var::from(&stopped.log)),
            ("logExcerpt", Var::from(log_excerpt(stopped_log))),
            (
                "finish",
                Var::from(format!(
                    "You are working in the build directory {tree}. Do not run debaser yourself. When the command passes, stop and say briefly what was wrong and what you changed; the user then runs `debaser continue`, which commits the fix and verifies the build again."
                )),
            ),
        ],
    );
    std::fs::write(&path, text)?;
    Ok(run_it(ctx, Task::Check, &path))
}

/// Where the prompt for fixing `step` by hand goes.
pub fn fix_prompt(run: &RunState, step: &str) -> PathBuf {
    Path::new(&run.report_dir).join(format!("fix-{step}.md"))
}

/// The ready-to-run command for the prompt at `path`: the harness configured
/// for `task`, else the top-level one, else claude, on it, in the build
/// directory, with the call's env exported, so a copied line runs what the
/// automatic call runs.
pub fn run_it(ctx: &Context, task: Task, path: &Path) -> String {
    let harness = configured(ctx.list.as_ref().and_then(|l| l.harness.as_ref()), task);
    format!(
        "cd {} && {}",
        word(&ctx.repo.display().to_string()),
        command_on(ctx, task.as_str(), harness.as_ref().map(|h| (&h.command, &h.env)), path)
    )
}

/// The failed harness `h`, whose automatic call ran `env_task` (`DEBASER_TASK`
/// as the runtime spells it, not the settings task), on the prompt at `path`,
/// in `dir`: what a stop offers to run by hand to see the harness's whole
/// output (FR-004), with the call's env exported, so the manual line matches
/// the automatic call.
pub fn rerun(ctx: &Context, env_task: &str, dir: &Path, h: &Harness, path: &Path) -> String {
    format!(
        "cd {} && {}",
        word(&dir.display().to_string()),
        command_on(ctx, env_task, Some((&h.command, &h.env)), path)
    )
}

/// Where a stop's prompt for resolving the conflict goes.
pub fn conflict_prompt_file(run: &RunState) -> PathBuf {
    Path::new(&run.report_dir).join("fix-conflict.md")
}

/// Writes a prompt for resolving the conflict a run stopped at with an agent
/// (FR-014); returns the command that runs it.
pub fn conflict_hint(ctx: &Context, run: &RunState, p: &ConflictPatch, files: &[String]) -> Result<String> {
    let path = conflict_prompt_file(run);
    std::fs::create_dir_all(&run.report_dir)?;
    let tree = ctx.repo.display().to_string();
    let text = conflict_prompt(ctx, run, p, files)?
        + &format!(
            "\nYou are working in the build directory {tree}. The run stopped at this conflict: do not run debaser yourself. The user stages your resolution and runs `debaser continue`.\n"
        );
    std::fs::write(&path, text)?;
    Ok(run_it(ctx, Task::Conflict, &path))
}

/// The conflict prompt for `p`, as the harness and a stop's hint get it.
pub fn conflict_prompt(ctx: &Context, run: &RunState, p: &ConflictPatch, files: &[String]) -> Result<String> {
    let recipe = ctx.recipe_of()?;
    Ok(fill(
        template(PromptName::Conflict, &recipe.prompts),
        &[
            ("project", Var::from(&recipe.project)),
            ("tree", Var::from(ctx.repo.display().to_string())),
            ("patch", Var::from(&p.display)),
            ("description", Var::from(&p.description)),
            ("prLink", Var::from(p.pr_link.clone())),
            ("prBody", Var::from(p.pr_body.clone().unwrap_or_default())),
            ("files", Var::from(files.to_vec())),
            ("upstream", Var::from(upstream_line(ctx, run)?)),
            ("mergedSoFar", Var::from(merged_lines(run))),
        ],
    ))
}

/// The command that runs the harness configured for `task` (or claude, without
/// one) on the prompt at `path`.
#[cfg(test)]
fn agent_command(ctx: &Context, task: Task, path: &Path) -> String {
    let harness = configured(ctx.list.as_ref().and_then(|l| l.harness.as_ref()), task);
    command_on(ctx, task.as_str(), harness.as_ref().map(|h| (&h.command, &h.env)), path)
}

/// The harness `command` (or claude, without one) on the prompt at `path`,
/// wrapped so it runs with what the automatic call exports: the runtime task
/// name and the prompt path (`DEBASER_TASK`, `DEBASER_PROMPT`), then the
/// built-in call's env pins, which only a built-in call carries. A subshell
/// (`export` then `exec`) keeps the executable boundary firm, so a resolved
/// path containing `=` is never mistaken for another assignment: the manual
/// line runs what the automatic call runs.
fn command_on(ctx: &Context, env_task: &str, harness: Option<(&Vec<String>, &Env)>, path: &Path) -> String {
    let path_text = path.display().to_string();
    let command: &[String] = harness.map(|(c, _)| c.as_slice()).unwrap_or_default();
    let opened = harness
        .map(|(_, env)| {
            let mut set = vec![
                format!("DEBASER_TASK={env_task}"),
                format!("DEBASER_PROMPT={path_text}"),
            ];
            set.extend(env.iter().map(|(k, v)| format!("{k}={v}")));
            let quoted = set.iter().map(|s| word(s)).collect::<Vec<_>>().join(" ");
            format!("( export {quoted}; exec ")
        })
        .unwrap_or_default();
    let closed = if opened.is_empty() { "" } else { " )" };
    let exe = match command.first().filter(|e| !e.is_empty()) {
        None => "claude".to_string(),
        Some(e) if e.contains('/') => resolve(&ctx.repo, Path::new(e)).display().to_string(),
        Some(e) => e.clone(),
    };
    let Some(_) = harness else {
        return format!("{} \"$(cat {})\"", word(&exe), word(&path_text));
    };
    // The command debaser itself would run: the whole harness command, its
    // {prompt_file} named in it; a program without one reads the prompt from
    // stdin, and a bare program takes it as its argument.
    let args: Vec<String> = std::iter::once(exe).chain(command.iter().skip(1).cloned()).collect();
    let full: Vec<String> = args.iter().map(|a| a.replace("{prompt_file}", &path_text)).collect();
    let named = full.iter().zip(&args).any(|(f, a)| f != a);
    let words = full.iter().map(|a| word(a)).collect::<Vec<_>>().join(" ");
    if named {
        format!("{opened}{words}{closed}")
    } else {
        format!("{opened}{words} < {}{closed}", word(&path_text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::Output;
    use crate::core::patchlist::{HarnessCommand, HarnessConfig, HarnessTasks, Upstream, create};
    use crate::core::paths::Env;
    use std::path::PathBuf;

    fn attribution(kind: AttributionKind, patch: &str) -> Attribution {
        Attribution {
            kind,
            patch: patch.into(),
            others: Vec::new(),
        }
    }

    fn clash(patch: &str, others: &[&str]) -> Attribution {
        Attribution {
            others: others.iter().map(|o| o.to_string()).collect(),
            ..attribution(AttributionKind::BuildClash, patch)
        }
    }

    #[test]
    fn the_cause_names_drifted_patches_first_then_each_clash_on_its_own() {
        use AttributionKind::BuildDrift;
        assert_eq!(cause(&[]), None);
        assert_eq!(
            cause(&[attribution(BuildDrift, "#1")]).as_deref(),
            Some("#1 fails alone on upstream")
        );
        assert_eq!(
            cause(&[attribution(BuildDrift, "#1"), attribution(BuildDrift, "#2")]).as_deref(),
            Some("#1, #2 fail alone on upstream")
        );
        assert_eq!(
            cause(&[clash("#1", &["#2", "#3"])]).as_deref(),
            Some("#1 together with the other patches")
        );
        assert_eq!(
            cause(&[clash("#1", &["#2"]), clash("#2", &["#1"])]).as_deref(),
            Some("#1 and #2 only together")
        );
        assert_eq!(
            cause(&[
                clash("#1", &["#2", "#3"]),
                clash("#2", &["#1", "#3"]),
                clash("#3", &["#1", "#2"])
            ])
            .as_deref(),
            Some("#1 and #2 and #3 only together")
        );
        assert_eq!(
            cause(&[
                attribution(BuildDrift, "#1"),
                clash("#2", &["#3"]),
                clash("#3", &["#2"]),
                clash("#4", &["#5"]),
                clash("#5", &["#4"]),
            ])
            .as_deref(),
            Some("#1 fails alone on upstream; #2 and #3 only together; #4 and #5 only together")
        );
    }

    fn context_with(harness: Option<HarnessConfig>) -> Context {
        let mut ctx = Context::new(
            PathBuf::from("/w/my repo"),
            PathBuf::from("/w/my repo/.git/debaser"),
            Env::new(),
            Output::capture().0,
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
        list.harness = harness;
        ctx.list = Some(list);
        ctx
    }

    fn context(command: Option<HarnessCommand>) -> Context {
        context_with(command.map(|command| HarnessConfig {
            command,
            timeout: None,
            attempts: None,
            tasks: None,
        }))
    }

    /// A custom command, without a kind.
    fn call(args: &[&str]) -> HarnessCommand {
        HarnessCommand {
            command: Some(args.iter().map(|s| s.to_string()).collect()),
            kind: None,
        }
    }

    #[test]
    fn the_agent_command_runs_the_configured_harness_on_the_prompt() {
        let prompt = Path::new("/r/fix-test.md");
        assert_eq!(
            agent_command(&context(None), Task::Check, prompt),
            "claude \"$(cat /r/fix-test.md)\""
        );
        assert_eq!(
            agent_command(&context(Some(call(&["claude", "-p"]))), Task::Check, prompt),
            "( export DEBASER_TASK=check DEBASER_PROMPT=/r/fix-test.md; exec claude -p < /r/fix-test.md )"
        );
        assert_eq!(
            agent_command(
                &context(Some(call(&["./agent.sh", "--prompt", "{prompt_file}"]))),
                Task::Check,
                prompt
            ),
            "( export DEBASER_TASK=check DEBASER_PROMPT=/r/fix-test.md; exec '/w/my repo/agent.sh' --prompt /r/fix-test.md )"
        );
        assert_eq!(
            agent_command(&context(Some(call(&[""]))), Task::Check, prompt),
            "( export DEBASER_TASK=check DEBASER_PROMPT=/r/fix-test.md; exec claude < /r/fix-test.md )"
        );
        // The built-in call renders its env pin behind the call's own
        // DEBASER_TASK and DEBASER_PROMPT inside the subshell, so the manual
        // line matches the automatic call exactly.
        assert_eq!(
            agent_command(
                &context(Some(HarnessCommand {
                    command: None,
                    kind: Some("opencode".into()),
                })),
                Task::Check,
                prompt
            ),
            "( export DEBASER_TASK=check DEBASER_PROMPT=/r/fix-test.md OPENCODE_CONFIG_PROJECT_DISABLE=1; exec opencode --standalone run --auto 'Follow the instructions in /r/fix-test.md' )"
        );
        // A custom command under the same kind runs without the pin.
        assert_eq!(
            agent_command(
                &context(Some(HarnessCommand {
                    command: Some(vec!["my-opencode".into(), "--auto".into()]),
                    kind: Some("opencode".into()),
                })),
                Task::Check,
                prompt
            ),
            "( export DEBASER_TASK=check DEBASER_PROMPT=/r/fix-test.md; exec my-opencode --auto < /r/fix-test.md )"
        );
    }

    /// A task that names its own agent gets that agent's call in its own hint:
    /// the manual line for a conflict offers the task's agent, not the
    /// top-level one, and a task without an entry inherits the top level.
    #[test]
    fn the_agent_command_resolves_the_harness_per_task() {
        let prompt = Path::new("/r/fix-conflict.md");
        let own = |tasks| HarnessConfig {
            command: HarnessCommand {
                command: None,
                kind: Some("claude".into()),
            },
            timeout: None,
            attempts: None,
            tasks: Some(tasks),
        };
        let both = own(HarnessTasks {
            conflict: Some(HarnessCommand {
                command: None,
                kind: Some("pi".into()),
            }),
            ..Default::default()
        });
        assert_eq!(
            agent_command(&context_with(Some(both.clone())), Task::Conflict, prompt),
            "( export DEBASER_TASK=conflict DEBASER_PROMPT=/r/fix-conflict.md; exec pi -p --no-approve --tools read,edit,bash @/r/fix-conflict.md )"
        );
        // A task without an entry runs the top-level harness.
        assert_eq!(
            agent_command(&context_with(Some(both)), Task::Check, prompt),
            "( export DEBASER_TASK=check DEBASER_PROMPT=/r/fix-conflict.md; exec claude -p 'Follow the instructions in /r/fix-conflict.md' \
             --allowedTools Read,Edit,Write,Grep,Glob --setting-sources user --strict-mcp-config )"
        );
        // An entry that names nothing counts as none, so the top level applies.
        let empty = own(HarnessTasks {
            conflict: Some(HarnessCommand::default()),
            ..Default::default()
        });
        assert_eq!(
            agent_command(&context_with(Some(empty)), Task::Conflict, prompt),
            "( export DEBASER_TASK=conflict DEBASER_PROMPT=/r/fix-conflict.md; exec claude -p 'Follow the instructions in /r/fix-conflict.md' \
             --allowedTools Read,Edit,Write,Grep,Glob --setting-sources user --strict-mcp-config )"
        );
        // Without any agent at all, the fallback stays claude.
        assert_eq!(
            agent_command(&context_with(None), Task::Conflict, prompt),
            "claude \"$(cat /r/fix-conflict.md)\""
        );
    }
}
