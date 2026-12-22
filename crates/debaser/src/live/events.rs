//! What a run tells its views (port of `src/live/events.ts`; data-model.md
//! "Run event"). The event stream is the only boundary between a run and its
//! output (FR-021): the plain sink turns `Log` events into stderr lines, the live
//! view reduces every event into its state.

use std::collections::BTreeMap;
use std::path::Path;

use crate::cli::outcome::Outcome;
use crate::core::clock::count_event;
use crate::live::term::Tone;
use crate::plugins::harness::{HarnessKind, Usage};
use crate::run::ending::Ending;
use crate::run::stop_view::StopView;
use crate::timings::Estimate;

/// A stage of a run, in the order the view shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stage {
    Fetch,
    Rebase,
    Merge,
    Verify,
    Accept,
    AfterBuild,
    Push,
    /// Publishing the build to the publish target (spec 009, FR-021).
    Publish,
    /// Attributing agent fixes after a finished build's report is written.
    Attribute,
}

impl Stage {
    /// The stage's id, as 0.1.2 spelled it (and timing items start with it).
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Fetch => "fetch",
            Stage::Rebase => "rebase",
            Stage::Merge => "merge",
            Stage::Verify => "verify",
            Stage::Accept => "accept",
            Stage::AfterBuild => "after-build",
            Stage::Push => "push",
            Stage::Publish => "publish",
            Stage::Attribute => "attribute",
        }
    }
}

/// What an attribution is doing (spec 016).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributePhase {
    /// Running the step on the tree the failure happened on.
    Reproduce,
    /// Looking for the merge that brought the failure in.
    Search,
    /// Running the found patch alone on upstream.
    Alone,
    /// Running the found patch with another one on upstream.
    Pair,
}

impl AttributePhase {
    /// The phase's name in the event log.
    pub fn as_str(self) -> &'static str {
        match self {
            AttributePhase::Reproduce => "reproduce",
            AttributePhase::Search => "search",
            AttributePhase::Alone => "alone",
            AttributePhase::Pair => "pair",
        }
    }
}

/// The command a live view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeginCommand {
    Build,
    Rebase,
    Continue,
}

impl BeginCommand {
    /// The command's name, as the view's header shows it.
    pub fn as_str(self) -> &'static str {
        match self {
            BeginCommand::Build => "build",
            BeginCommand::Rebase => "rebase",
            BeginCommand::Continue => "continue",
        }
    }
}

/// The upstream a run builds on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub name: String,
    pub tip: String,
    pub new_commits: u32,
}

/// A stage starting or done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageState {
    Start,
    Done,
}

/// An item starting, done, failed or skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemState {
    Start,
    Done,
    Failed,
    Skipped,
}

/// Why an item runs again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryWhy {
    Flaky,
    Harness,
    Upstream,
}

/// A harness call starting, showing activity, or ending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HarnessState {
    Start,
    Activity,
    End,
}

/// Item ids (patch names, step names) to the pages they link to.
pub type Links = BTreeMap<String, String>;

