//! What every command runs with (port of `src/core/context.ts`).
//!
//! 0.1.2's `progress`, `echo` and `task` are functions a view replaces; here
//! they are the hooks `on_progress`, `on_echo` and `on_task`, called through the
//! methods [`Context::progress`], [`Context::echo`] and [`Context::task`]. A new
//! context writes them plainly through its [`Output`]. `now` is gone: time is
//! read through `core::clock`, which carries the test hook. The effective recipe
//! is set by `recipes::load::load_recipe`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use crate::ask::Asker;
use crate::cli::output::Output;
use crate::core::errors::{Error, Result};
use crate::core::patchlist::PatchList;
use crate::core::paths::Env;
use crate::git::query::RepoSnapshot;
use crate::live::events::{RunEvent, Sink, send};
use crate::recipes::resolve::EffectiveRecipe;
use crate::timings::History;

/// A rollback task's state, for its checklist on a terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Running,
    Done,
    Skipped,
    Failed,
}

/// Receives a plain progress line (without the `debaser: ` prefix).
pub type ProgressHook = Box<dyn Fn(&str) + Send + Sync>;
/// Receives child output as it comes.
pub type EchoHook = Box<dyn Fn(&[u8]) + Send + Sync>;
/// Receives `rollback`'s tasks as they start and end.
pub type TaskHook = Box<dyn Fn(&str, TaskState, Option<&str>) + Send + Sync>;
/// Receives how far a running task is: `done` of `total` steps.
pub type MeterHook = Box<dyn Fn(&str, usize, usize) + Send + Sync>;

/// What every command runs with: the checkout, debaser's directory, the patch
/// list, and the ways it talks to the user.
pub struct Context {
    /// The checkout runs work in: the build directory once `build`, `continue`
    /// or `rollback` resolved it, else the worktree debaser was started from.
    pub repo: PathBuf,
    /// The worktree debaser was started from; never changed by a run.
    pub home: PathBuf,
    /// The directory debaser was run from (it may lie below `home`): commands
    /// in terminal output name worktrees inside it by a relative path (spec
    /// 011, FR-015).
    pub cwd: PathBuf,
    pub dir: PathBuf,
    /// The patch list; `None` before the first `add`.
    pub list: Option<PatchList>,
    /// The effective recipe, once a command loaded it.
    pub recipe: Option<EffectiveRecipe>,
    pub env: Env,
    /// The command's one writer for stdout and stderr.
    pub output: Output,
    /// Answers the command's questions.
    pub asker: Box<dyn Asker>,
    pub on_progress: ProgressHook,
    pub on_echo: EchoHook,
    /// Set by the rollback checklist on a terminal.
    pub on_task: Option<TaskHook>,
    pub on_meter: Option<MeterHook>,
    /// Receives the run events.
    pub sink: Option<Sink>,
    pub color: bool,
    pub columns: Option<u16>,
    /// `--trust-recipe`: a headless run may use an untrusted project-repo recipe.
    pub trust_recipe: bool,
    /// The running command accepts `--trust-recipe`, so a refusal may suggest it.
    pub offers_trust_recipe: bool,
    /// Harness commands already warned about as not executable (once per command).
    pub harness_warned: Mutex<BTreeSet<String>>,
    /// The timing history the live events read, loaded when they first need it.
    pub live_history: OnceLock<History>,
    /// What the command reads about the repository (R16): set at start, else
    /// loaded from `home` when first needed. Its refs and worktrees are read
    /// once, so code that changes them reads a [`RepoSnapshot::fresh`] copy.
    pub snapshot: OnceLock<RepoSnapshot>,
}

impl Context {
    /// A context for the checkout `repo` and debaser's directory `dir`, writing
    /// plainly through `output` (progress lines and child output to stderr).
    /// It runs from `repo` until the caller sets `cwd`.
    pub fn new(repo: PathBuf, dir: PathBuf, env: Env, output: Output, asker: Box<dyn Asker>) -> Context {
        let progress = output.clone();
        let echo = output.clone();
        Context {
            home: repo.clone(),
            cwd: repo.clone(),
            repo,
            dir,
            list: None,
            recipe: None,
            env,
            output,
            asker,
            on_progress: Box::new(move |line| progress.progress(line)),
            on_echo: Box::new(move |bytes| echo.echo(bytes)),
            on_task: None,
            on_meter: None,
            sink: None,
            color: false,
            columns: None,
            trust_recipe: false,
            offers_trust_recipe: false,
            harness_warned: Mutex::new(BTreeSet::new()),
            live_history: OnceLock::new(),
            snapshot: OnceLock::new(),
        }
    }

    /// The command's [`RepoSnapshot`].
    pub fn snapshot(&self) -> Result<&RepoSnapshot> {
        if let Some(snap) = self.snapshot.get() {
            return Ok(snap);
        }
        let snap = RepoSnapshot::load(&self.home)?;
        Ok(self.snapshot.get_or_init(|| snap))
    }

