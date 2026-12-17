//! Which patches a failure points at (port of `src/steps/attribute.ts`).

use std::path::Path;

use crate::core::context::Context;
use crate::core::errors::Result;
use crate::core::runstate::{Attribution, AttributionKind, RunState};
use crate::git::merge::files_touched_by_merge;
use crate::plugins::parsers::generic::failure_text;
use crate::plugins::parsers::registry::for_step;
use crate::run::common::ms;
use crate::run::live::attribute_progress;
use crate::steps::isolated::{Isolated, run_isolated};
use crate::timings;

/// A merged patch: its name, the commit merged and its merge commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    pub display: String,
    pub r#ref: String,
    pub merge: String,
}

/// Who a failure of `step` points at (FR-027): the merged patches whose
/// changed files a fix changed or the failure names (from the step's parser,
/// or the paths named in the log outside lines that hold nothing but a path),
/// each run alone on upstream. Those that fail alone drifted from upstream; if
/// none does, the implicated patches clash with each other. With no
/// candidate, nothing is run and nothing handed off.
pub fn attribute(
    ctx: &Context,
    run: &RunState,
    step: &str,
    merged: &[Merged],
    fix_files: &[String],
    log: &Path,
) -> Result<Vec<Attribution>> {
    attribute_inner(
        ctx,
        run,
        AttributeMode {
            timing: None,
            live: false,
            fix_index: 0,
        },
        step,
        merged,
        fix_files,
        log,
    )
}

/// Finished-build attribution with live progress and per-candidate timing.
/// The snapshot keeps the isolated runner's read-only run context separate
/// from the timing collection being updated.
pub fn attribute_live(
    ctx: &Context,
    run: &mut RunState,
    fix_index: usize,
    step: &str,
    merged: &[Merged],
    fix_files: &[String],
    log: &Path,
) -> Result<Vec<Attribution>> {
    let snapshot = run.clone();
    attribute_inner(
        ctx,
        &snapshot,
        AttributeMode {
            timing: Some(&mut run.timing),
            live: true,
            fix_index,
        },
        step,
        merged,
        fix_files,
        log,
    )
}

struct AttributeMode<'a> {
    timing: Option<&'a mut crate::timings::Timing>,
    live: bool,
    fix_index: usize,
}

