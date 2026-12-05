//! Interruptions: Ctrl-C, a hangup or a kill end the run where it is (R7).
//!
//! The run state stays for `continue` or `rollback`. Before the process ends,
//! the cleanups registered with [`on_interrupt`] run, newest first, like nested
//! `finally` blocks: a step's processes end before the worktree they run in
//! goes, and the run lock is released last (port of the registry in
//! `src/git/git.ts:16`).

use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::core::errors::{Exit, Result};
use crate::proc::ProcOutput;

/// What a cleanup is given as: it may run more than once (a nested interruption
/// runs every cleanup again, as 0.1.2 did).
pub type CleanupFn = Box<dyn Fn() + Send + Sync>;
type Cleanup = Arc<dyn Fn() + Send + Sync>;

static CLEANUPS: Mutex<Vec<(u64, Cleanup)>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// An interruption is ending the process.
static ENDING: AtomicBool = AtomicBool::new(false);
/// No later registration is picked up: the ending thread is exiting, or a
/// nested interruption is running its last snapshot (set under the registry lock).
static CLOSED: AtomicBool = AtomicBool::new(false);
static RESTORE: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);

thread_local! {
    /// Set on the thread that runs the cleanups, and for a moment on one that
    /// runs a late cleanup itself: its children run and it does not park.
    static CLEANING: Cell<bool> = const { Cell::new(false) };
    /// Set while [`contained`] runs code whose panic is caught: the panic hook
    /// then leaves the terminal to its owner, since the process goes on.
    static CONTAINED: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f`, catching a panic where panics unwind (debug builds and tests):
/// `None` when it panicked, and the panic hook does not restore the terminal,
/// since the process goes on. Release builds abort on a panic, after the hook
/// restored the terminal.
pub fn contained<T>(f: impl FnOnce() -> T) -> Option<T> {
    let was = CONTAINED.replace(true);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    CONTAINED.set(was);
    result.ok()
}

fn cleanups() -> MutexGuard<'static, Vec<(u64, Cleanup)>> {
    CLEANUPS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Removes its cleanup from the registry when dropped (without running it).
/// While an interruption ends the process the registry stays whole.
#[derive(Debug)]
#[must_use = "dropping the guard forgets the cleanup at once"]
pub struct InterruptGuard {
    id: u64,
}

impl Drop for InterruptGuard {
    fn drop(&mut self) {
        let mut all = cleanups();
        if !ENDING.load(Ordering::SeqCst) {
            all.retain(|(id, _)| *id != self.id);
        }
    }
}

/// Registers `f` to run if the process is interrupted while the guard lives.
/// Once an interruption is ending the process, the ending thread runs it with
/// the others (or, when that thread is already exiting, it runs here) and the
/// caller waits for the exit.
pub fn on_interrupt(f: CleanupFn) -> InterruptGuard {
    let f: Cleanup = Arc::from(f);
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let mut all = cleanups();
    if !CLOSED.load(Ordering::SeqCst) {
        all.push((id, f));
        drop(all);
        halt_if_ending();
        return InterruptGuard { id };
    }
    drop(all);
    // As a cleanup: its own children run.
    let cleaning = CLEANING.replace(true);
    quietly(&f);
    CLEANING.set(cleaning);
    halt_if_ending();
    InterruptGuard { id }
}

/// Starts something and registers its cleanup in one step under the registry
/// lock (a child and the kill of its process group): an interruption either
/// finds the cleanup or comes first, and then nothing starts and the caller
/// waits for the exit.
pub(crate) fn start_registered<T>(start: impl FnOnce() -> Result<(T, CleanupFn)>) -> Result<(T, InterruptGuard)> {
    let mut all = cleanups();
    if ENDING.load(Ordering::SeqCst) && !CLEANING.get() {
        drop(all);
        park_forever();
    }
    let (started, f) = start()?;
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    all.push((id, Arc::from(f)));
    Ok((started, InterruptGuard { id }))
}

/// Ends the process with `code` after the interruption cleanups, newest first.
/// A second caller (say, the signal thread while the main thread is already
/// ending) waits for the first one to exit. A cleanup whose own child was
/// interrupted (a second Ctrl-C during `git worktree remove`) calls this again
/// on the ending thread: as 0.1.2's nested `interrupt`, that call runs every
/// cleanup again, newest first, the interrupted one too, and exits with its code.
pub fn interrupt(code: Exit) -> ! {
    if CLEANING.get() {
        let all: Vec<Cleanup> = {
            let all = cleanups();
            CLOSED.store(true, Ordering::SeqCst);
            all.iter().rev().map(|(_, f)| f.clone()).collect()
        };
        for f in &all {
            quietly(f);
        }
        end(code)
    }
    if ENDING.swap(true, Ordering::SeqCst) {
        park_forever();
    }
    CLEANING.set(true);
    // Cleanups registered after a snapshot (`on_interrupt` on another thread,
    // or by a cleanup) run in the next round; the registry lock is not held
    // while one runs.
    let mut done = BTreeSet::new();
    loop {
        let left: Vec<(u64, Cleanup)> = {
            let all = cleanups();
            let left: Vec<_> = all.iter().rev().filter(|(id, _)| !done.contains(id)).cloned().collect();
            if left.is_empty() {
                CLOSED.store(true, Ordering::SeqCst);
            }
            left
        };
        if left.is_empty() {
            break;
        }
        for (id, f) in left {
            done.insert(id);
            quietly(&f);
        }
    }
    end(code)
}

/// Runs a cleanup; with unwinding (tests), a failing one doesn't keep the
/// others from running. Release builds abort on a panic: cleanups must not panic.
fn quietly(f: &Cleanup) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f()));
}

fn end(code: Exit) -> ! {
    run_restore();
    std::process::exit(code.code())
}

fn park_forever() -> ! {
    loop {
        std::thread::park();
    }
}

/// Parks the calling thread for good once an interruption is ending the
/// process, unless it is the thread running the cleanups. 0.1.2 ran its
/// cleanups and exited before the flow that awaited a child could go on; here
/// the cleanups run on another thread, so a thread that finds the child it
/// waited for killed by them waits for the exit instead of acting on it.
pub fn halt_if_ending() {
    if ENDING.load(Ordering::SeqCst) && !CLEANING.get() {
        park_forever();
    }
}

/// The interruption a finished child reports, if any: it died of SIGINT,
/// SIGTERM or SIGHUP, or exited with 130 or 143 (the codes a shell gives for
/// the first two). 129 by itself is git's code for a usage error, so only the
/// signal counts for SIGHUP. A timeout's kill is not an interruption.
pub fn interruption(out: &ProcOutput) -> Option<Exit> {
    if out.timed_out {
        return None;
    }
    match out.signal {
        Some(libc::SIGINT) => return Some(Exit::Int),
        Some(libc::SIGTERM) => return Some(Exit::Term),
        Some(libc::SIGHUP) => return Some(Exit::Hup),
        _ => {}
    }
    match out.code {
        Some(130) => Some(Exit::Int),
        Some(143) => Some(Exit::Term),
        _ => None,
    }
}

/// Stops the process when a child was interrupted (Ctrl-C, a kill); see
/// [`interruption`]. Returns `Ok` when it was not.
pub fn stop_if_interrupted(out: &ProcOutput) -> Result<()> {
    match interruption(out) {
        Some(code) => interrupt(code),
        None => Ok(()),
    }
}

/// Sets the terminal restore that runs on an interruption and on a panic
/// (the live view sets it while it owns the terminal). The guard clears it.
pub fn set_restore(f: Box<dyn Fn() + Send>) -> RestoreGuard {
    *RESTORE.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    RestoreGuard(())
}

/// Clears the terminal restore when dropped.
#[must_use = "dropping the guard clears the restore at once"]
pub struct RestoreGuard(());

impl Drop for RestoreGuard {
    fn drop(&mut self) {
        *RESTORE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Whether a terminal restore is set (a live view owns the terminal).
#[cfg(test)]
pub(crate) fn restore_set() -> bool {
    RESTORE.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

fn run_restore() {
    // `try_lock`: a panic while the lock is held must not deadlock the hook.
    if let Ok(mut slot) = RESTORE.try_lock()
        && let Some(f) = slot.take()
    {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    }
}

/// Turns SIGINT, SIGTERM and SIGHUP into an [`interrupt`] with 130, 143 and
/// 129 on a dedicated thread, and installs the panic hook that restores the
/// terminal. Called once, at the start of `main`.
pub fn install_signal_thread() {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    use signal_hook::iterator::Signals;

    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // A panic `contained` catches does not end the process (it can only be
        // caught where panics unwind).
        if !(cfg!(panic = "unwind") && CONTAINED.get()) {
            run_restore();
        }
        previous(info);
    }));
    let Ok(mut signals) = Signals::new([SIGINT, SIGTERM, SIGHUP]) else {
        return;
    };
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            if let Some(signal) = signals.forever().next() {
                interrupt(match signal {
                    SIGINT => Exit::Int,
                    SIGTERM => Exit::Term,
                    _ => Exit::Hup,
                });
            }
        })
        .ok();
}

/// A process for `tests/signals.rs` (`DEBASER_TEST_FIXTURE=signals`): it
/// installs the signal thread and two cleanups that append `first` and
/// `second` to `$DEBASER_TEST_FIXTURE_LOG`, then by `$DEBASER_TEST_FIXTURE_MODE`:
/// `wait` prints `ready` and blocks in a child process until a signal ends it;
/// `child` runs a child that SIGINTs itself, and stops as interrupted;
/// `group` prints `ready` and waits for a child in its own process group, which
/// the cleanups kill before one that takes a while, and appends `acted` if the
/// wait ends; `nested` prints `ready` and waits like `wait`, with a newest
/// cleanup whose own child is interrupted the first time it runs (appending
/// `nested`) and that appends `again` when it runs again;
/// `panic` sets a terminal restore that appends `restored`, then panics;
/// `contained` does the same inside `contained`, appends `caught` and exits 0.
pub mod fixture {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::{install_signal_thread, on_interrupt, set_restore, stop_if_interrupted};
    use crate::cli::output::Output;
    use crate::proc::{Cmd, Drain, run as run_child, spawn_group};

    fn append(line: &str) {
        let Ok(path) = std::env::var("DEBASER_TEST_FIXTURE_LOG") else {
            return;
        };
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }

    /// Runs the fixture and returns the exit code it ends with when nothing interrupts it.
    pub fn run() -> i32 {
        install_signal_thread();
        let _first = on_interrupt(Box::new(|| append("first")));
        let _second = on_interrupt(Box::new(|| append("second")));
        match std::env::var("DEBASER_TEST_FIXTURE_MODE").as_deref() {
            Ok("wait") => {
                Output::std().out(b"ready\n");
                loop {
                    let _ = run_child(&Cmd::new("sleep").arg("2"));
                }
            }
            Ok("child") => {
                let out = run_child(&Cmd::new("sh").args(["-c", "kill -INT $$"])).unwrap_or_default();
                let _ = stop_if_interrupted(&out);
                0
            }
            Ok("group") => {
                // Runs after the child's kill, which is newer, and takes a while,
                // as a worktree removal does.
                let _slow = on_interrupt(Box::new(|| std::thread::sleep(Duration::from_millis(300))));
                let Ok(mut child) = spawn_group(&Cmd::new("sleep").arg("30")) else {
                    return 2;
                };
                Output::std().out(b"ready\n");
                let d = Drain {
                    timeout: None,
                    kill_after_exit: false,
                    grace: Duration::from_secs(2),
                    grace_timed_out: Duration::from_millis(200),
                };
                let _ = child.drain(&d, |_| {});
                append("acted");
                0
            }
            Ok("nested") => {
                static FIRST: AtomicBool = AtomicBool::new(true);
                let _nested = on_interrupt(Box::new(|| {
                    if !FIRST.swap(false, Ordering::SeqCst) {
                        append("again");
                        return;
                    }
                    append("nested");
                    // A second Ctrl-C ends the cleanup's own child.
                    let out = run_child(&Cmd::new("sh").args(["-c", "kill -INT $$"])).unwrap_or_default();
                    let _ = stop_if_interrupted(&out);
                    append("unreached");
                }));
                Output::std().out(b"ready\n");
                loop {
                    let _ = run_child(&Cmd::new("sleep").arg("2"));
                }
            }
            Ok("panic") => {
                let _restore = set_restore(Box::new(|| append("restored")));
                panic!("fixture panic");
            }
            Ok("contained") => {
                let _restore = set_restore(Box::new(|| append("restored")));
                let caught = super::contained::<()>(|| panic!("contained panic"));
                append(if caught.is_none() { "caught" } else { "unreached" });
                0
            }
            _ => 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(code: Option<i32>, signal: Option<i32>, timed_out: bool) -> ProcOutput {
        ProcOutput {
            code,
            signal,
            timed_out,
            ..ProcOutput::default()
        }
    }

    #[test]
    fn interrupted_children_are_recognized_by_signal_or_shell_exit_code() {
        assert_eq!(interruption(&ended(None, Some(libc::SIGINT), false)), Some(Exit::Int));
        assert_eq!(interruption(&ended(None, Some(libc::SIGTERM), false)), Some(Exit::Term));
        assert_eq!(interruption(&ended(None, Some(libc::SIGHUP), false)), Some(Exit::Hup));
        assert_eq!(interruption(&ended(Some(130), None, false)), Some(Exit::Int));
        assert_eq!(interruption(&ended(Some(143), None, false)), Some(Exit::Term));
        // git's usage error, a kill for a timeout and other signals are no interruption.
        assert_eq!(interruption(&ended(Some(129), None, false)), None);
        assert_eq!(interruption(&ended(None, Some(libc::SIGKILL), true)), None);
        assert_eq!(interruption(&ended(None, Some(libc::SIGINT), true)), None);
        assert_eq!(interruption(&ended(None, Some(libc::SIGKILL), false)), None);
        assert_eq!(interruption(&ended(Some(1), None, false)), None);
        assert!(stop_if_interrupted(&ended(Some(0), None, false)).is_ok());
    }

    #[test]
    fn a_dropped_guard_removes_its_cleanup() {
        let guard = on_interrupt(Box::new(|| {}));
        let id = guard.id;
        let registered = || cleanups().iter().any(|(i, _)| *i == id);
        assert!(registered());
        drop(guard);
        assert!(!registered());
    }
}
