//! The live view's drawing (port of `src/live/worker.ts`, R6): a [`View`]
//! keeps the state the run's events build and draws it on a [`Screen`]. Run on
//! a thread of its own ([`serve`], which `live.rs` starts), it draws on the
//! terminal while the run's git calls block the main thread, so spinners and
//! clocks never freeze.
//!
//! The thread takes [`ToView`] messages over a channel: run events, a question
//! to make room for (acknowledged once the frame is suspended), its answer, and
//! the finish (answered with whether the card was drawn). Without the frames
//! test hook it ticks every [`FRAME_MS`], reading the terminal's size again on
//! every tick and message. Its writes go through [`Shared`], which the main
//! thread takes over for good when it ends the view itself.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::core::clock;
use crate::core::text::js_trim;
use crate::live::events::RunEvent;
use crate::live::render::{
    FrameOpts, OutcomeEnd, OutcomeOpts, card, clock as clock_text, done_line, frame, outcome_card,
};
use crate::live::screen::{Screen, ScreenIo};
use crate::live::state::{ItemStatus, LiveState, apply, initial};
use crate::live::term::{self, TabState};

/// At most 10 frames a second.
pub const FRAME_MS: u64 = 100;
/// A run that took longer than this sends a desktop notification at its end.
const NOTIFY_AFTER_MS: i64 = 60_000;
/// `--verbose` pins the view only on a terminal this tall; below, it draws
/// inline, so a short pane keeps the frame's footer.
const PINNED_ROWS: usize = 20;

/// Whether `--verbose` pins the view on a terminal of `rows` rows.
pub fn pinned(verbose: bool, rows: usize) -> bool {
    verbose && rows >= PINNED_ROWS
}

/// Where a view writes: the terminal, or a buffer in tests.
pub type Writer = Arc<dyn Fn(&str) + Send + Sync>;
/// The terminal's rows or columns as they are now.
pub type Measure = Arc<dyn Fn() -> usize + Send + Sync>;
/// Test hook: draws the card in place of `render::card`; an error is a card
/// that could not be drawn.
pub type CardFn = Box<dyn Fn(&LiveState, usize, bool) -> Result<Vec<String>, String> + Send>;

/// How a [`View`] draws.
pub struct ViewOptions {
    pub write: Writer,
    pub rows: Measure,
    pub cols: Measure,
    pub verbose: bool,
    pub color: bool,
    /// The command, for the card of an end without a run (an error before it began).
    pub command: Option<String>,
    /// The clock; the wall clock (`core::clock`) when `None`.
    pub now: Option<Box<dyn Fn() -> u64 + Send + Sync>>,
    /// Test hook (`DEBASER_TEST_FRAMES=events`): draws after every event, with no throttle.
    pub every_event: bool,
    pub card: Option<CardFn>,
}

/// The fields of an `End` event a view reads.
struct EndRef<'a> {
    ok: bool,
    headline: &'a str,
    lines: &'a [String],
    report: Option<&'a str>,
    active_ms: Option<u64>,
    artifact: Option<&'a str>,
}

fn end_of(e: &RunEvent) -> Option<EndRef<'_>> {
    match e {
        RunEvent::End {
            ok,
            headline,
            lines,
            report,
            active_ms,
            artifact,
            ..
        } => Some(EndRef {
            ok: *ok,
            headline,
            lines,
            report: report.as_deref(),
            active_ms: *active_ms,
            artifact: artifact.as_deref(),
        }),
        _ => None,
    }
}

/// The live view: the state the events built, drawn on a screen.
pub struct View {
    s: LiveState,
    screen: Screen,
    verbose: bool,
    o: ViewOptions,
    last_draw: Option<u64>,
    /// The frame on screen and the size it was drawn at, to skip drawing it again.
    shown: String,
    /// The tab progress written last.
    progress: String,
    /// Verbose: log text after its last line break.
    partial: String,
    asking: bool,
    done: bool,
}

impl View {
    pub fn new(o: ViewOptions) -> View {
        let verbose = pinned(o.verbose, (o.rows)());
        let write = o.write.clone();
        let (rows, cols) = (o.rows.clone(), o.cols.clone());
        let screen = Screen::new(
            ScreenIo {
                write: Box::new(move |s| write(s)),
                rows: Box::new(move || rows()),
                cols: Box::new(move || cols()),
            },
            verbose,
        );
        View {
            s: initial(),
            screen,
            verbose,
            o,
            last_draw: None,
            shown: String::new(),
            progress: String::new(),
            partial: String::new(),
            asking: false,
            done: false,
        }
    }

    fn now(&self) -> u64 {
        match &self.o.now {
            Some(now) => now(),
            None => clock::now_ms(),
        }
    }

    fn write(&self, s: &str) {
        (self.o.write)(s)
    }

    fn cols(&self) -> usize {
        (self.o.cols)()
    }

    fn rows(&self) -> usize {
        (self.o.rows)()
    }

    /// Takes an event at `at` (now when `None`); draws when the last frame is
    /// at least [`FRAME_MS`] old, or after every event under the frames test hook.
    pub fn event(&mut self, e: &RunEvent, at: Option<u64>) {
        if self.done {
            return;
        }
        let at = at.unwrap_or_else(|| self.now());
        self.s = apply(&self.s, e, at);
        if let RunEvent::Log { text } = e
            && self.verbose
        {
            self.log(text);
        }
        let due = self
            .last_draw
            .is_none_or(|last| self.now().saturating_sub(last) >= FRAME_MS);
        if self.o.every_event || due {
            self.draw();
        }
    }

