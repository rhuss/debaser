//! The commands (port of `src/cli/commands/`), and how their outcome is shown
//! (`src/cli/commands/index.ts`): `start_view` before the lock, `end_view`
//! with the outcome, `fail_view` with an error. On a terminal that takes
//! colors, `build`, `rebase` and `continue` show the live view and `rollback`
//! its checklist; an error on such a terminal ends in a card.

pub mod add;
pub mod build;
pub mod continue_cmd;
pub mod list;
pub mod move_cmd;
pub mod publish;
pub mod rebase;
pub mod recipe;
pub mod remove;
pub mod rollback;
pub mod status;
pub mod trust;

use std::sync::{Arc, Mutex};

use crate::ask::NoTerminalAsker;
use crate::ask::live::LiveAsker;
use crate::cli::args::{Options, Verb};
use crate::cli::outcome::Outcome;
use crate::core::context::Context;
use crate::core::errors::{Error, Exit, Result};
use crate::core::json::value_to_pretty;
use crate::core::text::Utf8Stream;
use crate::live::events::{RunEvent, end_from_outcome};
use crate::live::live::{Live, LiveOptions};
use crate::live::render::OutcomeOpts;
use crate::live::task_view::TaskView;
use crate::live::view::end_card;

/// The commands with a live view: the ones whose run sends a `Begin`.
pub use crate::live::events::BeginCommand as Command;

impl Command {
    /// The command `verb` names, when it has a live view.
    pub fn of(verb: &Verb) -> Option<Command> {
        match verb.name {
            "build" => Some(Command::Build),
            "rebase" => Some(Command::Rebase),
            "continue" => Some(Command::Continue),
            _ => None,
        }
    }
}

/// Runs the command `verb` names.
pub fn run(verb: &Verb, ctx: &mut Context, o: &Options) -> Result<Outcome> {
    match verb.name {
        "add" => add::run(ctx, o),
        "remove" => remove::run(ctx, o),
        "move" => move_cmd::run(ctx, o),
        "list" => list::run(ctx, o),
        "build" => build::run(ctx, o),
        "rebase" => rebase::run(ctx, o),
        "continue" => continue_cmd::run(ctx, o),
        "rollback" => rollback::run(ctx, o),
        "publish" => publish::run(ctx, o),
        "status" => status::run(ctx, o),
        "recipe" => recipe::run(ctx, o),
        "trust" => trust::run(ctx),
        name => Err(Error::msg(format!("{name} is not ported to this build yet"))),
    }
}

/// What a command shows on a terminal while it runs, and the warnings its
/// progress gave, which the end shows after the headline.
pub struct Shown {
    kind: ViewKind,
    warnings: Arc<Mutex<Vec<String>>>,
}

enum ViewKind {
    Live(Live),
    Tasks(TaskView),
}

