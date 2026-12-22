//! Handoffs (port of `src/report/handoff.ts`; FR-026): one Markdown file per
//! patch that needs its author, under `<report>/handoffs/<slug>.md`, filled
//! from the `handoff` template.

use std::collections::BTreeSet;
use std::path::Path;

use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::patchlist::Source;
use crate::core::runstate::{AcceptanceOutcome, Attribution, AttributionKind, RebaseOutcome, RunState};
use crate::core::text::js_trim_end;
use crate::git::git::git;
use crate::harness::prompts::{Var, fill, template};
use crate::plugins::sources::github::slug;
use crate::plugins::sources::parse::{display, link};
use crate::recipes::format::PromptName;
use crate::run::common::{step_vars, upstream_line};
use crate::steps::commands::expand;
use crate::timings::Command;

/// Whether a patch merges onto upstream alone, and where it conflicts: `clean`
/// is `None` when its commit is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeCheck {
    pub display: String,
    pub clean: Option<bool>,
    pub files: Vec<String>,
}

/// One patch's handoff: the template's placeholders. `kind` is one of
/// `rebase`, `rebase-checks`, `build-drift`, `build-clash`, `acceptance`, or
/// several of them joined with `, ` once [`combine`]d.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    pub kind: String,
    pub patch: String,
    pub description: String,
    pub link: String,
    pub upstream: String,
    pub problem: String,
    pub cause: String,
    pub fix: String,
    pub checkout: String,
    /// The build directory the run worked in.
    pub tree: String,
    pub task: String,
}

/// Writes a handoff for one patch from the template; returns its path.
pub fn write_handoff(report_dir: &str, text: &str, h: &Handoff) -> Result<String> {
    let dir = Path::new(report_dir).join("handoffs");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.md", slug(&h.patch)));
    let vars = [
        ("kind", Var::from(&h.kind)),
        ("patch", Var::from(&h.patch)),
        ("description", Var::from(&h.description)),
        ("link", Var::from(&h.link)),
        ("upstream", Var::from(&h.upstream)),
        ("problem", Var::from(&h.problem)),
        ("cause", Var::from(&h.cause)),
        ("fix", Var::from(&h.fix)),
        ("checkout", Var::from(&h.checkout)),
        ("tree", Var::from(&h.tree)),
        ("task", Var::from(&h.task)),
    ];
    std::fs::write(&path, fill(text, &vars))?;
    Ok(path.display().to_string())
}

/// `values` without repeats, in first-seen order.
fn unique(values: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values.filter(|v| seen.insert(v.clone())).collect()
}

/// One handoff per patch (FR-026): several problems of one patch become one
/// file, each problem, cause, fix and task in turn. A problem several of them
/// share (one failure, several clashes) is shown once.
pub fn combine(list: Vec<Handoff>) -> Vec<Handoff> {
    let mut groups: Vec<Vec<Handoff>> = Vec::new();
    for h in list {
        match groups.iter_mut().find(|g| g[0].patch == h.patch) {
            Some(g) => g.push(h),
            None => groups.push(vec![h]),
        }
    }
    groups
        .into_iter()
        .map(|group| {
            if group.len() == 1 {
                return group.into_iter().next().unwrap_or_else(|| unreachable!());
            }
            let problems = unique(group.iter().map(|h| h.problem.clone()));
            let problem = if let [one] = problems.as_slice() {
                one.clone()
            } else {
                let numbered = problems.iter().enumerate().map(|(i, problem)| {
                    let kinds = group.iter().filter(|h| h.problem == *problem).map(|h| h.kind.clone());
                    format!("{}. ({}) {problem}", i + 1, unique(kinds).join(", "))
                });
                numbered.collect::<Vec<_>>().join("\n\n")
            };
            Handoff {
                kind: unique(group.iter().map(|h| h.kind.clone())).join(", "),
                problem,
                cause: unique(group.iter().map(|h| h.cause.clone())).join("; "),
                fix: unique(group.iter().map(|h| h.fix.clone())).join("\n\n"),
                task: unique(group.iter().map(|h| h.task.clone())).join("\n>\n> "),
                ..group[0].clone()
            }
        })
        .collect()
}