fn attribute_inner(
    ctx: &Context,
    run: &RunState,
    mut mode: AttributeMode<'_>,
    step: &str,
    merged: &[Merged],
    fix_files: &[String],
    log: &Path,
) -> Result<Vec<Attribution>> {
    let parser = ctx
        .recipe_of()?
        .steps
        .iter()
        .find(|s| s.name == step)
        .and_then(|s| s.parser);
    if mode.live {
        let mut current = run.clone();
        if let Some(timing) = mode.timing.as_deref() {
            current.timing = timing.clone();
        }
        attribute_progress(ctx, &current, step, None, None, None);
    }
    let text = std::fs::read(log)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let root = ctx.repo.display().to_string();
    let named = parser.map_or_else(Vec::new, |p| {
        for_step(Some(p.as_str())).parse(&text, &root).implicated_paths
    });
    // A substring search over the failing text, as 0.1.2's `scanned.includes(file)`.
    let scanned = failure_text(&text);
    let implicated: Vec<&Merged> = merged
        .iter()
        .filter(|m| {
            files_touched_by_merge(&ctx.repo, &m.merge)
                .iter()
                .any(|file| fix_files.contains(file) || named.contains(file) || scanned.contains(file.as_str()))
        })
        .collect();
    if mode.live {
        let mut current = run.clone();
        if let Some(timing) = mode.timing.as_deref() {
            current.timing = timing.clone();
        }
        attribute_progress(ctx, &current, step, None, None, Some(implicated.len()));
    }
    if implicated.is_empty() {
        ctx.progress(&if fix_files.is_empty() {
            format!("no merged patch touches a file the {step} failure names; not attributed")
        } else {
            format!("no merged patch touches what the {step} fix changed or the failure names; not attributed")
        });
        return Ok(Vec::new());
    }
    let mut failing = Vec::new();
    for (i, m) in implicated.iter().enumerate() {
        let left = implicated.len() - i - 1;
        ctx.progress(&format!(
            "running {step} with {} alone on upstream ({} of {}, {left} left)",
            m.display,
            i + 1,
            implicated.len()
        ));
        if mode.live {
            let mut current = run.clone();
            if let Some(timing) = mode.timing.as_deref() {
                current.timing = timing.clone();
            }
            attribute_progress(
                ctx,
                &current,
                step,
                Some(m.display.clone()),
                Some(i + 1),
                Some(implicated.len()),
            );
        }
        let name = format!("attribute-{}", m.merge.chars().take(7).collect::<String>());
        let key_prefix = "attribute-rerun:";
        let sequence = mode
            .timing
            .as_deref()
            .map(|timing| timing.items.keys().filter(|key| key.starts_with(key_prefix)).count())
            .unwrap_or(0);
        let key = format!("{key_prefix}{sequence:06}:{:06}:{step}:{}", mode.fix_index, m.display);
        if let Some(timing) = mode.timing.as_deref_mut() {
            timings::start_item(timing, &key, ms());
        }
        let isolated = run_isolated(ctx, run, &name, &run.upstream.tip, std::slice::from_ref(&m.r#ref), step);
        if let Some(timing) = mode.timing.as_deref_mut() {
            timings::end_item(timing, &key, ms(), 0);
        }
        let alone = isolated?;
        if alone == Isolated::Failed {
            failing.push(m.display.clone());
        }
    }
    if !failing.is_empty() {
        return Ok(failing
            .into_iter()
            .map(|patch| Attribution {
                kind: AttributionKind::BuildDrift,
                patch,
                others: Vec::new(),
            })
            .collect());
    }
    // A clash needs two sides: a lone implicated patch clashes with the rest merged.
    let sides: Vec<&Merged> = if implicated.len() > 1 {
        implicated.clone()
    } else {
        merged.iter().collect()
    };
    Ok(implicated
        .iter()
        .map(|m| Attribution {
            kind: AttributionKind::BuildClash,
            patch: m.display.clone(),
            others: sides
                .iter()
                .filter(|other| !std::ptr::eq(**other, *m))
                .map(|other| other.display.clone())
                .collect(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::Output;
    use crate::core::patchlist::{Upstream, create};
    use crate::core::paths::Env;
    use crate::core::runstate::{Phase, Start, UpstreamTip};
    use crate::git::git::tests::Repo;
    use crate::recipes::format::Step;
    use crate::recipes::resolve::EffectiveRecipe;
    use crate::timings::Command;
    use std::sync::{Arc, Mutex};

    fn step(name: &str, script: &str) -> Step {
        Step {
            name: name.into(),
            run: vec!["sh".into(), "-c".into(), script.into()],
            parser: None,
            timeout: None,
            before: None,
            after: None,
            tests: None,
        }
    }

    /// Upstream with one file, and two patches merged on top: `adds-b` adds
    /// b.txt (which the `check` step refuses), `adds-c` adds c.txt.
    fn world(
        tag: &str,
    ) -> (
        Repo,
        Context,
        RunState,
        Vec<Merged>,
        Arc<Mutex<crate::cli::output::Captured>>,
    ) {
        let repo = Repo::new(tag);
        repo.write("a.txt", "a\n");
        repo.run(&["add", "."]);
        repo.run(&["commit", "-q", "-m", "upstream"]);
        let tip = repo.run(&["rev-parse", "HEAD"]);
        let mut merged = Vec::new();
        for (branch, file) in [("adds-b", "b.txt"), ("adds-c", "c.txt")] {
            repo.run(&["checkout", "-q", "-b", branch, &tip]);
            repo.write(file, "x\n");
            repo.run(&["add", "."]);
            repo.run(&["commit", "-q", "-m", branch]);
            merged.push(Merged {
                display: branch.into(),
                r#ref: repo.run(&["rev-parse", "HEAD"]),
                merge: String::new(),
            });
        }
        repo.run(&["checkout", "-q", "main"]);
        for m in &mut merged {
            repo.run(&["merge", "-q", "--no-ff", "--no-edit", &m.r#ref]);
            m.merge = repo.run(&["rev-parse", "HEAD"]);
        }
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
        ctx.list = Some(create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        }));
        ctx.recipe = Some(EffectiveRecipe {
            steps: vec![
                step("build", "touch built"),
                step(
                    "check",
                    "test -e built && test ! -e b.txt || { echo 'b.txt is not allowed'; exit 1; }",
                ),
            ],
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
            Phase::Verify {
                step: Some("check".into()),
                attempts: 0,
            },
        );
        run.report_dir = dir.join("reports/r").display().to_string();
        (repo, ctx, run, merged, buf)
    }

    #[test]
    fn a_patch_that_fails_alone_on_upstream_drifted_from_it() {
        let (repo, ctx, run, merged, buf) = world("attribute-drift");
        let log = repo.dir.join("check.log");
        std::fs::write(&log, "$ sh -c check\nb.txt is not allowed\n").unwrap();
        let blamed = attribute(&ctx, &run, "check", &merged, &[], &log).unwrap();
        assert_eq!(
            blamed,
            vec![Attribution {
                kind: AttributionKind::BuildDrift,
                patch: "adds-b".into(),
                others: vec![],
            }]
        );
        assert_eq!(
            buf.lock().unwrap().stderr_text(),
            "debaser: running check with adds-b alone on upstream (1 of 1, 0 left)\nb.txt is not allowed\n"
        );
        // The earlier step ran first in the throwaway worktree, which is gone again.
        let isolated = std::path::Path::new(&run.report_dir).join("isolated");
        let first = merged[0].merge.chars().take(7).collect::<String>();
        assert!(isolated.join(format!("attribute-{first}-build.log")).is_file());
        assert!(!ctx.dir.join(format!("work/isolated-attribute-{first}")).exists());
        assert!(!repo.dir.join("built").exists());
    }

    #[test]
    fn repeated_candidate_reruns_get_distinct_timing_items() {
        let (repo, ctx, mut run, merged, _) = world("attribute-timing");
        let log = repo.dir.join("check.log");
        std::fs::write(&log, "failure near b.txt\n").unwrap();
        for _ in 0..2 {
            assert_eq!(
                attribute_live(&ctx, &mut run, 1, "check", &merged, &[], &log)
                    .unwrap()
                    .len(),
                1
            );
        }
        let keys: Vec<&str> = run.timing.items.keys().map(String::as_str).collect();
        assert!(keys.contains(&"attribute-rerun:000000:000001:check:adds-b"), "{keys:?}");
        assert!(keys.contains(&"attribute-rerun:000001:000001:check:adds-b"), "{keys:?}");
    }

    #[test]
    fn patches_that_pass_alone_clash_and_a_failure_naming_no_patch_is_not_attributed() {
        let (repo, ctx, run, merged, buf) = world("attribute-clash");
        let log = repo.dir.join("check.log");
        // Names c.txt, whose patch passes alone: it clashes with the rest merged.
        std::fs::write(&log, "trouble near c.txt\n").unwrap();
        let blamed = attribute(&ctx, &run, "check", &merged, &[], &log).unwrap();
        assert_eq!(
            blamed,
            vec![Attribution {
                kind: AttributionKind::BuildClash,
                patch: "adds-c".into(),
                others: vec!["adds-b".into()],
            }]
        );
        std::fs::write(&log, "something else broke\n").unwrap();
        buf.lock().unwrap().stderr.clear();
        assert!(attribute(&ctx, &run, "check", &merged, &[], &log).unwrap().is_empty());
        assert_eq!(
            buf.lock().unwrap().stderr_text(),
            "debaser: no merged patch touches a file the check failure names; not attributed\n"
        );
        assert!(
            attribute(&ctx, &run, "check", &merged, &["a.txt".into()], &log)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn merges_that_do_not_apply_on_the_base_never_run_the_step() {
        let (repo, ctx, run, _, _) = world("isolated-conflict");
        repo.run(&["checkout", "-q", "-b", "other", &run.upstream.tip]);
        repo.write("a.txt", "other\n");
        repo.run(&["commit", "-q", "-am", "other"]);
        let other = repo.run(&["rev-parse", "HEAD"]);
        repo.run(&["checkout", "-q", "main"]);
        repo.write("a.txt", "mine\n");
        repo.run(&["commit", "-q", "-am", "mine"]);
        let mine = repo.run(&["rev-parse", "HEAD"]);
        let tip = run.upstream.tip.clone();
        assert_eq!(
            run_isolated(&ctx, &run, "upstream", &tip, &[other.clone(), mine], "check").unwrap(),
            Isolated::Conflict
        );
        assert_eq!(
            run_isolated(&ctx, &run, "upstream", &tip, &[], "check").unwrap(),
            Isolated::Passed
        );
        assert_eq!(
            run_isolated(&ctx, &run, "upstream", &tip, &[other], "check").unwrap(),
            Isolated::Passed
        );
    }
}
