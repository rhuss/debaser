//! What every phase of a run shares (port of `src/run/common.ts`): saving the
//! run state with its timings, report directories, events, step placeholders
//! and questions asked while the clock is paused.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::ask::{Answer, Asker, Question};
use crate::core::clock::{now_iso, now_ms};
use crate::core::context::{Context, signal};
use crate::core::errors::{Error, Result};
use crate::core::paths::{Paths, normalize, resolve};
use crate::core::runstate::{Event, RunState, save_run};
use crate::git::git::one_line;
use crate::live::events::{RunEvent, Stage, StageState};
use crate::recipes::load::load_recipe;
use crate::steps::attribute::Merged;
use crate::steps::commands::Vars;
use crate::timings::{self, Timing};
use crate::views::names::{NameMode, Names};

/// debaser's work directory (`<dir>/work`).
pub fn work(ctx: &Context) -> PathBuf {
    Paths::new(&ctx.dir).work()
}

/// How a run writes names (spec 013, research R11): with links and colors
/// when the live view draws its output (a terminal with colors, no `--json`,
/// not the events test hook), else plain, so output that is not a terminal
/// carries no escape code (FR-019).
pub fn run_name_mode(ctx: &Context) -> NameMode {
    let hooked = ctx.env.get(crate::live::event_log::VAR).is_some_and(|p| !p.is_empty());
    if ctx.color && ctx.sink.is_some() && !hooked {
        NameMode::Terminal
    } else {
        NameMode::Plain
    }
}

/// How the names of an outcome card without a run view are written (a
/// `rollback` ending a `rebase` run, spec 013, FR-018): with links and
/// colors on a terminal with colors, where that card is drawn, else plain.
pub fn card_name_mode(ctx: &Context) -> NameMode {
    let hooked = ctx.env.get(crate::live::event_log::VAR).is_some_and(|p| !p.is_empty());
    if ctx.color && !hooked {
        NameMode::Terminal
    } else {
        NameMode::Plain
    }
}

/// How a run names patches, branches and commits in its output (spec 013,
/// research R11): written in `mode`, from the patch list and the snapshot;
/// without a snapshot, nothing has a page on origin, and without a patch list
/// every name is its text.
pub fn run_names(ctx: &Context, mode: NameMode) -> Names {
    match (ctx.list.as_ref(), ctx.snapshot()) {
        (Some(list), Ok(snap)) => Names::new(mode, list, snap),
        // The build branch keeps its name for its line and its command.
        (Some(list), Err(_)) => Names::of_target(mode, "", list),
        _ => Names::plain(),
    }
}

/// A commit's first seven digits, or `none`.
pub fn short(sha: Option<&str>) -> String {
    match sha {
        Some(s) if !s.is_empty() => s.chars().take(7).collect(),
        _ => "none".into(),
    }
}

/// `n` with `one` or, unless it is 1, `many` (default: `one` plus `s`).
pub fn plural(n: usize, one: &str, many: Option<&str>) -> String {
    if n == 1 {
        format!("{n} {one}")
    } else {
        match many {
            Some(m) => format!("{n} {m}"),
            None => format!("{n} {one}s"),
        }
    }
}

/// A readable merge commit per patch, so the branch's log and the report say
/// what each patch is.
pub fn merge_message(display: &str, description: &str) -> String {
    if description.is_empty() {
        format!("Merge {display}")
    } else {
        format!("Merge {display}: {description}")
    }
}

/// The clock reading timings count with (0.1.2's `ms(ctx)`).
pub fn ms() -> u64 {
    now_ms()
}

/// `YYYYMMDD-HHMMSS` in UTC, from an ISO time as `toISOString` writes it.
pub fn stamp(iso: &str) -> String {
    iso.chars()
        .filter(|c| *c != '-' && *c != ':')
        .map(|c| if c == 'T' { '-' } else { c })
        .take(15)
        .collect()
}

/// Saves the run state, after bringing its active time up to now.
pub fn save(ctx: &Context, run: &mut RunState) -> Result<()> {
    timings::tick(&mut run.timing, ms());
    save_run(&ctx.dir, run)
}