/// What every handoff of `shown` has: its description, link, checkout and the
/// build directory; the problem, cause, fix and task are filled by the caller.
fn base(ctx: &Context, run: &RunState, shown: &str, upstream: &str) -> Result<Handoff> {
    let list = ctx.list_of()?;
    let planned = run.plan.iter().find(|p| p.display == shown);
    let listed = list.patches.iter().find(|c| display(&c.source) == shown);
    let source: Option<&Source> = planned.map(|p| &p.source).or(listed.map(|c| &c.source));
    let checkout = match source {
        Some(Source::Branch { name }) => format!("branch {name}"),
        Some(Source::ForkBranch { repo, url, branch }) => format!(
            "branch {branch} of {}",
            repo.as_deref().or(url.as_deref()).unwrap_or("undefined")
        ),
        _ => format!("the head branch of {shown}"),
    };
    let description = planned
        .map(|p| p.description.clone())
        .or(listed.map(|c| c.description.clone()))
        .unwrap_or_default();
    let link = planned
        .and_then(|p| p.pr_link.clone())
        .or_else(|| source.and_then(link))
        .unwrap_or_else(|| checkout.clone());
    Ok(Handoff {
        kind: String::new(),
        patch: shown.to_string(),
        description,
        link,
        upstream: upstream.to_string(),
        problem: String::new(),
        cause: String::new(),
        fix: String::new(),
        checkout,
        // A `debaser rebase` run never touches the build directory.
        tree: if run.command == Command::Build {
            ctx.repo.display().to_string()
        } else {
            "none (a rebase run)".into()
        },
        task: String::new(),
    })
}

/// The command a step runs, as the handoff shows it; the step's name when the
/// recipe has no such step.
fn command_of(ctx: &Context, step: &str) -> Result<String> {
    let recipe = ctx.recipe_of()?;
    Ok(match recipe.steps.iter().find(|s| s.name == step) {
        Some(s) => expand(&s.run, &step_vars(ctx, &ctx.repo, None)?, s.tests.as_deref()).join(" "),
        None => step.to_string(),
    })
}

/// The last `n` lines of a log, without its trailing whitespace.
fn excerpt(log: Option<&str>, n: usize) -> Vec<String> {
    let Some(text) = log.and_then(|l| std::fs::read(l).ok()) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = js_trim_end(&text).split('\n').collect();
    lines[lines.len().saturating_sub(n)..]
        .iter()
        .map(|l| l.to_string())
        .collect()
}

