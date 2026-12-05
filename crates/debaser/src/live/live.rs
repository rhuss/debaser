//! The live view as the run's main thread sees it (port of `src/live/live.ts`):
//! a sink for the run's events, its questions, and its end. On a terminal the
//! view draws on a thread of its own (`view.rs`), so it keeps drawing while git
//! calls block this thread; unit tests can also draw in the calling thread
//! (`Live::inline`). Nothing here stops the run, and the terminal is put back
//! however the process ends: the interrupt registry's restore (R7) takes the
//! terminal over and writes `term::restore()` after the cleanups ran, and the
//! panic hook does the same.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::core::clock;
use crate::live::events::{BeginCommand, RunEvent, Sink};
use crate::live::view::{
    CardFn, Serve, Shared, ToView, View, Writer, fallback, pinned, restore_text, serve, stdout_writer, terminal_size,
};
#[cfg(test)]
use crate::live::view::{FRAME_MS, ViewOptions};
use crate::proc::interrupt::{RestoreGuard, set_restore};

/// How long the run waits for the drawing thread: to make room for a question.
const ASK_WAIT: Duration = Duration::from_millis(2000);
/// And to write the card.
const FINISH_WAIT: Duration = Duration::from_millis(3000);

/// What a live view shows; the terminal's size is read by the view itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveOptions {
    pub command: BeginCommand,
    pub verbose: bool,
    pub color: bool,
}

/// The terminal's size (rows, columns) as it is now.
pub type MeasureBoth = Arc<dyn Fn() -> (usize, usize) + Send + Sync>;

/// Where a view on a drawing thread writes and how it measures the terminal
/// ([`Live::start`] uses standard output; tests use buffers).
pub struct LiveIo {
    pub write: Writer,
    pub measure: MeasureBoth,
    /// Test hook: draws the card in place of `render::card`.
    pub card: Option<CardFn>,
    /// The run's test clock at the start (`DEBASER_TEST_CLOCK`).
    pub clock: Option<u64>,
    /// `DEBASER_TEST_FRAMES=events`.
    pub frames: bool,
    /// Registers the terminal restore with the interrupt registry while the view lives.
    pub hooks: bool,
}

/// Where a view drawn in the calling thread writes, at a fixed size (tests).
#[cfg(test)]
pub struct InlineIo {
    pub write: Writer,
    pub rows: usize,
    pub cols: usize,
    pub card: Option<CardFn>,
    /// `DEBASER_TEST_FRAMES=events`: no ticks, a frame per event.
    pub frames: bool,
}

/// A running live view. A clone talks to the same view.
#[derive(Clone)]
pub struct Live {
    inner: Arc<Inner>,
}

struct Inner {
    /// The end the run sent, if it sent one.
    last: Mutex<Option<RunEvent>>,
    backend: Backend,
}

enum Backend {
    #[cfg(test)]
    Inline(Inline),
    Thread(Threaded),
}

/// A view drawn in the calling thread (unit tests).
#[cfg(test)]
struct Inline {
    view: Arc<Mutex<View>>,
    write: Writer,
    rows: usize,
    /// Dropping it stops the ticks.
    ticker: Mutex<Option<Sender<()>>>,
}

