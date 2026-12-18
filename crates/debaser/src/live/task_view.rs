//! A short command's progress on a terminal (`rollback`; port of
//! `src/live/task-view.ts`): its tasks as a checklist redrawn in place, a
//! spinner and clock on the running one, then the outcome's card below the
//! finished list. The terminal is put back however the process ends.
//!
//! 0.1.2 drew from the main thread and ticked with a timer while its only slow
//! task, the dependency install, ran async. Here the install blocks the main
//! thread, so a ticker thread draws every [`FRAME_MS`] while a task runs; the
//! checklist sits behind a mutex both threads take.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use crate::core::clock;
use crate::live::events::RunEvent;
use crate::live::render::{OutcomeOpts, TaskLine, TaskState, task_frame};
use crate::live::screen::{Screen, ScreenIo};
use crate::live::view::{FRAME_MS, Measure, Shared, Writer, end_card, restore_text, stdout_writer, terminal_size};
use crate::proc::interrupt::{RestoreGuard, set_restore};

/// How a [`TaskView`] draws.
pub struct TaskViewOptions {
    pub write: Writer,
    pub rows: Measure,
    pub cols: Measure,
    pub color: bool,
    pub command: String,
    pub branch: Option<String>,
    /// The clock; the wall clock (`core::clock`) when `None`.
    pub now: Option<Box<dyn Fn() -> u64 + Send + Sync>>,
    /// Registers the terminal restore with the interrupt registry while the view lives.
    pub hooks: bool,
    /// `DEBASER_TEST_FRAMES=events`: a running task draws only when tasks change.
    pub frames: bool,
}

/// The rollback checklist. A clone draws the same list.
#[derive(Clone)]
pub struct TaskView {
    inner: Arc<Mutex<Tasks>>,
}

struct Tasks {
    tasks: Vec<TaskLine>,
    screen: Screen,
    started: u64,
    o: TaskViewOptions,
    /// The view ended: tasks are ignored and nothing is drawn any more.
    done: bool,
    /// The view's last write (its card, or the restore) is out: the restore
    /// hook has nothing left to put back.
    closed: Arc<AtomicBool>,
    /// The running ticker's stop; dropping it stops the ticks.
    ticker: Option<Sender<()>>,
    /// Counts tickers, so one that was stopped while it waited for the list draws nothing.
    generation: u64,
    restore: Option<RestoreGuard>,
    shared: Arc<Shared>,
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes the terminal over for good and puts it back, unless the view's last
/// write is out already. The flag is set once the restore is written: a hook
/// that fires meanwhile writes it again rather than not at all.
fn put_back(closed: &AtomicBool, shared: &Shared, write: &Writer) {
    if !closed.load(Ordering::SeqCst) {
        shared.take_over(write, &restore_text(None));
        closed.store(true, Ordering::SeqCst);
    }
}

impl TaskView {
    /// The checklist of `command` on standard output, with the restore
    /// registered for an interruption or a panic.
    pub fn start(command: &str, branch: Option<String>, color: bool) -> TaskView {
        TaskView::new(TaskViewOptions {
            write: stdout_writer(),
            rows: Arc::new(|| terminal_size().0),
            cols: Arc::new(|| terminal_size().1),
            color,
            command: command.to_string(),
            branch,
            now: None,
            hooks: true,
            frames: clock::event_frames(),
        })
    }

    pub fn new(o: TaskViewOptions) -> TaskView {
        let shared = Arc::new(Shared::default());
        let (rows, cols) = (o.rows.clone(), o.cols.clone());
        let (guarded, write) = (shared.clone(), o.write.clone());
        let screen = Screen::new(
            ScreenIo {
                write: Box::new(move |s| guarded.write(&write, s)),
                rows: Box::new(move || rows()),
                cols: Box::new(move || cols()),
            },
            false,
        );
        let closed = Arc::new(AtomicBool::new(false));
        // Puts the terminal back when the process ends before the view did.
        let restore = o.hooks.then(|| {
            let (closed, shared, write) = (closed.clone(), shared.clone(), o.write.clone());
            set_restore(Box::new(move || put_back(&closed, &shared, &write)))
        });
        let started = now_of(&o);
        TaskView {
            inner: Arc::new(Mutex::new(Tasks {
                tasks: Vec::new(),
                screen,
                started,
                o,
                done: false,
                closed,
                ticker: None,
                generation: 0,
                restore,
                shared,
            })),
        }
    }