/// Starts a timed item (`fetch`, `merge:<patch>`, `step:<name>`, ...).
pub fn start_item(run: &mut RunState, key: &str) {
    timings::start_item(&mut run.timing, key, ms())
}

/// Ends a timed item, less `except_ms` (harness calls inside it); returns its time.
pub fn end_item(run: &mut RunState, key: &str, except_ms: u64) -> u64 {
    timings::end_item(&mut run.timing, key, ms(), except_ms)
}

/// Something worth telling in the report.
pub fn event(events: &mut Vec<Event>, kind: &str, patch: Option<&str>, step: Option<&str>, detail: Option<String>) {
    events.push(Event {
        kind: kind.into(),
        patch: patch.map(String::from),
        step: step.map(String::from),
        detail,
    });
}

/// A stage starting or done, with an optional summary.
pub fn stage(ctx: &Context, name: Stage, state: StageState, summary: Option<&str>) {
    signal(
        ctx,
        RunEvent::Stage {
            stage: name,
            state,
            summary: summary.map(String::from),
            upstream: None,
            ms: None,
            links: None,
            tones: None,
        },
    )
}

/// Copies `from` over `to` by renaming a sibling copy into place: a running
/// binary keeps its inode, and the copy may come from another file system.
pub fn replace_file(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut temporary = to.as_os_str().to_owned();
    temporary.push(format!(".tmp-{}", std::process::id()));
    let temporary = PathBuf::from(temporary);
    std::fs::copy(from, &temporary)?;
    std::fs::rename(&temporary, to)?;
    Ok(())
}

/// A new `reports/<prefix><timestamp>[-n]` directory for a run.
pub fn new_report_dir(ctx: &Context, prefix: &str) -> Result<String> {
    let reports = Paths::new(&ctx.dir).reports();
    let base = format!("{prefix}{}", stamp(&now_iso()));
    let mut name = base.clone();
    let mut n = 2;
    while reports.join(&name).exists() {
        name = format!("{base}-{n}");
        n += 1;
    }
    let dir = reports.join(&name);
    std::fs::create_dir_all(&dir)?;
    Ok(dir.display().to_string())
}

/// Paths a fix never includes: debaser's directory when `--dir` puts it inside
/// the checkout (relative to it).
pub fn excluded(ctx: &Context) -> Vec<String> {
    let repo = normalize(&ctx.repo);
    let dir = normalize(&ctx.dir);
    match dir.strip_prefix(&repo) {
        Ok(rel) if !rel.as_os_str().is_empty() => vec![rel.display().to_string()],
        _ => Vec::new(),
    }
}

/// The upstream commit the run builds on, as one line (`<sha7> <subject>`).
pub fn upstream_line(ctx: &Context, run: &RunState) -> Result<String> {
    one_line(&ctx.repo, &run.upstream.tip)
}

/// The patches merged so far, with their merge commits.
pub fn merged_patches(run: &RunState) -> Vec<Merged> {
    run.plan
        .iter()
        .filter(|p| p.skip.is_none())
        .filter_map(|p| {
            Some(Merged {
                display: p.display.clone(),
                r#ref: p.commit.clone().unwrap_or_default(),
                merge: p.merge.clone()?,
            })
        })
        .collect()
}

/// Placeholders for a step run in `tree`.
pub fn step_vars(ctx: &Context, tree: &Path, tests: Option<Vec<String>>) -> Result<Vars> {
    let path = ctx
        .recipe_of()?
        .artifact
        .as_ref()
        .and_then(|a| a.path.clone())
        .unwrap_or_else(|| "debaser-output".into());
    Ok(Vars {
        artifact: resolve(tree, Path::new(&path)).display().to_string(),
        root: tree.display().to_string(),
        tests,
    })
}

/// The installed artifact's path in the build directory `tree` (absolute
/// paths as they are), or `None` when the recipe installs none.
pub fn install_path(ctx: &Context, tree: &Path) -> Result<Option<PathBuf>> {
    Ok(ctx
        .recipe_of()?
        .artifact
        .as_ref()
        .and_then(|a| a.install_to.as_deref())
        .filter(|i| !i.is_empty())
        .map(|install| resolve(tree, Path::new(install))))
}