/// A view drawn by a thread on the terminal.
struct Threaded {
    /// `None` once the view ended; a send fails once the drawing thread is gone.
    tx: Mutex<Option<Sender<ToView>>>,
    shared: Arc<Shared>,
    write: Writer,
    measure: MeasureBoth,
    /// The view ended: a later finish or abandon does nothing.
    over: AtomicBool,
    /// The view's last write (its card, the fallback or the restore) is out:
    /// the restore hook has nothing left to put back. Until then it stays armed.
    closed: Arc<AtomicBool>,
    /// The drawing thread decides the same at its start, from the same terminal.
    pinned: bool,
    restore: Mutex<Option<RestoreGuard>>,
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes the terminal over for good and puts it back (below the log of a
/// pinned view), unless the view's last write is out already. The flag is set
/// once the restore is written: a hook that fires meanwhile writes it again
/// rather than not at all.
fn put_back(closed: &AtomicBool, shared: &Shared, write: &Writer, measure: &MeasureBoth, pinned: bool) {
    if !closed.load(Ordering::SeqCst) {
        shared.take_over(write, &restore_text(pinned.then(|| measure().0)));
        closed.store(true, Ordering::SeqCst);
    }
}

impl Live {
    /// A view drawn by a thread on standard output.
    pub fn start(o: LiveOptions) -> Live {
        Live::start_with(
            o,
            LiveIo {
                write: stdout_writer(),
                measure: Arc::new(terminal_size),
                card: None,
                clock: clock::test_clock().map(|t| t.max(0.0) as u64),
                frames: clock::event_frames(),
                hooks: true,
            },
        )
    }

    /// A view drawn by a thread into `io`.
    pub fn start_with(o: LiveOptions, io: LiveIo) -> Live {
        let (rows, _) = (io.measure)();
        let pinned = pinned(o.verbose, rows);
        let shared = Arc::new(Shared::default());
        let (tx, rx) = mpsc::channel();
        let serving = Serve {
            write: io.write.clone(),
            shared: shared.clone(),
            measure: io.measure.clone(),
            verbose: o.verbose,
            color: o.color,
            command: Some(o.command.as_str().to_string()),
            clock: io.clock,
            frames: io.frames,
            card: io.card,
        };
        // Without its thread the view is gone: the channel's receiver is
        // dropped, every send fails, and the finish prints the plain fallback.
        let _ = std::thread::Builder::new()
            .name("live-view".into())
            .spawn(move || serve(rx, serving, View::new));
        let closed = Arc::new(AtomicBool::new(false));
        let restore = io.hooks.then(|| {
            let (closed, shared, write, measure) =
                (closed.clone(), shared.clone(), io.write.clone(), io.measure.clone());
            set_restore(Box::new(move || put_back(&closed, &shared, &write, &measure, pinned)))
        });
        Live::of(Backend::Thread(Threaded {
            tx: Mutex::new(Some(tx)),
            shared,
            write: io.write,
            measure: io.measure,
            over: AtomicBool::new(false),
            closed,
            pinned,
            restore: Mutex::new(restore),
        }))
    }

    /// A view drawn in the calling thread into `io` (unit tests).
    #[cfg(test)]
    pub fn inline(o: LiveOptions, io: InlineIo) -> Live {
        let (rows, cols) = (io.rows, io.cols);
        let view = Arc::new(Mutex::new(View::new(ViewOptions {
            write: io.write.clone(),
            rows: Arc::new(move || rows),
            cols: Arc::new(move || cols),
            verbose: o.verbose,
            color: o.color,
            command: Some(o.command.as_str().to_string()),
            now: None,
            every_event: io.frames,
            card: io.card,
        })));
        // The frames test hook draws on events alone.
        let ticker = (!io.frames).then(|| {
            let (stop, stopped) = mpsc::channel::<()>();
            let ticked = view.clone();
            std::thread::spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(Duration::from_millis(FRAME_MS)) {
                    locked(&ticked).tick();
                }
            });
            stop
        });
        Live::of(Backend::Inline(Inline {
            view,
            write: io.write,
            rows,
            ticker: Mutex::new(ticker),
        }))
    }

    fn of(backend: Backend) -> Live {
        Live {
            inner: Arc::new(Inner {
                last: Mutex::new(None),
                backend,
            }),
        }
    }

    /// A sink for the run's events; it never stops the run.
    pub fn sink(&self) -> Sink {
        let live = self.clone();
        Box::new(move |e| live.send(e))
    }

    /// Takes one of the run's events.
    pub fn send(&self, e: RunEvent) {
        if matches!(e, RunEvent::End { .. }) {
            *locked(&self.inner.last) = Some(e.clone());
        }
        match &self.inner.backend {
            #[cfg(test)]
            Backend::Inline(b) => locked(&b.view).event(&e, None),
            Backend::Thread(b) => {
                b.post(ToView::Event { e, at: clock::now_ms() });
            }
        }
    }

    /// The end the run sent, if it sent one.
    pub fn received(&self) -> Option<RunEvent> {
        locked(&self.inner.last).clone()
    }

    /// Makes room for `question` below the view, runs `ask` (which returns its
    /// result and the answer as typed, kept for a verbose view's log), then
    /// draws again.
    pub fn ask_with<T>(&self, question: &str, ask: impl FnOnce() -> (T, Option<String>)) -> T {
        match &self.inner.backend {
            #[cfg(test)]
            Backend::Inline(b) => {
                locked(&b.view).ask(question);
                let (result, typed) = ask();
                locked(&b.view).answered(typed.as_deref());
                result
            }
            Backend::Thread(b) => {
                let (ack, acked) = mpsc::channel();
                // The question must come below the frame and with the cursor shown.
                if b.post(ToView::Ask {
                    question: question.to_string(),
                    ack,
                }) {
                    let _ = acked.recv_timeout(ASK_WAIT);
                }
                let (result, typed) = ask();
                b.post(ToView::Answered { answer: typed });
                result
            }
        }
    }