    /// The timer's frame, for spinners and clocks: drawn when it changed.
    pub fn tick(&mut self) {
        self.draw();
    }

    /// The terminal changed size: lay the frame out again now.
    pub fn resized(&mut self) {
        self.shown.clear();
        self.draw();
    }

    /// Shows the frame as it is now and stops drawing, so `question` can be
    /// asked below it; notifies, since the run waits for an answer.
    pub fn ask(&mut self, question: &str) {
        if self.done {
            return;
        }
        self.draw();
        self.screen.suspend();
        self.screen.keep(&[question.to_string()]);
        self.asking = true;
        self.write(&term::notify(&format!("debaser: {} (waiting)", js_trim(question))));
    }

    /// Draws again below the question and its answer.
    pub fn answered(&mut self, answer: Option<&str>) {
        if self.done || !self.asking {
            return;
        }
        if let Some(answer) = answer {
            self.screen.keep(&[answer.to_string()]);
        }
        self.asking = false;
        self.screen.resume();
        self.shown.clear();
        self.draw();
    }

    /// Replaces the view with the card for `e`, a build's done line last, and
    /// puts the terminal back. An error when the card could not be drawn: the
    /// caller then restores and prints [`plain`]`(e)`.
    pub fn finish(&mut self, e: &RunEvent) -> Result<(), String> {
        if let Some(mut lines) = self.end(e)? {
            lines.extend(self.closing(e));
            self.screen.finish(&lines);
        }
        Ok(())
    }

    /// The build's done line, last under the card.
    fn closing(&self, e: &RunEvent) -> Vec<String> {
        match (self.s.command, end_of(e)) {
            (Some(_), Some(end)) => done_line(end.ok, end.artifact, self.cols(), self.o.color),
            _ => Vec::new(),
        }
    }

    /// Ends the view on `e` and returns its card; `None` when it had ended already.
    fn end(&mut self, e: &RunEvent) -> Result<Option<Vec<String>>, String> {
        let Some(end) = end_of(e) else {
            return Ok(None);
        };
        if self.done {
            return Ok(None);
        }
        let now = self.now();
        self.s = apply(&self.s, e, now);
        if self.asking {
            self.answered(None);
        }
        if !self.partial.is_empty() {
            let partial = std::mem::take(&mut self.partial);
            self.screen.log(&[partial]);
        }
        let mut out = String::new();
        if !end.ok {
            out.push_str(&term::tab_progress(TabState::Error, Some(self.percent(now))));
        }
        let ms = match end.active_ms {
            Some(active) => active as i64 - self.s.clock.active_ms as i64,
            None => self.invocation(now) as i64,
        };
        if ms > NOTIFY_AFTER_MS {
            out.push_str(&term::notify(&notice(&self.s, &end, ms)));
        }
        if !out.is_empty() {
            self.write(&out);
        }
        self.done = true;
        // Without a begin there is no run to show: the outcome's card alone.
        let width = self.cols();
        let color = self.o.color;
        if self.s.command.is_none() {
            return Ok(Some(end_card(
                e,
                &OutcomeOpts {
                    width,
                    color,
                    command: self.o.command.as_deref(),
                    took_ms: None,
                },
            )));
        }
        match &self.o.card {
            Some(card) => card(&self.s, width, color).map(Some),
            None => Ok(Some(card(&self.s, width, color))),
        }
    }

    /// Whether `--verbose` pinned the view (it then needs the cursor moved below the log).
    pub fn pinned(&self) -> bool {
        self.verbose
    }

    fn log(&mut self, text: &str) {
        let joined = format!("{}{text}", self.partial);
        let mut parts: Vec<String> = joined.split('\n').map(str::to_string).collect();
        self.partial = parts.pop().unwrap_or_default();
        if !parts.is_empty() {
            self.screen.log(&parts);
        }
    }

    /// Time this invocation has run.
    fn invocation(&self, now: u64) -> u64 {
        self.s.clock.since_ms.map_or(0, |since| now.saturating_sub(since))
    }

    /// How far the run is: its time against the estimate, or without one the stages done.
    fn percent(&self, now: u64) -> f64 {
        let s = &self.s;
        if let Some(total) = s.estimate.total_ms.filter(|t| *t != 0.0 && !t.is_nan()) {
            return (((s.clock.active_ms + self.invocation(now)) as f64 / total) * 100.0).min(99.0);
        }
        if s.stages.is_empty() {
            return 0.0;
        }
        let done = s
            .stages
            .iter()
            .filter(|st| st.state == crate::live::state::StageStatus::Done)
            .count();
        done as f64 / s.stages.len() as f64 * 100.0
    }