/// Asks through `inner` with the run's clock paused: the wait for an answer
/// isn't the run's time (FR-048).
struct Paused {
    inner: Arc<Mutex<Option<Box<dyn Asker>>>>,
    timing: Arc<Mutex<Timing>>,
}

impl Asker for Paused {
    fn ask(&self, q: &Question) -> Result<Answer> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let asker = inner.as_ref().ok_or_else(|| Error::msg("no one to ask"))?;
        timings::pause(&mut self.timing.lock().unwrap_or_else(|e| e.into_inner()), ms());
        let answer = asker.ask(q);
        timings::resume(&mut self.timing.lock().unwrap_or_else(|e| e.into_inner()), ms());
        answer
    }

    fn terminal(&self) -> bool {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.as_ref().is_some_and(|a| a.terminal())
    }
}

/// Resolves the recipe at `tip` for a run, so the wait at a trust prompt isn't
/// the run's time (FR-048).
pub fn load_run_recipe(ctx: &mut Context, run: &mut RunState, tip: &str) -> Result<()> {
    let inner: Arc<Mutex<Option<Box<dyn Asker>>>> = Arc::new(Mutex::new(None));
    let timing = Arc::new(Mutex::new(std::mem::take(&mut run.timing)));
    let plain = std::mem::replace(
        &mut ctx.asker,
        Box::new(Paused {
            inner: inner.clone(),
            timing: timing.clone(),
        }),
    );
    *inner.lock().unwrap_or_else(|e| e.into_inner()) = Some(plain);
    let loaded = load_recipe(ctx, Some(tip), false).map(|_| ());
    // Put the plain asker and the timing back, whatever the load did.
    if let Some(plain) = inner.lock().unwrap_or_else(|e| e.into_inner()).take() {
        ctx.asker = plain;
    }
    run.timing = std::mem::take(&mut *timing.lock().unwrap_or_else(|e| e.into_inner()));
    loaded
}