/// One thing a run tells its views.
#[derive(Debug, Clone, PartialEq)]
pub enum RunEvent {
    /// The run starts (or continues): what it will do and how long it may take.
    Begin {
        command: BeginCommand,
        /// The run rewrites own branches (a `rebase` run, even continued): its
        /// left-alone and diverged results are named on the card.
        rebase_run: bool,
        branch: String,
        upstream: Upstream,
        stages: Vec<Stage>,
        items: BTreeMap<Stage, Vec<String>>,
        estimate: Estimate,
        links: Links,
        /// Patch displays by kind, for their color (cyan PR, blue own
        /// branch, magenta fork branch; spec 013, FR-020).
        tones: BTreeMap<String, Tone>,
        /// Which agent the harness runs, for its name in the view; `None` without a kind.
        harness: Option<HarnessKind>,
        /// The median harness call in earlier runs: a call that starts grows the estimate by it.
        harness_median_ms: Option<f64>,
        /// Active time before this invocation, for a continued run.
        elapsed_ms: u64,
    },
    /// A stage starts or is done.
    Stage {
        stage: Stage,
        state: StageState,
        summary: Option<String>,
        /// The upstream as fetched, on the fetch's `Done`: `Begin` only knows the tip from before.
        upstream: Option<Upstream>,
        /// The stage's time when it is known rather than clocked (a replayed run).
        ms: Option<u64>,
        /// Links beyond `Begin`'s: the step logs once the report has a directory.
        links: Option<Links>,
        /// Colors beyond `Begin`'s: own branch ids of the rebase stage that
        /// are not patch displays (spec 013).
        tones: Option<BTreeMap<String, Tone>>,
    },
    /// An item of a stage (a patch, a step, a branch) changes state.
    Item {
        stage: Stage,
        id: String,
        state: ItemState,
        outcome: Option<String>,
        /// Why it was skipped or failed; for a `diverged` own branch, how many
        /// commits only the local branch has (spec 011).
        detail: Option<String>,
        /// As for `Stage`.
        ms: Option<u64>,
    },
    /// An item runs again.
    Retry {
        stage: Stage,
        id: String,
        why: RetryWhy,
        detail: String,
    },
    /// A harness call.
    Harness {
        state: HarnessState,
        stage: Stage,
        id: String,
        attempt: u32,
        limit: u32,
        files: Option<Vec<String>>,
        text: Option<String>,
        usage: Option<Usage>,
        ok: Option<bool>,
        reason: Option<String>,
    },
    /// Text for the log: a progress line or child output.
    Log { text: String },
    /// A new estimate.
    Estimate { estimate: Estimate },
    /// Progress while a finished build attributes one agent fix: the phase
    /// (absent before the first run), the patch being tried, the `other` one
    /// of a pair, and where in the phase it is, one-based, when that is known.
    AttributeProgress {
        step: String,
        phase: Option<AttributePhase>,
        patch: Option<String>,
        other: Option<String>,
        index: Option<usize>,
        total: Option<usize>,
    },
    /// The run ends.
    End {
        ok: bool,
        code: i32,
        headline: String,
        lines: Vec<String>,
        report: Option<String>,
        /// The run's active time at its end, for the finished card's comparison with the last run.
        active_ms: Option<u64>,
        /// A finished run's short ending, which the card draws after its
        /// counts in place of `lines` (spec 013); `None` draws the details.
        ending: Option<Ending>,
        handoffs: Option<u32>,
        /// The artifact a build installed, absolute: the card's last line points to it.
        artifact: Option<String>,
        /// The stop the run ended at, which the card draws instead of `lines` (spec 007).
        stop: Option<Box<StopView>>,
    },
}

/// Receives the run events. It never stops the run: whatever goes wrong
/// in it stays in it.
pub type Sink = Box<dyn Fn(RunEvent) + Send + Sync>;

/// Sends an event to `sink`. Every event moves the test clock, with or without
/// a sink. A sink that panics never stops the run where panics unwind (debug
/// builds and tests); release builds abort on a panic, after the panic hook
/// restored the terminal (R7).
pub fn send(sink: Option<&Sink>, event: RunEvent) {
    count_event();
    if let Some(sink) = sink {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sink(event)));
    }
}

/// The `End` of a command's outcome: its first line without the `debaser: `
/// prefix leads.
pub fn end_from_outcome(outcome: &Outcome, report: Option<&Path>, active_ms: Option<u64>) -> RunEvent {
    let first = outcome.lines.first().map(String::as_str).unwrap_or("");
    let headline = first
        .strip_prefix("debaser: ")
        .or_else(|| first.strip_prefix("debaser "))
        .unwrap_or(first);
    RunEvent::End {
        ok: outcome.code.code() == 0,
        code: outcome.code.code(),
        headline: headline.to_string(),
        lines: outcome.lines.iter().skip(1).cloned().collect(),
        report: report.map(|p| p.display().to_string()),
        active_ms,
        ending: outcome.ending.clone(),
        handoffs: outcome.handoffs.filter(|n| *n != 0),
        artifact: outcome.artifact.clone().filter(|a| !a.is_empty()),
        stop: outcome.stop.clone(),
    }
}

/// Which harness call an activity line belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessRef {
    pub stage: Stage,
    pub id: String,
    pub attempt: u32,
    pub limit: u32,
}