    /// Starts task `id`, or ends it as `state` with what it did.
    pub fn task(&self, id: &str, state: TaskState, detail: &str) {
        let mut t = locked(&self.inner);
        if t.done {
            return;
        }
        let now = now_of(&t.o);
        let index = match t.tasks.iter().position(|x| x.id == id) {
            Some(i) => {
                t.tasks[i].state = state;
                if !detail.is_empty() {
                    t.tasks[i].detail = detail.to_string();
                }
                i
            }
            None => {
                t.tasks.push(TaskLine {
                    id: id.to_string(),
                    state,
                    detail: detail.to_string(),
                    started_ms: now,
                    ms: None,
                    meter: None,
                });
                t.tasks.len() - 1
            }
        };
        if state != TaskState::Running {
            let task = &mut t.tasks[index];
            task.ms = Some(now.saturating_sub(task.started_ms));
        }
        let running = t.tasks.iter().any(|x| x.state == TaskState::Running);
        self.spin(&mut t, running);
        t.draw();
    }

    /// Sets how far the running task `id` is; its line draws a meter.
    pub fn meter(&self, id: &str, done: usize, total: usize) {
        let mut t = locked(&self.inner);
        if t.done {
            return;
        }
        let Some(task) = t.tasks.iter_mut().find(|x| x.id == id) else {
            return;
        };
        task.meter = Some((done, total));
        t.draw();
    }

    /// Leaves the list in the scrollback without a card, for a command that
    /// goes on to print its own output (`move --propose`), and puts the
    /// terminal back. With `failed`, a task still running ends as failed.
    pub fn close(&self, failed: bool) {
        let mut t = locked(&self.inner);
        if t.done {
            return;
        }
        let now = now_of(&t.o);
        for task in t.tasks.iter_mut().filter(|x| x.state == TaskState::Running) {
            task.ms = Some(now.saturating_sub(task.started_ms));
            if failed {
                task.state = TaskState::Failed;
            }
        }
        t.done = true;
        self.spin(&mut t, false);
        let mut out = t.frame();
        out.push(String::new());
        t.screen.finish(&out);
        t.closed.store(true, Ordering::SeqCst);
        t.restore = None;
    }

    /// Leaves the finished list in the scrollback with the card for `e` below
    /// it, and puts the terminal back. The restore hook stays armed until the
    /// card is written.
    pub fn finish(&self, e: &RunEvent) {
        let RunEvent::End { ok, .. } = e else {
            return;
        };
        let mut t = locked(&self.inner);
        if t.done {
            return;
        }
        t.done = true;
        self.spin(&mut t, false);
        let mut out = if t.tasks.is_empty() {
            Vec::new()
        } else {
            let mut list = t.frame();
            list.push(String::new());
            list
        };
        let took = ok.then(|| now_of(&t.o).saturating_sub(t.started));
        out.extend(end_card(
            e,
            &OutcomeOpts {
                width: (t.o.cols)(),
                color: t.o.color,
                command: Some(&t.o.command),
                took_ms: took,
            },
        ));
        t.screen.finish(&out);
        t.closed.store(true, Ordering::SeqCst);
        t.restore = None;
    }

    /// Puts the terminal back without a card (the process ends some other way:
    /// 0.1.2's exit hook) and stops drawing.
    pub fn abandon(self) {
        let mut t = locked(&self.inner);
        if t.done {
            return;
        }
        t.done = true;
        self.spin(&mut t, false);
        put_back(&t.closed, &t.shared, &t.o.write);
        t.restore = None;
    }

    /// The spinner's ticker; `DEBASER_TEST_FRAMES=events` draws only per task
    /// change. The ticker holds the list weakly: it ends with the last handle.
    fn spin(&self, t: &mut Tasks, on: bool) {
        if on && t.ticker.is_none() && !t.o.frames {
            t.generation += 1;
            let generation = t.generation;
            let (stop, stopped) = mpsc::channel::<()>();
            let inner: Weak<Mutex<Tasks>> = Arc::downgrade(&self.inner);
            let spawned = std::thread::Builder::new().name("task-view".into()).spawn(move || {
                while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(Duration::from_millis(FRAME_MS)) {
                    let Some(inner) = inner.upgrade() else {
                        return;
                    };
                    let mut t = locked(&inner);
                    if t.generation != generation {
                        return;
                    }
                    t.draw();
                }
            });
            if spawned.is_ok() {
                t.ticker = Some(stop);
            }
        } else if !on && t.ticker.is_some() {
            t.ticker = None;
            t.generation += 1;
        }
    }
}

impl Tasks {
    fn frame(&self) -> Vec<String> {
        task_frame(
            &self.o.command,
            self.o.branch.as_deref(),
            &self.tasks,
            (self.o.cols)(),
            now_of(&self.o),
            self.o.color,
        )
    }

