//! The checkout's run lock (FR-001b; port of `src/core/lock.ts`).
//!
//! `run.lock` is the lock: held with the operating system's file lock, which
//! ends with its process, and never deleted, so every command locks the same
//! file and only one of them can take over what a dead one left.
//!
//! `lock` says who holds it, for readers, who take no lock, and for older
//! versions, which know only this file. It keeps the 0.1.2 content
//! `{"pid":…,"command":…,"startedAt":…}` with no version and lives only while
//! a command runs. Only the holder of `run.lock` replaces a stale one.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::core::errors::{Error, Result};
use crate::core::json::to_compact;
use crate::core::paths::Paths;
use crate::proc::interrupt::{InterruptGuard, on_interrupt};

/// Who holds the lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockInfo {
    pub pid: i64,
    pub command: String,
    #[serde(rename = "startedAt")]
    pub started_at: String,
}

/// Whether a process with `pid` is alive (a process we may not signal counts as alive).
fn alive(pid: i64) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    // SAFETY: signal 0 only checks that the process exists.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

fn read_lock(path: &Path) -> Option<LockInfo> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// A held run lock: released when dropped, and on an interruption.
#[derive(Debug)]
pub struct Lock {
    dir: PathBuf,
    pid: i64,
    /// `run.lock`, locked.
    file: File,
    _interrupt: InterruptGuard,
}

impl Drop for Lock {
    fn drop(&mut self) {
        release(&self.dir, self.pid);
        // Closing the file would leave it locked for as long as a child that
        // is just being started still shares it.
        let _ = self.file.unlock();
    }
}

fn own_pid() -> i64 {
    i64::from(std::process::id())
}

/// How long a command waits for the holder to say who it is.
const NAMED_WITHIN: u32 = 20;
const STEP: Duration = Duration::from_millis(25);

/// Locks `run.lock`, or refuses while another command holds it.
fn lock_file(dir: &Path) -> Result<File> {
    let paths = Paths::new(dir);
    let path = paths.run_lock();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| cannot_lock(&path, &e))?;
    let mut waited = 0;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            // A file system without file locks: `lock` alone, as before.
            Err(TryLockError::Error(e)) if e.kind() == ErrorKind::Unsupported => return Ok(file),
            Err(TryLockError::Error(e)) => return Err(cannot_lock(&path, &e)),
            Err(TryLockError::WouldBlock) => {}
        }
        // A dead owner is the one before the holder, which has yet to write its name.
        if let Some(h) = live_holder(dir) {
            return Err(running(&h));
        }
        if waited == NAMED_WITHIN {
            return Err(starting(&paths.lock()));
        }
        std::thread::sleep(STEP);
        waited += 1;
    }
}

fn cannot_lock(path: &Path, e: &std::io::Error) -> Error {
    Error::explained(
        format!("could not take the run lock at {}: {e}", path.display()),
        Vec::new(),
    )
}

fn starting(path: &Path) -> Error {
    Error::explained(
        format!(
            "another debaser command is starting in this checkout ({})",
            path.display()
        ),
        vec!["  wait for it to finish".into()],
    )
    .with_headline("another debaser command is running")
}

fn running(h: &LockInfo) -> Error {
    Error::explained(
        format!(
            "another debaser command is running in this checkout: {} (pid {}, since {})",
            h.command, h.pid, h.started_at
        ),
        vec!["  wait for it to finish, or end that process".into()],
    )
    .with_headline("another debaser command is running")
}

/// Takes the checkout's run lock for `command`, started at `started_at` (an
/// ISO time from the clock): refuses while a live process holds it, takes over
/// a lock left by a dead one.
pub fn acquire(dir: &Path, command: &str, started_at: &str) -> Result<Lock> {
    std::fs::create_dir_all(dir)?;
    let locked = lock_file(dir)?;
    let path = Paths::new(dir).lock();
    let info = LockInfo {
        pid: own_pid(),
        command: command.to_string(),
        started_at: started_at.to_string(),
    };
    for _ in 0..3 {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(format!("{}\n", to_compact(&info)).as_bytes())?;
                let (owned, pid) = (dir.to_path_buf(), info.pid);
                let guard = on_interrupt(Box::new(move || release(&owned, pid)));
                return Ok(Lock {
                    dir: dir.to_path_buf(),
                    pid,
                    file: locked,
                    _interrupt: guard,
                });
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        let mut held = read_lock(&path);
        // An older version creates this file before it writes its owner: give it a moment.
        let mut wait = 0;
        while held.is_none() && wait < NAMED_WITHIN && path.exists() {
            std::thread::sleep(STEP);
            held = read_lock(&path);
            wait += 1;
        }
        if held.is_none() && path.exists() && younger_than(&path, Duration::from_secs(2)) {
            return Err(starting(&path));
        }
        if let Some(h) = &held
            && h.pid != own_pid()
            && alive(h.pid)
        {
            return Err(running(h));
        }
        // A dead holder (or our own stale lock): take it over.
        let _ = std::fs::remove_file(&path);
    }
    Err(Error::explained(
        format!("could not take the run lock at {}", path.display()),
        Vec::new(),
    ))
}