    /// Puts the terminal back without a card (the process ends some other way:
    /// 0.1.2's exit hook) and stops the view.
    pub fn abandon(self) {
        match &self.inner.backend {
            #[cfg(test)]
            Backend::Inline(b) => drop(locked(&b.ticker).take()),
            Backend::Thread(b) => b.abandon(),
        }
    }

    /// Replaces the view with the card for `end` and puts the terminal back;
    /// false when the card couldn't be drawn, and the terminal was put back and
    /// the outcome printed as plain output instead.
    pub fn finish(self, end: RunEvent) -> bool {
        match &self.inner.backend {
            #[cfg(test)]
            Backend::Inline(b) => {
                drop(locked(&b.ticker).take());
                let mut view = locked(&b.view);
                match view.finish(&end) {
                    Ok(()) => true,
                    Err(_) => {
                        (b.write)(&fallback(&end, view.pinned().then_some(b.rows)));
                        false
                    }
                }
            }
            Backend::Thread(b) => b.finish(end),
        }
    }
}

impl Threaded {
    /// Puts the terminal back as the restore hook does, and stops the drawing thread.
    fn abandon(&self) {
        self.over.store(true, Ordering::SeqCst);
        put_back(&self.closed, &self.shared, &self.write, &self.measure, self.pinned);
        drop(locked(&self.restore).take());
        drop(locked(&self.tx).take());
    }

    /// Sends `m` to the drawing thread; false when it is gone or the view ended.
    fn post(&self, m: ToView) -> bool {
        locked(&self.tx).as_ref().is_some_and(|tx| tx.send(m).is_ok())
    }