    fn draw(&mut self) {
        if !self.done {
            let frame = self.frame();
            self.screen.draw(&frame);
        }
    }
}

fn now_of(o: &TaskViewOptions) -> u64 {
    match &o.now {
        Some(now) => now(),
        None => clock::now_ms(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::term;

    struct Fake {
        out: Arc<Mutex<Vec<String>>>,
        clock: Arc<Mutex<u64>>,
        view: TaskView,
    }

    fn fake(frames: bool) -> Fake {
        let out = Arc::new(Mutex::new(Vec::new()));
        let clock = Arc::new(Mutex::new(0u64));
        let (o, c) = (out.clone(), clock.clone());
        let view = TaskView::new(TaskViewOptions {
            write: Arc::new(move |s| o.lock().unwrap().push(s.to_string())),
            rows: Arc::new(|| 24),
            cols: Arc::new(|| 80),
            color: false,
            command: "rollback".into(),
            branch: Some("integration".into()),
            now: Some(Box::new(move || *c.lock().unwrap())),
            hooks: false,
            frames,
        });
        Fake { out, clock, view }
    }

    impl Fake {
        fn all(&self) -> String {
            self.out.lock().unwrap().concat()
        }
        fn set(&self, ms: u64) {
            *self.clock.lock().unwrap() = ms;
        }
        fn len(&self) -> usize {
            self.out.lock().unwrap().len()
        }
    }

    fn end(ok: bool, headline: &str) -> RunEvent {
        RunEvent::End {
            ok,
            code: if ok { 0 } else { 1 },
            headline: headline.into(),
            lines: vec![],
            report: None,
            active_ms: None,
            ending: None,
            handoffs: None,
            artifact: None,
            stop: None,
        }
    }

    #[test]
    fn a_running_task_draws_its_meter_and_close_leaves_the_list_without_a_card() {
        let f = fake(true);
        f.view.task("pairs", TaskState::Running, "in both orders");
        f.view.meter("pairs", 1, 2);
        assert!(f.all().contains("████████░░░░░░░░ 1/2  in both orders"), "{}", f.all());
        f.view.close(true);
        let all = f.all();
        // The running task ended failed, and the list stays without an outcome card.
        assert!(all.contains("✗ pairs"), "{all}");
        assert!(!all.contains("rollback done"), "{all}");
        // Nothing draws after the close.
        let n = f.len();
        f.view.meter("pairs", 2, 2);
        assert_eq!(f.len(), n);
    }

    #[test]
    fn tasks_redraw_in_place_and_the_finish_leaves_the_list_and_the_card() {
        // Under the frames hook, so no tick adds a frame between the checks.
        let f = fake(true);
        f.view.task("undo", TaskState::Running, "");
        f.set(100);
        f.view.task("undo", TaskState::Done, "integration back at 3b35a04");
        f.view.task("install", TaskState::Running, "restoring dependencies");
        // Each draw after the first moves up over the frame before it.
        assert!(f.out.lock().unwrap()[1].contains("\x1b[2A\x1b[0J"));
        f.set(3100);
        f.view.task("install", TaskState::Done, "dependencies restored");
        f.view.finish(&end(true, "rolled back to integration"));
        let all = f.all();
        let tail = &all[all.rfind("\x1b[3A").unwrap()..];
        assert!(
            tail.contains("debaser rollback · integration\n ✓ undo      integration back at 3b35a04"),
            "{tail:?}"
        );
        assert!(tail.contains("dependencies restored"));
        assert!(tail.contains("\n\n✓ rolled back to integration in 0:03\n"), "{tail:?}");
        assert!(all.ends_with(&term::restore()));
        // Nothing is drawn after the finish.
        let n = f.len();
        f.view.task("late", TaskState::Running, "");
        assert_eq!(f.len(), n);
    }

    #[test]
    fn a_failed_rollback_ends_in_a_card_with_the_error() {
        let f = fake(true);
        f.view.task("install", TaskState::Running, "");
        f.view.task("install", TaskState::Failed, "failed; see /tmp/log");
        f.view
            .finish(&end(false, "dependency restore failed after rollback; see /tmp/log"));
        let all = f.all();
        assert!(all.contains(" ✗ install"));
        assert!(all.contains("✗ debaser rollback: dependency restore failed after rollback; see /tmp/log\n"));
    }

    #[test]
    fn with_debaser_test_frames_events_a_running_task_draws_only_when_tasks_change() {
        let f = fake(true);
        f.view.task("install", TaskState::Running, "");
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(f.len(), 1);
        f.view.task("install", TaskState::Done, "");
        assert_eq!(f.len(), 2);
    }

    #[test]
    fn without_the_hook_a_running_task_s_spinner_turns_until_it_ends() {
        let out = Arc::new(Mutex::new(Vec::<String>::new()));
        let o = out.clone();
        let started = std::time::Instant::now();
        let view = TaskView::new(TaskViewOptions {
            write: Arc::new(move |s| o.lock().unwrap().push(s.to_string())),
            rows: Arc::new(|| 24),
            cols: Arc::new(|| 80),
            color: false,
            command: "rollback".into(),
            branch: None,
            now: Some(Box::new(move || started.elapsed().as_millis() as u64)),
            hooks: false,
            frames: false,
        });
        view.task("install", TaskState::Running, "");
        std::thread::sleep(Duration::from_millis(350));
        let glyphs = |out: &[String]| -> std::collections::BTreeSet<char> {
            out.iter()
                .flat_map(|s| s.chars())
                .filter(|c| "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏".contains(*c))
                .collect()
        };
        let ticked = out.lock().unwrap().clone();
        assert!(ticked.len() >= 3, "{}", ticked.len());
        // The spinner turned: the ticks drew different glyphs.
        assert!(glyphs(&ticked).len() >= 2, "{:?}", glyphs(&ticked));
        view.task("install", TaskState::Done, "");
        let ended = out.lock().unwrap().len();
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(out.lock().unwrap().len(), ended);
        view.finish(&end(true, "rolled back"));
    }

    /// The restore hook stays armed while the card goes out (0.1.2 dropped it
    /// first): a signal in that window still finds a restore to write.
    #[test]
    fn the_restore_stays_armed_until_the_card_is_written() {
        let closed: Arc<std::sync::OnceLock<Arc<AtomicBool>>> = Arc::new(std::sync::OnceLock::new());
        let armed_at_card = Arc::new(Mutex::new(None));
        let (c, seen) = (closed.clone(), armed_at_card.clone());
        let view = TaskView::new(TaskViewOptions {
            write: Arc::new(move |s| {
                if s.contains("rolled back")
                    && let Some(closed) = c.get()
                {
                    *seen.lock().unwrap() = Some(!closed.load(Ordering::SeqCst));
                }
            }),
            rows: Arc::new(|| 24),
            cols: Arc::new(|| 80),
            color: false,
            command: "rollback".into(),
            branch: None,
            now: Some(Box::new(|| 0)),
            hooks: false,
            frames: true,
        });
        let _ = closed.set(locked(&view.inner).closed.clone());
        view.task("undo", TaskState::Done, "");
        view.finish(&end(true, "rolled back"));
        assert_eq!(*armed_at_card.lock().unwrap(), Some(true));
        assert!(closed.get().unwrap().load(Ordering::SeqCst));
    }

    /// A restore that ran first (a signal before the finish) is the last
    /// write: the card is not drawn over the shell's prompt.
    #[test]
    fn after_a_signal_s_restore_the_card_is_not_drawn() {
        let out = Arc::new(Mutex::new(String::new()));
        let o = out.clone();
        let view = TaskView::new(TaskViewOptions {
            write: Arc::new(move |s| o.lock().unwrap().push_str(s)),
            rows: Arc::new(|| 24),
            cols: Arc::new(|| 80),
            color: false,
            command: "rollback".into(),
            branch: None,
            now: Some(Box::new(|| 0)),
            hooks: false,
            frames: true,
        });
        view.task("undo", TaskState::Running, "");
        {
            let t = locked(&view.inner);
            put_back(&t.closed, &t.shared, &t.o.write);
        }
        view.finish(&end(true, "rolled back"));
        let all = out.lock().unwrap().clone();
        assert!(all.ends_with(&term::restore()), "{all:?}");
        assert_eq!(all.matches(&term::restore()).count(), 1);
        assert!(!all.contains("rolled back"), "{all:?}");
    }

    #[test]
    fn abandon_puts_the_terminal_back_once_and_draws_nothing_after() {
        let f = fake(true);
        f.view.task("undo", TaskState::Running, "");
        let view = f.view.clone();
        view.abandon();
        f.view.task("undo", TaskState::Done, "");
        f.view.finish(&end(true, "rolled back"));
        let all = f.all();
        assert!(all.ends_with(&term::restore()), "{all:?}");
        assert_eq!(all.matches(&term::restore()).count(), 1);
        assert!(!all.contains("rolled back"), "{all:?}");
    }
}
