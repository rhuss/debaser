//! Child processes (R5): every child debaser starts goes through here.
//!
//! [`run`] runs a child to its end and collects its output, optionally with a
//! timeout. [`spawn_group`] starts a long-running child (a step, the harness,
//! an acceptance check) in its own process group, streams its output and can
//! kill the whole group. [`run_in_group`] runs a child to its end in its own
//! group (git's fetches, gh in the fetch pool), where a [`Canceller`] can end
//! it along with the others.

pub mod interrupt;

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::core::errors::{Error, Result};

/// How long output readers may take after the child ended (children it left
/// behind may hold the pipes open).
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// How many chunks of a group child's output may wait for the consumer. A
/// full queue holds the pipe readers, and the pipes then hold the child, as
/// 0.1.2's pumps did by reading the next chunk only after the last one was
/// logged: memory stays bounded, and little is left queued when it exits.
const QUEUED_CHUNKS: usize = 16;

/// A child process to run, built step by step.
#[derive(Debug, Clone)]
pub struct Cmd {
    program: OsString,
    args: Vec<OsString>,
    cwd: Option<PathBuf>,
    env_clear: bool,
    env: Vec<(OsString, OsString)>,
    stdin: Option<Vec<u8>>,
    timeout: Option<Duration>,
    group: bool,
    session: bool,
}

impl Cmd {
    pub fn new(program: impl AsRef<OsStr>) -> Cmd {
        Cmd {
            program: program.as_ref().to_os_string(),
            args: Vec::new(),
            cwd: None,
            env_clear: false,
            env: Vec::new(),
            stdin: None,
            timeout: None,
            group: false,
            session: false,
        }
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Cmd {
        self.args.push(arg.as_ref().to_os_string());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Cmd
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args.extend(args.into_iter().map(|a| a.as_ref().to_os_string()));
        self
    }

    pub fn cwd(mut self, dir: impl AsRef<Path>) -> Cmd {
        self.cwd = Some(dir.as_ref().to_path_buf());
        self
    }

    /// Sets one environment variable on top of the inherited environment.
    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Cmd {
        self.env
            .push((key.as_ref().to_os_string(), value.as_ref().to_os_string()));
        self
    }

    /// Sets several environment variables.
    pub fn envs<I, K, V>(mut self, vars: I) -> Cmd
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<OsStr>,
        V: AsRef<OsStr>,
    {
        for (k, v) in vars {
            self = self.env(k, v);
        }
        self
    }

    /// Starts from an empty environment instead of the inherited one.
    pub fn env_clear(mut self) -> Cmd {
        self.env_clear = true;
        self
    }

    /// Bytes for the child's stdin; without them stdin is `/dev/null`.
    pub fn stdin(mut self, bytes: impl Into<Vec<u8>>) -> Cmd {
        self.stdin = Some(bytes.into());
        self
    }

    /// Kills the child (with SIGKILL) when it runs longer than `d`.
    pub fn timeout(mut self, d: Duration) -> Cmd {
        self.timeout = Some(d);
        self
    }

    /// Starts the child in its own process group, so a timeout kills
    /// everything it started. Such a child does not get the terminal's Ctrl-C;
    /// register a cleanup with [`interrupt::on_interrupt`] for it.
    pub fn group(mut self, own_group: bool) -> Cmd {
        self.group = own_group;
        self
    }

    /// Starts the child in a session of its own (which is also its own
    /// process group), so it has no controlling terminal: a program that would
    /// ask on the terminal (ssh's passphrase or host-key question) fails at
    /// once instead of being stopped as a background job.
    pub fn session(mut self, own_session: bool) -> Cmd {
        self.session = own_session;
        self
    }

    /// The program and its arguments, for log lines.
    pub fn display(&self) -> String {
        std::iter::once(&self.program)
            .chain(&self.args)
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn command(&self) -> Command {
        let mut c = Command::new(&self.program);
        c.args(&self.args);
        if let Some(dir) = &self.cwd {
            c.current_dir(dir);
        }
        if self.env_clear {
            c.env_clear();
        }
        for (k, v) in &self.env {
            c.env(k, v);
        }
        if self.session {
            // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
            unsafe {
                c.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        } else if self.group {
            c.process_group(0);
        }
        c
    }
}

/// What a finished child left: its exit code, or the signal that ended it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcOutput {
    /// The exit code; `None` when a signal ended the child.
    pub code: Option<i32>,
    /// The signal that ended the child.
    pub signal: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// The child ran past its timeout and was killed.
    pub timed_out: bool,
}

impl ProcOutput {
    /// Exit code 0.
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
    /// The exit code, 1 when there is none (Bun's `exitCode ?? 1`).
    pub fn status(&self) -> i32 {
        self.code.unwrap_or(1)
    }
    /// stdout as text (lossy UTF-8, as Bun's `toString()`).
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    /// stderr as text (lossy UTF-8).
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

fn status_parts(status: ExitStatus) -> (Option<i32>, Option<i32>) {
    (status.code(), status.signal())
}

/// Reads a pipe to its end on a thread; the result arrives on the receiver.
fn read_all<R: Read + Send + 'static>(pipe: Option<R>) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        let _ = tx.send(buf);
    });
    rx
}