/// Asks on the terminal; the wait for the answer isn't the run's time.
pub fn ask(ctx: &Context, run: &mut RunState, q: &Question) -> Result<Answer> {
    timings::pause(&mut run.timing, ms());
    let answer = ctx.asker.ask(q);
    timings::resume(&mut run.timing, ms());
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::cli::output::Output;
    use crate::core::clock::tests::{ENV_LOCK, with_hook};
    use crate::core::paths::Env;
    use crate::core::runstate::{Phase, Start, UpstreamTip};
    use crate::recipes::format::Artifact;
    use crate::recipes::resolve::EffectiveRecipe;
    use crate::timings::Command;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("debaser-common-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Scratch(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn context(repo: &Path, dir: &Path) -> Context {
        Context::new(
            repo.to_path_buf(),
            dir.to_path_buf(),
            Env::new(),
            Output::capture().0,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        )
    }

    fn run() -> RunState {
        RunState::new(
            Command::Build,
            "2026-12-03T10:00:00.000Z".into(),
            Start::default(),
            UpstreamTip::default(),
            Phase::Merge { cursor: 0 },
        )
    }

    #[test]
    fn small_helpers_word_things_as_0_1_2_did() {
        assert_eq!(short(Some("0123456789abcdef")), "0123456");
        assert_eq!(short(None), "none");
        assert_eq!(short(Some("")), "none");
        assert_eq!(plural(1, "patch", Some("patches")), "1 patch");
        assert_eq!(plural(2, "patch", Some("patches")), "2 patches");
        assert_eq!(plural(0, "step", None), "0 steps");
        assert_eq!(merge_message("#12", "fix it"), "Merge #12: fix it");
        assert_eq!(merge_message("#12", ""), "Merge #12");
        assert_eq!(stamp("2026-12-03T10:04:05.678Z"), "20261203-100405");
    }

    #[test]
    fn report_directories_are_named_after_the_clock_and_numbered_when_taken() {
        let s = Scratch::new("reports");
        let ctx = context(&s.0, &s.0.join("debaser"));
        with_hook(Some("1764756245000"), None, || {
            let first = new_report_dir(&ctx, "").unwrap();
            let second = new_report_dir(&ctx, "").unwrap();
            let third = new_report_dir(&ctx, "rollback-").unwrap();
            let reports = s.0.join("debaser/reports");
            assert_eq!(first, reports.join("20251203-100405").display().to_string());
            assert_eq!(second, reports.join("20251203-100405-2").display().to_string());
            assert_eq!(third, reports.join("rollback-20251203-100405").display().to_string());
            assert!(Path::new(&second).is_dir());
        });
    }

    #[test]
    fn debasers_directory_inside_the_checkout_is_never_part_of_a_fix() {
        let ctx = context(Path::new("/w/repo"), Path::new("/w/repo/.debaser"));
        assert_eq!(excluded(&ctx), vec![".debaser".to_string()]);
        let ctx = context(Path::new("/w/repo"), Path::new("/w/repo/.git/debaser"));
        assert_eq!(excluded(&ctx), vec![".git/debaser".to_string()]);
        let ctx = context(Path::new("/w/repo"), Path::new("/w/elsewhere"));
        assert!(excluded(&ctx).is_empty());
        let ctx = context(Path::new("/w/repo"), Path::new("/w/repo"));
        assert!(excluded(&ctx).is_empty());
    }

    #[test]
    fn step_placeholders_point_at_the_artifact_in_the_tree_the_step_runs_in() {
        let mut ctx = context(Path::new("/w/repo"), Path::new("/w/repo/.git/debaser"));
        assert!(step_vars(&ctx, Path::new("/t"), None).is_err());
        ctx.recipe = Some(EffectiveRecipe::default());
        let vars = step_vars(&ctx, Path::new("/t"), None).unwrap();
        assert_eq!(vars.artifact, "/t/debaser-output");
        assert_eq!(vars.root, "/t");
        assert_eq!(install_path(&ctx, Path::new("/t")).unwrap(), None);
        ctx.recipe = Some(EffectiveRecipe {
            artifact: Some(Artifact {
                path: Some("dist/app".into()),
                install_to: Some("/opt/bin/app".into()),
                after_install: None,
            }),
            ..EffectiveRecipe::default()
        });
        let vars = step_vars(&ctx, Path::new("/t"), Some(vec!["a.test.ts".into()])).unwrap();
        assert_eq!(vars.artifact, "/t/dist/app");
        assert_eq!(vars.tests, Some(vec!["a.test.ts".to_string()]));
        assert_eq!(
            install_path(&ctx, Path::new("/t")).unwrap(),
            Some(PathBuf::from("/opt/bin/app"))
        );
    }

    #[test]
    fn saving_brings_the_active_time_up_to_now() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let s = Scratch::new("save");
        let ctx = context(&s.0, &s.0.join("debaser"));
        let mut r = run();
        timings::resume(&mut r.timing, 1_000);
        // Without the hook the real clock is far past 1000 ms since the epoch.
        save(&ctx, &mut r).unwrap();
        assert!(r.timing.active_ms > 0);
        assert!(s.0.join("debaser/run.json").is_file());
    }

    #[test]
    fn the_wait_for_an_answer_is_not_the_runs_time() {
        struct Slow;
        impl Asker for Slow {
            fn ask(&self, _: &Question) -> Result<Answer> {
                // The answer comes 5 events (5 s on the test clock) later.
                for _ in 0..5 {
                    crate::core::clock::count_event();
                }
                Ok(Answer::Yes)
            }
        }
        with_hook(Some("0"), None, || {
            let mut ctx = context(Path::new("/w"), Path::new("/w/d"));
            ctx.asker = Box::new(Slow);
            let mut r = run();
            timings::resume(&mut r.timing, ms());
            crate::core::clock::count_event();
            let answer = ask(&ctx, &mut r, &Question::ApplyProposal).unwrap();
            assert_eq!(answer, Answer::Yes);
            crate::core::clock::count_event();
            timings::tick(&mut r.timing, ms());
            assert_eq!(r.timing.active_ms, 2000);
        });
    }
}