/// One handoff per affected patch (FR-026); a stopped and continued run
/// writes its report again, so the set is rewritten each time.
pub fn write_handoffs(ctx: &Context, run: &RunState, merge_check: &[MergeCheck]) -> Result<Vec<String>> {
    let recipe = ctx.recipe_of()?;
    let text = template(PromptName::Handoff, &recipe.prompts).to_string();
    let upstream = upstream_line(ctx, run)?;
    let branch = ctx.list_of()?.upstream.branch.clone();
    let mut found: Vec<Handoff> = Vec::new();
    let _ = std::fs::remove_dir_all(Path::new(&run.report_dir).join("handoffs"));
    for r in merge_check.iter().filter(|r| r.clean == Some(false)) {
        let bullets = r.files.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n");
        found.push(Handoff {
            kind: "rebase".into(),
            problem: format!("Merging it alone onto upstream {branch} conflicts in:\n\n{bullets}"),
            cause: format!("upstream {branch} moved on"),
            fix: "none".into(),
            task: format!(
                "Rebase this branch onto the latest upstream {branch} and resolve the conflicts in {}, keeping the change's intent. Check that the project's checks still pass.",
                r.files.join(", ")
            ),
            ..base(ctx, run, &r.display, &upstream)?
        });
    }
    let handed: BTreeSet<&str> = merge_check
        .iter()
        .filter(|r| r.clean == Some(false))
        .map(|r| r.display.as_str())
        .collect();
    for r in run.rebased.iter().flatten() {
        if r.outcome != RebaseOutcome::Failed {
            continue;
        }
        if let Some(step) = &r.step {
            let command = command_of(ctx, step)?;
            let from: String = r.from.chars().take(7).collect();
            found.push(Handoff {
                kind: "rebase-checks".into(),
                problem: format!(
                    "Rebased onto upstream {branch}, `{command}` ({step}) fails on {} alone:\n\n```text\n{}\n```",
                    r.branch,
                    excerpt(r.log.as_deref(), 40).join("\n")
                ),
                cause: format!("upstream {branch} moved on"),
                fix: format!("none; {} kept its old tip {from}", r.branch),
                task: format!(
                    "Rebase this branch onto the latest upstream {branch} and make `{command}` pass, keeping the change's intent. Check that the project's checks pass."
                ),
                ..base(ctx, run, &r.patch, &upstream)?
            });
        } else if !handed.contains(r.patch.as_str()) {
            found.push(Handoff {
                kind: "rebase".into(),
                problem: format!(
                    "Rebasing {} onto upstream {branch} stopped: {}.",
                    r.branch,
                    r.reason.as_deref().unwrap_or("undefined")
                ),
                cause: format!("upstream {branch} moved on"),
                fix: "none".into(),
                task: format!(
                    "Rebase this branch onto the latest upstream {branch} and resolve the conflicts, keeping the change's intent. Check that the project's checks still pass."
                ),
                ..base(ctx, run, &r.patch, &upstream)?
            });
        }
    }
    let attributed = |found: &mut Vec<Handoff>,
                      step: &str,
                      log: Option<&str>,
                      a: &Attribution,
                      fix: &str,
                      hint: &str|
     -> Result<()> {
        let command = command_of(ctx, step)?;
        let drift = a.kind == AttributionKind::BuildDrift;
        found.push(Handoff {
            kind: if drift { "build-drift" } else { "build-clash" }.into(),
            problem: format!(
                "`{command}` ({step}) failed in the patched build:\n\n```text\n{}\n```",
                excerpt(log, 40).join("\n")
            ),
            cause: if drift {
                format!("upstream {branch} moved on")
            } else if !a.others.is_empty() {
                format!("clashes with: {}", a.others.join(", "))
            } else {
                "clashes with the other changes in this build".into()
            },
            fix: fix.to_string(),
            task: if drift {
                format!(
                    "With this branch merged alone onto the latest upstream {branch}, `{command}` fails. Update the branch onto upstream {branch} and fix it{hint}."
                )
            } else {
                format!(
                    "This branch and {} fail `{command}` only when merged together. Decide with their authors which side adapts, or wait until one of them is merged upstream, then update this branch if it is the one to change.",
                    a.others.join(", ")
                )
            },
            ..base(ctx, run, &a.patch, &upstream)?
        });
        Ok(())
    };
    let acceptance_handoff = |found: &mut Vec<Handoff>, patch: &str, log: Option<&str>, fix: &str| -> Result<()> {
        let command = run
            .plan
            .iter()
            .find(|p| p.display == patch)
            .and_then(|p| p.acceptance.as_ref())
            .map_or_else(|| "its acceptance check".to_string(), |c| c.run.join(" "));
        found.push(Handoff {
            kind: "acceptance".into(),
            problem: format!(
                "The acceptance check `{command}` fails on the patched build:\n\n```text\n{}\n```",
                excerpt(log, 40).join("\n")
            ),
            cause: "the build no longer does what this patch is for".into(),
            fix: fix.to_string(),
            task: format!(
                "Make `{command}` pass again on a build of this branch merged onto the latest upstream {branch}, keeping the change's intent."
            ),
            ..base(ctx, run, patch, &upstream)?
        });
        Ok(())
    };
    for fix in &run.fixes {
        let stat = git(&ctx.repo, &["show", "--stat", "--format=", &fix.commit])
            .stdout_text()
            .trim_end()
            .to_string();
        let what = match &fix.acceptance {
            Some(patch) => format!("acceptance {patch}"),
            None => fix.step.clone(),
        };
        let by = match fix.by {
            crate::core::runstate::FixBy::Agent => "agent",
            crate::core::runstate::FixBy::User => "user",
        };
        let short: String = fix.commit.chars().take(7).collect();
        let shown = format!("{short} debaser: fix {what} ({by})\n\n```text\n{stat}\n```");
        if let Some(patch) = &fix.acceptance {
            acceptance_handoff(&mut found, patch, fix.log.as_deref(), &shown)?;
            continue;
        }
        for a in fix.attribution.iter().flatten() {
            attributed(
                &mut found,
                &fix.step,
                fix.log.as_deref(),
                a,
                &shown,
                "; the fix the patched build applied is shown above as a hint",
            )?;
        }
    }
    // A run stopped at a failing step hands it to the patches it points at before anyone fixed it.
    let stopped = run.stop.as_ref().and(run.stop_failure.as_ref());
    match stopped {
        Some(s) if s.acceptance.is_some() => {
            for a in run.acceptance.iter().filter(|a| a.result == AcceptanceOutcome::Fail) {
                acceptance_handoff(
                    &mut found,
                    &a.patch,
                    a.log.as_deref(),
                    "none; the patched build stopped on it",
                )?;
            }
        }
        Some(s) => {
            for a in &s.attribution {
                attributed(
                    &mut found,
                    &s.step,
                    Some(&s.log),
                    a,
                    "none; the patched build stopped on it",
                    "",
                )?;
            }
        }
        None => {}
    }
    combine(found)
        .iter()
        .map(|h| write_handoff(&run.report_dir, &text, h))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handoff(patch: &str, kind: &str, n: u32) -> Handoff {
        Handoff {
            kind: kind.into(),
            patch: patch.into(),
            description: "about it".into(),
            link: "https://example.com".into(),
            upstream: "abc1234 up".into(),
            problem: format!("problem {n}"),
            cause: "upstream main moved on".into(),
            fix: "none".into(),
            checkout: format!("branch {patch}"),
            tree: "/work".into(),
            task: format!("task {n}"),
        }
    }

    #[test]
    fn several_problems_of_one_patch_become_one_handoff() {
        let combined = combine(vec![
            handoff("mine", "rebase", 1),
            handoff("other", "build-clash", 2),
            handoff("mine", "build-drift", 3),
            handoff("mine", "rebase", 4),
        ]);
        assert_eq!(combined.len(), 2);
        let mine = &combined[0];
        assert_eq!(mine.kind, "rebase, build-drift");
        assert_eq!(
            mine.problem,
            "1. (rebase) problem 1\n\n2. (build-drift) problem 3\n\n3. (rebase) problem 4"
        );
        assert_eq!(mine.cause, "upstream main moved on");
        assert_eq!(mine.fix, "none");
        assert_eq!(mine.task, "task 1\n>\n> task 3\n>\n> task 4");
        assert_eq!(combined[1], handoff("other", "build-clash", 2));
    }

    #[test]
    fn a_problem_several_entries_share_is_shown_once_with_every_cause_and_task() {
        let entry = |kind: &str, n: u32, problem: &str| Handoff {
            problem: problem.into(),
            cause: format!("cause {n}"),
            ..handoff("mine", kind, n)
        };
        let clashes = vec![
            entry("build-clash", 1, "`test` failed"),
            entry("build-clash", 2, "`test` failed"),
        ];
        let mine = &combine(clashes.clone())[0];
        assert_eq!(mine.problem, "`test` failed");
        assert_eq!(mine.kind, "build-clash");
        assert_eq!(mine.cause, "cause 1; cause 2");
        assert_eq!(mine.task, "task 1\n>\n> task 2");
        let mut all = vec![
            entry("rebase", 3, "conflicts"),
            entry("build-drift", 4, "`test` failed"),
        ];
        all.extend(clashes);
        let mine = &combine(all)[0];
        assert_eq!(
            mine.problem,
            "1. (rebase) conflicts\n\n2. (build-drift, build-clash) `test` failed"
        );
        assert_eq!(mine.cause, "cause 3; cause 4; cause 1; cause 2");
    }

    #[test]
    fn a_handoff_is_written_from_the_template_under_the_patch_slug() {
        let dir = std::env::temp_dir().join(format!("debaser-handoff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let report = dir.display().to_string();
        let path = write_handoff(
            &report,
            "# {{patch}} ({{kind}}): {{task}} in {{tree}}\n",
            &handoff("acme/widget#7", "rebase", 1),
        )
        .unwrap();
        assert_eq!(path, dir.join("handoffs/acme-widget-7.md").display().to_string());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "# acme/widget#7 (rebase): task 1 in /work\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