/// Sends SIGKILL to `pid`, or to its whole group when it leads one.
fn kill(pid: i32, group: bool) {
    // SAFETY: plain syscalls with no memory arguments. The child is not reaped
    // yet (only `wait` reaps it), so `pid` still names it.
    unsafe {
        if group {
            libc::killpg(pid, libc::SIGKILL);
        } else {
            libc::kill(pid, libc::SIGKILL);
        }
    }
}

/// Runs `cmd` to its end and collects its output. An error only when the
/// child could not be started. Once an interruption is ending the process,
/// other threads than the cleanups' start no child here and don't act on one
/// that ends ([`interrupt::halt_if_ending`]); a child already running is not
/// waited for by the cleanups.
pub fn run(cmd: &Cmd) -> Result<ProcOutput> {
    interrupt::halt_if_ending();
    let mut c = cmd.command();
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    c.stdin(if cmd.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    let mut child = c
        .spawn()
        .map_err(|e| Error::msg(format!("cannot run {}: {e}", cmd.program.to_string_lossy())))?;
    if let (Some(bytes), Some(mut pipe)) = (cmd.stdin.clone(), child.stdin.take()) {
        thread::spawn(move || {
            let _ = pipe.write_all(&bytes);
        });
    }
    let out = read_all(child.stdout.take());
    let err = read_all(child.stderr.take());
    let pid = child.id() as i32;

    let (status, timed_out) = match cmd.timeout {
        None => (child.wait()?, false),
        Some(limit) => {
            // A waiter thread owns the child; this thread watches the clock.
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = tx.send(child.wait());
            });
            match rx.recv_timeout(limit) {
                Ok(status) => (status?, false),
                Err(_) => {
                    kill(pid, cmd.group);
                    let status = rx.recv().map_err(|_| Error::msg("lost the child process"))??;
                    (status, true)
                }
            }
        }
    };
    interrupt::halt_if_ending();
    let grace = if timed_out {
        Duration::from_millis(200)
    } else {
        DRAIN_GRACE
    };
    let deadline = Instant::now() + grace;
    let stdout = out
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_default();
    let stderr = err
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_default();
    let (code, signal) = status_parts(status);
    Ok(ProcOutput {
        code,
        signal,
        stdout,
        stderr,
        timed_out,
    })
}

/// Which pipe a chunk of output came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// A piece of a child's output, in the order it arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub stream: Stream,
    pub bytes: Vec<u8>,
}

/// The result of waiting for the next chunk.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Chunk(Chunk),
    /// Nothing arrived in time.
    Timeout,
    /// Both pipes are closed.
    Closed,
}

/// Kills a process group; cheap to clone into an interrupt cleanup.
#[derive(Debug, Clone, Copy)]
pub struct GroupKiller {
    pgid: i32,
}

impl GroupKiller {
    /// SIGKILL to every process in the group.
    pub fn kill(&self) {
        kill(self.pgid, true);
    }

    /// SIGTERM to every process in the group, which git ends on after
    /// removing its lock and temporary files.
    fn terminate(&self) {
        // SAFETY: a plain syscall with no memory arguments; callers hold the
        // group only while its leader is not reaped.
        unsafe {
            libc::killpg(self.pgid, libc::SIGTERM);
        }
    }
}

/// Receives a child's output as it comes.
pub type Echo<'a> = &'a dyn Fn(&[u8]);

/// How [`GroupChild::drain`] watches a child.
#[derive(Debug, Clone, Copy)]
pub struct Drain {
    /// When the whole group is killed and the child counts as timed out.
    pub timeout: Option<Duration>,
    /// Kill the group once the child ended (the harness), not only on a timeout.
    pub kill_after_exit: bool,
    /// How long output may still come after the child ended.
    pub grace: Duration,
    /// The same after a timeout.
    pub grace_timed_out: Duration,
}