    fn draw(&mut self) {
        if self.done || self.asking || self.s.command.is_none() {
            return;
        }
        let now = self.now();
        let s = &self.s;
        let stopped = s.ended.as_ref().is_some_and(|e| !e.ok)
            || s.stages.iter().any(|st| {
                s.items
                    .get(&st.name)
                    .is_some_and(|items| items.iter().any(|it| it.state == ItemStatus::Failed))
            });
        let progress = term::tab_progress(
            if stopped { TabState::Error } else { TabState::On },
            Some(self.percent(now)),
        );
        let (cols, rows) = (self.cols(), self.rows());
        let lines = frame(
            s,
            &FrameOpts {
                width: cols,
                now_ms: now,
                color: self.o.color,
                verbose: self.verbose,
                rows: Some(self.screen.room()),
            },
        );
        let shown = format!("{cols}x{rows}\n{}", lines.join("\n"));
        self.last_draw = Some(now);
        if progress != self.progress {
            self.write(&progress);
            self.progress = progress;
        }
        if shown == self.shown {
            return;
        }
        self.shown = shown;
        self.screen.draw(&lines);
    }
}

/// The end `e` as the plain output prints it: its headline, lines and report.
pub fn plain(e: &RunEvent) -> Vec<String> {
    let Some(end) = end_of(e) else {
        return Vec::new();
    };
    let mut lines = vec![format!("debaser: {}", end.headline)];
    lines.extend(end.lines.iter().cloned());
    if let Some(report) = end.report.filter(|r| !r.is_empty())
        && !end.lines.iter().any(|line| line.contains(report))
    {
        lines.push(format!("  report: {report}"));
    }
    lines
}

/// What puts the terminal back: `term::restore()`, and for a pinned view of
/// `pinned_rows` rows the cursor moved below its log (the prompt goes there).
pub fn restore_text(pinned_rows: Option<usize>) -> String {
    match pinned_rows.filter(|r| *r != 0) {
        Some(rows) => format!("{}\x1b[{rows};1H\n", term::restore()),
        None => term::restore(),
    }
}

/// What puts the terminal back after a view that couldn't finish, then prints
/// `e` as plain output: a pinned view first moves the cursor below its log.
pub fn fallback(e: &RunEvent, pinned_rows: Option<usize>) -> String {
    let pinned_rows = pinned_rows.filter(|r| *r != 0);
    let gap = if pinned_rows.is_some() { "" } else { "\n" };
    format!("{}{gap}{}\n", restore_text(pinned_rows), plain(e).join("\n"))
}

/// The outcome card of the end `e` (an error, a refusal, a rollback), drawn as
/// `o` says; nothing for any other event.
pub fn end_card(e: &RunEvent, o: &OutcomeOpts) -> Vec<String> {
    match end_of(e) {
        Some(end) => outcome_card(
            &OutcomeEnd {
                ok: end.ok,
                headline: end.headline,
                lines: end.lines,
                report: end.report,
            },
            o,
        ),
        None => Vec::new(),
    }
}

/// `/^stopped\b/`.
fn stopped_headline(headline: &str) -> bool {
    headline.strip_prefix("stopped").is_some_and(|rest| {
        rest.chars()
            .next()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'))
    })
}

/// The desktop notification's text for the end `e` after `ms` of running.
fn notice(s: &LiveState, e: &EndRef, ms: i64) -> String {
    if stopped_headline(e.headline) {
        return format!("debaser {}", e.headline);
    }
    if !e.ok {
        return format!("debaser: {}", e.headline);
    }
    let took = e.active_ms.map_or(ms as f64, |a| a as f64);
    let last = s
        .estimate
        .last
        .as_ref()
        .or(s.base.last.as_ref())
        .map(|r| r.active_ms)
        .filter(|l| *l != 0);
    let compare = match (e.active_ms.filter(|a| *a != 0), last) {
        (Some(active), Some(last)) => format!(
            " ({} {})",
            clock_text((last as f64 - active as f64).abs()),
            if last >= active { "faster" } else { "slower" }
        ),
        _ => String::new(),
    };
    format!("debaser: {} in {}{compare}", e.headline, clock_text(took))
}

/// What the run's thread sends the drawing thread. `at` is the run's clock
/// when it sent the message: under the test clock the drawing thread takes its
/// time from it, since only the run's thread counts the run's events.
pub enum ToView {
    Event {
        e: RunEvent,
        at: u64,
    },
    /// Make room for `question`; `ack` is sent once the frame is suspended.
    Ask {
        question: String,
        ack: Sender<()>,
    },
    Answered {
        answer: Option<String>,
    },
    /// Draw the card for `e`; `done` gets whether it was drawn.
    Finish {
        e: RunEvent,
        at: Option<u64>,
        done: Sender<bool>,
    },
}

/// What both threads share: a lock around terminal writes, and whether the
/// run's thread took the terminal over for good (it is ending the view or the
/// process).
#[derive(Default)]
pub struct Shared {
    lock: Mutex<()>,
    stopped: AtomicBool,
}