/// An `on_activity` for a harness call that sends its lines as `Activity`
/// events; `None` without a sink. Activity is not counted as a run event (it
/// goes to the sink directly, as in 0.1.2), and a panicking sink is ignored.
pub fn activity<'a>(sink: Option<&'a Sink>, call: HarnessRef) -> Option<impl Fn(&str) + 'a> {
    let sink = sink?;
    Some(move |line: &str| {
        let event = RunEvent::Harness {
            state: HarnessState::Activity,
            stage: call.stage,
            id: call.id.clone(),
            attempt: call.attempt,
            limit: call.limit,
            files: None,
            text: Some(line.to_string()),
            usage: None,
            ok: None,
            reason: None,
        };
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sink(event)));
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::clock::{monotonic_ms, tests::with_hook};
    use crate::core::errors::Exit;
    use std::sync::{Arc, Mutex};

    fn log(text: &str) -> RunEvent {
        RunEvent::Log { text: text.into() }
    }

    #[test]
    fn every_signalled_run_event_moves_the_clock_with_or_without_a_sink() {
        with_hook(Some("0"), None, || {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let s = seen.clone();
            let sink: Sink = Box::new(move |_| s.lock().unwrap().push(monotonic_ms()));
            send(Some(&sink), log("one\n"));
            send(None, log("two\n"));
            assert_eq!(*seen.lock().unwrap(), [1000]);
            assert_eq!(monotonic_ms(), 2000);
        });
    }

    #[test]
    fn a_sink_that_panics_never_stops_the_run() {
        with_hook(Some("0"), None, || {
            let sink: Sink = Box::new(|_| panic!("broken view"));
            send(Some(&sink), log("x"));
            let line = activity(
                Some(&sink),
                HarnessRef {
                    stage: Stage::Verify,
                    id: "test".into(),
                    attempt: 1,
                    limit: 3,
                },
            )
            .unwrap();
            line("thinking");
            assert_eq!(monotonic_ms(), 1000);
        });
    }

    #[test]
    fn the_end_leads_with_the_first_line_without_the_debaser_prefix() {
        let outcome = Outcome {
            code: Exit::Step,
            lines: vec!["debaser: stopped: test fails".into(), "  report: r".into()],
            ending: None,
            handoffs: Some(0),
            artifact: Some(String::new()),
            ..Outcome::default()
        };
        let RunEvent::End {
            ok,
            code,
            headline,
            lines,
            report,
            ending,
            handoffs,
            artifact,
            active_ms,
            stop,
        } = end_from_outcome(&outcome, Some(Path::new("/r/report.md")), Some(5))
        else {
            panic!("not an end");
        };
        assert_eq!((ok, code), (false, 3));
        assert_eq!(headline, "stopped: test fails");
        assert_eq!(lines, ["  report: r"]);
        assert_eq!(stop, None);
        assert_eq!(report.as_deref(), Some("/r/report.md"));
        assert_eq!(active_ms, Some(5));
        assert_eq!(ending, None);
        assert_eq!((handoffs, artifact), (None, None));
        let bare = |first: &str| match end_from_outcome(
            &Outcome {
                lines: vec![first.into()],
                ..Outcome::default()
            },
            None,
            None,
        ) {
            RunEvent::End { headline, ok, .. } => (headline, ok),
            _ => unreachable!(),
        };
        assert_eq!(bare("debaser rebased"), ("rebased".to_string(), true));
        assert_eq!(bare("debaser:x"), ("debaser:x".to_string(), true));
        assert_eq!(
            end_from_outcome(&Outcome::default(), None, None),
            RunEvent::End {
                ok: true,
                code: 0,
                headline: String::new(),
                lines: vec![],
                report: None,
                active_ms: None,
                ending: None,
                handoffs: None,
                artifact: None,
                stop: None,
            }
        );
    }

    #[test]
    fn stages_are_spelled_as_timing_items_spell_them() {
        let all = [
            Stage::Fetch,
            Stage::Rebase,
            Stage::Merge,
            Stage::Verify,
            Stage::Accept,
            Stage::AfterBuild,
            Stage::Push,
            Stage::Publish,
            Stage::Attribute,
        ];
        assert_eq!(
            all.map(Stage::as_str),
            [
                "fetch",
                "rebase",
                "merge",
                "verify",
                "accept",
                "after-build",
                "push",
                "publish",
                "attribute"
            ]
        );
        let mut sorted = all;
        sorted.sort();
        assert_eq!(sorted, all);
    }
}