    fn finish(&self, end: RunEvent) -> bool {
        if self.over.swap(true, Ordering::SeqCst) {
            return false;
        }
        let (done, got) = mpsc::channel();
        let finished = self.post(ToView::Finish {
            e: end.clone(),
            at: Some(clock::now_ms()),
            done,
        }) && got.recv_timeout(FINISH_WAIT).unwrap_or(false);
        // The view is gone or failed: put the terminal back and print the outcome as plain output would.
        if !finished {
            let rows = self.pinned.then(|| (self.measure)().0);
            self.shared.take_over(&self.write, &fallback(&end, rows));
        }
        // Only now is the terminal back: until here a signal's restore writes it.
        self.closed.store(true, Ordering::SeqCst);
        drop(locked(&self.restore).take());
        drop(locked(&self.tx).take());
        finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::events::{Stage, StageState};
    use crate::live::state::LiveState;
    use crate::live::term;
    use crate::live::view::tests::{begin, end, end_with, log, stage, strip};
    use crate::proc::interrupt::restore_set;

    fn options(verbose: bool, color: bool) -> LiveOptions {
        LiveOptions {
            command: BeginCommand::Build,
            verbose,
            color,
        }
    }

    type Out = Arc<Mutex<Vec<String>>>;

    fn capture() -> (Writer, Out) {
        let out: Out = Arc::new(Mutex::new(Vec::new()));
        let o = out.clone();
        (Arc::new(move |s: &str| o.lock().unwrap().push(s.to_string())), out)
    }

    fn inline(verbose: bool, color: bool, rows: usize, card: Option<CardFn>, frames: bool) -> (Live, Out) {
        let (write, out) = capture();
        (
            Live::inline(
                options(verbose, color),
                InlineIo {
                    write,
                    rows,
                    cols: 100,
                    card,
                    frames,
                },
            ),
            out,
        )
    }

    fn text(out: &Out) -> String {
        out.lock().unwrap().concat()
    }

    fn failing() -> Option<CardFn> {
        Some(Box::new(|_: &LiveState, _: usize, _: bool| {
            Err("card failed".to_string())
        }))
    }

    #[test]
    fn inline_live_renders_frames_and_ends_with_the_card() {
        let (live, out) = inline(false, true, 30, None, false);
        live.send(begin());
        live.send(stage(Stage::Fetch, StageState::Start));
        assert!(live.finish(end()));
        let out = text(&out);
        let hidden = out.find("\x1b[?25l").expect("cursor hidden");
        let headline = out.find("built dist/app").unwrap();
        assert!(strip(&out).contains("debaser build"));
        assert!(strip(&out).contains("✓ built dist/app on upstream 170454d with 2 patches"));
        assert!(strip(&out).contains("  report: /tmp/reports/1/report.md"));
        assert!(hidden < headline);
        assert!(out.rfind("\x1b[?25h").unwrap() > headline);
        assert!(out.ends_with(&term::restore()));
    }

    #[test]
    fn a_sink_never_throws_even_after_the_end() {
        let live = Live::inline(
            options(false, true),
            InlineIo {
                write: Arc::new(|_| {}),
                rows: 30,
                cols: 100,
                card: None,
                frames: false,
            },
        );
        let sink = live.sink();
        crate::live::events::send(Some(&sink), begin());
        assert!(live.clone().finish(end()));
        crate::live::events::send(Some(&sink), log("late\n"));
    }

    #[test]
    fn the_run_s_own_end_is_kept_for_the_card() {
        let (live, _) = inline(false, false, 30, None, false);
        assert_eq!(live.received(), None);
        live.send(begin());
        live.send(end_with(|e| e.active_ms = Some(5000)));
        let got = live.received().expect("the end");
        assert!(matches!(
            got,
            RunEvent::End {
                active_ms: Some(5000),
                ..
            }
        ));
        live.finish(got);
    }

    #[test]
    fn a_question_suspends_the_view_before_it_is_asked_and_resumes_after() {
        let (live, out) = inline(false, true, 30, None, false);
        live.send(begin());
        let question = "Force-push 1 rebased branch to origin (mine)? [y/N] ";
        let o = out.clone();
        let answer = live.ask_with(question, || {
            o.lock().unwrap().push(question.to_string());
            ("n", Some("n".to_string()))
        });
        assert_eq!(answer, "n");
        let all = text(&out);
        // The last: the notification before it names the question too.
        let asked = all.rfind("Force-push").unwrap();
        assert!(all[..asked].contains("\x1b[?25h"));
        assert!(all[..asked].contains(&term::notify(
            "debaser: Force-push 1 rebased branch to origin (mine)? [y/N] (waiting)"
        )));
        live.send(stage(Stage::Fetch, StageState::Start));
        live.finish(end());
        let all = text(&out);
        assert!(all[asked..].contains("\x1b[?25l"));
    }

    #[test]
    fn verbose_keeps_the_question_and_the_answer_for_the_log_it_replays() {
        let (live, out) = inline(true, false, 30, None, false);
        live.send(begin());
        live.send(log("debaser: fetching upstream main\n"));
        live.ask_with("Push? [y/N] ", || ((), Some("y".to_string())));
        live.finish(end());
        let all = text(&out);
        let replay = &all[all.rfind("\x1b[H").unwrap()..];
        assert!(
            replay.contains("debaser: fetching upstream main\nPush? [y/N] \ny\n"),
            "{replay:?}"
        );
    }

    #[test]
    fn verbose_falls_back_to_the_inline_layout_on_a_short_terminal() {
        let (live, out) = inline(true, false, 11, None, false);
        live.send(begin());
        live.finish(end());
        let all = text(&out);
        assert!(!all.contains("\x1b[r\x1b[H"));
        assert!(!regex_lite::Regex::new(r"\x1b\[\d+;\d+r").unwrap().is_match(&all));
    }

    #[test]
    fn a_card_that_fails_is_replaced_by_the_restore_and_the_plain_outcome() {
        let (live, out) = inline(false, true, 30, failing(), false);
        live.send(begin());
        let e = end_with(|e| {
            e.lines = vec![
                "  push: git push origin mine".into(),
                "  report: /tmp/reports/1/report.md".into(),
            ]
        });
        assert!(!live.finish(e.clone()));
        let all = text(&out);
        assert!(all.ends_with(&format!(
            "{}\ndebaser: built dist/app on upstream 170454d with 2 patches\n  push: git push origin mine\n  report: /tmp/reports/1/report.md\n",
            term::restore()
        )));
        assert!(all.ends_with(&fallback(&e, None)));
    }

    fn threaded(card: Option<CardFn>, hooks: bool) -> (Live, Out) {
        let (write, out) = capture();
        (
            Live::start_with(
                options(false, true),
                LiveIo {
                    write,
                    measure: Arc::new(|| (30, 100)),
                    card,
                    clock: None,
                    frames: false,
                    hooks,
                },
            ),
            out,
        )
    }

    #[test]
    fn a_worker_whose_card_failed_leaves_the_plain_outcome_after_the_restore() {
        let (live, out) = threaded(failing(), false);
        live.send(begin());
        let e = end();
        assert!(!live.finish(e.clone()));
        assert!(text(&out).ends_with(&fallback(&e, None)));
    }

    #[test]
    fn a_threaded_view_draws_its_frames_and_ends_with_the_card() {
        let (live, out) = threaded(None, false);
        live.send(begin());
        live.send(stage(Stage::Fetch, StageState::Start));
        std::thread::sleep(Duration::from_millis(250));
        let asked = live.ask_with("Push? [y/N] ", || ("n", None::<String>));
        assert_eq!(asked, "n");
        assert!(live.finish(end()));
        let all = text(&out);
        assert!(strip(&all).contains("debaser build"));
        assert!(strip(&all).contains("✓ built dist/app on upstream 170454d with 2 patches"));
        assert!(all.contains(&term::notify("debaser: Push? [y/N] (waiting)")));
        assert!(all.ends_with(&term::restore()));
    }

    /// The one test that sets the process-wide restore slot (`hooks: true`):
    /// tests run in parallel, so every check of the slot lives here.
    #[test]
    fn signal_listeners_exist_only_while_a_terminal_view_is_live() {
        assert!(!restore_set());
        let (inline, _) = inline(false, true, 30, None, false);
        assert!(!restore_set());
        inline.finish(end());
        let (live, out) = threaded(None, true);
        assert!(restore_set());
        live.send(begin());
        assert!(live.finish(end()));
        assert!(!restore_set());
        assert!(text(&out).ends_with(&term::restore()));
        // A card that fails clears the restore too, after the fallback.
        let (failed, out) = threaded(failing(), true);
        assert!(restore_set());
        failed.send(begin());
        assert!(!failed.finish(end()));
        assert!(!restore_set());
        assert!(text(&out).ends_with(&fallback(&end(), None)));
        // Abandoning writes exactly the restore, below the log of a pinned view.
        for (verbose, tail) in [
            (false, term::restore()),
            (true, format!("{}\x1b[30;1H\n", term::restore())),
        ] {
            let (write, out) = capture();
            let live = Live::start_with(
                options(verbose, true),
                LiveIo {
                    write,
                    measure: Arc::new(|| (30, 100)),
                    card: None,
                    clock: None,
                    frames: true,
                    hooks: true,
                },
            );
            assert!(restore_set());
            live.abandon();
            assert!(!restore_set());
            assert_eq!(text(&out), tail, "verbose {verbose}");
        }
    }

    #[test]
    fn a_drawing_thread_that_died_leaves_the_restore_and_the_plain_outcome() {
        let (write, out) = capture();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let measured = calls.clone();
        let live = Live::start_with(
            options(false, true),
            LiveIo {
                write,
                // The drawing thread's own first measure panics: it never serves.
                measure: Arc::new(move || {
                    if measured.fetch_add(1, Ordering::SeqCst) > 0 {
                        panic!("the terminal went away");
                    }
                    (30, 100)
                }),
                card: None,
                clock: None,
                frames: true,
                hooks: false,
            },
        );
        std::thread::sleep(Duration::from_millis(100));
        live.send(begin());
        let asked = live.ask_with("Push? [y/N] ", || ("n", None::<String>));
        assert_eq!(asked, "n");
        let e = end();
        assert!(!live.clone().finish(e.clone()));
        assert_eq!(text(&out), fallback(&e, None));
        // Ended: later events and finishes write nothing.
        live.send(log("late\n"));
        assert!(!live.finish(e));
        assert_eq!(text(&out), fallback(&end(), None));
    }

    #[test]
    fn the_frames_hook_draws_once_per_event_without_the_throttle_or_ticks() {
        let (live, out) = inline(false, true, 30, None, true);
        let steps = [
            begin(),
            stage(Stage::Fetch, StageState::Start),
            stage(Stage::Fetch, StageState::Done),
            stage(Stage::Merge, StageState::Start),
            crate::live::view::tests::item(Stage::Merge, "left", crate::live::events::ItemState::Start, None),
        ];
        let frames = |out: &Out| {
            out.lock()
                .unwrap()
                .iter()
                .filter(|s| s.starts_with(term::sync(true)))
                .count()
        };
        for e in &steps {
            live.send(e.clone());
        }
        assert_eq!(frames(&out), steps.len());
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(frames(&out), steps.len());
        live.finish(end());
        assert!(strip(&text(&out)).contains("✓ built dist/app on upstream 170454d with 2 patches"));
    }
}