/// How a drained child ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drained {
    /// The exit code; `None` when a signal ended it.
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
}

impl Drained {
    /// What 0.1.2 saw as the exit: Bun's `exited` gives 128 plus the signal
    /// number for a child a signal ended.
    pub fn exited(&self) -> i32 {
        self.code.or(self.signal.map(|s| 128 + s)).unwrap_or(1)
    }
}

/// A child running in its own process group, with its output streamed. While
/// it lives, an interruption kills its group.
pub struct GroupChild {
    child: Child,
    chunks: Receiver<Chunk>,
    pending_stdout: Vec<u8>,
    /// The interrupt registry's kill of the group, dropped before the leader
    /// is reaped (see [`run_in_group`]).
    interrupt: Option<interrupt::InterruptGuard>,
}

fn pump<R: Read + Send + 'static>(pipe: Option<R>, stream: Stream, tx: mpsc::SyncSender<Chunk>) {
    let Some(mut p) = pipe else { return };
    thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match p.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx
                        .send(Chunk {
                            stream,
                            bytes: buf[..n].to_vec(),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    });
}

/// Starts `cmd` in its own process group with stdout and stderr streamed.
/// The timeout and stdin of `cmd` are not used: the caller watches the clock.
/// An interrupted debaser takes the group with it: the kill is registered as
/// the child starts, and once an interruption is ending the process only the
/// cleanups' own children start.
pub fn spawn_group(cmd: &Cmd) -> Result<GroupChild> {
    let mut c = cmd.clone().group(true).command();
    c.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    let (mut child, guard) = interrupt::start_registered(|| {
        let child = c
            .spawn()
            .map_err(|e| Error::msg(format!("cannot run {}: {e}", cmd.program.to_string_lossy())))?;
        let killer = GroupKiller {
            pgid: child.id() as i32,
        };
        let kill: interrupt::CleanupFn = Box::new(move || killer.kill());
        Ok((child, kill))
    })?;
    let (tx, rx) = mpsc::sync_channel(QUEUED_CHUNKS);
    let out: Option<ChildStdout> = child.stdout.take();
    let err: Option<ChildStderr> = child.stderr.take();
    pump(out, Stream::Stdout, tx.clone());
    pump(err, Stream::Stderr, tx);
    Ok(GroupChild {
        child,
        chunks: rx,
        pending_stdout: Vec::new(),
        interrupt: Some(guard),
    })
}

impl GroupChild {
    pub fn pid(&self) -> i32 {
        self.child.id() as i32
    }

    /// A handle that kills this child's group, for the interrupt registry.
    pub fn killer(&self) -> GroupKiller {
        GroupKiller { pgid: self.pid() }
    }

    /// SIGKILL to the child and everything it started.
    pub fn kill_group(&self) {
        self.killer().kill();
    }

    /// The next chunk of output, waiting at most `timeout`.
    pub fn next_chunk(&self, timeout: Duration) -> Next {
        match self.chunks.recv_timeout(timeout) {
            Ok(c) => Next::Chunk(c),
            Err(RecvTimeoutError::Timeout) => Next::Timeout,
            Err(RecvTimeoutError::Disconnected) => Next::Closed,
        }
    }