impl Shared {
    /// Writes `text` with `write` under the lock, unless the terminal was taken over.
    pub fn write(&self, write: &Writer, text: &str) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        let _held = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        // The run's thread may have taken over while this waited.
        if !self.stopped.load(Ordering::SeqCst) {
            write(text);
        }
    }

    /// Takes the terminal from the drawing thread for good and writes `text`:
    /// waits up to 200 ms for a write in progress, then writes anyway.
    pub fn take_over(&self, write: &Writer, text: &str) {
        self.stopped.store(true, Ordering::SeqCst);
        let until = Instant::now() + Duration::from_millis(200);
        let _held = loop {
            match self.lock.try_lock() {
                Ok(held) => break Some(held),
                Err(std::sync::TryLockError::Poisoned(e)) => break Some(e.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                Err(std::sync::TryLockError::WouldBlock) => break None,
            }
        };
        write(text);
    }

    /// Whether the terminal was taken over.
    #[cfg(test)]
    pub(crate) fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

/// A writer to the terminal on standard output: all of `text`, waiting out
/// a terminal that is full for now (up to 200 tries 5 ms apart). The live
/// view's writes take this path; everything else writes through
/// `cli::output::Output` (FR-021).
pub fn stdout_writer() -> Writer {
    Arc::new(|text| write_all(libc::STDOUT_FILENO, text))
}

fn write_all(fd: i32, text: &str) {
    let bytes = text.as_bytes();
    let mut at = 0;
    let mut tries = 0;
    while at < bytes.len() {
        // SAFETY: the pointer and length describe the unwritten rest of `bytes`.
        let n = unsafe { libc::write(fd, bytes[at..].as_ptr().cast(), bytes.len() - at) };
        if n >= 0 {
            at += n as usize;
            continue;
        }
        match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::EINTR) => {}
            Some(libc::EAGAIN) if tries < 200 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => return,
        }
    }
}

/// The size of the terminal on standard output (rows, columns), when it is one.
pub fn winsize() -> Option<(u16, u16)> {
    // SAFETY: TIOCGWINSZ fills the zeroed winsize it is given.
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0;
    ok.then_some((size.ws_row, size.ws_col))
}

/// The terminal's size on standard output as it is now (rows, columns), read
/// again on every call; 24x80 when it can't be read.
pub fn terminal_size() -> (usize, usize) {
    let (rows, cols) = winsize().unwrap_or((0, 0));
    (
        if rows > 0 { rows as usize } else { 24 },
        if cols > 0 { cols as usize } else { 80 },
    )
}

/// How [`serve`] draws.
pub struct Serve {
    /// Where the view writes; [`Shared`] guards every write.
    pub write: Writer,
    pub shared: Arc<Shared>,
    /// The terminal's size now (rows, columns).
    pub measure: Arc<dyn Fn() -> (usize, usize) + Send + Sync>,
    pub verbose: bool,
    pub color: bool,
    pub command: Option<String>,
    /// The run's test clock at the start, under the hook: the view's time then
    /// comes from the messages.
    pub clock: Option<u64>,
    /// `DEBASER_TEST_FRAMES=events`: one frame per event, no ticks.
    pub frames: bool,
    pub card: Option<CardFn>,
}