/// Whether the file was modified less than `age` ago (the real clock: the
/// file's time is real too).
fn younger_than(path: &Path, age: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| SystemTime::now().duration_since(t).unwrap_or_default() < age)
        .unwrap_or(false)
}

/// Drops the lock when `pid` still holds it.
pub fn release(dir: &Path, pid: i64) {
    let path = Paths::new(dir).lock();
    match read_lock(&path) {
        Some(held) if held.pid != pid => {}
        _ => {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Who holds the lock, if anyone.
pub fn holder(dir: &Path) -> Option<LockInfo> {
    read_lock(&Paths::new(dir).lock())
}

/// The lock's holder when that process is still alive, else `None` (a stale lock).
pub fn live_holder(dir: &Path) -> Option<LockInfo> {
    holder(dir).filter(|h| alive(h.pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let d = std::env::temp_dir().join(format!("debaser-lock-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn write_lock(dir: &Path, pid: i64, command: &str) {
        let info = LockInfo {
            pid,
            command: command.into(),
            started_at: "x".into(),
        };
        std::fs::write(dir.join("lock"), to_compact(&info)).unwrap();
    }

    #[test]
    fn a_lock_is_taken_refused_while_held_by_a_live_process_and_released() {
        let d = scratch("live");
        let lock = acquire(&d, "build", "2026-12-01T10:00:00.000Z").unwrap();
        assert_eq!(holder(&d).unwrap().command, "build");
        assert_eq!(
            std::fs::read_to_string(d.join("lock")).unwrap(),
            format!(
                "{{\"pid\":{},\"command\":\"build\",\"startedAt\":\"2026-12-01T10:00:00.000Z\"}}\n",
                own_pid()
            )
        );
        // A live process (this test's parent) holding it refuses.
        // SAFETY: getppid has no preconditions.
        let parent = i64::from(unsafe { libc::getppid() });
        write_lock(&d, parent, "rebase");
        let err = acquire(&d, "continue", "now").unwrap_err();
        assert!(err.to_string().contains(&format!("rebase (pid {parent}")), "{err}");
        assert_eq!(err.headline(), Some("another debaser command is running"));
        assert_eq!(err.lines(), ["  wait for it to finish, or end that process"]);
        assert!(live_holder(&d).is_some());
        write_lock(&d, own_pid(), "build");
        drop(lock);
        assert!(!d.join("lock").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_lock_left_by_a_dead_process_is_taken_over() {
        let d = scratch("dead");
        std::fs::create_dir_all(&d).unwrap();
        write_lock(&d, dead_pid(), "build");
        assert!(live_holder(&d).is_none());
        let lock = acquire(&d, "rollback", "now").unwrap();
        let held = holder(&d).unwrap();
        assert_eq!((held.pid, held.command.as_str()), (own_pid(), "rollback"));
        drop(lock);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The pid of a process that has ended.
    fn dead_pid() -> i64 {
        let out = std::process::Command::new("sh")
            .args(["-c", "echo $$"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
    }

    #[test]
    fn a_lock_left_by_a_dead_process_is_taken_over_by_one_command_only() {
        use std::sync::Barrier;
        use std::sync::atomic::{AtomicU32, Ordering};
        let d = scratch("race");
        std::fs::create_dir_all(&d).unwrap();
        let dead = dead_pid();
        for _ in 0..20 {
            write_lock(&d, dead, "build");
            let (start, end, taken) = (Barrier::new(4), Barrier::new(4), AtomicU32::new(0));
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| {
                        start.wait();
                        let lock = acquire(&d, "config set", "now");
                        if lock.is_ok() {
                            taken.fetch_add(1, Ordering::SeqCst);
                        }
                        // Held until every thread has its answer.
                        end.wait();
                    });
                }
            });
            assert_eq!(taken.load(Ordering::SeqCst), 1);
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_fresh_lock_without_an_owner_means_another_command_is_starting() {
        let d = scratch("starting");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("lock"), "").unwrap();
        // acquire polls the empty lock for up to 500 ms before it checks the
        // file's age; a future mtime keeps the lock young on a slow runner.
        std::fs::File::options()
            .write(true)
            .open(d.join("lock"))
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(60))
            .unwrap();
        let err = acquire(&d, "build", "now").unwrap_err();
        assert!(
            err.to_string()
                .starts_with("another debaser command is starting in this checkout ("),
            "{err}"
        );
        assert_eq!(err.lines(), ["  wait for it to finish"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_lock_held_by_someone_else_survives_our_release() {
        let d = scratch("other");
        std::fs::create_dir_all(&d).unwrap();
        write_lock(&d, 1, "build");
        release(&d, own_pid());
        assert!(d.join("lock").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