    /// Whether the child has ended, without reaping it: until it is reaped its
    /// process group id cannot be given to another process.
    pub fn has_exited(&self) -> Result<bool> {
        // SAFETY: an all-zero siginfo_t is valid; waitid writes into it and
        // leaves si_pid zero when the child has not ended (WNOHANG).
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let r = unsafe {
            libc::waitid(
                libc::P_PID,
                self.pid() as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if r == -1 {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: waitid filled `info` for a WEXITED query. macOS also
        // reports a stopped child here: only an end counts.
        let pid = unsafe { info.si_pid() };
        Ok(pid != 0 && matches!(info.si_code, libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED))
    }

    /// The exit code and signal, when the child has ended.
    pub fn try_wait(&mut self) -> Result<Option<(Option<i32>, Option<i32>)>> {
        Ok(self.child.try_wait()?.map(status_parts))
    }

    /// Waits for the child to end: its exit code and signal.
    pub fn wait(&mut self) -> Result<(Option<i32>, Option<i32>)> {
        Ok(status_parts(self.child.wait()?))
    }

    /// Passes the child's output to `on_chunk` as it comes until the child
    /// ends, then for a little longer (children it left behind may hold the
    /// pipes open). Past `d.timeout` the whole group is killed and the child
    /// counts as timed out (0.1.2's timer beside `await child.exited`). A child
    /// that an interruption's cleanup killed is not reported: the caller's
    /// thread waits for the process to exit ([`interrupt::halt_if_ending`]).
    pub fn drain(&mut self, d: &Drain, mut on_chunk: impl FnMut(Chunk)) -> Result<Drained> {
        const POLL: Duration = Duration::from_millis(10);
        let started = Instant::now();
        let mut timed_out = false;
        let mut closed = false;
        let status = loop {
            if let Some(limit) = d.timeout
                && !timed_out
                && started.elapsed() >= limit
            {
                timed_out = true;
                self.kill_group();
            }
            if closed {
                match self.try_wait()? {
                    Some(status) => break status,
                    None => thread::sleep(POLL),
                }
                continue;
            }
            match self.next_chunk(POLL) {
                Next::Chunk(c) => on_chunk(c),
                Next::Closed => closed = true,
                Next::Timeout => {}
            }
            if let Some(status) = self.try_wait()? {
                break status;
            }
        };
        interrupt::halt_if_ending();
        if timed_out || d.kill_after_exit {
            self.kill_group();
        }
        let until = Instant::now() + if timed_out { d.grace_timed_out } else { d.grace };
        while !closed {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match self.next_chunk(left) {
                Next::Chunk(c) => on_chunk(c),
                Next::Closed => closed = true,
                Next::Timeout => break,
            }
        }
        interrupt::halt_if_ending();
        Ok(Drained {
            code: status.0,
            signal: status.1,
            timed_out,
        })
    }

    /// The complete lines of stdout, in order, until the pipe closes; stderr
    /// chunks are passed to `on_stderr`. A last line without a newline is
    /// returned too.
    pub fn stdout_lines(&mut self, mut on_stderr: impl FnMut(&[u8])) -> Vec<String> {
        let mut lines = Vec::new();
        while let Ok(chunk) = self.chunks.recv() {
            match chunk.stream {
                Stream::Stderr => on_stderr(&chunk.bytes),
                Stream::Stdout => {
                    self.pending_stdout.extend_from_slice(&chunk.bytes);
                    while let Some(at) = self.pending_stdout.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = self.pending_stdout.drain(..=at).collect();
                        lines.push(String::from_utf8_lossy(&line[..line.len() - 1]).into_owned());
                    }
                }
            }
        }
        if !self.pending_stdout.is_empty() {
            lines.push(String::from_utf8_lossy(&std::mem::take(&mut self.pending_stdout)).into_owned());
        }
        lines
    }
}

/// Kills a set of children at once, those running and those started later
/// (the fetch pool's cancellation, R15). A child joins with [`run_in_group`].
#[derive(Debug, Default)]
pub struct Canceller {
    cancelled: AtomicBool,
    running: Mutex<Vec<(u64, GroupKiller)>>,
    next: AtomicU64,
}

impl Canceller {
    pub fn new() -> Canceller {
        Canceller::default()
    }

    fn running(&self) -> MutexGuard<'_, Vec<(u64, GroupKiller)>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends the process group of every child running (SIGTERM, then SIGKILL
    /// from [`run_in_group`] after [`CANCEL_GRACE`]), and kills any started
    /// from now on.
    pub fn cancel(&self) {
        let running = self.running();
        self.cancelled.store(true, Ordering::SeqCst);
        for (_, k) in running.iter() {
            k.terminate();
        }
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Adds a running child; one that starts after the cancel is killed at once.
    fn enter(&self, k: GroupKiller) -> u64 {
        let mut running = self.running();
        if self.cancelled() {
            k.kill();
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        running.push((id, k));
        id
    }

    /// Takes a child out before it is reaped, so its process group id is
    /// never killed after the system may have given it to another process.
    fn leave(&self, id: u64) {
        self.running().retain(|(i, _)| *i != id);
    }
}

/// How long a cancelled child may take to end on SIGTERM before it gets SIGKILL.
const CANCEL_GRACE: Duration = Duration::from_millis(300);
/// How long output is still collected after a timeout killed the group.
const GRACE_TIMED_OUT: Duration = Duration::from_millis(200);

/// Runs `cmd` to its end in a process group of its own and collects its
/// output, as [`run`] does: an interruption kills the group, and so does
/// `cancel` (SIGTERM, then SIGKILL after [`CANCEL_GRACE`]; a child cancelled
/// before it started is not started and reports SIGKILL). Past `cmd`'s timeout
/// the group is killed and the child counts as timed out. The child's exit is
/// watched apart from its output: once it ended, output is collected for at
/// most [`DRAIN_GRACE`] more (something it left behind may hold the pipes),
/// and a child that closed its pipes but runs on is still timed and
/// cancelled. The stdin of `cmd` is not used.
pub fn run_in_group(cmd: &Cmd, cancel: Option<&Canceller>) -> Result<ProcOutput> {
    const POLL: Duration = Duration::from_millis(20);
    if cancel.is_some_and(Canceller::cancelled) {
        return Ok(ProcOutput {
            signal: Some(libc::SIGKILL),
            ..ProcOutput::default()
        });
    }
    let mut child = spawn_group(cmd)?;
    let mut joined = cancel.map(|c| (c, c.enter(child.killer())));
    let deadline = cmd.timeout.map(|t| Instant::now() + t);
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut timed_out = false;
    let mut cancel_seen: Option<Instant> = None;
    let mut killed = false;
    // When to stop collecting output: set once the child ended or was killed.
    let mut until: Option<Instant> = None;
    let (mut closed, mut exited) = (false, false);
    loop {
        let now = Instant::now();
        if !exited && child.has_exited()? {
            exited = true;
            let drain = now + DRAIN_GRACE;
            until = Some(until.map_or(drain, |u| u.min(drain)));
        }
        if !killed {
            if !exited && deadline.is_some_and(|d| now >= d) {
                timed_out = true;
                killed = true;
                child.kill_group();
                until = Some(now + GRACE_TIMED_OUT);
            } else if joined.as_ref().is_some_and(|(c, _)| c.cancelled()) {
                // A cancelled group ends whole: once the leader ended, what it
                // left behind may ignore SIGTERM. The leader is not reaped
                // until the end, so the group id still names this group.
                let seen = *cancel_seen.get_or_insert(now);
                if exited || now >= seen + CANCEL_GRACE {
                    killed = true;
                    child.kill_group();
                }
            }
        }
        if (closed && exited) || until.is_some_and(|u| now >= u) {
            break;
        }
        if closed {
            thread::sleep(POLL);
            continue;
        }
        match child.next_chunk(POLL) {
            Next::Chunk(c) => match c.stream {
                Stream::Stdout => stdout.extend(c.bytes),
                Stream::Stderr => stderr.extend(c.bytes),
            },
            Next::Closed => closed = true,
            Next::Timeout => {}
        }
    }
    // Out of the canceller and the interrupt registry just before the reap,
    // so the group id is never killed after the system may have reused it;
    // while an interruption ends debaser its cleanups come first.
    if let Some((c, id)) = joined.take() {
        c.leave(id);
    }
    child.interrupt = None;
    interrupt::halt_if_ending();
    let (code, signal) = child.wait()?;
    interrupt::halt_if_ending();
    Ok(ProcOutput {
        code,
        signal,
        stdout,
        stderr,
        timed_out,
    })
}

/// The executable `name` on the process's `PATH`.
pub fn which(name: &str) -> Option<PathBuf> {
    which_in(name, &std::env::var("PATH").unwrap_or_default())
}

/// The executable `name` on `path` (a `PATH` value); a name with a slash is
/// checked as it is.
pub fn which_in(name: &str, path: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let executable = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.is_empty() {
        return None;
    }
    if name.contains('/') {
        let p = PathBuf::from(name);
        return executable(&p).then_some(p);
    }
    path.split(':')
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d).join(name))
        .find(|p| executable(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only checks the process exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[test]
    fn a_child_gets_its_cwd_environment_and_stdin() {
        let out = run(&Cmd::new("sh")
            .args(["-c", "pwd; printf '%s\\n' \"$DEBASER_X\"; cat; echo oops >&2; exit 3"])
            .cwd("/")
            .env("DEBASER_X", "hello")
            .stdin("from stdin"))
        .unwrap();
        assert_eq!(out.stdout_text(), "/\nhello\nfrom stdin");
        assert_eq!(out.stderr_text(), "oops\n");
        assert_eq!(out.code, Some(3));
        assert!(!out.timed_out);
    }

    #[test]
    fn a_cleared_environment_reaches_the_child_empty() {
        let out = run(&Cmd::new("/usr/bin/env").env_clear().env("ONLY", "1")).unwrap();
        assert_eq!(out.stdout_text(), "ONLY=1\n");
    }

    #[test]
    fn a_signal_ends_a_child_without_an_exit_code() {
        let out = run(&Cmd::new("sh").args(["-c", "kill -TERM $$"])).unwrap();
        assert_eq!(out.code, None);
        assert_eq!(out.signal, Some(libc::SIGTERM));
        assert_eq!(out.status(), 1);
    }

    #[test]
    fn a_timeout_kills_the_whole_group() {
        let pids = pidfile("timeout-run");
        let script = r#"sleep 30 & echo $! > "$1"; wait"#;
        let started = Instant::now();
        let out = run(&Cmd::new("sh")
            .args(["-c", script, "sh"])
            .arg(&pids)
            .group(true)
            // Long enough for the shell to start and note the pid under load.
            .timeout(Duration::from_millis(1000)))
        .unwrap();
        assert!(out.timed_out);
        assert_eq!(out.signal, Some(libc::SIGKILL));
        assert!(started.elapsed() < Duration::from_secs(5));
        // The grandchild is killed too.
        assert_killed(&pids);
    }

    #[test]
    fn a_group_child_streams_its_output_and_dies_with_its_group() {
        let mut child = spawn_group(&Cmd::new("sh").args(["-c", "echo one; echo err >&2; printf two"])).unwrap();
        let mut errs = Vec::new();
        let lines = child.stdout_lines(|b| errs.extend_from_slice(b));
        assert_eq!(lines, vec!["one".to_string(), "two".to_string()]);
        assert_eq!(errs, b"err\n");
        assert_eq!(child.wait().unwrap(), (Some(0), None));

        let mut sleeper = spawn_group(&Cmd::new("sh").args(["-c", "sleep 30; sleep 30"])).unwrap();
        assert_eq!(sleeper.next_chunk(Duration::from_millis(50)), Next::Timeout);
        sleeper.kill_group();
        assert_eq!(sleeper.wait().unwrap(), (None, Some(libc::SIGKILL)));
    }

    fn drain(timeout_ms: Option<u64>, kill_after_exit: bool) -> Drain {
        Drain {
            timeout: timeout_ms.map(Duration::from_millis),
            kill_after_exit,
            grace: Duration::from_millis(300),
            grace_timed_out: Duration::from_millis(100),
        }
    }

    #[test]
    fn draining_passes_every_chunk_and_ends_with_the_exit_code() {
        let mut child = spawn_group(&Cmd::new("sh").args(["-c", "echo one; echo err >&2; exit 3"])).unwrap();
        let mut seen = Vec::new();
        let end = child.drain(&drain(None, false), |c| seen.push(c)).unwrap();
        assert_eq!(
            end,
            Drained {
                code: Some(3),
                signal: None,
                timed_out: false
            }
        );
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        for c in seen {
            match c.stream {
                Stream::Stdout => out.extend(c.bytes),
                Stream::Stderr => err.extend(c.bytes),
            }
        }
        assert_eq!((out.as_slice(), err.as_slice()), (&b"one\n"[..], &b"err\n"[..]));
    }

    /// A scratch file for the pid a test's shell leaves behind.
    fn pidfile(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("debaser-proc-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("grandchild")
    }

    /// The process whose pid is in `file` ends soon (the kernel may take a moment).
    fn assert_killed(file: &Path) {
        let pid: i32 = std::fs::read_to_string(file).unwrap().trim().parse().unwrap();
        let gone = (0..50).any(|_| {
            thread::sleep(Duration::from_millis(20));
            !alive(pid)
        });
        assert!(gone, "process {pid} outlived its group");
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn draining_kills_the_group_past_the_timeout() {
        let pids = pidfile("timeout-group");
        let script = r#"sleep 30 & echo $! > "$1"; sleep 30"#;
        let started = Instant::now();
        let mut child = spawn_group(&Cmd::new("sh").args(["-c", script, "sh"]).arg(&pids)).unwrap();
        // A long grace: only the group's death closes the output in time.
        let d = Drain {
            grace_timed_out: Duration::from_secs(10),
            // Long enough for the shell to start and note the pid under load.
            ..drain(Some(1000), false)
        };
        let end = child.drain(&d, |_| {}).unwrap();
        assert!(end.timed_out);
        assert_eq!(end.code, None);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_killed(&pids);
    }

    #[test]
    fn a_child_left_behind_holding_the_output_is_waited_for_only_a_little() {
        // The background sleep keeps stdout open after the shell exits.
        let started = Instant::now();
        let mut child = spawn_group(&Cmd::new("sh").args(["-c", "sleep 30 & echo done"])).unwrap();
        let end = child.drain(&drain(None, false), |_| {}).unwrap();
        assert_eq!(end.code, Some(0));
        assert!(started.elapsed() < Duration::from_secs(5));
        // Without kill_after_exit the leftover lives on: end it here.
        child.kill_group();

        // With it, the leftover dies at once and closes the output, well
        // before a long grace would end.
        let pids = pidfile("kill-after-exit");
        let script = r#"sleep 30 & echo $! > "$1"; echo done"#;
        let started = Instant::now();
        let mut harness = spawn_group(&Cmd::new("sh").args(["-c", script, "sh"]).arg(&pids)).unwrap();
        let d = Drain {
            grace: Duration::from_secs(10),
            ..drain(None, true)
        };
        let end = harness.drain(&d, |_| {}).unwrap();
        assert_eq!(end.code, Some(0));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_killed(&pids);
    }

    #[test]
    fn a_consumer_that_falls_behind_holds_the_child_back_and_loses_nothing() {
        // Far more than the queued chunks and a pipe buffer hold.
        const SIZE: usize = 4 << 20;
        let mut child = spawn_group(&Cmd::new("head").args(["-c", &SIZE.to_string(), "/dev/zero"])).unwrap();
        thread::sleep(Duration::from_millis(500));
        assert_eq!(
            child.try_wait().unwrap(),
            None,
            "the child ran ahead of a consumer that took nothing"
        );
        let mut got = 0;
        let end = child.drain(&drain(None, false), |c| got += c.bytes.len()).unwrap();
        assert_eq!((end.code, got), (Some(0), SIZE));
    }

    #[test]
    fn which_finds_executables_on_the_path() {
        assert_eq!(which_in("sh", "/nonexistent:/bin"), Some(PathBuf::from("/bin/sh")));
        assert_eq!(which_in("sh", ""), None);
        assert_eq!(which_in("/bin/sh", ""), Some(PathBuf::from("/bin/sh")));
        assert!(which("sh").is_some());
    }

    #[test]
    fn a_group_run_collects_output_and_its_exit() {
        let out = run_in_group(&Cmd::new("sh").args(["-c", "echo out; echo err >&2; exit 3"]), None).unwrap();
        assert_eq!(
            (out.code, out.stdout_text().as_str(), out.stderr_text().as_str()),
            (Some(3), "out\n", "err\n")
        );
        assert!(!out.timed_out);
    }

    #[test]
    fn a_group_run_past_its_timeout_is_killed_with_everything_it_started() {
        let started = Instant::now();
        let out = run_in_group(
            &Cmd::new("sh")
                .args(["-c", "sleep 30 & echo $!; wait"])
                // Long enough for sh to print the pid under a loaded suite
                // (300 ms was not, run 17), far below the 30 s sleep.
                .timeout(Duration::from_secs(2)),
            None,
        )
        .unwrap();
        assert!(out.timed_out && started.elapsed() < Duration::from_secs(10), "{out:?}");
        let pid: i32 = out.stdout_text().trim().parse().unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(!alive(pid), "the grandchild outlived the timeout");
    }

    #[test]
    fn a_cancel_kills_the_running_groups_and_keeps_later_ones_from_starting() {
        let cancel = Canceller::new();
        let started = Instant::now();
        thread::scope(|s| {
            let runs: Vec<_> = (0..3)
                .map(|_| s.spawn(|| run_in_group(&Cmd::new("sh").args(["-c", "sleep 30"]), Some(&cancel)).unwrap()))
                .collect();
            thread::sleep(Duration::from_millis(300));
            cancel.cancel();
            // SIGTERM first, so git can remove its lock and temporary files.
            for r in runs {
                assert_eq!(r.join().unwrap().signal, Some(libc::SIGTERM));
            }
        });
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(cancel.cancelled() && cancel.running().is_empty());
        // Once cancelled, nothing starts.
        let late = run_in_group(&Cmd::new("sh").args(["-c", "exit 0"]), Some(&cancel)).unwrap();
        assert_eq!((late.code, late.signal), (None, Some(libc::SIGKILL)));
    }

    #[test]
    fn a_cancelled_group_that_ignores_sigterm_gets_sigkill() {
        let cancel = Canceller::new();
        let started = Instant::now();
        thread::scope(|s| {
            let run = s.spawn(|| {
                run_in_group(
                    &Cmd::new("sh").args(["-c", "trap '' TERM; sleep 30; sleep 30"]),
                    Some(&cancel),
                )
                .unwrap()
            });
            thread::sleep(Duration::from_millis(300));
            cancel.cancel();
            assert_eq!(run.join().unwrap().signal, Some(libc::SIGKILL));
        });
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    }

    #[test]
    fn a_cancelled_group_ends_whole_though_the_leader_left_one_that_ignores_sigterm() {
        let cancel = Canceller::new();
        let pids = pidfile("cancel-leftover");
        // The leader ends on SIGTERM; the child it started ignores it.
        let script = r#"(trap '' TERM; exec sleep 30) & echo $! > "$1"; wait"#;
        thread::scope(|s| {
            let run =
                s.spawn(|| run_in_group(&Cmd::new("sh").args(["-c", script, "sh"]).arg(&pids), Some(&cancel)).unwrap());
            let waiting = Instant::now();
            while std::fs::read_to_string(&pids).map_or(true, |t| t.trim().is_empty())
                && waiting.elapsed() < Duration::from_secs(10)
            {
                thread::sleep(Duration::from_millis(20));
            }
            cancel.cancel();
            run.join().unwrap();
        });
        assert_killed(&pids);
    }

    #[test]
    fn a_group_run_ends_with_its_child_though_something_it_left_holds_the_output() {
        let started = Instant::now();
        let out = run_in_group(
            &Cmd::new("sh")
                .args(["-c", "sleep 30 & echo $!"])
                .timeout(Duration::from_secs(60)),
            None,
        )
        .unwrap();
        // Done once the shell exited and the drain grace passed, not at the timeout.
        assert!(
            started.elapsed() < DRAIN_GRACE + Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        assert_eq!((out.code, out.signal, out.timed_out), (Some(0), None, false));
        let pid: i32 = out.stdout_text().trim().parse().unwrap();
        kill(pid, false);
    }

    #[test]
    fn a_stopped_group_run_is_not_taken_for_ended_and_still_times_out() {
        let started = Instant::now();
        let out = run_in_group(
            &Cmd::new("sh")
                .args(["-c", "kill -STOP $$; echo resumed"])
                .timeout(Duration::from_millis(500)),
            None,
        )
        .unwrap();
        assert!(out.timed_out && started.elapsed() < Duration::from_secs(5), "{out:?}");
        assert_eq!(out.signal, Some(libc::SIGKILL));
    }

    #[test]
    fn a_group_run_that_closed_its_output_is_still_timed_and_cancelled() {
        let quiet = || Cmd::new("sh").args(["-c", "exec >/dev/null 2>&1; sleep 30"]);
        let started = Instant::now();
        let out = run_in_group(&quiet().timeout(Duration::from_millis(300)), None).unwrap();
        assert!(out.timed_out && started.elapsed() < Duration::from_secs(5), "{out:?}");
        let cancel = Canceller::new();
        let started = Instant::now();
        thread::scope(|s| {
            let run = s.spawn(|| run_in_group(&quiet(), Some(&cancel)).unwrap());
            thread::sleep(Duration::from_millis(300));
            cancel.cancel();
            let out = run.join().unwrap();
            assert!(out.signal.is_some() && !out.timed_out, "{out:?}");
        });
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    }

    #[test]
    fn a_session_child_has_no_terminal_and_leads_its_own_group() {
        let mut child = spawn_group(&Cmd::new("sleep").arg("30").session(true)).unwrap();
        let pid = child.pid();
        // SAFETY: plain queries of a live child's ids.
        let (sid, pgid) = unsafe { (libc::getsid(pid), libc::getpgid(pid)) };
        assert_eq!((sid, pgid), (pid, pid));
        child.kill_group();
        assert_eq!(child.wait().unwrap(), (None, Some(libc::SIGKILL)));
        let mut grouped = spawn_group(&Cmd::new("sleep").arg("30")).unwrap();
        let pid = grouped.pid();
        // SAFETY: as above.
        let (sid, pgid) = unsafe { (libc::getsid(pid), libc::getpgid(pid)) };
        assert_eq!(pgid, pid);
        assert_ne!(sid, pid, "a group of its own, in debaser's session");
        grouped.kill_group();
        grouped.wait().unwrap();
    }
}