    /// A progress line: `debaser: <line>` on stderr, or a log line in a view.
    pub fn progress(&self, line: &str) {
        (self.on_progress)(line)
    }

    /// Child output, echoed as it comes.
    pub fn echo(&self, bytes: &[u8]) {
        (self.on_echo)(bytes)
    }

    /// Tells the rollback checklist about a task, when there is one.
    pub fn task(&self, id: &str, state: TaskState, detail: Option<&str>) {
        if let Some(task) = &self.on_task {
            task(id, state, detail)
        }
    }

    /// Tells the checklist how far the running task `id` is, when there is one.
    pub fn meter(&self, id: &str, done: usize, total: usize) {
        if let Some(meter) = &self.on_meter {
            meter(id, done, total)
        }
    }

    /// The patch list, or the refusal to work without one.
    pub fn list_of(&self) -> Result<&PatchList> {
        self.list
            .as_ref()
            .ok_or_else(|| Error::msg("there is no patch list yet; add a patch first with `debaser add <source>`"))
    }

    /// The effective recipe, which a run resolves before it needs it.
    pub fn recipe_of(&self) -> Result<&EffectiveRecipe> {
        self.recipe
            .as_ref()
            .ok_or_else(|| Error::msg("the recipe is not resolved yet"))
    }

    /// The remote upstream is fetched from: the patch list's, else `origin` when
    /// there is no `upstream` remote (origin may fetch upstream and push to the fork).
    pub fn upstream_remote(&self) -> Result<String> {
        let name = &self.list_of()?.upstream.remote;
        // As `git remote get-url`: no remote where git can't tell.
        let has = |remote: &str| self.snapshot().is_ok_and(|s| s.has_remote(remote));
        if has(name) {
            return Ok(name.clone());
        }
        Ok(if name == "upstream" && has("origin") {
            "origin".into()
        } else {
            name.clone()
        })
    }
}

/// Sends a run event to the context's sink; it never stops the run.
pub fn signal(ctx: &Context, e: RunEvent) {
    send(ctx.sink.as_ref(), e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::NoTerminalAsker;
    use crate::core::clock::{monotonic_ms, tests::with_hook};
    use crate::core::patchlist::{Upstream, create};
    use std::sync::{Arc, Mutex};

    fn context() -> (Context, Arc<Mutex<crate::cli::output::Captured>>) {
        let (out, buf) = Output::capture();
        let ctx = Context::new(
            PathBuf::from("/nonexistent/repo"),
            PathBuf::from("/nonexistent/dir"),
            Env::new(),
            out,
            Box::new(NoTerminalAsker {
                offers_trust_recipe: false,
            }),
        );
        (ctx, buf)
    }

    #[test]
    fn a_new_context_writes_progress_and_echo_plainly_to_stderr() {
        let (ctx, buf) = context();
        ctx.progress("fetching upstream main");
        ctx.echo(b"raw child output\n");
        ctx.task("undo", TaskState::Running, None);
        let got = buf.lock().unwrap().clone();
        assert_eq!(got.stdout_text(), "");
        assert_eq!(got.stderr_text(), "debaser: fetching upstream main\nraw child output\n");
    }

    #[test]
    fn views_replace_the_hooks_and_receive_the_events() {
        with_hook(Some("0"), None, || {
            let (mut ctx, buf) = context();
            let seen = Arc::new(Mutex::new(Vec::new()));
            let s = seen.clone();
            ctx.sink = Some(Box::new(move |e| s.lock().unwrap().push(e)));
            let s = seen.clone();
            ctx.on_progress = Box::new(move |line| {
                s.lock().unwrap().push(RunEvent::Log {
                    text: format!("debaser: {line}\n"),
                })
            });
            ctx.progress("merging");
            signal(&ctx, RunEvent::Log { text: "x".into() });
            assert_eq!(seen.lock().unwrap().len(), 2);
            assert_eq!(buf.lock().unwrap().stderr_text(), "");
            // Only the signalled event moved the clock.
            assert_eq!(monotonic_ms(), 1000);
        });
    }

    #[test]
    fn without_a_patch_list_a_command_is_told_to_add_a_patch_first() {
        let (mut ctx, _) = context();
        assert_eq!(
            ctx.list_of().unwrap_err().to_string(),
            "there is no patch list yet; add a patch first with `debaser add <source>`"
        );
        ctx.list = Some(create(Upstream {
            repo: "acme/widget".into(),
            remote: "upstream".into(),
            branch: "main".into(),
            pin: None,
        }));
        assert_eq!(ctx.list_of().unwrap().branch, "debaser");
        // Neither remote exists outside a repository: the patch list's name stays.
        assert_eq!(ctx.upstream_remote().unwrap(), "upstream");
    }
}