/// Serves the run's messages on `rx` until the finish or until the run's side
/// is gone, drawing with the view `make` builds from the options.
pub fn serve(rx: Receiver<ToView>, o: Serve, make: impl FnOnce(ViewOptions) -> View) {
    let size = Arc::new(Mutex::new((o.measure)()));
    let test_now: Option<Arc<Mutex<u64>>> = o.clock.map(|c| Arc::new(Mutex::new(c)));
    let (shared, write) = (o.shared.clone(), o.write.clone());
    let guarded: Writer = Arc::new(move |text: &str| shared.write(&write, text));
    let (rows_of, cols_of) = (size.clone(), size.clone());
    let mut view = make(ViewOptions {
        write: guarded,
        rows: Arc::new(move || rows_of.lock().unwrap_or_else(|e| e.into_inner()).0),
        cols: Arc::new(move || cols_of.lock().unwrap_or_else(|e| e.into_inner()).1),
        verbose: o.verbose,
        color: o.color,
        command: o.command.clone(),
        now: test_now.clone().map(|t| {
            Box::new(move || *t.lock().unwrap_or_else(|e| e.into_inner())) as Box<dyn Fn() -> u64 + Send + Sync>
        }),
        every_event: o.frames,
        card: o.card,
    });
    // Reads the terminal's size; a change lays the frame out again.
    let remeasure = |view: &mut View| {
        let now = (o.measure)();
        let was = std::mem::replace(&mut *size.lock().unwrap_or_else(|e| e.into_inner()), now);
        if now != was {
            view.resized();
        }
    };
    let set_now = |at: u64| {
        if let Some(t) = &test_now {
            *t.lock().unwrap_or_else(|e| e.into_inner()) = at;
        }
    };
    let tick = Duration::from_millis(FRAME_MS);
    let mut next = Instant::now() + tick;
    loop {
        let message = if o.frames {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(next.saturating_duration_since(Instant::now()))
        };
        let m = match message {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => {
                quietly(|| {
                    remeasure(&mut view);
                    view.tick();
                });
                next += tick;
                let now = Instant::now();
                if next <= now {
                    next = now + tick;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match m {
            ToView::Event { e, at } => {
                quietly(|| {
                    set_now(at);
                    remeasure(&mut view);
                    view.event(&e, Some(at));
                });
            }
            ToView::Ask { question, ack } => {
                quietly(|| view.ask(&question));
                // The run's thread waits for this, whatever happened.
                let _ = ack.send(());
            }
            ToView::Answered { answer } => {
                quietly(|| view.answered(answer.as_deref()));
            }
            ToView::Finish { e, at, done } => {
                let ok = quietly(|| {
                    if let Some(at) = at {
                        set_now(at);
                    }
                    remeasure(&mut view);
                    view.finish(&e).is_ok()
                })
                .unwrap_or(false);
                let _ = done.send(ok);
                return;
            }
        }
    }
}

/// Runs `f`; a view that panics stops nothing (where panics unwind: debug
/// builds and tests; release builds abort after the panic hook restored the
/// terminal).
fn quietly<T>(f: impl FnOnce() -> T) -> Option<T> {
    crate::proc::interrupt::contained(f)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::live::events::{BeginCommand, ItemState, Stage, StageState, Upstream};
    use crate::timings::Estimate;
    use std::collections::BTreeMap;
    use std::sync::mpsc;

    /// `text` without escape sequences (`Bun.stripANSI`): CSI, OSC and cursor save/restore.
    pub(crate) fn strip(text: &str) -> String {
        regex_lite::Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b[78]")
            .unwrap()
            .replace_all(text, "")
            .into_owned()
    }

    pub(crate) fn begin() -> RunEvent {
        begin_with(|_| {})
    }

    pub(crate) fn begin_with(f: impl FnOnce(&mut BeginParts)) -> RunEvent {
        let mut p = BeginParts {
            stages: vec![Stage::Fetch, Stage::Merge, Stage::Verify],
            items: BTreeMap::from([
                (Stage::Merge, vec!["left".to_string(), "right".to_string()]),
                (
                    Stage::Verify,
                    ["install", "typecheck", "test", "build"].map(String::from).to_vec(),
                ),
            ]),
            estimate: Estimate::default(),
            elapsed_ms: 0,
        };
        f(&mut p);
        RunEvent::Begin {
            command: BeginCommand::Build,
            rebase_run: false,
            branch: "integration".into(),
            upstream: Upstream {
                name: "upstream/main".into(),
                tip: "170454d".into(),
                new_commits: 7,
            },
            stages: p.stages,
            items: p.items,
            estimate: p.estimate,
            links: BTreeMap::new(),
            tones: BTreeMap::new(),
            harness: None,
            harness_median_ms: None,
            elapsed_ms: p.elapsed_ms,
        }
    }

    pub(crate) struct BeginParts {
        pub stages: Vec<Stage>,
        pub items: BTreeMap<Stage, Vec<String>>,
        pub estimate: Estimate,
        pub elapsed_ms: u64,
    }

    pub(crate) struct EndParts {
        pub ok: bool,
        pub code: i32,
        pub headline: String,
        pub lines: Vec<String>,
        pub report: Option<String>,
        pub active_ms: Option<u64>,
        pub artifact: Option<String>,
    }

    pub(crate) fn end_with(f: impl FnOnce(&mut EndParts)) -> RunEvent {
        let mut p = EndParts {
            ok: true,
            code: 0,
            headline: "built dist/app on upstream 170454d with 2 patches".into(),
            lines: vec!["  report: /tmp/reports/1/report.md".into()],
            report: Some("/tmp/reports/1/report.md".into()),
            active_ms: None,
            artifact: None,
        };
        f(&mut p);
        RunEvent::End {
            ok: p.ok,
            code: p.code,
            headline: p.headline,
            lines: p.lines,
            report: p.report,
            active_ms: p.active_ms,
            ending: None,
            handoffs: None,
            artifact: p.artifact,
            stop: None,
        }
    }

    pub(crate) fn end() -> RunEvent {
        end_with(|_| {})
    }

    pub(crate) fn stage(stage: Stage, state: StageState) -> RunEvent {
        RunEvent::Stage {
            stage,
            state,
            summary: None,
            upstream: None,
            ms: None,
            links: None,
            tones: None,
        }
    }

    pub(crate) fn item(stage: Stage, id: &str, state: ItemState, outcome: Option<&str>) -> RunEvent {
        RunEvent::Item {
            stage,
            id: id.into(),
            state,
            outcome: outcome.map(String::from),
            detail: None,
            ms: None,
        }
    }

    pub(crate) fn log(text: &str) -> RunEvent {
        RunEvent::Log { text: text.into() }
    }

    /// A view at a fake clock, writing into a list of writes.
    struct Fake {
        v: View,
        out: Arc<Mutex<Vec<String>>>,
        clock: Arc<Mutex<u64>>,
    }

    impl Fake {
        fn new(verbose: bool, rows: usize) -> Fake {
            let out = Arc::new(Mutex::new(Vec::new()));
            let clock = Arc::new(Mutex::new(1_000_000u64));
            let (o, c) = (out.clone(), clock.clone());
            let v = View::new(ViewOptions {
                write: Arc::new(move |s| o.lock().unwrap().push(s.to_string())),
                rows: Arc::new(move || rows),
                cols: Arc::new(|| 100),
                verbose,
                color: true,
                command: None,
                now: Some(Box::new(move || *c.lock().unwrap())),
                every_event: false,
                card: None,
            });
            Fake { v, out, clock }
        }
        fn all(&self) -> String {
            self.out.lock().unwrap().concat()
        }
        fn advance(&self, ms: u64) {
            *self.clock.lock().unwrap() += ms;
        }
        fn frames(&self) -> usize {
            self.out
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.starts_with(term::sync(true)))
                .count()
        }
    }

    fn estimate(total: f64) -> Estimate {
        Estimate {
            total_ms: Some(total),
            left_ms: Some(total),
            ahead_ms: None,
            last: None,
        }
    }

    #[test]
    fn a_view_on_24_rows_draws_a_frame_that_fits_footer_and_running_item_included() {
        let ids: Vec<String> = (1..=12).map(|i| format!("patch-{i}")).collect();
        for verbose in [false, true] {
            let mut f = Fake::new(verbose, 24);
            f.v.event(
                &begin_with(|p| {
                    p.items.insert(Stage::Merge, ids.clone());
                }),
                None,
            );
            f.v.event(&stage(Stage::Merge, StageState::Start), None);
            for id in &ids[..8] {
                f.v.event(&item(Stage::Merge, id, ItemState::Start, None), None);
                f.v.event(&item(Stage::Merge, id, ItemState::Done, Some("merged")), None);
            }
            f.v.event(&item(Stage::Merge, "patch-9", ItemState::Start, None), None);
            f.advance(100);
            f.v.tick();
            let raw = f.out.lock().unwrap().last().unwrap().clone();
            let drawn = strip(&raw);
            assert!(drawn.contains("✦ harness"), "{drawn}");
            assert!(drawn.contains("↻ retries"), "{drawn}");
            assert!(drawn.contains("patch-9 "), "{drawn}");
            // Inline every line ends in a newline; pinned every line is placed on its row.
            let lines = if verbose {
                regex_lite::Regex::new(r"\x1b\[\d+;1H\x1b\[2K")
                    .unwrap()
                    .split(&raw)
                    .count()
                    - 1
            } else {
                raw.split('\n').count() - 1
            };
            assert!(lines > 10, "{lines}");
            assert!(lines <= if verbose { 19 } else { 23 }, "{lines}");
        }
    }

    #[test]
    fn tab_progress_follows_the_estimate_or_the_stages_done_without_one() {
        let mut timed = Fake::new(false, 30);
        timed.v.event(
            &begin_with(|p| {
                p.estimate = estimate(100_000.0);
            }),
            None,
        );
        timed.advance(25_000);
        timed.v.tick();
        assert!(timed.all().contains(&term::tab_progress(TabState::On, Some(25.0))));

        let mut counted = Fake::new(false, 30);
        counted.v.event(&begin(), None);
        counted.v.event(&stage(Stage::Fetch, StageState::Start), None);
        counted.v.event(&stage(Stage::Fetch, StageState::Done), None);
        counted.advance(1000);
        counted.v.tick();
        assert!(counted.all().contains(&term::tab_progress(TabState::On, Some(33.0))));
    }

    #[test]
    fn a_stop_sets_the_tab_s_error_state_and_the_end_clears_it() {
        let mut f = Fake::new(false, 30);
        f.v.event(&begin(), None);
        f.v.event(&item(Stage::Merge, "right", ItemState::Failed, Some("stopped")), None);
        f.v.finish(&end_with(|e| {
            e.ok = false;
            e.code = 2;
            e.headline = "stopped: merge conflict in right".into();
            e.lines = vec![];
        }))
        .unwrap();
        let text = f.all();
        let error = text.find("\x1b]9;4;2;").expect("error state");
        assert!(text.rfind(&term::tab_progress(TabState::Off, None)).unwrap() > error);
    }

    #[test]
    fn the_end_notifies_only_after_more_than_a_minute_of_this_invocation() {
        let mut quick = Fake::new(false, 30);
        quick.v.event(&begin_with(|p| p.elapsed_ms = 300_000), None);
        quick.v.finish(&end_with(|e| e.active_ms = Some(360_000))).unwrap();
        assert!(!quick.all().contains("\x1b]9;debaser"));

        let mut slow = Fake::new(false, 30);
        slow.v.event(&begin_with(|p| p.elapsed_ms = 300_000), None);
        slow.v.finish(&end_with(|e| e.active_ms = Some(361_000))).unwrap();
        assert!(slow.all().contains(&term::notify(
            "debaser: built dist/app on upstream 170454d with 2 patches in 6:01"
        )));

        let mut stopped = Fake::new(false, 30);
        stopped.v.event(&begin(), None);
        stopped.advance(90_000);
        stopped
            .v
            .finish(&end_with(|e| {
                e.ok = false;
                e.code = 2;
                e.headline = "stopped: merge conflict in right".into();
                e.lines = vec![];
            }))
            .unwrap();
        assert!(
            stopped
                .all()
                .contains(&term::notify("debaser stopped: merge conflict in right"))
        );
    }

    #[test]
    fn redraws_at_most_every_100_ms() {
        let mut f = Fake::new(false, 30);
        f.v.event(&begin(), None);
        let first = f.frames();
        f.v.event(&stage(Stage::Fetch, StageState::Start), None);
        f.v.event(&log("debaser: fetching\n"), None);
        assert_eq!(f.frames(), first);
        f.advance(100);
        f.v.tick();
        assert_eq!(f.frames(), first + 1);
        f.advance(100);
        f.v.event(&stage(Stage::Fetch, StageState::Done), None);
        assert_eq!(f.frames(), first + 2);
    }

    #[test]
    fn an_end_without_a_begin_shows_the_outcome_as_a_card() {
        let mut f = Fake::new(false, 30);
        f.v.finish(&end_with(|e| {
            e.ok = false;
            e.code = 1;
            e.headline = "a run is stopped or in progress".into();
            e.lines = vec![];
            e.report = None;
        }))
        .unwrap();
        assert!(strip(&f.all()).contains("✗ a run is stopped or in progress\n"));
    }

    #[test]
    fn an_end_without_a_begin_names_its_report_once() {
        let mut f = Fake::new(false, 30);
        f.v.finish(&end_with(|e| {
            e.ok = false;
            e.code = 2;
            e.headline = "stopped".into();
        }))
        .unwrap();
        let text = strip(&f.all());
        assert_eq!(text.split("/tmp/reports/1/report.md").count(), 2, "{text}");
        assert!(text.contains("   report  /tmp/reports/1/report.md\n"), "{text}");
    }

    #[test]
    fn a_build_that_installed_its_artifact_ends_its_card_with_where_the_artifact_is() {
        let show = |f: &dyn Fn(&mut EndParts)| {
            let out = Arc::new(Mutex::new(String::new()));
            let o = out.clone();
            let mut view = View::new(ViewOptions {
                write: Arc::new(move |s| o.lock().unwrap().push_str(s)),
                rows: Arc::new(|| 40),
                cols: Arc::new(|| 120),
                verbose: false,
                color: true,
                command: None,
                now: None,
                every_event: false,
                card: None,
            });
            // A branch that couldn't be rebased: the run ends "with problems", and its artifact is still installed.
            view.event(
                &begin_with(|p| {
                    p.stages = vec![Stage::Fetch, Stage::Rebase, Stage::Merge, Stage::Verify];
                    p.items = BTreeMap::from([
                        (Stage::Rebase, vec!["b".to_string()]),
                        (Stage::Merge, vec!["left".to_string()]),
                    ]);
                }),
                Some(0),
            );
            view.event(
                &RunEvent::Item {
                    stage: Stage::Rebase,
                    id: "b".into(),
                    state: ItemState::Skipped,
                    outcome: Some("not-rebased".into()),
                    detail: Some("x".into()),
                    ms: None,
                },
                Some(1),
            );
            view.finish(&end_with(|e| f(e))).unwrap();
            let text = out.lock().unwrap().clone();
            regex_lite::Regex::new(r"\x1b\]8;;[^\x1b]*\x1b\\|\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07\x1b]*\x07|\x1b[78]")
                .unwrap()
                .replace_all(&text, "")
                .into_owned()
        };
        let last = |s: &str| s.trim_end().rsplit('\n').next().unwrap().to_string();
        let built = show(&|e| e.artifact = Some("/repo/dist/app".into()));
        assert!(built.contains("◐ built"), "{built}");
        assert_eq!(last(&built), "✓ build done · artifact /repo/dist/app");
        // No animation: the card is written once, in one finish.
        assert_eq!(built.split("◐ built").count(), 2);
        // A refused push still built it: the done line is amber.
        let refused = show(&|e| {
            e.artifact = Some("/repo/dist/app".into());
            e.ok = false;
            e.code = 1;
        });
        assert_eq!(last(&refused), "◐ build done · artifact /repo/dist/app");
        // Without an artifact (a rebase run), no done line.
        assert!(!show(&|_| {}).contains("build done"));
    }

    fn steps() -> Vec<RunEvent> {
        vec![
            begin(),
            stage(Stage::Fetch, StageState::Start),
            stage(Stage::Fetch, StageState::Done),
            stage(Stage::Merge, StageState::Start),
            item(Stage::Merge, "left", ItemState::Start, None),
        ]
    }

    /// A drawing thread serving `rx`, writing into a list; the view's options
    /// come back through the returned slot once it started.
    fn serve_into(
        clock: Option<u64>,
        frames: bool,
        card: Option<CardFn>,
    ) -> (Sender<ToView>, Arc<Mutex<Vec<String>>>, std::thread::JoinHandle<()>) {
        let (tx, rx) = mpsc::channel();
        let out = Arc::new(Mutex::new(Vec::new()));
        let o = out.clone();
        let handle = std::thread::spawn(move || {
            serve(
                rx,
                Serve {
                    write: Arc::new(move |s| o.lock().unwrap().push(s.to_string())),
                    shared: Arc::new(Shared::default()),
                    measure: Arc::new(|| (30, 100)),
                    verbose: false,
                    color: true,
                    command: None,
                    clock,
                    frames,
                    card,
                },
                View::new,
            )
        });
        (tx, out, handle)
    }

    fn finish(tx: &Sender<ToView>, e: RunEvent, at: Option<u64>) -> bool {
        let (done, got) = mpsc::channel();
        tx.send(ToView::Finish { e, at, done }).unwrap();
        got.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    #[test]
    fn the_worker_reports_a_card_that_failed_and_one_that_didn_t() {
        for (card, ok) in [
            (
                Some(Box::new(|_: &LiveState, _: usize, _: bool| Err("card failed".to_string())) as CardFn),
                false,
            ),
            (None, true),
        ] {
            let (tx, _, handle) = serve_into(None, false, card);
            tx.send(ToView::Event { e: begin(), at: 0 }).unwrap();
            assert_eq!(finish(&tx, end(), None), ok);
            handle.join().unwrap();
        }
    }

    #[test]
    fn a_worker_under_the_test_hooks_draws_once_per_event_at_the_main_thread_s_time() {
        let (tx, rx) = mpsc::channel();
        let out = Arc::new(Mutex::new(Vec::new()));
        let o = out.clone();
        // The view's clock, as the thread gave it.
        type Now = Arc<dyn Fn() -> u64 + Send + Sync>;
        let (give, clock_of) = mpsc::channel::<Now>();
        let handle = std::thread::spawn(move || {
            serve(
                rx,
                Serve {
                    write: Arc::new(move |s| o.lock().unwrap().push(s.to_string())),
                    shared: Arc::new(Shared::default()),
                    measure: Arc::new(|| (30, 100)),
                    verbose: false,
                    color: true,
                    command: None,
                    clock: Some(5000),
                    frames: true,
                    card: None,
                },
                |mut options| {
                    let now: Now = Arc::from(options.now.take().expect("a test clock"));
                    give.send(now.clone()).unwrap();
                    options.now = Some(Box::new(move || now()));
                    View::new(options)
                },
            )
        });
        let now = clock_of.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(now(), 5000);
        let frames = |out: &Arc<Mutex<Vec<String>>>| {
            out.lock()
                .unwrap()
                .iter()
                .filter(|s| s.starts_with(term::sync(true)))
                .count()
        };
        let events = steps();
        for (i, e) in events.iter().enumerate() {
            tx.send(ToView::Event {
                e: e.clone(),
                at: 6000 + 1000 * i as u64,
            })
            .unwrap();
        }
        // An ask is answered after the events before it were drawn.
        let (ack, acked) = mpsc::channel();
        tx.send(ToView::Ask {
            question: "q? ".into(),
            ack,
        })
        .unwrap();
        acked.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(frames(&out), events.len());
        assert_eq!(now(), 6000 + 1000 * (events.len() as u64 - 1));
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(frames(&out), events.len());
        tx.send(ToView::Answered { answer: None }).unwrap();
        assert!(finish(&tx, end(), Some(20_000)));
        assert_eq!(now(), 20_000);
        handle.join().unwrap();
    }

    #[test]
    fn without_the_frames_hook_the_thread_ticks_spinners_and_clocks() {
        let (tx, out, handle) = serve_into(None, false, None);
        tx.send(ToView::Event {
            e: begin(),
            at: clock::now_ms(),
        })
        .unwrap();
        tx.send(ToView::Event {
            e: stage(Stage::Fetch, StageState::Start),
            at: clock::now_ms(),
        })
        .unwrap();
        std::thread::sleep(Duration::from_millis(450));
        let frames = out
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.starts_with(term::sync(true)))
            .count();
        assert!(frames >= 3, "{frames}");
        assert!(finish(&tx, end(), None));
        handle.join().unwrap();
    }

    #[test]
    fn the_plain_outcome_names_the_report_once_and_the_fallback_restores_first() {
        let e = end_with(|e| e.lines = vec!["  push: git push origin mine".into()]);
        assert_eq!(
            plain(&e),
            vec![
                "debaser: built dist/app on upstream 170454d with 2 patches",
                "  push: git push origin mine",
                "  report: /tmp/reports/1/report.md",
            ]
        );
        assert_eq!(
            fallback(&end(), None),
            format!(
                "{}\ndebaser: built dist/app on upstream 170454d with 2 patches\n  report: /tmp/reports/1/report.md\n",
                term::restore()
            )
        );
        assert!(fallback(&end(), Some(24)).starts_with(&format!("{}\x1b[24;1H\n", term::restore())));
    }

    #[test]
    fn a_taken_over_terminal_gets_no_more_frames() {
        let shared = Shared::default();
        let out = Arc::new(Mutex::new(String::new()));
        let o = out.clone();
        let write: Writer = Arc::new(move |s| o.lock().unwrap().push_str(s));
        shared.write(&write, "a");
        shared.take_over(&write, "b");
        shared.write(&write, "c");
        assert!(shared.stopped());
        assert_eq!(*out.lock().unwrap(), "ab");
    }

    /// A terminal that went away (the reading end closed) ends the write at
    /// once: the view stops drawing, the run goes on. Rust ignores SIGPIPE.
    #[test]
    fn a_write_to_a_closed_terminal_returns_at_once() {
        let mut fds = [0; 2];
        // SAFETY: `pipe` fills the two descriptors it is given.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        // SAFETY: closes the reading end this test owns.
        unsafe { libc::close(fds[0]) };
        let started = Instant::now();
        write_all(fds[1], &"x".repeat(1 << 20));
        assert!(started.elapsed() < Duration::from_secs(1));
        // SAFETY: closes the writing end this test owns.
        unsafe { libc::close(fds[1]) };
    }

    #[test]
    fn only_a_stopped_headline_is_named_as_a_stop() {
        assert!(stopped_headline("stopped: merge conflict"));
        assert!(stopped_headline("stopped"));
        assert!(!stopped_headline("stoppedx"));
        assert!(!stopped_headline("not stopped"));
    }
}