impl Shown {
    fn warnings(&self) -> Vec<String> {
        self.warnings.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Puts the terminal back without a card, for an end that prints none (a
    /// usage error): what 0.1.2's exit hook did.
    pub fn abandon(self) {
        match self.kind {
            ViewKind::Live(live) => live.abandon(),
            ViewKind::Tasks(tasks) => tasks.abandon(),
        }
    }
}

/// Collects the `warning:` lines of a run's progress.
fn collect(warnings: &Arc<Mutex<Vec<String>>>, line: &str) {
    if line.starts_with("warning:") {
        warnings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(line.to_string());
    }
}

/// Turns on the live view once the arguments are good (FR-046): on a terminal
/// that takes colors, for the commands that run a build or rebase; `rollback`
/// shows a checklist of its steps instead (unless `--verbose`). No view when a
/// sink already listens, or with `--json` (0.1.2's `index.ts:123`; its inline
/// test mode is not ported: tests run the binary on a pseudo-terminal).
pub fn start_view(ctx: &mut Context, verb: &Verb, opts: &Options) -> Option<Shown> {
    if ctx.sink.is_some() || !ctx.color || opts.json {
        return None;
    }
    let warnings = Arc::new(Mutex::new(Vec::new()));
    if let Some(command) = Command::of(verb) {
        let live = Live::start(LiveOptions {
            command,
            verbose: opts.verbose,
            color: ctx.color,
        });
        let (log, w) = (live.clone(), warnings.clone());
        ctx.on_progress = Box::new(move |line| {
            collect(&w, line);
            log.send(RunEvent::Log {
                text: format!("debaser: {line}\n"),
            });
        });
        let (echo, decoder) = (live.clone(), Mutex::new(Utf8Stream::default()));
        ctx.on_echo = Box::new(move |bytes| {
            let text = decoder.lock().unwrap_or_else(|e| e.into_inner()).decode(bytes);
            echo.send(RunEvent::Log { text });
        });
        ctx.sink = Some(live.sink());
        // Off a terminal (stdin) there is no one to ask, view or not.
        if ctx.asker.terminal() {
            let none = Box::new(NoTerminalAsker {
                offers_trust_recipe: ctx.offers_trust_recipe,
            });
            let terminal = std::mem::replace(&mut ctx.asker, none);
            ctx.asker = Box::new(LiveAsker::new(live.clone(), terminal));
        }
        return Some(Shown {
            kind: ViewKind::Live(live),
            warnings,
        });
    }
    if verb.name == "rollback" && !opts.verbose {
        let tasks = TaskView::start("rollback", ctx.list.as_ref().map(|l| l.branch.clone()), ctx.color);
        let shown = tasks.clone();
        ctx.on_task = Some(Box::new(move |id, state, detail| {
            shown.task(id, state, detail.unwrap_or(""))
        }));
        let w = warnings.clone();
        ctx.on_progress = Box::new(move |line| collect(&w, line));
        ctx.on_echo = Box::new(|_| {});
        return Some(Shown {
            kind: ViewKind::Tasks(tasks),
            warnings,
        });
    }
    None
}

/// An outcome as a view's end.
fn ended(outcome: &Outcome) -> RunEvent {
    end_from_outcome(outcome, None, None)
}

/// The end with the run's warnings after its headline, as plain output shows them on stderr.
fn warned(e: RunEvent, warnings: &[String]) -> RunEvent {
    if warnings.is_empty() {
        return e;
    }
    let shown: Vec<String> = warnings.iter().map(|line| format!("  {line}")).collect();
    match e {
        RunEvent::End {
            ok,
            code,
            headline,
            lines,
            report,
            active_ms,
            brief,
            handoffs,
            artifact,
            stop,
        } => RunEvent::End {
            ok,
            code,
            headline,
            lines: shown.iter().cloned().chain(lines).collect(),
            report,
            active_ms,
            brief: brief.map(|b| shown.iter().cloned().chain(b).collect()),
            handoffs,
            artifact,
            stop,
        },
        other => other,
    }
}

/// Shows a command's outcome and returns its exit code: the live view's card
/// (for the end the run sent, else the outcome's), the checklist's card,
/// `--json`'s JSON, else its lines (0.1.2's `endView`).
pub fn end_view(ctx: &Context, verb: &Verb, view: Option<Shown>, opts: &Options, outcome: Outcome) -> Exit {
    let Some(view) = view else {
        return end_plain(ctx, verb, opts, &outcome);
    };
    let warnings = view.warnings();
    match view.kind {
        ViewKind::Live(live) => {
            let e = live.received().unwrap_or_else(|| ended(&outcome));
            live.finish(warned(e, &warnings));
        }
        ViewKind::Tasks(tasks) => tasks.finish(&warned(ended(&outcome), &warnings)),
    }
    outcome.code
}

/// Ends a live view or checklist with an error, or prints the error as a card
/// on a terminal that takes colors; false when the plain error line should be
/// printed instead (0.1.2's `failView`).
pub fn fail_view(ctx: &Context, verb: &Verb, view: Option<Shown>, err: &Error) -> bool {
    let warnings = view.as_ref().map(Shown::warnings).unwrap_or_default();
    let headline = err.headline().map(String::from).unwrap_or_else(|| err.to_string());
    let mut lines = vec![format!("debaser: {headline}")];
    lines.extend(err.lines().iter().cloned());
    let failure = warned(
        ended(&Outcome {
            code: Exit::Usage,
            lines,
            ..Outcome::default()
        }),
        &warnings,
    );
    match view.map(|v| v.kind) {
        Some(ViewKind::Live(live)) => {
            live.finish(failure);
            true
        }
        Some(ViewKind::Tasks(tasks)) => {
            tasks.finish(&failure);
            true
        }
        None if ctx.color && ctx.sink.is_none() => {
            let card = card_of(&failure, ctx.columns, Some(verb.name));
            ctx.output.err(format!("{}\n", card.join("\n")).as_bytes());
            true
        }
        None => false,
    }
}

/// The outcome card of the end `e` in color, `columns` wide (80 when unknown).
fn card_of(e: &RunEvent, columns: Option<u16>, command: Option<&str>) -> Vec<String> {
    end_card(
        e,
        &OutcomeOpts {
            width: columns.map_or(80, usize::from),
            color: true,
            command,
            took_ms: None,
        },
    )
}

/// Prints an outcome plainly: `--json`'s JSON on stdout with the summary on
/// stderr, else its lines on stdout; a `rollback` on a terminal that takes
/// colors ends in a card like the views' (`endView` without a view).
pub fn end_plain(ctx: &Context, verb: &Verb, o: &Options, outcome: &Outcome) -> Exit {
    let json = if o.json {
        outcome.json.as_ref().or(outcome.result.as_ref())
    } else {
        None
    };
    if let Some(json) = json {
        // The summary still goes to stderr; stdout holds only the JSON.
        if !outcome.lines.is_empty() {
            ctx.output.err(format!("{}\n", outcome.lines.join("\n")).as_bytes());
        }
        ctx.output.out(value_to_pretty(json).as_bytes());
    } else if !outcome.lines.is_empty() {
        let lines = if verb.name == "rollback" && ctx.color {
            card_of(&ended(outcome), ctx.columns, None)
        } else {
            outcome.lines.clone()
        };
        ctx.output.out(format!("{}\n", lines.join("\n")).as_bytes());
    }
    outcome.code
}
